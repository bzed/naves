// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The visible water of a map (spec 2026-11-28, 5.5; water plan Task 6): the river and stream pieces of the game laid
//! along every reach, the planes a lake is covered with, the ground raised inside a plane, and the stones along a bed.
//!
//! **A reach is a chain of chords** (ruling 1 of Task 6). The straight water pieces of the game carry no end points
//! (`docs/formats/rail-water-objects.md`, section 6): only their bounding box is known, so a curved piece cannot be
//! chained at all. A reach is therefore walked along its length, and at every step the longest straight chord of the
//! line is taken whose own span stays within [`CHORD_SIDEWAYS_M`] of the line and whose surface stays within
//! [`PROFILE_ABOVE_M`] over the profile. Water overlaps without a seam (section 9.6), so the pieces need no exact ends;
//! a piece is centred on its chord, so it reaches past the joint at both ends and no wedge opens on the outside of a
//! bend, where a piece overlaps its neighbour by what the bend takes out of it — by at most half of itself (ruling 1 of
//! the second round), which bounds how many pieces a bend spends. A bend no whole piece can follow is laid with **one
//! piece on the bend's own bisector**, its window as long as [`CHORD_SIDEWAYS_M`] allows and no shorter: 1.4 m at a
//! right angle, 3.9 m at 30 degrees. Its own sheet is longer than its window, so it covers the corner and the wedge
//! outside it, and no cascade of short pieces is needed.
//!
//! **Everything is scaled uniformly** (ruling 2): Chernarus scales every water piece the same on all three axes
//! (section 9.1), and an across-only scale is lost between the server and the client (section 9.4). A stream piece is
//! scaled from [`STREAM_MIN_SCALE`] to [`STREAM_MAX_SCALE`], a river piece from [`RIVER_MIN_SCALE`] to
//! [`RIVER_MAX_SCALE`], and its length shrinks with its width.
//!
//! **The width comes from the carved ground** (ruling 3), not from the class: at samples along a chord the trough is
//! measured on the final ground, how far it lies under the piece's surface on each side, and the piece is made as wide
//! as the wider side plus [`WIDTH_SURPLUS_M`] each side — the surplus is hidden in the bank. Where a side does not
//! close within the crest of the channel, the water stands over the bank there and the reach is reported
//! ([`Rule::WaterLeak`]).
//!
//! **The heights are the game's own** (ruling 5, section 9.2): the origin of a piece lies below the water surface it
//! shows — [`RIVER_ORIGIN_BELOW_SURFACE_M`] for a river, [`STREAM_ORIGIN_BELOW_SURFACE_M`] for a stream,
//! [`PLANE_ORIGIN_BELOW_SURFACE_M`] for a plane. **The pitch** follows the profile up to the pitch the class's pieces
//! take in the game ([`RIVER_MAX_PITCH_DEG`], [`STREAM_MAX_PITCH_DEG`], section 9.1); where the profile falls faster,
//! the piece keeps the level of its downstream end and the drop is left at the joint above it.
//!
//! **A lake is covered with planes** (ruling 9): squares of [`LAKE_PLANE_SIDE_M`] metres times a uniform scale, turned
//! to the narrowest rectangle around the outline and all at one level, overlapping [`LAKE_PLANE_OVERLAP_M`]. The ground
//! inside a plane but outside the outline is raised to [`LAKE_GROUND_ABOVE_M`] over the water by the carve, which is
//! why the plan of the planes is made here **before** the heights are solved. A square that would need a raise of more
//! than [`LAKE_RAISE_MAX_M`] is split into four, down to [`LAKE_PLANE_MIN_SIDE_M`]; what still lies under the water is
//! reported, one finding per lake with its worst place. A lake that OpenStreetMap draws intermittent gets no plane.
//!
//! **Creeks carry no water of their own** (ruling 7): their channel is dry, with stone groups along the bed
//! ([`STONES_EVERY_M`], seeded from the project's seed and the reach's id). Water is laid only where the bed is flat and
//! long — a grade under [`CREEK_WATER_MAX_GRADE`] over more than [`CREEK_WATER_MIN_RUN_M`] metres — and there with the
//! stream pieces of the class. No streambed model is used in this task: every one of them carries a sheet of water of
//! its own, so a bed cannot be dry, and a 14 m slab does not fit a 1.5 m creek (section 9.5); the game check decides
//! about them.
//!
//! **Every object has a stable identity** `water/<feature>/<slot>`: the reach or the lake it belongs to and its place
//! along it, so that an edit of the user's survives a rebuild of the rest of the map. The work is bounded per reach and
//! per lake — the chords of one line, the squares of one outline — and the output is the same for the same input.

use std::collections::BTreeMap;

use crate::catalog::{PieceCatalog, WaterPart, WaterPiece};
use crate::corridor::{Channel, Pt, WaterClass};
use crate::heightmap::Heightmap;
use crate::objects::{GeneratedObject, ObjectId};
use crate::validate::{Rule, Violation};
use crate::water::BANK_FREEBOARD_M;
use crate::water::levels::{Levels, RIVER_MAX_PITCH_DEG, STREAM_MAX_PITCH_DEG};
use crate::water::network::{FlowNetwork, Lake, Reach};

/// How far the origin of a river piece stands below the water surface it shows, in metres (section 9.2 of
/// `docs/formats/rail-water-objects.md`: `river_24_24` gives +0.17 m against the engine's water query).
pub const RIVER_ORIGIN_BELOW_SURFACE_M: f64 = 0.17;

/// How far the origin of a stream piece stands below its water surface, in metres (section 9.2: +0.09 m).
pub const STREAM_ORIGIN_BELOW_SURFACE_M: f64 = 0.09;

/// How far the origin of a lake or pond plane stands below its water surface, in metres (section 9.2: +0.10 m).
pub const PLANE_ORIGIN_BELOW_SURFACE_M: f64 = 0.10;

/// How much wider than the trough a piece is made on each side, in metres (ruling 3): the surplus is hidden in the
/// bank, so that the edge of the water sheet is never seen on the bed.
pub const WIDTH_SURPLUS_M: f64 = 0.3;

/// How far a chord may lie from the line it is laid along, in metres (ruling 1): the pieces are straight.
pub const CHORD_SIDEWAYS_M: f64 = 0.5;

/// How far a piece may stand over the profile of its reach, in metres (rulings 1 and 6): above that the water would
/// stand over the bank instead of in the trough.
pub const PROFILE_ABOVE_M: f64 = 0.10;

/// The smallest scale a stream piece is laid at (ruling 2): 2.8 m of water. Smaller worked in the game (section 9.4),
/// and Chernarus uses no less than 0.63, so this is the safe floor.
pub const STREAM_MIN_SCALE: f64 = 0.2;

/// The largest scale a stream piece is laid at (ruling 2): 16.8 m of water, a little over the 14 m of the model.
pub const STREAM_MAX_SCALE: f64 = 1.2;

/// The smallest scale a river piece is laid at (ruling 2): 12 m of water.
pub const RIVER_MIN_SCALE: f64 = 0.5;

/// The largest scale a river piece is laid at (ruling 2): the model's own 24 m.
pub const RIVER_MAX_SCALE: f64 = 1.0;

/// How far two rows of river pieces side by side overlap, in metres (ruling 4).
pub const ROW_OVERLAP_M: f64 = 2.0;

/// How many rows of river pieces a river may be laid with (ruling 4): 4 rows cover 90 m of water. A river wider than
/// that is reported ([`Rule::RiverWiderThanPieces`]) and laid with the widest the pieces allow.
pub const ROWS_MAX: usize = 4;

/// How often the scale of a reach's pieces is solved again before it is taken as it is: each pass chains the reach
/// once, measures the trough against its own chords and takes the scale the trough asks for. Four passes are enough
/// for the scale to settle on a trough of one map, and bound the work per reach.
pub const SCALE_PASSES: usize = 4;

/// How far apart the line and the trough are sampled, in metres.
pub const SAMPLE_STEP_M: f64 = 2.0;

/// How far apart the trough is probed across the line, in metres: fine enough for the shore of a channel carved on a
/// grid of a few metres.
pub const ACROSS_STEP_M: f64 = 0.5;

/// How often a stone group is laid along a bed, in metres (ruling 8).
pub const STONES_EVERY_M: f64 = 15.0;

/// The steepest a creek's bed may run and still carry water, as a rise over run (ruling 7, spec 5.5): under 2 %.
pub const CREEK_WATER_MAX_GRADE: f64 = 0.02;

/// How long a stretch of a creek's bed must be before it carries water, in metres (ruling 7): longer than 20 m.
pub const CREEK_WATER_MIN_RUN_M: f64 = 20.0;

/// How far the water must stand over the ground outside its trough before it counts as a leak, in metres (ruling 13).
pub const LEAK_MIN_RISE_M: f64 = 0.3;

/// How long a leak must run along a reach before it is reported, in metres (ruling 13).
pub const LEAK_MIN_RUN_M: f64 = 4.0;

/// How far the water surface may drop at a joint of two pieces before the step is counted, in metres (ruling 6).
pub const STEP_JOINT_M: f64 = 0.5;

/// The side of a lake plane's square at scale 1, in metres (section 6: `lake_50x50` is a 52 m square).
pub const LAKE_PLANE_SIDE_M: f64 = 52.0;

/// How far two lake planes overlap, in metres (ruling 9): the game shows one seamless surface over an overlap.
pub const LAKE_PLANE_OVERLAP_M: f64 = 0.5;

/// The smallest side a lake plane is split down to, in metres (ruling 9: about 6.5 m).
pub const LAKE_PLANE_MIN_SIDE_M: f64 = 6.5;

/// How much a lake plane may raise the ground inside it and outside its outline before the square is split, in metres
/// (ruling 9).
pub const LAKE_RAISE_MAX_M: f64 = 1.0;

/// How far above the water the ground inside a plane and outside the outline is left, in metres (ruling 9).
pub const LAKE_GROUND_ABOVE_M: f64 = 0.1;

/// How many pieces and stones a single reach is laid with at most, so that a line of no sense cannot buy unbounded
/// work: at the shortest piece of 1.2 m this is 120 km of water in one reach.
pub const MAX_LAID: usize = 100_000;

/// The surface and the pitch of one water object.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Level {
    /// The height of the object's origin, in map metres.
    pub height: f64,
    /// How far it is tilted nose up about the axis across its heading, in radians.
    pub pitch: f64,
}

/// One plane of a lake: a square of the game's `lake_50x50`, turned and scaled.
#[derive(Debug, Clone, PartialEq)]
pub struct Plane {
    /// The lake it belongs to.
    pub lake: String,
    /// Its centre, in map metres.
    pub centre: Pt,
    /// Its turn in radians: the yaw that lays the square's local x axis along the narrowest rectangle's across side.
    pub yaw: f64,
    /// Its side, in metres.
    pub side_m: f64,
}

impl Plane {
    /// Whether the map point `p` lies in its square.
    #[must_use]
    pub fn holds(&self, p: Pt) -> bool {
        let half = self.side_m / 2.0;
        if !(half.is_finite() && half >= 0.0) {
            return false;
        }
        let (sin, cos) = self.yaw.sin_cos();
        let (rx, ry) = (p.0 - self.centre.0, p.1 - self.centre.1);
        // the frame of the square: its own x axis first
        let x = rx * cos - ry * sin;
        let y = rx * sin + ry * cos;
        x.abs() <= half && y.abs() <= half
    }
}

/// The planes of the lakes of a map, and the ground they raise: what [`crate::water::beds::carve`] digs the lake's bed
/// with (ruling 9).
///
/// The plan is made before the heights are solved, because the ground inside a plane and outside the outline must end
/// above the water, which is the carve's work. The carve applies [`LakePlanes::raised`] to every vertex that is not in
/// a channel, and reports the places that still lie under the water.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct LakePlanes {
    /// The planes of every lake, in the order of the network's lakes and then of the squares.
    pub planes: Vec<Plane>,
    /// Every vertex a plane raises, by its index in [`Heightmap::h`], with the height it is raised to, in ascending
    /// vertex order.
    pub raised: BTreeMap<usize, f64>,
}

impl LakePlanes {
    /// The squares of `lake`, in the order of the plan.
    pub fn of_lake<'a>(&'a self, lake: &'a str) -> impl Iterator<Item = &'a Plane> {
        self.planes.iter().filter(move |plane| plane.lake == lake)
    }

    /// Whether it holds no plane at all.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.planes.is_empty()
    }
}

/// What the pieces of a map came to, for the report of the stage (water plan Task 8).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Counts {
    /// How many objects were laid of each model, by model path, in ascending order.
    pub pieces: BTreeMap<String, usize>,
    /// How many stone groups were laid.
    pub stones: usize,
    /// How many lake planes there are.
    pub planes: usize,
    /// How many joints of the pieces are a step deeper than [`STEP_JOINT_M`].
    pub steps: usize,
    /// How many findings the pieces made ([`Rule::WaterLeak`], [`Rule::RiverWiderThanPieces`]).
    pub findings: usize,
}

impl Counts {
    /// Counts one object of `model`.
    fn laid(&mut self, model: &str) {
        let entry = self.pieces.entry(model.to_string()).or_insert(0);
        *entry = entry.saturating_add(1);
    }
}

/// Everything the water surfaces of a map are: the objects, where each of them stands, and what was found.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Surfaces {
    /// The pieces, the planes and the stones, in the order of the network: the reaches first, then the lakes.
    pub objects: Vec<GeneratedObject>,
    /// Where the origin of each object stands and how it is pitched, by its id. An object without an entry stands on
    /// the ground (a stone group does).
    pub levels: BTreeMap<ObjectId, Level>,
    /// What the pieces found, in the order of the network.
    pub findings: Vec<Violation>,
    /// What a reader should know and what is no finding of a rule: a catalog without a water model a class needs, for
    /// one line per class (ruling 15).
    pub warnings: Vec<String>,
    /// What was laid and what it found.
    pub counts: Counts,
}

/// A straight chord of a line: the span a piece is laid over.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Chord {
    /// Where it starts and where it ends, in map metres.
    a: Pt,
    b: Pt,
}

impl Chord {
    /// Its length in metres.
    fn length_m(self) -> f64 {
        (self.b.0 - self.a.0).hypot(self.b.1 - self.a.1)
    }

    /// The place at `t` metres from its start.
    fn at(self, t: f64) -> Pt {
        let length = self.length_m();
        if !(length.is_finite() && length > 0.0) {
            return self.a;
        }
        let s = (t / length).clamp(0.0, 1.0);
        (
            self.a.0 + (self.b.0 - self.a.0) * s,
            self.a.1 + (self.b.1 - self.a.1) * s,
        )
    }

    /// How far along the chord the place `p` lies, and how far sideways from it, in metres.
    fn project(self, p: Pt) -> (f64, f64) {
        let length = self.length_m();
        if !(length.is_finite() && length > 0.0) {
            return (0.0, (p.0 - self.a.0).hypot(p.1 - self.a.1));
        }
        let (dx, dy) = (
            (self.b.0 - self.a.0) / length,
            (self.b.1 - self.a.1) / length,
        );
        let (rx, ry) = (p.0 - self.a.0, p.1 - self.a.1);
        (rx * dx + ry * dy, (rx * dy - ry * dx).abs())
    }

    /// The unit direction of the chord, or `(1, 0)` for one of no length.
    fn direction(self) -> Pt {
        let length = self.length_m();
        if !(length.is_finite() && length > 0.0) {
            return (1.0, 0.0);
        }
        (
            (self.b.0 - self.a.0) / length,
            (self.b.1 - self.a.1) / length,
        )
    }

    /// The yaw of the piece laid on this chord, in radians: the angle whose sine is the chord's step east and whose
    /// cosine is its step north — the best fit of the model's own +z axis of `piece_transform`.
    fn yaw(self) -> f64 {
        let (dx, dy) = self.direction();
        dx.atan2(dy)
    }

    /// The place `across` metres to the left of the chord's direction, at `t` metres from its start.
    fn offset(self, t: f64, across: f64) -> Pt {
        let (dx, dy) = self.direction();
        let p = self.at(t);
        (p.0 - dy * across, p.1 + dx * across)
    }
}

/// The total length of a line of points, in metres.
fn line_length(points: &[Pt]) -> f64 {
    points
        .windows(2)
        .map(|pair| match pair {
            &[a, b] => (b.0 - a.0).hypot(b.1 - a.1),
            _ => 0.0,
        })
        .sum()
}

/// The place `along` metres from the start of `points`, held at the line's two ends.
fn line_at(points: &[Pt], along: f64) -> Option<Pt> {
    let first = points.first().copied()?;
    let last = points.last().copied()?;
    if !along.is_finite() || along <= 0.0 {
        return Some(first);
    }
    let mut met = 0.0_f64;
    for pair in points.windows(2) {
        let &[a, b] = pair else {
            continue;
        };
        let length = (b.0 - a.0).hypot(b.1 - a.1);
        if !(length.is_finite() && length > 0.0) {
            continue;
        }
        if met + length >= along {
            let t = ((along - met) / length).clamp(0.0, 1.0);
            return Some((a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t));
        }
        met += length;
    }
    Some(last)
}

/// The value of a profile of (metres along, height) knots at `along` metres, held flat beyond its two ends. `None`
/// for no knots and for a position that is not a number.
fn profile_at(knots: &[(f64, f64)], along: f64) -> Option<f64> {
    if !along.is_finite() {
        return None;
    }
    let first = *knots.first()?;
    let last = *knots.last()?;
    if along <= first.0 {
        return Some(first.1);
    }
    if along >= last.0 {
        return Some(last.1);
    }
    let after = knots.partition_point(|&(at, _)| at <= along);
    let before = knots.get(after.saturating_sub(1))?;
    let next = knots.get(after).unwrap_or(&last);
    let span = next.0 - before.0;
    if !(span.is_finite() && span > 0.0) {
        return Some(next.1);
    }
    Some(before.1 + (next.1 - before.1) * ((along - before.0) / span))
}

/// The water surface of a reach, in metres, at `along` metres from where its water enters: the level solve's own
/// surface, and for a creek, which carries none, the bed its banks hold at [`BANK_FREEBOARD_M`] under their top.
fn surface_of(levels: &Levels, reach: &Reach, along: f64) -> Option<f64> {
    if let Some(knots) = levels.reach_surface.get(&reach.id) {
        return profile_at(knots, along);
    }
    levels
        .bank_top(&reach.id, along)
        .map(|top| top - BANK_FREEBOARD_M)
}

/// The steepest pitch a piece of `class` is laid at, in radians: the limit of the class (ruling 6).
fn max_pitch(class: WaterClass) -> f64 {
    match class {
        WaterClass::River => RIVER_MAX_PITCH_DEG,
        WaterClass::Stream | WaterClass::Creek => STREAM_MAX_PITCH_DEG,
    }
    .to_radians()
}

/// How far the origin of a piece of `class` stands below the water surface it shows (ruling 5): the game's own figure.
fn origin_below(class: WaterClass) -> f64 {
    match class {
        WaterClass::River => RIVER_ORIGIN_BELOW_SURFACE_M,
        WaterClass::Stream | WaterClass::Creek => STREAM_ORIGIN_BELOW_SURFACE_M,
    }
}

/// The scale a piece of `class` may be laid at, the smallest and the largest (ruling 2).
fn scale_bounds(class: WaterClass) -> (f64, f64) {
    match class {
        WaterClass::River => (RIVER_MIN_SCALE, RIVER_MAX_SCALE),
        WaterClass::Stream | WaterClass::Creek => (STREAM_MIN_SCALE, STREAM_MAX_SCALE),
    }
}

/// The scale a piece of `model_width` metres takes to cover a trough that reaches `widest` metres to one side of its
/// centre line, clamped to the bounds of `class` (rulings 2, 3).
///
/// A piece is laid as wide as the trough plus [`WIDTH_SURPLUS_M`] each side, and the game scales a water piece alike in
/// all three axes, so one number covers both (ruling 2): the trough of a stream 4.1 m to each side of its line is 8.8 m
/// of piece, and a `stream_14` takes the scale 0.63 for it — the narrowest a stream is laid at on the game's own map.
fn scale_for(widest: f64, crest: f64, model_width: f64, class: WaterClass) -> f64 {
    let (min_scale, max_scale) = scale_bounds(class);
    if !(widest.is_finite() && model_width.is_finite() && model_width > 0.0) {
        return min_scale;
    }
    (2.0 * (piece_half(widest, crest) / model_width)).clamp(min_scale, max_scale)
}

/// How far to one side of its centre line a piece of the water may reach, in metres (ruling 4 of the second round): the
/// trough plus [`WIDTH_SURPLUS_M`] for the bank to hide the edge in, and never beyond the crest of the channel.
fn piece_half(widest: f64, crest: f64) -> f64 {
    let wanted = widest + WIDTH_SURPLUS_M;
    if !(wanted.is_finite() && wanted > 0.0) {
        return 0.0;
    }
    if crest.is_finite() && crest > 0.0 {
        wanted.min(crest)
    } else {
        wanted
    }
}

/// Where the crest of the channel of `channel` lies from its centre line, in metres: the furthest the water of the reach
/// may reach to a side.
fn crest_of(channel: Channel, cell: f64) -> f64 {
    let top = channel.top_m() / 2.0;
    // a channel narrower than two cells is dug as the V of the cells its line crosses (spec 5.4), and the ground the
    // carve leaves under the water reaches a cell past the bed on such a grid: the same two cells the trough itself is
    // measured over, so that a piece is never wider than the ground it is measured on
    let slack = if cell.is_finite() && cell > 0.0 {
        2.0 * cell
    } else {
        0.0
    };
    if top.is_finite() && top > 0.0 {
        top + slack
    } else {
        channel.bed_m / 2.0 + slack
    }
}

/// The straight pieces of `class` the catalog holds, longest first, as (model, length, width).
///
/// A river takes the river pieces, a stream and a creek the stream pieces. A catalog that holds none of them gives an
/// empty list, and the reach gets no water rather than a panic (ruling 15).
fn line_pieces(catalog: &PieceCatalog, class: WaterClass) -> Vec<(String, f64, f64)> {
    let wanted = match class {
        WaterClass::River => WaterPart::River,
        WaterClass::Stream | WaterClass::Creek => WaterPart::Stream,
    };
    let mut found: Vec<(String, f64, f64)> = catalog
        .water()
        .iter()
        .filter(|piece: &&WaterPiece| piece.part == wanted && piece.part.is_line())
        .filter(|piece| piece.length_m.is_finite() && piece.length_m > 0.0)
        .map(|piece| (piece.model.clone(), piece.length_m, piece.width_m))
        .collect();
    found.sort_by(|a, b| b.1.total_cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    found
}

/// The planes a lake may be covered with: the models of the catalog that are a plane, in ascending model order.
fn plane_pieces(catalog: &PieceCatalog) -> Vec<(String, f64)> {
    catalog
        .water()
        .iter()
        .filter(|piece: &&WaterPiece| matches!(piece.part, WaterPart::Plane { .. }))
        .map(|piece| (piece.model.clone(), piece.width_m))
        .collect()
}

/// The stone groups of the catalog, in ascending model order.
fn stone_pieces(catalog: &PieceCatalog) -> Vec<String> {
    catalog
        .water()
        .iter()
        .filter(|piece: &&WaterPiece| piece.part == WaterPart::Stones)
        .map(|piece| piece.model.clone())
        .collect()
}

/// How far the line lies sideways from `chord` at its widest, in metres, sampled every [`SAMPLE_STEP_M`].
fn sideways_of(chord: Chord, points: &[Pt], from: f64, to: f64) -> f64 {
    let mut worst = 0.0_f64;
    let mut at = from;
    let mut apart = |p: Pt| {
        let (_, across) = chord.project(p);
        if across.is_finite() {
            worst = worst.max(across);
        }
    };
    while at <= to {
        if let Some(p) = line_at(points, at) {
            apart(p);
        }
        at += SAMPLE_STEP_M;
    }
    // the corners of the line, which the samples every SAMPLE_STEP_M can miss: the place a chord leaves the line the
    // most is a corner's, and a chord laid over one that the samples step past is a chord off the line
    let mut met = 0.0_f64;
    for pair in points.windows(2) {
        let &[a, b] = pair else {
            continue;
        };
        let length = (b.0 - a.0).hypot(b.1 - a.1);
        if !(length.is_finite() && length > 0.0) {
            continue;
        }
        met += length;
        if met >= from && met <= to {
            apart(b);
        }
    }
    worst
}

/// The piece laid over a span of `length` metres where no piece of the class fits it as a chord: the chord's own
/// surface, lowered until it lies under the profile everywhere.
///
/// A profile that turns downwards in the middle of a span would stand the straight sheet over its bank there, and the
/// drop of the water at the joint that this leaves is what ruling 6 asks for instead. It is the last resort of
/// [`chain`], so it never fails: `None` only for a span with no surface at all.
fn fit_span_forced(
    profile: &dyn Fn(f64) -> Option<f64>,
    length: f64,
    class: WaterClass,
) -> Option<Fit> {
    let up = profile(0.0)?;
    let down = profile(length)?;
    if !(up.is_finite() && down.is_finite() && length.is_finite() && length > 0.0) {
        return None;
    }
    let limit = max_pitch(class);
    let pitch = (down - up).atan2(length).clamp(-limit, limit);
    let fit = Fit { up, down, pitch };
    let over = over_profile(&|t| fit.surface(t, length), profile, length);
    Some(Fit {
        up: up - over,
        down: down - over,
        pitch,
    })
}

/// How far a surface stands over the profile of its reach at its worst, in metres, sampled every [`ACROSS_STEP_M`].
fn over_profile(
    surface: &dyn Fn(f64) -> f64,
    profile: &dyn Fn(f64) -> Option<f64>,
    length: f64,
) -> f64 {
    let mut worst = f64::NEG_INFINITY;
    let mut t = 0.0;
    while t <= length {
        if let Some(want) = profile(t)
            && want.is_finite()
        {
            let over = surface(t) - want;
            if over.is_finite() {
                worst = worst.max(over);
            }
        }
        t += ACROSS_STEP_M;
    }
    if worst.is_finite() { worst } else { 0.0 }
}

/// A piece fitted over a span of a reach: where its surface ends and how it is tilted.
#[derive(Debug, Clone, Copy)]
struct Fit {
    /// The water surface at the piece's upstream end.
    up: f64,
    /// The water surface at its downstream end.
    down: f64,
    /// Its pitch, nose up (positive where the water rises towards the downstream end).
    pitch: f64,
}

impl Fit {
    /// The water surface at `t` metres from the piece's upstream end.
    fn surface(&self, t: f64, length: f64) -> f64 {
        let mid = f64::midpoint(self.up, self.down);
        mid + (t - length / 2.0) * self.pitch.tan()
    }

    /// The height of the piece's origin: its surface at its own centre, less what the game puts the origin below it.
    fn height(&self, class: WaterClass) -> f64 {
        f64::midpoint(self.up, self.down) - origin_below(class)
    }
}

/// The piece fitted over a span of `length` metres of a reach of `class` whose water surface at `t` metres from the
/// span's start is `profile(t)`, or `None` where the span has no surface.
///
/// The pitch is the chord's own where it is inside the class's limit, so that the surface runs from the profile at the
/// span's start to the profile at its end; where the profile falls faster the piece keeps the level of its downstream
/// end and rises towards its start at the limit, and the drop is left at the joint above it (ruling 6).
fn fit_span(profile: &dyn Fn(f64) -> Option<f64>, length: f64, class: WaterClass) -> Option<Fit> {
    if !(length.is_finite() && length > 0.0) {
        return None;
    }
    let up = profile(0.0)?;
    let down = profile(length)?;
    if !(up.is_finite() && down.is_finite()) {
        return None;
    }
    let limit = max_pitch(class);
    let wanted = (down - up).atan2(length);
    let fit = if wanted.abs() <= limit {
        Fit {
            up,
            down,
            pitch: wanted,
        }
    } else {
        let pitch = limit * wanted.signum();
        Fit {
            up: down + length * pitch.tan().abs(),
            down,
            pitch,
        }
    };
    let over = over_profile(&|t| fit.surface(t, length), profile, length);
    (over <= PROFILE_ABOVE_M).then_some(fit)
}

/// One piece as it is laid: its model, its chord, the metres along the reach where its span starts, its scale and its
/// fit.
#[derive(Debug, Clone)]
struct Laid {
    /// The model path of the piece.
    model: String,
    /// Its chord, which its origin is centred on.
    chord: Chord,
    /// The metres along the reach where the chord starts.
    along_m: f64,
    /// Its scale (one number: the game scales water pieces uniformly, ruling 2).
    scale: f64,
    /// Where its surface runs and how it is tilted.
    fit: Fit,
    /// Whether it is the piece of a bend, laid on the bend's own bisector rather than along a chord of the line: its
    /// chord cuts the corner, so its trough is the corner's and not the reach's.
    bend: bool,
}

impl Laid {
    /// Its length along its own axis: the chord's own length.
    fn length_m(&self) -> f64 {
        self.chord.length_m()
    }
}

/// Lays a chain of chords along `points` from `from` to `to` metres, for the pieces of `class` scaled by `scale`.
///
/// The longest chord of `pieces` is taken at every step whose own span stays within [`CHORD_SIDEWAYS_M`] of the line
/// and whose surface stays within [`PROFILE_ABOVE_M`] of the profile; where none of them does, the shortest is laid
/// anyway, because the water is there and a bend of the line is no reason for a dry channel. The walk is bounded by the
/// length of the line and by [`MAX_LAID`].
fn chain(
    points: &[Pt],
    profile: &dyn Fn(f64) -> Option<f64>,
    pieces: &[(String, f64, f64)],
    scale: f64,
    class: WaterClass,
    from: f64,
    to: f64,
) -> Vec<Laid> {
    let mut laid: Vec<Laid> = Vec::new();
    let mut at = from;
    let piece_half = pieces
        .iter()
        .map(|(_, _, width)| *width)
        .fold(0.0_f64, f64::max)
        * scale
        / 2.0;
    let mut guard = 0_usize;
    while at < to - 0.05 && guard < MAX_LAID {
        guard = guard.saturating_add(1);
        let left = to - at;
        let mut chosen: Option<Laid> = None;
        let mut fallback: Option<Laid> = None;
        for (model, model_length, _) in pieces {
            let length = (model_length * scale).min(left);
            if !(length.is_finite() && length > 0.0) {
                continue;
            }
            let (Some(a), Some(b)) = (line_at(points, at), line_at(points, at + length)) else {
                continue;
            };
            let chord = Chord { a, b };
            if !(chord.length_m().is_finite() && chord.length_m() > 0.0) {
                continue;
            }
            let offset = at;
            // the last piece tried is the shortest: where none of them fits as a chord, this one is laid anyway, lowered
            // under the profile
            if let Some(forced) = fit_span_forced(&|t| profile(offset + t), length, class) {
                fallback = Some(Laid {
                    model: model.clone(),
                    chord,
                    along_m: at,
                    scale,
                    fit: forced,
                    bend: false,
                });
            }
            let Some(fit) = fit_span(&|t| profile(offset + t), length, class) else {
                continue;
            };
            let sideways = sideways_of(chord, points, at, at + length);
            if sideways <= CHORD_SIDEWAYS_M {
                chosen = Some(Laid {
                    model: model.clone(),
                    chord,
                    along_m: at,
                    scale,
                    fit,
                    bend: false,
                });
                break;
            }
        }
        let (one, next) = if let Some(one) = chosen {
            let length = one.length_m().max(ACROSS_STEP_M);
            // the next piece starts early enough that the wedge on the outside of a bend does not open at the water's
            // width: the pieces overlap by what the bend takes out of them (ruling 1)
            // a point `piece_half` to the side of the joint lies `piece_half * tan(turn)` past the end edge of the piece
            // that ends there, so that is what the next piece has to reach back; the turn is the one of the chord the
            // next piece is laid along, which is not the line's direction at the joint. A piece overlaps another by at
            // most half of it (ruling 1 of the second round), which bounds how many pieces a bend spends.
            let turn = two_chord_turn(points, at + length, length, one.chord.direction());
            let overlap = (piece_half * turn.tan()).clamp(0.0, 0.5 * length);
            (one, (at + length - overlap).max(at + ACROSS_STEP_M))
        } else if let Some(bend) = bend_piece(points, profile, pieces, scale, class, at, to) {
            // a bend no whole piece can follow: one piece on the bend's bisector, its window as long as the 0.5 m of
            // the chord tolerance allow and no shorter, and the walk goes on past the bend (ruling 1 of the second
            // round). Its own sheet is longer than its window, so it covers the corner and the wedge outside it.
            let length = bend.length_m().max(ACROSS_STEP_M);
            let joint = bend.along_m + length;
            (bend, (joint - length / 2.0).max(at + ACROSS_STEP_M))
        } else if let Some(one) = fallback {
            let length = one.length_m().max(ACROSS_STEP_M);
            let turn = two_chord_turn(points, at + length, length, one.chord.direction());
            let overlap = (piece_half * turn.tan()).clamp(0.0, 0.5 * length);
            (one, (at + length - overlap).max(at + ACROSS_STEP_M))
        } else {
            break;
        };
        laid.push(one);
        at = next;
    }
    laid
}

/// The piece of a bend: the water of a corner no whole piece can follow, laid on the bend's own bisector, with the
/// longest window the chord tolerance allows and no shorter, or `None` where the line turns nowhere between `from` and
/// `to` (ruling 1 of the second round).
///
/// The straight water pieces of the game cannot follow a bend: a chord of a whole piece over a corner of a right angle
/// leaves the line by metres. What follows it is the corner-cutting chord — its direction is the bisector of the two
/// branches — as long as the tolerance allows: a corner of a turn `t` needs a window of
/// `2 * CHORD_SIDEWAYS_M / sin(t / 2)`, which is 1.4 m for a right angle and 3.9 m for 30 degrees. That is one piece
/// where the pieces of a bend used to be laid in a cascade, each reaching back over 80 % of its own length, and the
/// sheet of the piece, longer than its window, covers the wedge on the outside of the bend.
fn bend_piece(
    points: &[Pt],
    profile: &dyn Fn(f64) -> Option<f64>,
    pieces: &[(String, f64, f64)],
    scale: f64,
    class: WaterClass,
    from: f64,
    to: f64,
) -> Option<Laid> {
    let (model, model_length, _) = pieces.last()?;
    let reach = (model_length * scale).max(2.0 * ACROSS_STEP_M);
    let (bend_at, turn) = sharpest_bend(points, from, (from + reach).min(to))?;
    let half_sin = (turn / 2.0).sin();
    if !(half_sin.is_finite() && half_sin > 0.0) {
        return None;
    }
    let window = (2.0 * CHORD_SIDEWAYS_M / half_sin).clamp(2.0 * ACROSS_STEP_M, reach);
    let start = (bend_at - window / 2.0).max(from);
    let end = (start + window).min(to);
    let length = end - start;
    if !(length.is_finite() && length > 0.0) {
        return None;
    }
    let (a, b) = (line_at(points, start)?, line_at(points, end)?);
    let chord = Chord { a, b };
    if !(chord.length_m().is_finite() && chord.length_m() > 0.0) {
        return None;
    }
    let fit = fit_span(&|t| profile(start + t), length, class)
        .or_else(|| fit_span_forced(&|t| profile(start + t), length, class))?;
    Some(Laid {
        model: model.clone(),
        chord,
        along_m: start,
        scale,
        fit,
        bend: true,
    })
}

/// The place between `from` and `to` metres where the line of `points` turns the most, with the turn in radians: where a
/// straight piece of the water cannot follow it.
fn sharpest_bend(points: &[Pt], from: f64, to: f64) -> Option<(f64, f64)> {
    let mut best: Option<(f64, f64)> = None;
    let mut met = 0.0_f64;
    for pair in points.windows(2) {
        let &[a, b] = pair else {
            continue;
        };
        let length = (b.0 - a.0).hypot(b.1 - a.1);
        if !(length.is_finite() && length > 0.0) {
            continue;
        }
        met += length;
        // a bend at the very place the walk reached is the bend to lay a piece on
        if !(met >= from && met < to) {
            continue;
        }
        let Some(after) = line_at(points, met + SAMPLE_STEP_M) else {
            continue;
        };
        let Some(here) = line_at(points, met) else {
            continue;
        };
        let (ux, uy) = ((b.0 - a.0) / length, (b.1 - a.1) / length);
        let (vx, vy) = (after.0 - here.0, after.1 - here.1);
        let v = vx.hypot(vy);
        if !(v.is_finite() && v > 0.0) {
            continue;
        }
        let dot = (ux * vx / v + uy * vy / v).clamp(-1.0, 1.0);
        let turn = dot.acos();
        if turn.is_finite() && best.is_none_or(|(have, _)| turn > have) {
            best = Some((turn, met));
        }
    }
    best.map(|(turn, at)| (at, turn))
}

/// How far the chord of the span `span` metres long that starts `along` metres along `points` turns against the
/// direction `before`, in radians: the turn between a piece and the one laid after it.
fn two_chord_turn(points: &[Pt], along: f64, span: f64, before: Pt) -> f64 {
    let (Some(a), Some(b)) = (line_at(points, along), line_at(points, along + span)) else {
        return 0.0;
    };
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let length = dx.hypot(dy);
    if !(length.is_finite() && length > 0.0) {
        return 0.0;
    }
    let (dx, dy) = (dx / length, dy / length);
    let dot = (before.0 * dx + before.1 * dy).clamp(-1.0, 1.0);
    // a bend of more than a right angle reaches back the whole of the piece, which the cap of the caller takes
    dot.acos().min(std::f64::consts::FRAC_PI_2)
}

/// How far to each side of a piece's chord the trough lies under its water surface, in metres, and how much of the
/// chord's length stands over the ground outside the trough (ruling 3).
///
/// The trough is read on the ground the carve left ([`Carved::heightmap`]) at samples along the chord and probed across
/// it every [`ACROSS_STEP_M`] up to the crest of the channel. A side that does not close within the crest stops there
/// and counts its length as a leak.
fn trough_of(base: &Heightmap, laid: &Laid, channel: Channel) -> Trough {
    let length = laid.length_m();
    let cell = f64::from(base.cell_m);
    let crest = channel.top_m() / 2.0;
    // the crest of the channel, plus the two cells a terrain grid lets the ground under the water reach: a vertex a cell
    // outside the bed is dug too, and the reading between that vertex and the one past it lies under the surface still
    let limit = if crest.is_finite() && crest > 0.0 {
        crest + 2.0 * cell.abs() + WIDTH_SURPLUS_M
    } else {
        channel.bed_m / 2.0 + 2.0 * cell.abs() + WIDTH_SURPLUS_M
    };
    let mut trough = Trough::default();
    if !(length.is_finite() && length > 0.0) {
        return trough;
    }
    let mut t = 0.0_f64;
    while t <= length + 1e-9 {
        let mut leaked = 0.0_f64;
        let level = laid.fit.surface(t, length);
        let p = laid.chord.at(t);
        let (dx, dy) = laid.chord.direction();
        // the water's edge on each side: the furthest probe whose ground still lies under the surface
        let mut sides = [0.0_f64, 0.0_f64];
        // the left of the chord first, then the right
        for (index, sign) in [(1.0_f64), -1.0].into_iter().enumerate() {
            let mut across = 0.0_f64;
            let mut open = true;
            while across < limit {
                let next = (across + ACROSS_STEP_M).min(limit);
                let probe = (p.0 + sign * -dy * next, p.1 + sign * dx * next);
                if f64::from(base.sample(probe.0, probe.1).height) >= level {
                    open = false;
                    break;
                }
                across = next;
            }
            if let Some(side) = sides.get_mut(index) {
                *side = across;
            }
            if open {
                // the ground is still under the surface at the crest: the water stands over the bank here
                let over = level
                    - f64::from(
                        base.sample(p.0 + sign * -dy * limit, p.1 + sign * dx * limit)
                            .height,
                    );
                if over.is_finite() && over > LEAK_MIN_RISE_M {
                    leaked = leaked.max(over);
                }
            }
        }
        let [left, right] = sides;
        trough.left = trough.left.max(left);
        trough.right = trough.right.max(right);
        if leaked > 0.0 {
            trough.leak_m += SAMPLE_STEP_M.min(length);
            trough.leak_rise_m = trough.leak_rise_m.max(leaked);
            if trough.leak_at.is_none() {
                trough.leak_at = Some(p);
            }
        }
        t += SAMPLE_STEP_M;
    }
    trough
}

/// How far the trough of a chain of pieces reaches on each side of its chords, and where the water stands over the
/// bank.
#[derive(Debug, Clone, Default, PartialEq)]
struct Trough {
    /// How far the trough reaches to the left of the piece's own left, in metres.
    left: f64,
    /// How far it reaches to the right, in metres.
    right: f64,
    /// How much of the chain's length stands over the ground outside the trough, in metres.
    leak_m: f64,
    /// The most it stands over that ground, in metres.
    leak_rise_m: f64,
    /// The first place it stands over the ground outside the trough.
    leak_at: Option<Pt>,
}

impl Trough {
    /// The widest the trough is on one side of a chord, in metres.
    fn widest(&self) -> f64 {
        self.left.max(self.right)
    }
}

/// Whether a trough is a leak a player would see (ruling 13 of the second round): the edge of the water sheet stands
/// [`LEAK_MIN_RISE_M`] or more over the ground outside the trough, and it does so along [`LEAK_MIN_RUN_M`] of the
/// reach's length or more. A bank cut away by less than that is no finding.
fn is_leak(trough: &Trough) -> bool {
    trough.leak_at.is_some()
        && trough.leak_m >= LEAK_MIN_RUN_M
        && trough.leak_rise_m >= LEAK_MIN_RISE_M
}

/// The stretches of a creek that carry water: the runs of its bed whose grade is under [`CREEK_WATER_MAX_GRADE`] and
/// that are longer than [`CREEK_WATER_MIN_RUN_M`] metres, as (from, to) in metres from where its water enters (ruling 7).
fn creek_runs(levels: &Levels, reach: &Reach, total: f64) -> Vec<(f64, f64)> {
    let mut runs: Vec<(f64, f64)> = Vec::new();
    if !(total.is_finite() && total > 0.0) {
        return runs;
    }
    let mut start: Option<f64> = None;
    let mut at = 0.0_f64;
    while at < total {
        let to = (at + SAMPLE_STEP_M).min(total);
        let grade = match (surface_of(levels, reach, at), surface_of(levels, reach, to)) {
            (Some(a), Some(b)) => ((a - b) / (to - at)).abs(),
            _ => f64::INFINITY,
        };
        let flat = grade.is_finite() && grade < CREEK_WATER_MAX_GRADE;
        match (flat, start) {
            (true, None) => start = Some(at),
            (false, Some(from)) => {
                if at - from > CREEK_WATER_MIN_RUN_M {
                    runs.push((from, at));
                }
                start = None;
            }
            _ => {}
        }
        at = to;
    }
    if let Some(from) = start
        && total - from > CREEK_WATER_MIN_RUN_M
    {
        runs.push((from, total));
    }
    runs
}

/// A seeded number from the project's `seed` and a name: the same input gives the same number, in every build and on
/// every machine (FNV-1a, so that no hash map's order may leak into it).
fn seeded(seed: u64, name: &str) -> u64 {
    let mut hash = 0xcbf2_9ce4_8422_2325_u64 ^ seed;
    for byte in name.as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

/// The chain of pieces of one reach at `scale`, its trough measured on the ground, and what it leaked: the pieces the
/// leave-out `spans` keep out are not laid and not measured.
#[expect(
    clippy::too_many_arguments,
    reason = "one input per source, as a chain and its trough need them"
)]
fn measure_chain(
    base: &Heightmap,
    reach: &Reach,
    levels: &Levels,
    profile: &dyn Fn(f64) -> Option<f64>,
    pieces: &[(String, f64, f64)],
    scale: f64,
    spans: &[(f64, f64)],
    total: f64,
) -> (Vec<Laid>, Trough) {
    let mut laid: Vec<Laid> = Vec::new();
    let mut trough = Trough::default();
    let mut runs: Vec<(f64, f64)> = Vec::new();
    if reach.class == WaterClass::Creek {
        runs = creek_runs(levels, reach, total);
    } else {
        runs.push((0.0, total));
    }
    for (from, to) in runs {
        for one in chain(&reach.points, profile, pieces, scale, reach.class, from, to) {
            if span_holds(spans, one.along_m, one.along_m + one.length_m()) {
                continue;
            }
            // the piece of a bend cuts the corner: the ground it spans is the corner's, not the reach's, so it is no
            // part of what the reach's own width is read from
            if one.bend {
                laid.push(one);
                continue;
            }
            let measured = trough_of(base, &one, reach.channel);
            trough.left = trough.left.max(measured.left);
            trough.right = trough.right.max(measured.right);
            if measured.leak_m > 0.0 {
                trough.leak_m += measured.leak_m;
                trough.leak_rise_m = trough.leak_rise_m.max(measured.leak_rise_m);
                if trough.leak_at.is_none() {
                    trough.leak_at = measured.leak_at;
                }
            }
            laid.push(one);
        }
    }
    (laid, trough)
}

/// Lays the pieces of one reach as objects — one per chord and per row of a wide river — with the level and the pitch
/// each of them stands at.
fn lay_objects(reach: &Reach, laid: &[Laid], rows: usize, row_width: f64, out: &mut Surfaces) {
    let step = (row_width - ROW_OVERLAP_M).max(row_width / 2.0);
    for (slot, one) in laid.iter().enumerate() {
        let slot = u32::try_from(slot).unwrap_or(u32::MAX);
        let length = one.length_m();
        for row in 0..rows {
            let across = (f64::from(u32::try_from(row).unwrap_or(u32::MAX))
                - f64::from(u32::try_from(rows.saturating_sub(1)).unwrap_or(u32::MAX)) / 2.0)
                * step;
            let at = one.chord.offset(length / 2.0, across);
            let id = ObjectId {
                preset: match (one.bend, row) {
                    (true, 0) => "water-bend".to_string(),
                    (true, _) => format!("water-bend-{row}"),
                    (false, 0) => "water".to_string(),
                    (false, _) => format!("water-{row}"),
                },
                feature: reach.id.clone(),
                slot,
            };
            let level = Level {
                height: one.fit.height(reach.class),
                pitch: one.fit.pitch,
            };
            out.counts.laid(&one.model);
            out.levels.insert(id.clone(), level);
            out.objects.push(GeneratedObject {
                id,
                model: one.model.clone(),
                x: at.0,
                y: at.1,
                yaw: one.chord.yaw(),
                scale: one.scale,
            });
        }
    }
}

/// The objects of one reach: its pieces (one per row of a wide river), the stones along its bed, and what they found.
fn lay_reach(
    base: &Heightmap,
    reach: &Reach,
    levels: &Levels,
    catalog: &PieceCatalog,
    seed: u64,
    spans: &[(f64, f64)],
    out: &mut Surfaces,
) {
    let total = line_length(&reach.points);
    if !(total.is_finite() && total > 0.0) {
        return;
    }
    let pieces = line_pieces(catalog, reach.class);
    if pieces.is_empty() && matches!(reach.class, WaterClass::River | WaterClass::Stream) {
        let name = match reach.class {
            WaterClass::River => "river",
            _ => "stream",
        };
        let once = format!("holds no {name} piece");
        if !out.warnings.iter().any(|have| have.contains(&once)) {
            out.warnings.push(format!(
                "the catalog holds no {name} piece, so the {name} reach {} is laid without water",
                reach.id
            ));
        }
        return;
    }
    let Some(model_width) =
        pieces
            .iter()
            .map(|(_, _, width)| *width)
            .fold(None, |worst: Option<f64>, width| {
                (width.is_finite() && width > 0.0)
                    .then(|| worst.map_or(width, |have: f64| have.max(width)))
            })
    else {
        return;
    };
    let profile = |t: f64| surface_of(levels, reach, t);
    // the crest of the reach's channel: the furthest a piece of its water may reach to a side (ruling 4 of the second
    // round), for a piece whose trough would be wider than the banks that hold it
    let crest = crest_of(reach.channel, f64::from(base.cell_m));
    // the scale is grown until the pieces are wide enough for the trough they are laid over (ruling 3)
    let (min_scale, _) = scale_bounds(reach.class);
    let mut scale = min_scale;
    let mut laid_scale = scale;
    let mut laid: Vec<Laid> = Vec::new();
    let mut trough = Trough::default();
    for _ in 0..SCALE_PASSES {
        laid_scale = scale;
        let (chain, measured) =
            measure_chain(base, reach, levels, &profile, &pieces, scale, spans, total);
        laid = chain;
        trough = measured;
        let want = scale_for(trough.widest(), crest, model_width, reach.class);
        if !(want.is_finite() && want > scale) {
            break;
        }
        scale = want;
    }
    if (laid_scale - scale).abs() > f64::EPSILON {
        // the pieces have to be laid at the scale they are finally measured with
        let (chain, measured) =
            measure_chain(base, reach, levels, &profile, &pieces, scale, spans, total);
        laid = chain;
        trough = measured;
    }
    let widest = piece_half(trough.widest(), crest);
    // how many rows of pieces the water needs at this scale (ruling 4), and no row that would reach beyond the crest of
    // the channel on the outside: a water wider than the pieces may cover within its own banks is reported instead
    let row_width = model_width * scale;
    let rows = rows_for(widest, crest, row_width);
    if row_coverage(rows, row_width) < widest
        && let Some(at) = trough.leak_at.or_else(|| reach.points.first().copied())
    {
        out.findings.push(Violation {
            rule: Rule::RiverWiderThanPieces,
            at,
            message: format!(
                "the water of {} reaches {widest:.1} m to one side of its centre line, wider than the {rows} row(s) of \
                 water pieces its banks hold ({:.1} m): another row would reach over them",
                reach.id,
                row_coverage(rows, row_width)
            ),
        });
    }
    lay_objects(reach, &laid, rows, row_width, out);
    // the steps at the joints (ruling 6)
    for pair in laid.windows(2) {
        let (Some(before), Some(after)) = (pair.first(), pair.get(1)) else {
            continue;
        };
        if before.fit.down - after.fit.up > STEP_JOINT_M {
            out.counts.steps = out.counts.steps.saturating_add(1);
        }
    }
    // the water that stands over its bank (ruling 13)
    if is_leak(&trough)
        && let Some(at) = trough.leak_at
    {
        out.findings.push(Violation {
            rule: Rule::WaterLeak,
            at,
            message: format!(
                "the water of {} stands up to {:.2} m over the ground outside its banks along {:.0} m of its length: \
                 the trough does not close within the crest of its channel there, so the edge of the water sheet \
                 lies on the bank",
                reach.id, trough.leak_rise_m, trough.leak_m
            ),
        });
    }
    // the stones along a stream's and a creek's bed (ruling 8)
    if reach.class != WaterClass::River {
        lay_stones(reach, catalog, seed, spans, total, out);
    }
}

/// How many rows of pieces of `row_width` metres the water needs to reach `widest` metres to a side of its centre line,
/// adding no row that would reach beyond the crest of the channel (ruling 4 of the second round).
fn rows_for(widest: f64, crest: f64, row_width: f64) -> usize {
    let mut rows = 1_usize;
    while rows < ROWS_MAX
        && row_coverage(rows, row_width) < widest
        && row_coverage(rows.saturating_add(1), row_width) <= crest
    {
        rows = rows.saturating_add(1);
    }
    rows
}

/// How far to one side of its centre a row of `rows` pieces of `row_width` metres reaches, in metres.
fn row_coverage(rows: usize, row_width: f64) -> f64 {
    let rows = u32::try_from(rows).unwrap_or(u32::MAX);
    let step = (row_width - ROW_OVERLAP_M).max(row_width / 2.0);
    row_width / 2.0 + f64::from(rows.saturating_sub(1)) / 2.0 * step
}

/// Whether the stretch from `from` to `to` metres along a reach lies in one of the spans a crossing leaves out (ruling
/// 11).
fn span_holds(spans: &[(f64, f64)], from: f64, to: f64) -> bool {
    spans.iter().any(|&(start, end)| {
        let (start, end) = if start <= end {
            (start, end)
        } else {
            (end, start)
        };
        start.is_finite() && end.is_finite() && from < end && to > start
    })
}

/// Lays the stone groups of a reach along its bed: one every [`STONES_EVERY_M`] metres, at a place across the bed that
/// the project's `seed` and the reach's id pick (ruling 8). A stone group stands on the ground of the bed, so it gets
/// no level of its own.
fn lay_stones(
    reach: &Reach,
    catalog: &PieceCatalog,
    seed: u64,
    spans: &[(f64, f64)],
    total: f64,
    out: &mut Surfaces,
) {
    let stones = stone_pieces(catalog);
    let count = u64::try_from(stones.len()).unwrap_or(0);
    if count == 0 || !(total.is_finite() && total > 0.0) {
        return;
    }
    let mut slot = 0_u32;
    let mut at = STONES_EVERY_M / 2.0;
    while at < total && slot < u32::MAX {
        if !span_holds(spans, at, at)
            && let Some(p) = line_at(&reach.points, at)
        {
            let pick = seeded(seed, &format!("{}:{at:.3}", reach.id));
            // the place across the bed, and the turn of the group
            let ahead = line_at(&reach.points, at + ACROSS_STEP_M).unwrap_or(p);
            let behind = line_at(&reach.points, (at - ACROSS_STEP_M).max(0.0)).unwrap_or(p);
            let (ax, ay) = (ahead.0 - behind.0, ahead.1 - behind.1);
            let along = ax.hypot(ay);
            let (dx, dy) = if along.is_finite() && along > 0.0 {
                (ax / along, ay / along)
            } else {
                (1.0, 0.0)
            };
            let bound = reach.channel.bed_m.abs().max(0.0) / 2.0;
            let fraction = f64::from(u32::try_from(pick % 1000).unwrap_or(0)) / 1000.0;
            let across = (fraction - 0.5) * 2.0 * bound;
            let index = usize::try_from(pick % count).unwrap_or(0);
            let Some(model) = stones.get(index) else {
                at += STONES_EVERY_M;
                continue;
            };
            out.counts.stones = out.counts.stones.saturating_add(1);
            out.counts.laid(model);
            out.objects.push(GeneratedObject {
                id: ObjectId {
                    preset: "water-stones".to_string(),
                    feature: reach.id.clone(),
                    slot,
                },
                model: model.clone(),
                x: p.0 - dy * across,
                y: p.1 + dx * across,
                yaw: f64::from(u32::try_from(pick % 628).unwrap_or(0)) / 100.0,
                scale: 1.0,
            });
            slot = slot.saturating_add(1);
        }
        at += STONES_EVERY_M;
    }
}

/// A square of the plane plan, in map metres: `lake_50x50` turned by `yaw` and scaled to `side`.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Square {
    /// Its centre.
    centre: Pt,
    /// Its turn, in radians: the compass angle of its own x axis.
    yaw: f64,
    /// Its side.
    side_m: f64,
}

impl Square {
    /// Whether the map point `p` lies in it.
    fn holds(&self, p: Pt) -> bool {
        let half = self.side_m / 2.0;
        if !(half.is_finite() && half >= 0.0) {
            return false;
        }
        let (sin, cos) = self.yaw.sin_cos();
        let (rx, ry) = (p.0 - self.centre.0, p.1 - self.centre.1);
        // the frame of the square: its own x axis first
        let x = rx * cos - ry * sin;
        let y = rx * sin + ry * cos;
        x.abs() <= half && y.abs() <= half
    }

    /// The box of the grid this square covers, clamped to the map's vertices, as (first column, last column, first row,
    /// last row).
    fn grid_box(&self, base: &Heightmap) -> Option<(u32, u32, u32, u32)> {
        let cell = f64::from(base.cell_m);
        let last = base.size.saturating_sub(1);
        if !(cell.is_finite() && cell > 0.0) {
            return None;
        }
        let (sin, cos) = self.yaw.sin_cos();
        let half = self.side_m.abs() / 2.0;
        // the square's own corners, so that the box holds all of it whatever its turn
        let reach_x = half * (cos.abs() + sin.abs());
        let reach_y = half * (sin.abs() + cos.abs());
        let clamp = |value: f64| -> u32 {
            let col = (value / cell).round();
            if !col.is_finite() {
                return 0;
            }
            #[expect(
                clippy::cast_possible_truncation,
                clippy::cast_sign_loss,
                reason = "a column of the grid, clamped to the grid's own size"
            )]
            let col = col.clamp(0.0, f64::from(last)) as u32;
            col.min(last)
        };
        let first_col = clamp(self.centre.0 - reach_x);
        let last_col = clamp(self.centre.0 + reach_x);
        let first_row = clamp(self.centre.1 - reach_y);
        let last_row = clamp(self.centre.1 + reach_y);
        Some((first_col, last_col, first_row, last_row))
    }
}

/// The narrowest rectangle around `outline`, turned to it: (the across side's direction, the across extent, the along
/// extent), both extents in metres. The direction is the compass angle of the rectangle's across side.
fn narrowest_rectangle(outline: &[Pt]) -> Option<(f64, f64, f64)> {
    if outline.len() < 3 {
        return None;
    }
    let mut best: Option<(f64, f64, f64, f64)> = None;
    // a degree of turn is fine enough for a lake: the squares are 6.5 m at the smallest and the overlap is 0.5 m
    for step in 0..90 {
        let yaw = f64::from(step) * std::f64::consts::PI / 180.0;
        let (sin, cos) = yaw.sin_cos();
        let mut across = (f64::INFINITY, f64::NEG_INFINITY);
        let mut along = (f64::INFINITY, f64::NEG_INFINITY);
        for &(x, y) in outline {
            let u = x * cos - y * sin;
            let v = x * sin + y * cos;
            if u.is_finite() && v.is_finite() {
                across = (across.0.min(u), across.1.max(u));
                along = (along.0.min(v), along.1.max(v));
            }
        }
        let (width, height) = (across.1 - across.0, along.1 - along.0);
        if !(width.is_finite() && height.is_finite() && width >= 0.0 && height >= 0.0) {
            continue;
        }
        let (short, long) = if width <= height {
            (width, height)
        } else {
            (height, width)
        };
        let area = short * long;
        if best.is_none_or(|(have, _, _, _)| area < have) {
            best = Some((area, yaw, short, long));
        }
    }
    best.map(|(_, yaw, short, long)| (yaw, short, long))
}

/// The squares of `side` metres that cover a rectangle of `across` by `along` metres at one level, overlapping
/// [`LAKE_PLANE_OVERLAP_M`], as centres in the rectangle's own frame (0, 0 at its centre).
fn cover_squares(across: f64, along: f64, side: f64) -> Vec<(f64, f64)> {
    let step = (side - LAKE_PLANE_OVERLAP_M).max(side / 2.0);
    let count = |extent: f64| -> u32 {
        if !(extent.is_finite() && extent > 0.0 && step.is_finite() && step > 0.0) {
            return 1;
        }
        let needed = ((extent - LAKE_PLANE_OVERLAP_M) / step).ceil();
        if needed.is_finite() && needed >= 1.0 {
            #[expect(
                clippy::cast_possible_truncation,
                clippy::cast_sign_loss,
                reason = "a count of squares over one lake, bounded by the map's own size"
            )]
            let count = needed.min(f64::from(u32::MAX)) as u32;
            count
        } else {
            1
        }
    };
    let columns = count(across);
    let rows = count(along);
    let mut squares = Vec::new();
    for row in 0..rows {
        for column in 0..columns {
            let place = |index: u32, whole: u32, extent: f64| -> f64 {
                if whole <= 1 {
                    0.0
                } else {
                    // the squares are spread evenly over the extent, so that the overhang is the same on both sides
                    let spread = (extent - f64::from(whole) * step) / 2.0
                        + f64::from(index) * step
                        + side / 2.0;
                    spread - extent / 2.0
                }
            };
            squares.push((place(column, columns, across), place(row, rows, along)));
        }
    }
    squares
}

/// The ground a lake's planes raise: every vertex inside one of `squares` and outside the water of `lake` that lies
/// under the level plus [`LAKE_GROUND_ABOVE_M`], with the height it is raised to.
///
/// The worst raise it needs is in `worst.0`, and where it is over [`LAKE_RAISE_MAX_M`] the square is split into four
/// (ruling 9).
fn raise_of(
    base: &Heightmap,
    lake: &Lake,
    level: f64,
    squares: &[Square],
    raised: &mut BTreeMap<usize, f64>,
) -> (f64, Option<Pt>) {
    let cell = f64::from(base.cell_m);
    let mut worst = 0.0_f64;
    let mut place: Option<Pt> = None;
    if !(cell.is_finite() && cell > 0.0) {
        return (0.0, None);
    }
    for square in squares {
        let Some((first_col, last_col, first_row, last_row)) = square.grid_box(base) else {
            continue;
        };
        let mut row = first_row;
        while row <= last_row {
            let mut col = first_col;
            while col <= last_col {
                let index = usize::try_from(u64::from(row) * u64::from(base.size) + u64::from(col))
                    .unwrap_or(usize::MAX);
                if let Some(&ground) = base.h.get(index) {
                    let ground = f64::from(ground);
                    let p = (f64::from(col) * cell, f64::from(row) * cell);
                    if ground.is_finite() && square.holds(p) && !lake.in_water(p) {
                        let target = level + LAKE_GROUND_ABOVE_M;
                        let need = target - ground;
                        if need > 0.0 {
                            if need > worst {
                                worst = need;
                                place = Some(p);
                            }
                            let entry = raised.entry(index).or_insert(target);
                            if target > *entry {
                                *entry = target;
                            }
                        }
                    }
                }
                col = col.saturating_add(1);
                if col < first_col {
                    break;
                }
            }
            row = row.saturating_add(1);
            if row < first_row {
                break;
            }
        }
    }
    (worst, place)
}

/// Splits `square` into four of half its side where the ground under it would be raised by more than
/// [`LAKE_RAISE_MAX_M`], down to [`LAKE_PLANE_MIN_SIDE_M`], and adds the squares that are left to `out` (ruling 9).
fn refine_square(
    base: &Heightmap,
    lake: &Lake,
    level: f64,
    square: Square,
    out: &mut Vec<Square>,
    raised: &mut BTreeMap<usize, f64>,
) {
    let (worst, _) = raise_of(base, lake, level, std::slice::from_ref(&square), raised);
    let half = square.side_m / 2.0;
    if worst > LAKE_RAISE_MAX_M
        && half * 2.0 > LAKE_PLANE_MIN_SIDE_M
        && half.is_finite()
        && half > 0.0
    {
        // each quarter is a square of half the side plus the overlap, centred a quarter of the parent out: the four of
        // them cover their parent and no more than that
        let child = half + LAKE_PLANE_OVERLAP_M;
        let quarter = half / 2.0;
        for (dx, dy) in [
            (-quarter, -quarter),
            (quarter, -quarter),
            (-quarter, quarter),
            (quarter, quarter),
        ] {
            let (sin, cos) = square.yaw.sin_cos();
            let child_square = Square {
                centre: (
                    square.centre.0 + dx * cos - dy * sin,
                    square.centre.1 + dx * sin + dy * cos,
                ),
                yaw: square.yaw,
                side_m: child,
            };
            refine_square(base, lake, level, child_square, out, raised);
        }
        return;
    }
    out.push(square);
}

/// The planes of the lakes of `net`: the squares that cover every lake that holds water, turned to its narrowest
/// rectangle, all at one level, and the ground they raise out of the water (ruling 9).
///
/// A lake OpenStreetMap draws intermittent, and an area of a river, which has no level of its own, get no plane. The plan
/// is made on `base`, the ground before the beds are dug, because the carve raises the ground inside a plane with it.
#[must_use]
pub fn lake_planes(base: &Heightmap, net: &FlowNetwork, levels: &Levels) -> LakePlanes {
    let mut plan = LakePlanes::default();
    for lake in &net.lakes {
        if lake.intermittent || !lake.has_level() || lake.outline.len() < 4 {
            continue;
        }
        let Some(&level) = levels.lake_level.get(&lake.id) else {
            continue;
        };
        if !level.is_finite() {
            continue;
        }
        let Some((yaw, across, along)) = narrowest_rectangle(&lake.outline) else {
            continue;
        };
        // the rectangle's centre: the middle of its own extents
        let (sin, cos) = yaw.sin_cos();
        let mut extents = (
            (f64::INFINITY, f64::NEG_INFINITY),
            (f64::INFINITY, f64::NEG_INFINITY),
        );
        for &(x, y) in &lake.outline {
            let u = x * cos - y * sin;
            let v = x * sin + y * cos;
            if u.is_finite() && v.is_finite() {
                extents.0 = (extents.0.0.min(u), extents.0.1.max(u));
                extents.1 = (extents.1.0.min(v), extents.1.1.max(v));
            }
        }
        let centre = (
            f64::midpoint(extents.0.0, extents.0.1) * cos
                + f64::midpoint(extents.1.0, extents.1.1) * sin,
            -f64::midpoint(extents.0.0, extents.0.1) * sin
                + f64::midpoint(extents.1.0, extents.1.1) * cos,
        );
        let squares: Vec<Square> = cover_squares(across, along, LAKE_PLANE_SIDE_M)
            .into_iter()
            .map(|(u, v)| Square {
                centre: (centre.0 + u * cos - v * sin, centre.1 + u * sin + v * cos),
                yaw,
                side_m: LAKE_PLANE_SIDE_M,
            })
            .collect();
        let mut kept: Vec<Square> = Vec::new();
        for square in squares {
            refine_square(base, lake, level, square, &mut kept, &mut plan.raised);
        }
        for square in kept {
            plan.planes.push(Plane {
                lake: lake.id.clone(),
                centre: square.centre,
                yaw: square.yaw,
                side_m: square.side_m,
            });
        }
    }
    plan
}

/// The water surfaces of a map (water plan Task 6): the pieces of every reach, the stones along the beds, and the planes
/// of every lake.
///
/// `base` is the ground the pieces are laid on — the terrain the carve left, so that the trough they measure is the one
/// the player sees — and `planes` the plan of the lake planes that [`crate::water::beds::carve`] raised the ground with,
/// so that the planes and the ground under them are one plan. `spans` are the parts of a reach a crossing leaves out
/// (ruling 11), and `seed` the project's seed, which picks the stone groups and their places.
///
/// No piece is laid where the catalog holds no model for the class of a reach: the reach is reported once
/// ([`Surfaces::warnings`]) and nothing panics (ruling 15).
#[must_use]
pub fn surface_objects(
    base: &Heightmap,
    net: &FlowNetwork,
    levels: &Levels,
    planes: &LakePlanes,
    catalog: &PieceCatalog,
    seed: u64,
    spans: &BTreeMap<String, Vec<(f64, f64)>>,
) -> Surfaces {
    let _span = tracing::debug_span!("fn.water.pieces").entered();
    let mut out = Surfaces::default();
    let ground = base;
    for reach in &net.reaches {
        let leave_out = spans.get(&reach.id).map_or(&[][..], Vec::as_slice);
        lay_reach(ground, reach, levels, catalog, seed, leave_out, &mut out);
    }
    // the planes of the lakes, at one level each
    let models = plane_pieces(catalog);
    let Some((plane_model, plane_width)) = models
        .iter()
        .find(|(_, width)| (*width - LAKE_PLANE_SIDE_M).abs() < 0.01)
        .or_else(|| models.first())
        .map(|(model, width)| (model.clone(), *width))
    else {
        if !planes.planes.is_empty() {
            out.warnings.push(
                "the catalog holds no water plane, so the lakes of the map are laid without a water surface".to_string(),
            );
        }
        out.counts.findings = out.findings.len();
        return out;
    };
    for lake in &net.lakes {
        let Some(&level) = levels.lake_level.get(&lake.id) else {
            continue;
        };
        for (slot, plane) in planes.of_lake(&lake.id).enumerate() {
            let slot = u32::try_from(slot).unwrap_or(u32::MAX);
            let scale = if plane_width.is_finite() && plane_width > 0.0 {
                plane.side_m / plane_width
            } else {
                1.0
            };
            let id = ObjectId {
                preset: "water".to_string(),
                feature: lake.id.clone(),
                slot,
            };
            out.counts.planes = out.counts.planes.saturating_add(1);
            out.counts.laid(&plane_model);
            out.levels.insert(
                id.clone(),
                Level {
                    height: level - PLANE_ORIGIN_BELOW_SURFACE_M,
                    pitch: 0.0,
                },
            );
            out.objects.push(GeneratedObject {
                id,
                model: plane_model.clone(),
                x: plane.centre.0,
                y: plane.centre.1,
                yaw: plane.yaw,
                scale,
            });
        }
    }
    out.counts.findings = out.findings.len();
    out
}

#[cfg(test)]
mod tests {
    use super::{
        Channel, Fit, Heightmap, LEAK_MIN_RISE_M, LEAK_MIN_RUN_M, Laid, STREAM_MAX_SCALE,
        STREAM_MIN_SCALE, Trough, WaterClass, is_leak, scale_for, trough_of,
    };

    /// A grid of `side` metres at `cell` metres, its whole ground `ground` metres, for the unit tests of the measurement.
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "a test grid of a few hundred metres at a cell of a metre"
    )]
    fn flat(cell: f64, side: f64, ground: f64) -> Heightmap {
        let count = u32::try_from((side / cell).round() as u64).unwrap_or(1) + 1;
        let vertices = usize::try_from(count).unwrap_or(0).pow(2);
        let mut h = Vec::with_capacity(vertices);
        for _ in 0..count {
            for _ in 0..count {
                h.push(ground as f32);
            }
        }
        Heightmap {
            size: count,
            cell_m: cell as f32,
            h,
        }
    }

    #[test]
    fn a_trough_8_8_m_wide_gives_a_scale_of_0_63() {
        // Ruling 3, and the mapping the manual states: a trough reaching 4.1 m to each side of the reach's line is 8.8 m
        // of piece once the 0.3 m each side that hides in the bank is added, and a `stream_14` at the scale 0.63 is 8.8 m
        // wide — the narrowest a stream is laid at on the game's own map (rail-water-objects.md section 9).
        let scale = scale_for(4.1, 4.4, 14.0, WaterClass::Stream);
        assert!(
            (scale - 0.63).abs() < 0.005,
            "a trough of 8.8 m took the scale {scale}"
        );
        assert!(
            (scale * 14.0 - 8.8).abs() < 0.1,
            "{} m of piece, not 8.8",
            scale * 14.0
        );
        // wider troughs take larger scales, up to the class's own top
        assert!(scale > scale_for(2.6, 4.4, 14.0, WaterClass::Stream));
        assert!(
            (scale_for(80.0, 80.4, 14.0, WaterClass::Stream) - STREAM_MAX_SCALE).abs()
                < f64::EPSILON
        );
        assert!(
            (scale_for(0.0, 4.4, 14.0, WaterClass::Stream) - STREAM_MIN_SCALE).abs() < f64::EPSILON
        );
    }

    #[test]
    fn a_piece_is_never_wider_than_the_crest_of_its_channel() {
        // Ruling 4 of the second round: the surplus is hidden in the bank only as far as the bank goes, so a trough wider
        // than its channel asks for the same piece as a trough that just reaches the crest.
        let at_the_crest = scale_for(4.4 - 0.3, 4.4, 14.0, WaterClass::Stream);
        assert!(
            (scale_for(90.0, 4.4, 14.0, WaterClass::Stream) - at_the_crest).abs() < f64::EPSILON,
            "a trough of 90 m took a wider piece than the crest of 4.4 m holds"
        );
    }

    #[test]
    fn a_scale_of_no_piece_is_the_class_floor_and_no_panic() {
        // A catalog figure of zero, or a trough that is not a number, gives the class's floor rather than a panic or a
        // scale of infinity (ruling 15).
        assert!(
            (scale_for(4.1, 4.4, 0.0, WaterClass::Stream) - STREAM_MIN_SCALE).abs() < f64::EPSILON
        );
        assert!((scale_for(f64::NAN, 4.4, 14.0, WaterClass::River) - 0.5).abs() < f64::EPSILON);
        // a trough that is not a number, or is infinite, takes the floor and not the top: a piece too wide shows water
        // where there is ground, which is worse than one too narrow
        assert!(
            (scale_for(f64::INFINITY, 4.4, 14.0, WaterClass::Stream) - STREAM_MIN_SCALE).abs()
                < f64::EPSILON
        );
    }

    #[test]
    fn a_leak_is_counted_only_where_a_player_sees_it() {
        // Ruling 13 of the second round: the rule counts the water a player sees standing over the ground — the edge of
        // the sheet LEAK_MIN_RISE_M over it for LEAK_MIN_RUN_M of length — and nothing less.
        let at = Some((0.0, 0.0));
        let seen = Trough {
            leak_m: LEAK_MIN_RUN_M,
            leak_rise_m: LEAK_MIN_RISE_M,
            leak_at: at,
            ..Trough::default()
        };
        assert!(is_leak(&seen));
        // a metre less of it, or a centimetre less high, is no finding
        assert!(!is_leak(&Trough {
            leak_m: LEAK_MIN_RUN_M - 0.01,
            ..seen.clone()
        }));
        assert!(!is_leak(&Trough {
            leak_rise_m: LEAK_MIN_RISE_M - 0.01,
            ..seen.clone()
        }));
        // and a trough that leaked nowhere has no place to stand a finding on
        assert!(!is_leak(&Trough {
            leak_at: None,
            ..seen
        }));
    }

    #[test]
    #[expect(
        clippy::cast_precision_loss,
        reason = "a test grid of a few hundred metres: its columns are small and exact in an f64"
    )]
    fn a_bank_cut_away_is_a_leak_of_its_own_length() {
        // The measurement the rule stands on: a piece of the water laid along a straight channel whose ground lies a
        // metre under the surface beside it reads a leak of exactly the length it stands over.
        let level = 100.0;
        let cell = 1.0;
        let base = flat(cell, 200.0, 100.0);
        // the ground beyond 4 m of the line at y = 100, 1 m under the water, from y = 60 to y = 100
        let mut ground = base.clone();
        let size = usize::try_from(ground.size).unwrap_or(0);
        for row in 0..size {
            for col in 0..size {
                let x = col as f64 * cell - 100.0;
                let y = row as f64 * cell;
                if x.abs() > 4.0
                    && (60.0..100.0).contains(&y)
                    && let Some(slot) = ground.h.get_mut(row * size + col)
                {
                    *slot = 99.0;
                }
            }
        }
        let laid = Laid {
            model: String::new(),
            chord: super::Chord {
                a: (0.0, 60.0),
                b: (0.0, 100.0),
            },
            along_m: 0.0,
            scale: 1.0,
            fit: Fit {
                up: level,
                down: level,
                pitch: 0.0,
            },
            bend: false,
        };
        let trough = trough_of(&ground, &laid, Channel::of(WaterClass::Stream, Some(3.0)));
        assert!(
            (trough.leak_m - 40.0).abs() <= 2.0 * super::SAMPLE_STEP_M,
            "a bank cut away along 40 m is measured as {:.1} m",
            trough.leak_m
        );
        assert!(
            (trough.leak_rise_m - 1.0).abs() < 0.2,
            "the sheet's edge stands {:.2} m over the ground, not 1",
            trough.leak_rise_m
        );
        assert!(
            is_leak(&trough),
            "a metre under the water for 40 m is no leak"
        );
        // the same cut over 1 m of its length is under LEAK_MIN_RUN_M and no leak
        let mut short = ground.clone();
        for row in 0..size {
            for col in 0..size {
                let x = col as f64 * cell - 100.0;
                let y = row as f64 * cell;
                if let Some(slot) = short.h.get_mut(row * size + col) {
                    *slot = if x.abs() > 4.0 && y < 100.0 {
                        99.0
                    } else {
                        100.0
                    };
                }
            }
        }
        if let Some(slot) = short.h.get_mut(99 * size + 100) {
            *slot = 100.0;
        }
        let one = super::Chord {
            a: (0.0, 98.0),
            b: (0.0, 99.0),
        };
        let laid = Laid {
            chord: one,
            along_m: 0.0,
            ..laid
        };
        let trough = trough_of(&short, &laid, Channel::of(WaterClass::Stream, Some(3.0)));
        assert!(
            !is_leak(&trough),
            "a bank cut away along 1 m is a leak of {:.1} m",
            trough.leak_m
        );
    }
}
