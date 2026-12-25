// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The visible water of a map (spec 2026-11-28, 5.5; water plan Task 6): the river and stream pieces of the game laid
//! along every reach, the planes a lake is covered with, the ground raised inside a plane, and the stones along a bed.
//!
//! **A reach is a shortest path over nodes** (ruling 1 of Task 6, replaced in fix round 1). The straight water pieces of
//! the game carry no end points (`docs/formats/rail-water-objects.md`, section 6): only their bounding box is known, so a
//! curved piece cannot be chained at all, but water overlaps without a seam (section 9.6), so the pieces need no exact
//! ends. A run of a reach is cut into nodes about every [`NODE_STEP_M`] along the line, each with the height of the
//! profile and the width of the trough on the final ground. A piece from node *i* to node *j* is a candidate: one of the
//! model lengths, over a few spans from the full usable length down to a short one, **scaled to the width its own span
//! needs**, laid on the chord from *i* to *j*, centred on it, so that it reaches past both joints by an overlap of at
//! least [`OVERLAP_MIN_M`] and more at a bend. Its surface runs through the profile at both nodes, so neighbours meet at
//! the node without a step. Where a river or a wide stream falls more steeply than the pitch limit of its class no
//! sheet is laid at all: the bed stays dry there, with boulders in it, and the water above and below ends under the bed. A
//! small stream goes on in streambeds (below). A piece that would stand over a
//! steeper neighbour with its overlap slides back along its own plane. What step is left is told
//! ([`crate::validate::Rule::WaterStep`], over [`STEP_JOINT_M`]). The cost of a candidate is one
//! per object plus penalties, measured over its whole footprint, overlaps included: the surface over the profile by more
//! than [`PROFILE_ABOVE_M`], under it by more than [`PROFILE_BELOW_M`], the line further than [`CHORD_SIDEWAYS_M`] from
//! the chord, a piece reaching more than [`END_OVERSHOOT_M`] past a run's end where the water does not go on. The
//! penalties grow with the excess and are finite, so a path always exists and the cheapest one is the chain; ties go to
//! the first candidate in a fixed order, so the output is deterministic.
//!
//! **Everything is scaled uniformly** (ruling 2): Chernarus scales every water piece the same on all three axes
//! (section 9.1), and an across-only scale is lost between the server and the client (section 9.4). A stream piece is
//! scaled from [`STREAM_MIN_SCALE`] to [`STREAM_MAX_SCALE`], a river piece from [`RIVER_MIN_SCALE`] to
//! [`RIVER_MAX_SCALE`], and its length shrinks with its width.
//!
//! **A small stream takes streambeds** ([`crate::water::beds::is_small`]): slabs with stones and shallow
//! water, as Chernarus lays them in every stream (section 9.7). Only the middle is seen; the sides and the ends lie in the
//! banks of the V the stream is dug as. A streambed lies in the plane of its ground, tilted along the flow and, where it is
//! steep, sideways as well, so a stream carries its water down slopes of up to 66 degrees; only a wall is left dry. A plain
//! sheet lies in a small stream only at a ford. Its ground (sand, moss, leaf) is that of the land around, one for a stretch
//! of the reach. In bends the short `arrow` comes in, 6 m wide where the other slabs are 14 m, so that no corner lies over
//! the bank.
//!
//! **An end of the water lies in the ground.** Where the water starts or stops with nothing beyond its last piece, that piece
//! is tilted about its inner end until its outer one is under the ground, and a streambed that would have to be tilted too
//! far is left out. An end over other water stays: it falls into it.
//!
//! **A river lies low in its trough** (`RIVER_DRAWN_M` under the level its channel is planned for), so that the banks hide
//! the edges of its flat sheets, and a sheet lies beside its line where the trough does. What a bend of a falling river still
//! opens on its outside is closed with a small sheet.
//!
//! **No corner is to be seen.** An edge over the ground costs a piece dearly, and what corners are left over
//! [`CORNER_OVER_M`] with no other water over them are told ([`crate::validate::Rule::WaterCorner`], [`shown_corners`]).
//!
//! **The width comes from the carved ground** (ruling 3, fix round 1): at every node the trough is measured on the final
//! ground, on each side the distance to where the ground rises over the surface, plus [`WIDTH_SURPLUS_M`] that hides in
//! the bank. A side that does not close within the channel's top half width and one cell is open and gives no width of its
//! own; a piece takes the widest closed node of its span, else the top half width. A river piece wider than its widest
//! scale is laid with up to [`ROWS_MAX`] rows side by side ([`ROW_OVERLAP_M`] at least); where even they cannot cover a run
//! of [`RIVER_WIDER_MIN_RUN_M`] or more, it is reported ([`crate::validate::Rule::RiverWiderThanPieces`]). The edges of the pieces as laid
//! are measured against the ground, and an edge that floats over it is a leak ([`crate::validate::Rule::WaterLeak`]).
//!
//! **The heights are the game's own** (ruling 5, section 9.2): the origin of a piece lies below the water surface it
//! shows — [`RIVER_ORIGIN_BELOW_SURFACE_M`] for a river, [`STREAM_ORIGIN_BELOW_SURFACE_M`] for a stream,
//! [`PLANE_ORIGIN_BELOW_SURFACE_M`] for a plane. **The pitch** follows the profile up to the pitch the class's pieces
//! take in the game ([`crate::water::levels::RIVER_RAPID_PITCH_DEG`], [`crate::water::levels::STREAM_MAX_PITCH_DEG`], section 9.1);
//! a river's level comes down ahead of a drop so that its water stays within the pitch, and what is still steeper is dry.
//!
//! **Roads and stones.** No sheet lies over the carriageway of a road that is no ford and no bridge, nor over a track or a
//! lot ([`Beside`], [`carriageways`]); the water ends under the bank there. Stones keep [`STONES_OFF_ROAD_M`] off them and
//! lie as their ground is tilted (boulders are tilted by the game itself), and a slab lies only on ground flatter than [`SLAB_MAX_SLOPE`] that is neither rock nor
//! snow.
//!
//! **A lake is covered with planes**: squares of [`LAKE_PLANE_SIDE_M`] metres times a uniform scale, on the
//! terrain's grid and all at one level, overlapping [`LAKE_PLANE_OVERLAP_M`]. Their edges run along ground above the water, so
//! that the shore one sees is the ground's. Ground of up to [`LAKE_RAISE_MAX_M`] under that is raised to
//! [`LAKE_GROUND_ABOVE_M`] over the water by the carve, which is why the plan of the planes is made here **before** the
//! heights are solved. A lake that OpenStreetMap draws intermittent gets no plane.
//!
//! **Creeks carry no water of their own** (ruling 7): their channel is dry, with stone groups along the bed
//! ([`STONES_EVERY_M`], on steep beds [`STEEP_STONES_EVERY_M`], seeded from the project's seed and the reach's id). Water is laid only where the bed is flat and
//! long — a grade under [`CREEK_WATER_MAX_GRADE`] over more than [`CREEK_WATER_MIN_RUN_M`] metres — and there with the
//! pieces of the class, which are streambeds for a small one.
//!
//! **Every object has a stable identity** `water/<feature>/<slot>`: the reach or the lake it belongs to and its place
//! along it, so that an edit of the user's survives a rebuild of the rest of the map. The work is bounded per reach and
//! per lake — the chords of one line, the squares of one outline — and the output is the same for the same input.

mod clamp;
mod corner_sheets;
mod corners;
mod keep;
mod lakes;
mod reaches;
mod shore;
mod stones;
mod streambeds;

pub use clamp::{
    LOWER_MIN_M, LOWER_STATION_M, LOWER_STATIONS_MAX, RIVER_DRAWN_M, lowered_levels,
    lowered_surface,
};
pub use corners::{CORNER_COVER_M, CORNER_OVER_M, Corner, shown_corners};
pub use keep::{Beside, Carriageway, STONES_OFF_ROAD_M, carriageways};
pub(crate) use lakes::lake_leaks;
pub use lakes::{
    Dropped, Frame, LAKE_LEAK_MIN_AREA_M2, LakePlanes, Plane, lake_planes, lake_planes_beside,
    natural_levels,
};
pub(crate) use shore::sill_allowed;
pub use stones::{BOULDERS_MAX_SLOPE, SLAB_MAX_SLOPE, STEEP_STONES_EVERY_M, is_stone};

use std::collections::{BTreeMap, BTreeSet};

use rayon::prelude::*;

use crate::catalog::{PieceCatalog, WaterPart, WaterPiece};
use crate::corridor::{Pt, WaterClass};
use crate::heightmap::Heightmap;
use crate::objects::{GeneratedObject, ObjectId};
use crate::roadnet::NO_NODE;
use crate::validate::Violation;
use crate::water::beds::is_small;
use crate::water::crossings::{SpanKind, Spans};
use crate::water::levels::Levels;
use crate::water::network::{FlowNetwork, Lake, LakeNodes, Reach};
use crate::water::wet::WaterSheet;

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
/// that is reported ([`crate::validate::Rule::RiverWiderThanPieces`]) and laid with the widest the pieces allow.
pub const ROWS_MAX: usize = 4;

/// How far apart the nodes of a run lie along its line, in metres (fix round 1, part C). A run longer than
/// [`NODES_MAX`] of these has fewer, further apart.
pub const NODE_STEP_M: f64 = 1.0;

/// How many nodes a run has at most, so that a very long reach costs a bounded amount of work.
pub const NODES_MAX: usize = 4_096;

/// How far a piece may stand under the profile of its reach, in metres (fix round 1): the water in the trough is a little
/// under the profile at worst, which the bank hides.
pub const PROFILE_BELOW_M: f64 = 0.15;

/// How far a piece reaches past each end of the span it is laid on, at least, in metres: the overlap of two neighbours.
pub const OVERLAP_MIN_M: f64 = 0.2;

/// How far a piece may reach past the end of a run where the water does not go on, in metres: a reach end that is neither
/// a confluence nor a lake, a creek's wet stretch, a stretch a crossing leaves out.
pub const END_OVERSHOOT_M: f64 = 1.0;

/// How long a run of a river the rows cannot cover must be before it is reported, in metres.
pub const RIVER_WIDER_MIN_RUN_M: f64 = 20.0;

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

/// How far the visible edge of a reach's pieces must stand over dry ground before it counts as a leak, in metres (fix round 2;
/// lakes keep [`LEAK_MIN_RISE_M`]).
pub const REACH_LEAK_MIN_RISE_M: f64 = 1.0;

/// How long such an edge must run along a reach before it is reported, in metres (fix round 2).
pub const REACH_LEAK_MIN_RUN_M: f64 = 10.0;

/// How far the water may step down at a joint of two pieces, or from the end of a reach to the water it flows into, before it is
/// reported, in metres ([`crate::validate::Rule::WaterStep`]).
pub const STEP_JOINT_M: f64 = 0.3;

/// The side of a lake plane's square at scale 1, in metres (section 6: `lake_50x50` is a 52 m square).
pub const LAKE_PLANE_SIDE_M: f64 = 52.0;

/// How far two lake planes overlap, in metres: the game shows one seamless surface over an overlap. Half of it is
/// how far the outer edge of a plane reaches past the line of the shore, so it is small.
pub const LAKE_PLANE_OVERLAP_M: f64 = 0.1;

/// How much ground beside a lake is raised out of its water at most, in metres.
pub const LAKE_RAISE_MAX_M: f64 = 0.3;

/// How far the level of a lake comes down at most so that its shore stands over it, in metres.
pub const LAKE_LOWER_FOR_SHORE_M: f64 = 1.0;

/// How far the edge of a lake's plane may stand over the ground before it is seen, in metres.
pub const SHEET_SHOWS_M: f64 = 0.05;

/// How far another water may lie under a lake it meets and still hide the edge of the lake's planes, in metres.
pub const OTHER_WATER_M: f64 = 0.1;

/// The part of a lake that must keep its water, or it gets none.
pub const LAKE_KEPT_MIN: f64 = 0.5;

/// How well the water of a small lake must fill its outline (the ground both have, over the ground either has), or it gets
/// none.
pub const LAKE_AGREEMENT_MIN: f64 = 0.5;

/// How far above the water the ground beside a lake is left, in metres.
pub const LAKE_GROUND_ABOVE_M: f64 = 0.1;

/// How many pieces and stones a single reach is laid with at most, so that a line of no sense cannot buy unbounded
/// work: at the shortest piece of 1.2 m this is 120 km of water in one reach.
pub const MAX_LAID: usize = 100_000;

/// How many planes the lakes of a map are covered with at most, in total: the map's own area bounds the number, and this bounds
/// it again for a map of the largest size with a lake that fills it with the smallest squares.
pub const LAKE_PLANES_MAX: usize = 40_000;

/// The surface and the pitch of one water object.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Level {
    /// The height of the object's origin, in map metres.
    pub height: f64,
    /// How far it is tilted nose up about the axis across its heading, in radians.
    pub pitch: f64,
    /// How much its plane rises for every metre to the right of its heading: a streambed on a steep slope lies as its ground does.
    pub bank: f64,
}

/// The metres of the reaches of one class, by what is on them: they add up to the length of those reaches.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Lengths {
    /// Covered by water pieces.
    pub water_m: f64,
    /// A bed with no water piece over it.
    pub bed_m: f64,
    /// Left out for a crossing or a `tunnel=culvert` run.
    pub culvert_m: f64,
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
    /// How many lakes have at least one plane.
    pub lakes_with_plane: usize,
    /// The metres of the reaches, by class; a class with no reach has no entry.
    pub lengths: BTreeMap<WaterClass, Lengths>,
    /// How many joints of the water are a step deeper than [`STEP_JOINT_M`].
    pub steps: usize,
    /// How many findings the pieces made ([`crate::validate::Rule::WaterLeak`], [`crate::validate::Rule::RiverWiderThanPieces`]).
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
    /// Where the origin of each object stands and how it is pitched, by its id.
    pub levels: BTreeMap<ObjectId, Level>,
    /// What the pieces found, in the order of the network.
    pub findings: Vec<Violation>,
    /// What a reader should know and what is no finding of a rule: a catalog without a water model a class needs, for
    /// one line per class (ruling 15).
    pub warnings: Vec<String>,
    /// What was laid and what it found.
    pub counts: Counts,
    /// The water that can be seen, as rectangles: every piece over all its rows, then the planes of the lakes.
    pub sheets: Vec<WaterSheet>,
}

impl Surfaces {
    /// Takes the water of the lake `id` away again: its planes, with what is counted of them.
    pub fn take_out_lake(&mut self, id: &str) {
        let (planes, rest): (Vec<_>, Vec<_>) = std::mem::take(&mut self.objects)
            .into_iter()
            .partition(|object| object.id.feature == id);
        self.objects = rest;
        for plane in &planes {
            self.levels.remove(&plane.id);
            if let Some(count) = self.counts.pieces.get_mut(&plane.model) {
                *count = count.saturating_sub(1);
            }
        }
        self.sheets.retain(|sheet| sheet.water != id);
        self.counts.planes = self.counts.planes.saturating_sub(planes.len());
        if !planes.is_empty() {
            self.counts.lakes_with_plane = self.counts.lakes_with_plane.saturating_sub(1);
        }
    }

    /// Adds what was laid of one reach.
    fn take(&mut self, part: Surfaces) {
        self.objects.extend(part.objects);
        self.levels.extend(part.levels);
        self.findings.extend(part.findings);
        self.warnings.extend(part.warnings);
        for (model, count) in part.counts.pieces {
            let entry = self.counts.pieces.entry(model).or_insert(0);
            *entry = entry.saturating_add(count);
        }
        self.counts.stones = self.counts.stones.saturating_add(part.counts.stones);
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

/// The planes a lake may be covered with: the models of the catalog that are a plane, in ascending model order.
fn plane_pieces(catalog: &PieceCatalog) -> Vec<(String, f64)> {
    catalog
        .water()
        .iter()
        .filter(|piece: &&WaterPiece| matches!(piece.part, WaterPart::Plane { .. }))
        .map(|piece| (piece.model.clone(), piece.width_m))
        .collect()
}

/// Lays the planes of the lakes of `net`, one level each, into `out`.
fn lay_planes(
    net: &FlowNetwork,
    levels: &Levels,
    planes: &LakePlanes,
    catalog: &PieceCatalog,
    out: &mut Surfaces,
) {
    let models = plane_pieces(catalog);
    let Some((plane_model, plane_width)) = models
        .iter()
        .find(|(_, width)| (*width - LAKE_PLANE_SIDE_M).abs() < 0.01)
        .or_else(|| models.first())
        .map(|(model, width)| (model.clone(), *width))
    else {
        return;
    };
    for lake in &net.lakes {
        let Some(&level) = levels.lake_level.get(&lake.id) else {
            continue;
        };
        if planes.of_lake(&lake.id).next().is_some() {
            out.counts.lakes_with_plane = out.counts.lakes_with_plane.saturating_add(1);
        }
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
            out.sheets.push(WaterSheet {
                water: lake.id.clone(),
                centre: plane.centre,
                along: lakes::Frame::new(plane.yaw).to_map((1.0, 0.0)),
                half_length_m: plane.side_m / 2.0,
                half_width_m: plane.side_m / 2.0,
                surface_m: level,
                slope: 0.0,
                bank: 0.0,
            });
            out.levels.insert(
                id.clone(),
                Level {
                    height: level - PLANE_ORIGIN_BELOW_SURFACE_M,
                    pitch: 0.0,
                    bank: 0.0,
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
}

/// For each reach, whether all the other water at the node of its start and of its end is in a culvert: the sheet ends
/// there as at a span of its own.
fn shut_ends<'a>(net: &'a FlowNetwork, spans: &Spans) -> BTreeMap<&'a String, [bool; 2]> {
    let mut at_node: BTreeMap<i64, Vec<(&Reach, usize)>> = BTreeMap::new();
    for reach in &net.reaches {
        for (end, &node) in reach.nodes.iter().enumerate() {
            if node != NO_NODE {
                at_node.entry(node).or_default().push((reach, end));
            }
        }
    }
    let left_out = |&(other, end): &(&Reach, usize)| {
        let at = if end == 0 { 0.0 } else { other.length_m() };
        spans.get(&other.id).is_some_and(|taken| {
            taken
                .iter()
                .any(|s| s.kind == SpanKind::LeftOut && at >= s.from_m - 0.5 && at <= s.to_m + 0.5)
        })
    };
    net.reaches
        .iter()
        .map(|reach| {
            let shut = |end: usize| {
                let Some(there) = reach.nodes.get(end).and_then(|node| at_node.get(node)) else {
                    return false;
                };
                let mut others = there
                    .iter()
                    .filter(|(other, _)| other.id != reach.id)
                    .peekable();
                others.peek().is_some() && others.all(left_out)
            };
            (&reach.id, [shut(0), shut(1)])
        })
        .collect()
}

/// One warning for each class of `net` that has no model among `models`: its reaches get no water.
fn without_models(
    net: &FlowNetwork,
    models: &BTreeMap<WaterClass, Vec<reaches::LineModel>>,
) -> Vec<String> {
    [(WaterClass::River, "river"), (WaterClass::Stream, "stream")]
        .into_iter()
        .filter(|(class, _)| models.get(class).is_none_or(Vec::is_empty))
        .filter_map(|(class, name)| {
            let first = net.reaches.iter().find(|reach| reach.class == class)?;
            Some(format!(
                "the catalog holds no {name} piece, so the {name} reach {} is laid without water",
                first.id
            ))
        })
        .collect()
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
    spans: &Spans,
) -> Surfaces {
    surface_objects_beside(
        base,
        net,
        levels,
        planes,
        catalog,
        seed,
        spans,
        &Beside::NOTHING,
    )
}

/// The sheets of each class of running water.
fn sheets_of_classes(catalog: &PieceCatalog) -> BTreeMap<WaterClass, Vec<reaches::LineModel>> {
    [WaterClass::River, WaterClass::Stream, WaterClass::Creek]
        .into_iter()
        .map(|class| (class, reaches::line_pieces(catalog, class)))
        .collect()
}

/// The pieces of a small stream of each class: the streambeds before the sheets `models` holds.
fn with_streambeds(
    models: &BTreeMap<WaterClass, Vec<reaches::LineModel>>,
    catalog: &PieceCatalog,
) -> BTreeMap<WaterClass, Vec<reaches::LineModel>> {
    let beds = reaches::bed_pieces(catalog);
    models
        .iter()
        .map(|(&class, sheets)| (class, beds.iter().chain(sheets).cloned().collect()))
        .collect()
}

/// All the water of a map: that of the reaches in their order, then that of the lakes.
fn all_water(
    net: &FlowNetwork,
    sheets: &[reaches::Sheet],
    lakes: &[WaterSheet],
) -> Vec<WaterSheet> {
    net.reaches
        .iter()
        .zip(sheets)
        .flat_map(|(reach, sheet)| sheet.water(&reach.id))
        .chain(lakes.iter().cloned())
        .collect()
}

/// How often the outsides of the bends are looked at for what still hangs.
const CLOSING_ROUNDS: usize = 2;

/// The levels of the lakes with water that the start and the end of `reach` lie in, for a small stream.
fn lakes_beyond(
    net: &FlowNetwork,
    levels: &Levels,
    planes: &LakePlanes,
    nodes: &LakeNodes,
    reach: &Reach,
) -> [Option<f64>; 2] {
    [reach.points.first(), reach.points.last()].map(|end| {
        let lake = net.lakes.get(nodes.hold(*end?)?)?;
        let laid = is_small(reach) && planes.of_lake(&lake.id).next().is_some();
        laid.then(|| levels.lake_level.get(&lake.id).copied())?
    })
}

/// Closes what is open in the water once all of it is known: the ends with none beyond them go into the ground, and then the
/// outsides of the bends of the rivers get their small sheets.
fn close_sheets(
    base: &Heightmap,
    net: &FlowNetwork,
    keep: &keep::Keep<'_>,
    lakes: &[WaterSheet],
    models: &BTreeMap<WaterClass, Vec<reaches::LineModel>>,
    sheets: &mut [reaches::Sheet],
) {
    let all = all_water(net, sheets, lakes);
    let water = crate::water::wet::Sheets::of(&all);
    sheets
        .par_iter_mut()
        .for_each(|sheet| reaches::close_ends(base, sheet, &water));
    // where the water of each reach starts in the list of all water
    let firsts = |sheets: &[reaches::Sheet]| -> Vec<usize> {
        let mut first = 0;
        net.reaches
            .iter()
            .zip(sheets)
            .map(|(reach, sheet)| {
                let here = first;
                first += sheet.water(&reach.id).count();
                here
            })
            .collect()
    };
    let all = all_water(net, sheets, lakes);
    let water = crate::water::wet::Sheets::of(&all);
    let starts = firsts(sheets);
    sheets
        .par_iter_mut()
        .zip(&starts)
        .for_each(|(sheet, &first)| reaches::hide_corners(base, sheet, &water, first));
    let Some(shortest) = models
        .get(&WaterClass::River)
        .and_then(|found| found.last())
    else {
        return;
    };
    // what one of them leaves open the next round closes
    for _ in 0..CLOSING_ROUNDS {
        let all = all_water(net, sheets, lakes);
        let water = crate::water::wet::Sheets::of(&all);
        let starts = firsts(sheets);
        sheets
            .par_iter_mut()
            .zip(&starts)
            .for_each(|(sheet, &first)| {
                reaches::close_corners(base, sheet, keep, &water, first, shortest);
            });
    }
}

/// The nodes where two reaches or more meet: the water goes on there.
fn joined_nodes(net: &FlowNetwork) -> BTreeSet<i64> {
    net.confluences
        .iter()
        .filter(|confluence| confluence.reaches.len() >= 2)
        .map(|confluence| confluence.node)
        .collect()
}

/// Puts the water of the finished `sheets` into `out`, and the lengths of each class.
fn count_lengths(net: &FlowNetwork, sheets: &[reaches::Sheet], spans: &Spans, out: &mut Surfaces) {
    for (reach, sheet) in net.reaches.iter().zip(sheets) {
        out.sheets.extend(sheet.water(&reach.id));
        let taken = spans.get(&reach.id).map_or(&[][..], Vec::as_slice);
        let of_reach = reaches::lengths(reach, sheet, taken);
        let of_class = out.counts.lengths.entry(reach.class).or_default();
        of_class.water_m += of_reach.water_m;
        of_class.bed_m += of_reach.bed_m;
        of_class.culvert_m += of_reach.culvert_m;
    }
}

/// [`surface_objects`] beside the roads, tracks and lots that are built (`beside`): no sheet of a reach shows on one of them,
/// but for the road of a ford, and no stone stands on one or within [`STONES_OFF_ROAD_M`] of it.
#[expect(
    clippy::too_many_arguments,
    reason = "one input per source: the ground, the water as solved, the models, the crossings and what is beside it"
)]
#[must_use]
pub fn surface_objects_beside(
    base: &Heightmap,
    net: &FlowNetwork,
    levels: &Levels,
    planes: &LakePlanes,
    catalog: &PieceCatalog,
    seed: u64,
    spans: &Spans,
    beside: &Beside<'_>,
) -> Surfaces {
    let _span = tracing::debug_span!("fn.water.pieces").entered();
    // the surface the pieces follow, lowered to the bed the carve finished (and the roads and rails left): one function for
    // the pieces, the wet stretches of a creek and the leak measurement
    let lowered = clamp::lowered_levels_past(base, net, levels, spans);
    let levels = &lowered;
    let mut out = Surfaces::default();
    // a class the catalog holds none of is reported once and its reaches get no water
    let models = sheets_of_classes(catalog);
    let small = with_streambeds(&models, catalog);
    let keep = keep::Keep::of(beside.roads);
    let stone_models = reaches::stone_pieces(catalog);
    let stones = stones::Stones {
        base,
        models: &stone_models,
        seed,
        keep: &keep,
        beside,
    };
    let none: Vec<reaches::LineModel> = Vec::new();
    out.warnings.extend(without_models(net, &models));
    let joined = joined_nodes(net);
    let lake_index = LakeIndex::of(&net.lakes, base);
    let goes_on = |reach: &Reach, end: usize| -> bool {
        let id_at_end = reach.nodes.get(end).copied().unwrap_or(NO_NODE);
        let ends = [reach.points.first(), reach.points.last()];
        let point = ends.get(end).copied().flatten();
        (id_at_end != NO_NODE && joined.contains(&id_at_end))
            || (end == 1 && reach.downstream.is_some())
            || point.is_some_and(|&p| lake_index.holding(&net.lakes, p))
    };
    let lake_nodes = LakeNodes::of(&net.lakes);
    let shut = shut_ends(net, spans);
    let parts: Vec<(Surfaces, reaches::Sheet)> = net
        .reaches
        .par_iter()
        .map(|reach| {
            let mut part = Surfaces::default();
            let mut sheet = reaches::Sheet::default();
            let leave_out = spans.get(&reach.id).map_or(&[][..], Vec::as_slice);
            let here = if is_small(reach) { &small } else { &models };
            let here = here.get(&reach.class);
            reaches::lay_reach(
                base,
                reach,
                levels,
                here.unwrap_or(&none),
                &stones,
                leave_out,
                [goes_on(reach, 0), goes_on(reach, 1)],
                lakes_beyond(net, levels, planes, &lake_nodes, reach),
                shut.get(&reach.id).copied().unwrap_or_default(),
                &mut part,
                &mut sheet,
            );
            (part, sheet)
        })
        .collect();
    let (mut parts, mut sheets): (Vec<Surfaces>, Vec<reaches::Sheet>) = parts.into_iter().unzip();
    // the planes of the lakes, at one level each
    let mut of_lakes = Surfaces::default();
    lay_planes(net, levels, planes, catalog, &mut of_lakes);
    close_sheets(base, net, &keep, &of_lakes.sheets, &models, &mut sheets);
    net.reaches
        .par_iter()
        .zip(parts.par_iter_mut().zip(&mut sheets))
        .for_each(|(reach, (part, sheet))| {
            reaches::finish_reach(
                base,
                reach,
                &stones,
                spans.get(&reach.id).map_or(&[][..], Vec::as_slice),
                shut.get(&reach.id).copied().unwrap_or_default(),
                part,
                sheet,
            );
        });
    // what each reach shows over the ground, told once every sheet is laid: an end under another one is not open
    let leaks = reaches::leak_findings(&net.reaches, &sheets);
    for (mut part, leak) in parts.into_iter().zip(leaks) {
        part.findings.extend(leak);
        out.take(part);
    }
    count_lengths(net, &sheets, spans, &mut out);
    // what the plan of the lakes said (a cap, a catalog with no plane) is the stage's
    out.warnings.extend(planes.warnings.iter().cloned());
    out.counts.planes = of_lakes.counts.planes;
    out.counts.lakes_with_plane = of_lakes.counts.lakes_with_plane;
    out.sheets.append(&mut of_lakes.sheets);
    out.take(of_lakes);
    let lookup = crate::water::wet::Sheets::of(&out.sheets);
    let steps: Vec<Vec<reaches::Step>> = net
        .reaches
        .iter()
        .zip(&sheets)
        .map(|(reach, sheet)| {
            sheet.steps_to(reach, goes_on(reach, 1), &|p| lookup.beside(p, &reach.id))
        })
        .collect();
    for (reach, steps) in net.reaches.iter().zip(&steps) {
        out.counts.steps = out.counts.steps.saturating_add(steps.len());
        out.findings.extend(reaches::step_finding(reach, steps));
    }
    out.findings
        .extend(corners::corner_findings(&net.reaches, &out.sheets, base));
    out.counts.findings = out.findings.len();
    out
}

/// The lakes of a network by the kilometre of the map they reach, so that the question whether a point lies in the water of
/// some lake looks at the few lakes near it, not at all of them. A lake or a point beyond the map's edge is put at the
/// edge's cell: the answer is the same as asking every lake, only found sooner.
struct LakeIndex {
    /// The metres of a cell.
    cell: f64,
    /// The cells per side.
    cells: i64,
    /// The lakes (indices into the network's) that reach each cell, within the shore tolerance.
    by_cell: BTreeMap<(i64, i64), Vec<usize>>,
}

impl LakeIndex {
    /// The cell of a coordinate, clamped to the map.
    fn at(&self, v: f64) -> i64 {
        #[expect(
            clippy::cast_possible_truncation,
            reason = "a cell number, clamped to the map's cells"
        )]
        let n = if v.is_finite() {
            (v / self.cell).floor().clamp(-1.0e9, 1.0e9) as i64
        } else {
            0
        };
        n.clamp(0, self.cells - 1)
    }

    /// The index of `lakes` for a map `base`.
    fn of(lakes: &[Lake], base: &Heightmap) -> Self {
        let extent = f64::from(base.size.saturating_sub(1)) * f64::from(base.cell_m);
        let cell = 1_024.0;
        #[expect(
            clippy::cast_possible_truncation,
            reason = "a few cells for a map of kilometres"
        )]
        let cells = ((extent / cell).ceil() as i64).max(1);
        let mut index = Self {
            cell,
            cells,
            by_cell: BTreeMap::new(),
        };
        for (n, lake) in lakes.iter().enumerate() {
            let (mut lo, mut hi) = (
                (f64::INFINITY, f64::INFINITY),
                (f64::NEG_INFINITY, f64::NEG_INFINITY),
            );
            for &(x, y) in &lake.outline {
                if x.is_finite() && y.is_finite() {
                    lo = (lo.0.min(x), lo.1.min(y));
                    hi = (hi.0.max(x), hi.1.max(y));
                }
            }
            if lo.0 > hi.0 {
                continue;
            }
            let reach = crate::water::LAKE_SHORE_TOLERANCE_M;
            for cx in index.at(lo.0 - reach)..=index.at(hi.0 + reach) {
                for cy in index.at(lo.1 - reach)..=index.at(hi.1 + reach) {
                    index.by_cell.entry((cx, cy)).or_default().push(n);
                }
            }
        }
        index
    }

    /// Whether some lake of `lakes` holds `p`.
    fn holding(&self, lakes: &[Lake], p: Pt) -> bool {
        if !(p.0.is_finite() && p.1.is_finite()) {
            return false;
        }
        self.by_cell
            .get(&(self.at(p.0), self.at(p.1)))
            .is_some_and(|near| {
                near.iter()
                    .filter_map(|&n| lakes.get(n))
                    .any(|lake| lake.holds(p))
            })
    }
}
