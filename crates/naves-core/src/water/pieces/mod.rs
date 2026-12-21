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

mod lakes;
mod reaches;

pub(crate) use lakes::lake_leaks;
pub use lakes::{Frame, LAKE_LEAK_MIN_AREA_M2, LakePlanes, Plane, lake_planes};
use reaches::lay_reach;

use std::collections::BTreeMap;

use crate::catalog::{PieceCatalog, WaterPart, WaterPiece};
use crate::corridor::Pt;
use crate::heightmap::Heightmap;
use crate::objects::{GeneratedObject, ObjectId};
use crate::validate::Violation;
use crate::water::levels::Levels;
use crate::water::network::FlowNetwork;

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
    // the planes of the lakes, at one level each; what the plan said of them (a cap, a catalog with no plane) is the stage's
    out.warnings.extend(planes.warnings.iter().cloned());
    let models = plane_pieces(catalog);
    let Some((plane_model, plane_width)) = models
        .iter()
        .find(|(_, width)| (*width - LAKE_PLANE_SIDE_M).abs() < 0.01)
        .or_else(|| models.first())
        .map(|(model, width)| (model.clone(), *width))
    else {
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
