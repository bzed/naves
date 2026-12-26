// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The pieces of the reaches: the chain of pieces along a line as a shortest path over nodes, the dry stretches in it, its
//! width, its leaks and its steps. The module documentation of [`super`] says what the
//! path is made of.

use std::collections::BTreeSet;

use super::clamp::on_map;
use super::keep::{DryPlace, Keep, ROAD_WET_TOL_M};
use super::stones::Stones;
use super::{corner_sheets, fit, streambeds};

use super::{
    CHORD_SIDEWAYS_M, CREEK_WATER_MAX_GRADE, CREEK_WATER_MIN_RUN_M, END_OVERSHOOT_M,
    LAKE_GROUND_ABOVE_M, Level, NODE_STEP_M, NODES_MAX, OVERLAP_MIN_M, PROFILE_ABOVE_M,
    PROFILE_BELOW_M, REACH_LEAK_MIN_RISE_M, REACH_LEAK_MIN_RUN_M, RIVER_MAX_SCALE, RIVER_MIN_SCALE,
    RIVER_ORIGIN_BELOW_SURFACE_M, RIVER_WIDER_MIN_RUN_M, ROW_OVERLAP_M, ROWS_MAX, SAMPLE_STEP_M,
    STEP_JOINT_M, STREAM_MAX_SCALE, STREAM_MIN_SCALE, STREAM_ORIGIN_BELOW_SURFACE_M, Surfaces,
    WIDTH_SURPLUS_M, line_at, line_length,
};
use rayon::prelude::*;
use rstar::primitives::{GeomWithData, Rectangle};
use rstar::{AABB, RTree};

use crate::catalog::{BedGround, PieceCatalog, WaterPart, WaterPiece};
use crate::corridor::{Pt, WaterClass};
use crate::heightmap::Heightmap;
use crate::objects::{GeneratedObject, ObjectId};
use crate::validate::{Rule, Violation};
use crate::water::BANK_FREEBOARD_M;
use crate::water::crossings::{ReachSpan, SpanKind};
use crate::water::levels::{Levels, RIVER_RAPID_PITCH_DEG, STREAM_MAX_PITCH_DEG};
use crate::water::network::{NodeRef, Reach};
use crate::water::pieces::Lengths;
use crate::water::wet::{SEEN_M, Sheets, WaterSheet};

/// What a metre of surface over the profile (past [`PROFILE_ABOVE_M`]) or under it (past [`PROFILE_BELOW_M`]) costs per
/// metre of length, in objects: 0.5 m over the profile along 10 m costs 50 pieces, and a hundredth of a metre over the
/// tolerance costs next to nothing.
const PENALTY_SURFACE: f64 = 200.0;

/// What a metre of the line further than [`CHORD_SIDEWAYS_M`] from the chord costs per metre of length, in objects.
const PENALTY_SIDEWAYS: f64 = 10.0;

/// What a metre of the edge of a river's sheet over the ground costs at each of the ten places it is read at, in objects.
const PENALTY_SIDE_SHOWN: f64 = 6.0;

/// What a metre of a piece reaching past [`END_OVERSHOOT_M`] beyond the end of a run costs, in objects.
const PENALTY_OVERSHOOT: f64 = 10.0;

/// What a metre of span a piece is too short to cover costs, in objects.
const PENALTY_SHORT: f64 = 50.0;

/// What a metre of a piece's half width past what its span needs and [`WIDE_ALLOWED_M`] costs per metre of span, in
/// objects: a wider sheet than the trough needs floats over the bank.
const PENALTY_WIDE: f64 = 0.3;

/// How much wider than its trough a piece may be before [`PENALTY_WIDE`] counts, in metres: a short model has to be scaled
/// up to cover its span, and the surplus is hidden in the bank.
const WIDE_ALLOWED_M: f64 = 0.5;

/// The spans a model is tried over, as shares of its full usable length.
const SPAN_FRACTIONS: [f64; 5] = [1.0, 0.85, 0.7, 0.5, 0.3];

/// The shares of the needed half width a piece is also tried at on a steep run.
const SHARES: [f64; 3] = [1.0, 0.7, 0.45];

/// The pitch (rise over run) over which a piece narrower than the trough is tried: a wide piece overhangs its span over
/// the next one on a run that steep.
const NARROW_MIN_PITCH: f64 = 0.15;

/// What a metre of the trough's half width left uncovered by a narrower piece costs per metre of its span, in objects.
const PENALTY_NARROW: f64 = 5.0;

/// What a metre of surface over the own profile (past [`HAIRPIN_OVER_M`]) at another place of the reach, within
/// [`HAIRPIN_WINDOW_M`] of the span and inside the piece's rectangle, costs per metre of length: a hairpin covered by the
/// piece of its upper leg.
const PENALTY_HAIRPIN: f64 = 20.0;

/// How far over the own profile the surface of a piece may stand at another place of the reach before [`PENALTY_HAIRPIN`].
const HAIRPIN_OVER_M: f64 = 0.3;

/// How far past its span, in metres of the reach, the nodes under a piece's rectangle are looked at.
const HAIRPIN_WINDOW_M: f64 = 20.0;

/// What a metre of surface over the profile costs at the very edge of a footprint, per metre of length: the neighbour that
/// ends there stands on the profile, and what stands over it is a rise of the water downstream.
const PENALTY_EDGE: f64 = 100.0;

/// What a metre of the same costs past [`LIP_FREE_M`], in objects: there the edge is seen as a step.
const PENALTY_LIP: f64 = 400.0;

/// How far the edge of a piece may stand over the profile before [`PENALTY_LIP`], in metres.
const LIP_FREE_M: f64 = 0.12;

/// How many of the nodes that bend the grade or the line the most a piece is also tried to end at, besides the shares of
/// its length.
const BENDS_TRIED: usize = 2;

/// What a stretch without water costs to begin, in objects: a gap is laid where no piece can be, or where every piece would
/// stand far off the profile.
const DRY_START: f64 = 120.0;

/// What a metre of a stretch without water costs, in objects.
const DRY_PER_M: f64 = 20.0;

/// How far beside a ford of a small stream a plain sheet may still lie, in metres: the shortest streambed ends that far off.
const FORD_BESIDE_M: f64 = 3.0;

/// What a sheet costs in a small stream on top, in objects.
const SHEET_IN_SMALL: f64 = 25.0;

/// The shortest stretch of water left between a dry one and another end of the water, in metres: less is a puddle.
const WET_MIN_M: f64 = 8.0;

/// How far under the ground the end of a sheet is brought where the water stops or starts on the open bed, in metres.
const END_BURIED_M: f64 = 0.08;

/// How much steeper than the class's pitch the last piece may be tilted for that, as a rise over run.
const END_EXTRA_TAN: f64 = 0.25;

/// How high the edge of a piece may stand over its neighbour before it is moved, in metres ([`settle`]).
const SETTLE_MIN_M: f64 = 0.03;

/// How far to each side of a line the roads are looked at, in metres: half of what the rows of a river cover at the most.
const ROADS_WITHIN_M: f64 = 46.0;

/// How steep a stretch without water falls at the least to be given boulders, as a rise over run.
const STEEP_DRY_MIN: f64 = 0.3;

/// How much a node has to bend the grade and the line before a piece is tried to end there (a grade in metres per metre
/// and a turn in radians added).
const BEND_MIN: f64 = 0.03;

/// How far past a joint the line is looked at to tell how much it turns there, in metres.
const TURN_WINDOW_M: f64 = 3.0;

/// The most a joint's turn counts for when the overlap is worked out, in radians (120 degrees): a corner sharper than that
/// would ask a piece to reach back over the whole of itself.
pub(super) const TURN_MAX: f64 = 2.0 * std::f64::consts::FRAC_PI_3;

/// The turn assumed where a river goes on in another reach, in radians: the sheets of the two have to meet there.
const TURN_ONWARD: f64 = 0.6;

/// The smallest scale a river's sheet is narrowed to where it is fitted to its neighbours.
const RIVER_FIT_MIN_SCALE: f64 = 0.5;

/// A straight chord of a line: the span a piece is laid over.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Chord {
    /// Where it starts and where it ends, in map metres.
    a: Pt,
    b: Pt,
}

impl Chord {
    /// Its length in metres.
    fn length_m(self) -> f64 {
        (self.b.0 - self.a.0).hypot(self.b.1 - self.a.1)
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

    /// The middle of the chord, `across` metres to the left of its direction.
    pub(super) fn middle(self, across: f64) -> Pt {
        let (dx, dy) = self.direction();
        let (mx, my) = (
            f64::midpoint(self.a.0, self.b.0),
            f64::midpoint(self.a.1, self.b.1),
        );
        (mx - dy * across, my + dx * across)
    }
}

/// The value of a profile of (metres along, height) knots at `along` metres, held flat beyond its two ends. `None` for no
/// knots and for a position that is not a number.
pub(crate) fn profile_at(knots: &[(f64, f64)], along: f64) -> Option<f64> {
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
        WaterClass::River => RIVER_RAPID_PITCH_DEG,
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

/// The scale a piece of `model_width` metres takes to cover `half` metres to one side of its centre line, clamped to the
/// bounds of `class` (rulings 2, 3).
///
/// The game scales a water piece alike in all three axes (ruling 2), so one number covers width and length: a trough
/// 4.1 m to each side of its line is 8.8 m of piece with the 0.3 m each side that hides in the bank, and a `stream_14`
/// takes the scale 0.63 for it, the narrowest a stream is laid at on the game's own map.
fn scale_for(half: f64, model_width: f64, class: WaterClass) -> f64 {
    let (min_scale, max_scale) = scale_bounds(class);
    if !(half.is_finite() && model_width.is_finite() && model_width > 0.0) {
        return min_scale;
    }
    (2.0 * ((half + WIDTH_SURPLUS_M) / model_width)).clamp(min_scale, max_scale)
}

/// A straight model a line is laid with.
#[derive(Debug, Clone)]
pub(super) struct LineModel {
    pub(super) model: String,
    /// The length of its flat water and its width at scale 1, in metres.
    pub(super) length_m: f64,
    pub(super) width_m: f64,
    /// Whether it is a streambed.
    pub(super) bed: bool,
}

/// The straight streambeds of the catalog, longest first, one ground for all: [`streambeds::on_ground`] gives the others.
pub(super) fn bed_pieces(catalog: &PieceCatalog) -> Vec<LineModel> {
    let mut found: Vec<LineModel> = catalog
        .water()
        .iter()
        .filter(|piece| {
            matches!(
                piece.part,
                WaterPart::Streambed {
                    ground: BedGround::Sand,
                    ..
                }
            )
        })
        .map(|piece| LineModel {
            model: piece.model.clone(),
            length_m: piece.length_m - 2.0 * streambeds::SKIRT_M,
            width_m: piece.width_m,
            bed: true,
        })
        .filter(|piece| piece.length_m > 0.0 && piece.width_m > 0.0)
        .collect();
    found.sort_by(|a, b| {
        b.length_m
            .total_cmp(&a.length_m)
            .then_with(|| a.model.cmp(&b.model))
    });
    found
}

/// The straight pieces of `class` the catalog holds, longest first.
///
/// A river takes the river pieces, a stream and a creek the stream pieces. A catalog that holds none of them gives an
/// empty list, and the reach gets no water rather than a panic (ruling 15).
pub(super) fn line_pieces(catalog: &PieceCatalog, class: WaterClass) -> Vec<LineModel> {
    let wanted = match class {
        WaterClass::River => WaterPart::River,
        WaterClass::Stream | WaterClass::Creek => WaterPart::Stream,
    };
    let mut found: Vec<LineModel> = catalog
        .water()
        .iter()
        .filter(|piece: &&WaterPiece| piece.part == wanted && piece.part.is_line())
        .filter(|piece| piece.length_m.is_finite() && piece.length_m > 0.0)
        .filter(|piece| piece.width_m.is_finite() && piece.width_m > 0.0)
        .map(|piece| LineModel {
            model: piece.model.clone(),
            length_m: piece.length_m,
            width_m: piece.width_m,
            bed: false,
        })
        .collect();
    found.sort_by(|a, b| {
        b.length_m
            .total_cmp(&a.length_m)
            .then_with(|| a.model.cmp(&b.model))
    });
    found
}

/// The stone groups of the catalog, in ascending model order.
pub(super) fn stone_pieces(catalog: &PieceCatalog) -> Vec<String> {
    catalog
        .water()
        .iter()
        .filter(|piece: &&WaterPiece| piece.part == WaterPart::Stones)
        .map(|piece| piece.model.clone())
        .collect()
}

/// One node of a run: a place along the line, the profile's height there and how far the trough reaches.
#[derive(Debug, Clone, Copy)]
pub(super) struct Node {
    /// Where it lies, in map metres.
    pub(super) pos: Pt,
    /// Metres along the reach from where its water enters.
    pub(super) arc: f64,
    /// The profile's height at the node, in metres.
    pub(super) prof: f64,
    /// How far to one side of the line a piece has to reach to cover the trough here, with the surplus, or `None` where
    /// neither side closes.
    need: Option<f64>,
    /// How much the profile's grade and the line's direction change at the node (a grade in metres per metre and a turn in
    /// radians added): a span of a piece is also tried to end at the nodes that bend the most.
    bend: f64,
}

/// A stretch of a reach that carries water, cut into nodes.
pub(super) struct Run<'a> {
    /// The nodes, at least two, in order along the line.
    nodes: Vec<Node>,
    /// The metres between two nodes (the last interval may be shorter).
    pub(super) step: f64,
    /// Whether the water goes on past the run's start and its end: a confluence or a lake there.
    pub(super) continues: [bool; 2],
    /// The places of roads, tracks and lots near it that no sheet may lie over.
    pub(super) dry: RTree<DryPlace>,
    /// The ground.
    pub(super) base: &'a Heightmap,
    /// The stretches of the reach in which a road fords it.
    pub(super) fords: Vec<(f64, f64)>,
    /// The ground of a river to the left and to the right of each node, every [`super::ACROSS_STEP_M`] from the line outwards.
    sides: Vec<[Vec<f64>; 2]>,
}

impl Run<'_> {
    /// The node `k`, held at the last one.
    #[expect(
        clippy::indexing_slicing,
        reason = "k is clamped to the nodes, and a run always holds two of them"
    )]
    pub(super) fn at(&self, k: usize) -> &Node {
        &self.nodes[k.min(self.nodes.len() - 1)]
    }

    /// The profile's height at `arc` metres along the reach, between the nodes, held at the first and the last.
    pub(super) fn prof_at(&self, arc: f64) -> f64 {
        let first = self.at(0);
        let last = self.at(self.len() - 1);
        if arc.is_nan() || arc <= first.arc {
            return first.prof;
        }
        if arc >= last.arc {
            return last.prof;
        }
        let k = count_of(((arc - first.arc) / self.step).floor()).min(self.len() - 2);
        let (a, b) = (self.at(k), self.at(k + 1));
        let span = b.arc - a.arc;
        if span > 0.0 {
            a.prof + (b.prof - a.prof) * ((arc - a.arc) / span).clamp(0.0, 1.0)
        } else {
            b.prof
        }
    }

    /// Whether the road of a ford lies within a node or two of the span from node `from` to node `to`.
    fn fords_within(&self, from: usize, to: usize) -> bool {
        let (start, end) = (self.at(from).arc, self.at(to).arc);
        self.fords
            .iter()
            .any(|&(a, b)| end > a - FORD_BESIDE_M && start < b + FORD_BESIDE_M)
    }

    /// The number of nodes.
    pub(super) fn len(&self) -> usize {
        self.nodes.len()
    }
}

/// What a reach's pieces are made of, for the whole reach.
pub(super) struct Ctx<'a> {
    /// The models of the class: the streambeds of a small stream, then the sheets, longest first.
    pub(super) models: &'a [LineModel],
    /// The class.
    class: WaterClass,
    /// The scale bounds of the class.
    scale: (f64, f64),
    /// The tangent of the steepest pitch of the class.
    pub(super) limit_tan: f64,
    /// Half the width of the channel at the top of its banks: what a piece takes where no side of the trough closes.
    top_half: f64,
    /// The level of the lake at the start and at the end of a small stream.
    lakes: [Option<f64>; 2],
}

/// A count of nodes or steps from a length, as a `usize`.
fn count_of(value: f64) -> usize {
    if !(value.is_finite() && value > 0.0) {
        return 0;
    }
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "a count of nodes: the caller clamps it to NODES_MAX"
    )]
    let count = value.min(1.0e9) as usize;
    count
}

/// The places of `points` at the ascending distances `arcs` along it, in one pass.
fn points_at(points: &[Pt], arcs: &[f64]) -> Vec<Pt> {
    let mut out = Vec::with_capacity(arcs.len());
    let Some(&last) = points.last() else {
        return out;
    };
    let mut segment = 0_usize;
    let mut met = 0.0_f64;
    for &want in arcs {
        let mut found = last;
        while let (Some(&a), Some(&b)) = (points.get(segment), points.get(segment + 1)) {
            let length = (b.0 - a.0).hypot(b.1 - a.1);
            if !(length.is_finite() && length > 0.0) {
                segment += 1;
                continue;
            }
            if met + length >= want {
                let t = ((want - met) / length).clamp(0.0, 1.0);
                found = (a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t);
                break;
            }
            met += length;
            segment += 1;
        }
        out.push(found);
    }
    out
}

/// How far under the water the ground at the design crest of an open side of a river may lie for the piece to reach there, in
/// metres: over ground that falls away further the edge of the piece would stand in the air.
const OPEN_CREST_DROP_M: f64 = 0.5;

/// How far to one side of `p` the ground stays under `level` (the piece adds [`WIDTH_SURPLUS_M`] in [`scale_for`]), for the side that closes within
/// `limit` metres; the wider closed side, or `None` where neither closes. A side that does not close, where the other one
/// does, counts as `open` metres wide (a river's design crest) if the ground there is at most [`OPEN_CREST_DROP_M`] under
/// `level`, and else, or where `open` is `None`, not at all.
fn closed_half(
    base: &Heightmap,
    p: Pt,
    tangent: Pt,
    level: f64,
    limit: f64,
    open: Option<f64>,
) -> Option<f64> {
    let normal = (-tangent.1, tangent.0);
    let mut best: Option<f64> = None;
    let mut open_half: Option<f64> = None;
    for sign in [1.0_f64, -1.0] {
        let mut across = 0.0_f64;
        let mut closed = false;
        while across < limit {
            let next = (across + super::ACROSS_STEP_M).min(limit);
            let probe = (p.0 + sign * normal.0 * next, p.1 + sign * normal.1 * next);
            if base.sample_game(probe.0, probe.1) >= level {
                closed = true;
                break;
            }
            across = next;
        }
        if closed {
            let half = across;
            best = Some(best.map_or(half, |have: f64| have.max(half)));
        } else if let Some(crest) = open {
            let at = (p.0 + sign * normal.0 * crest, p.1 + sign * normal.1 * crest);
            if level - base.sample_game(at.0, at.1) <= OPEN_CREST_DROP_M {
                open_half = Some(crest);
            }
        }
    }
    best.map(|half| open_half.map_or(half, |crest| half.max(crest)))
}

/// The ground to the left and to the right of `p` on a line that runs in `tangent`, from the line out to `limit` metres.
fn ground_beside(base: &Heightmap, p: Pt, tangent: Pt, limit: f64) -> [Vec<f64>; 2] {
    let count = count_of((limit / super::ACROSS_STEP_M).ceil());
    [1.0, -1.0].map(|side| {
        (0..=count)
            .map(|k| {
                let out = side * super::ACROSS_STEP_M * f64::from(u32::try_from(k).unwrap_or(0));
                base.sample_game(p.0 - tangent.1 * out, p.1 + tangent.0 * out)
            })
            .collect()
    })
}

/// The share of the half width of a channel at the top of its banks that is its flat bed, at the most: the edge of a sheet lies
/// beyond it where no place of its side is dry all along.
const BED_SHARE: f64 = 0.8;

/// How far to the left and to the right of its line a sheet of a river from node `from` to node `to` reaches: on each side to
/// the first place where the ground stands over the water all along the span, so that its edge lies in the bank, and where there
/// is none to the place beyond the bed where it shows the least. The two sides differ where the river does not lie in the middle
/// of its trough.
fn sides_of(run: &Run<'_>, ctx: &Ctx<'_>, from: usize, to: usize) -> Option<[f64; 2]> {
    let mut out = [0.0_f64; 2];
    let places = |share: f64| count_of((ctx.top_half * share / super::ACROSS_STEP_M).ceil());
    for (side, out) in out.iter_mut().enumerate() {
        let mut best: Option<(f64, usize)> = None;
        for place in places(0.25)..run.sides.get(from)?.get(side)?.len() {
            let mut shows = f64::NEG_INFINITY;
            for k in from..=to {
                let ground = run.sides.get(k)?.get(side)?.get(place)?;
                shows = shows.max(run.at(k).prof - ground);
            }
            // a place that shows no less than another further in is none better
            if shows <= 0.0
                || (place >= places(BED_SHARE) && best.is_none_or(|(have, _)| shows < have - 0.01))
            {
                best = Some((shows, place));
            }
            if shows <= 0.0 {
                break;
            }
        }
        let (_, place) = best?;
        *out = super::ACROSS_STEP_M * f64::from(u32::try_from(place).ok()?);
    }
    Some(out)
}

/// What the edges of a sheet of a river cost where they stand over the ground: its middle and direction, half its length and
/// width, and its surface at the middle with its slope.
fn sides_shown(
    run: &Run<'_>,
    (middle, dir): (Pt, Pt),
    (half_length, half_across): (f64, f64),
    (mid_height, tan_pitch): (f64, f64),
) -> f64 {
    let mut shown = 0.0;
    for share in [-1.0, -0.5, 0.0, 0.5, 1.0] {
        let along = share * half_length;
        for left in [half_across, -half_across] {
            let x = middle.0 + dir.0 * along - dir.1 * left;
            let y = middle.1 + dir.1 * along + dir.0 * left;
            let over = mid_height + tan_pitch * along - run.base.sample_game(x, y);
            shown += (over - streambeds::EDGE_OVER_M).max(0.0);
        }
    }
    PENALTY_SIDE_SHOWN * shown
}

/// How far from the end of a small stream at a lake its water is led over the sill, in metres, how high over the sill it
/// stands there, and how fast it comes up to that, as rise over run.
const SILL_WITHIN_M: f64 = 10.0;
const OVER_SILL_M: f64 = 0.15;
const TO_SILL_TAN: f64 = 0.03;

/// Leads the water of a small stream over the sill its bed rises to at the shore of a lake (`beds::lake_sills`): the profile
/// would go on under it, and the stream would be seen to stop before the lake. `lakes` are the levels of the lakes at its two
/// ends, and `total` is its length.
fn over_the_sills(base: &Heightmap, nodes: &mut [Node], lakes: [Option<f64>; 2], total: f64) {
    for (end, level) in [0.0, total].into_iter().zip(lakes) {
        let Some(level) = level else {
            continue;
        };
        let sill = level + LAKE_GROUND_ABOVE_M;
        let raised: Vec<(f64, f64)> = nodes
            .iter()
            .filter(|node| (node.arc - end).abs() <= SILL_WITHIN_M)
            .map(|node| {
                let ground = base.sample_game(node.pos.0, node.pos.1);
                (node.arc, ground.min(sill) + OVER_SILL_M)
            })
            .filter(|(_, height)| height.is_finite())
            .collect();
        for node in nodes.iter_mut() {
            // past the sill the water comes back to its bed at once: that of an outflow may fall steeply from there
            let past = ((node.arc - end).abs() - SILL_WITHIN_M).max(0.0);
            node.prof = raised
                .iter()
                .map(|&(arc, height)| height - TO_SILL_TAN * (node.arc - arc).abs() - past)
                .fold(node.prof, f64::max);
        }
    }
}

/// The run from `from` to `to` metres along `reach`, or `None` for one too short or one with no surface.
fn build_run<'a>(
    base: &'a Heightmap,
    reach: &Reach,
    levels: &Levels,
    ctx: &Ctx<'_>,
    keep: &Keep<'_>,
    (from, to): (f64, f64),
    continues: [bool; 2],
) -> Option<Run<'a>> {
    let length = to - from;
    if !(length.is_finite() && length > 0.05) {
        return None;
    }
    let step =
        NODE_STEP_M.max(length / f64::from(u32::try_from(NODES_MAX - 1).unwrap_or(u32::MAX)));
    let count = count_of((length / step).ceil()).max(1).saturating_add(1);
    let arcs: Vec<f64> = (0..count)
        .map(|k| {
            if k + 1 == count {
                to
            } else {
                from + step * f64::from(u32::try_from(k).unwrap_or(u32::MAX))
            }
        })
        .collect();
    let positions = points_at(&reach.points, &arcs);
    let limit = ctx.top_half + f64::from(base.cell_m).abs();
    let mut nodes: Vec<Node> = Vec::with_capacity(count);
    let mut sides = Vec::new();
    for (k, (&arc, &pos)) in arcs.iter().zip(&positions).enumerate() {
        let before = positions.get(k.saturating_sub(1)).copied().unwrap_or(pos);
        let after = positions.get(k + 1).copied().unwrap_or(pos);
        let (tx, ty) = (after.0 - before.0, after.1 - before.1);
        let size = tx.hypot(ty);
        let tangent = if size.is_finite() && size > 0.0 {
            (tx / size, ty / size)
        } else {
            (1.0, 0.0)
        };
        let prof = surface_of(levels, reach, arc)?;
        if !prof.is_finite() {
            return None;
        }
        if reach.class == WaterClass::River {
            sides.push(ground_beside(
                base,
                pos,
                tangent,
                limit + f64::from(base.cell_m).abs(),
            ));
        }
        nodes.push(Node {
            pos,
            arc,
            prof,
            need: closed_half(
                base,
                pos,
                tangent,
                prof,
                limit,
                (reach.class == WaterClass::River).then_some(ctx.top_half),
            ),
            bend: 0.0,
        });
    }
    over_the_sills(base, &mut nodes, ctx.lakes, line_length(&reach.points));
    let bends: Vec<f64> = (0..nodes.len())
        .map(|k| {
            let at = |i: usize| nodes.get(i.min(nodes.len().saturating_sub(1)));
            let (Some(before), Some(here), Some(after)) =
                (at(k.saturating_sub(1)), at(k), at(k + 1))
            else {
                return 0.0;
            };
            let grade_in = (here.prof - before.prof) / (here.arc - before.arc).max(1e-9);
            let grade_out = (after.prof - here.prof) / (after.arc - here.arc).max(1e-9);
            let turn = angle_between(
                (here.pos.0 - before.pos.0, here.pos.1 - before.pos.1),
                (after.pos.0 - here.pos.0, after.pos.1 - here.pos.1),
            );
            (grade_out - grade_in).abs() + turn
        })
        .collect();
    for (node, bend) in nodes.iter_mut().zip(bends) {
        node.bend = bend;
    }
    let highest = nodes.iter().map(|node| node.prof).fold(f64::MIN, f64::max);
    let dry = keep.dry_places(
        base,
        nodes.iter().map(|node| node.pos),
        ROADS_WITHIN_M,
        highest + PROFILE_ABOVE_M,
    );
    (nodes.len() >= 2).then_some(Run {
        nodes,
        step,
        continues,
        dry,
        base,
        fords: Vec::new(),
        sides,
    })
}

/// A piece the path may lay: the span from node `from` to node `to`, the model, the scale and the cost.
#[derive(Debug, Clone, Copy)]
pub(super) struct Cand {
    pub(super) from: usize,
    pub(super) to: usize,
    pub(super) model: usize,
    pub(super) scale: f64,
    /// The surface at the span's start and at its end.
    pub(super) up: f64,
    pub(super) down: f64,
    /// What the trough of the span needs to each side of the line, with the surplus.
    pub(super) half: f64,
    /// How much it rises for every metre to the right.
    pub(super) bank: f64,
    /// How far to the left of the line its middle lies, in metres.
    pub(super) aside: f64,
    pub(super) cost: f64,
}

/// How much the direction `a` turns into `b`, in radians.
fn angle_between(a: Pt, b: Pt) -> f64 {
    let (la, lb) = (a.0.hypot(a.1), b.0.hypot(b.1));
    if !(la > 0.0 && lb > 0.0) {
        return 0.0;
    }
    ((a.0 * b.0 + a.1 * b.1) / (la * lb))
        .clamp(-1.0, 1.0)
        .acos()
}

/// The widest closed trough half width over the nodes `from` to `to`, or `None` where none of them closes.
fn widest_need(run: &Run<'_>, from: usize, to: usize) -> Option<f64> {
    (from..=to)
        .filter_map(|k| run.at(k).need)
        .fold(None, |best: Option<f64>, half| {
            Some(best.map_or(half, |have| have.max(half)))
        })
}

/// The nodes a piece of model `model` laid from node `from` is tried to end at: the shares of its usable length in
/// [`SPAN_FRACTIONS`], and the [`BENDS_TRIED`] nodes of that length that bend the grade or the line the most, which are the
/// places a piece should end.
fn span_ends(run: &Run<'_>, ctx: &Ctx<'_>, from: usize, model: usize) -> Vec<usize> {
    let Some(LineModel {
        length_m: model_length,
        width_m: model_width,
        ..
    }) = ctx.models.get(model)
    else {
        return Vec::new();
    };
    let last = run.len() - 1;
    let start = run.at(from);
    // the usable length of the model over the window it could cover: its width over the window, its length at that scale
    let window_to =
        (from + count_of((model_length * ctx.scale.1 / run.step).ceil()).max(1)).min(last);
    let window_half = widest_need(run, from, window_to).unwrap_or(ctx.top_half);
    let window_scale = scale_for(window_half, *model_width, ctx.class);
    let reach_to =
        (from + count_of((model_length * window_scale / run.step).ceil()).max(1)).min(last);
    let guess_d =
        (run.at(reach_to).pos.0 - start.pos.0).hypot(run.at(reach_to).pos.1 - start.pos.1);
    let guess_tan = ((run.at(reach_to).prof - start.prof) / guess_d.max(1e-6))
        .clamp(-ctx.limit_tan, ctx.limit_tan);
    let guess_cos = guess_tan.atan().cos();
    let usable = (model_length * window_scale * guess_cos - 2.0 * OVERLAP_MIN_M).max(run.step);
    let mut ends: Vec<usize> = Vec::new();
    for &fraction in &SPAN_FRACTIONS {
        let to = (from + count_of((fraction * usable / run.step).round()).max(1)).min(last);
        if to > from && !ends.contains(&to) {
            ends.push(to);
        }
    }
    let full = (from + count_of((usable / run.step).floor()).max(1)).min(last);
    let mut bends: Vec<(f64, usize)> = (from + 1..=full)
        .map(|k| (run.at(k).bend, k))
        .filter(|&(bend, _)| bend > BEND_MIN)
        .collect();
    bends.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(&b.1)));
    for &(_, k) in bends.iter().take(BENDS_TRIED) {
        if !ends.contains(&k) {
            ends.push(k);
        }
    }
    ends
}

/// Why a span takes no piece.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Refused {
    /// It goes nowhere, falls steeper than the class's pieces are tilted, or needs no narrower piece.
    Span,
    /// The sheet would lie over a road, a track or a lot.
    Road,
}

/// [`turns_at`], with the turn a river takes where it goes on in another reach, whose line this one does not know.
fn turns_past(run: &Run<'_>, ctx: &Ctx<'_>, (from, to): (usize, usize), dir: Pt) -> (f64, f64) {
    let (mut start, mut end) = turns_at(run, (from, to), dir);
    if ctx.class == WaterClass::River {
        if from == 0 && run.continues[0] {
            start = TURN_ONWARD;
        }
        if to == run.len() - 1 && run.continues[1] {
            end = TURN_ONWARD;
        }
    }
    (start, end)
}

/// The candidate piece of model `model` laid from node `from` to node `to`, at `share` of the width its span needs: less than
/// all of it only on a steep run, or where the full width is refused for a road (`beside_road`).
fn candidate(
    run: &Run<'_>,
    ctx: &Ctx<'_>,
    (from, to): (usize, usize),
    model: usize,
    share: f64,
    beside_road: bool,
) -> Result<Cand, Refused> {
    let LineModel {
        length_m: model_length,
        width_m: model_width,
        ..
    } = ctx.models.get(model).ok_or(Refused::Span)?;
    let start = run.at(from);
    let to = to.min(run.len() - 1);
    if to <= from {
        return Err(Refused::Span);
    }
    let end = run.at(to);
    let chord = Chord {
        a: start.pos,
        b: end.pos,
    };
    let d = chord.length_m().max(1e-3);
    let dir = if chord.length_m() > 1e-6 {
        chord.direction()
    } else {
        (1.0, 0.0)
    };
    // the profile through both ends, so that neighbours meet at the node without a step
    let (up, down) = (start.prof, end.prof);
    let tan_pitch = (down - up) / d;
    if tan_pitch.abs() > ctx.limit_tan {
        return Err(Refused::Span);
    }
    let cos_pitch = tan_pitch.atan().cos();
    // what the span needs, and the overlap at both joints from how much the line turns past them (half the turn, at the
    // half width of the piece)
    let sides = sides_of(run, ctx, from, to);
    let (full_half, aside) = match sides {
        Some([left, right]) => (f64::midpoint(left, right), (left - right) / 2.0),
        None => (widest_need(run, from, to).unwrap_or(ctx.top_half), 0.0),
    };
    let middle = chord.middle(aside);
    if share < 1.0 && !beside_road && tan_pitch.abs() < NARROW_MIN_PITCH {
        return Err(Refused::Span);
    }
    let half = full_half * share;
    let need_scale = scale_for(half, *model_width, ctx.class);
    let (turn_start, turn_end) = turns_past(run, ctx, (from, to), dir);
    // the outer edge of a sheet that lies beside its line is further out than half its width
    let piece_half = need_scale * model_width / 2.0 + aside.abs();
    let overlap = overlap_at(piece_half, turn_start).max(overlap_at(piece_half, turn_end));
    // the scale covers the width and, where the model is too short for the span and its overlaps, the span
    let cover = (d + 2.0 * overlap) / (model_length * cos_pitch);
    let (min_scale, max_scale) = ctx.scale;
    let scale = need_scale.max(cover).clamp(min_scale, max_scale);
    let plan = model_length * scale * cos_pitch;
    let shortfall = (d + 2.0 * overlap - plan).max(0.0);
    let reach_out = ((plan - d) / 2.0).max(0.0);
    let across = scale * model_width;
    let half_across = match ctx.class {
        WaterClass::River => rows_half(half, across),
        _ => across / 2.0,
    };
    let mid_height = f64::midpoint(up, down);
    if on_a_road(
        &run.dry,
        (middle, dir),
        (plan.max(d) / 2.0, half_across),
        (mid_height, tan_pitch, 0.0),
    ) {
        return Err(Refused::Road);
    }
    let mut cost = 1.0
        + PENALTY_SHORT * shortfall
        + surface_cost(run, (from, to), reach_out, (mid_height, tan_pitch));
    cost += line_and_end_cost(run, (from, to), (start.pos, dir), reach_out);
    // a narrower piece than the trough needs, on a steep run, where a wide one would overhang its span over the next piece:
    // what is left uncovered at its sides costs
    if share < 1.0 {
        cost +=
            PENALTY_NARROW * (full_half + WIDTH_SURPLUS_M - scale * model_width / 2.0).max(0.0) * d;
    }
    cost += hairpin_cost(
        run,
        (from, to),
        (dir, middle),
        (plan, scale * model_width),
        (mid_height, tan_pitch),
    );
    if sides.is_some() {
        cost += sides_shown(
            run,
            (middle, dir),
            (plan.max(d) / 2.0, half_across),
            (mid_height, tan_pitch),
        );
    }
    // wider than the trough needs
    let wide = scale * model_width / 2.0 - half - WIDE_ALLOWED_M;
    if wide > 0.0 && scale < max_scale {
        cost += PENALTY_WIDE * wide * d;
    }
    Ok(Cand {
        from,
        to,
        model,
        scale,
        up,
        down,
        half,
        bank: 0.0,
        aside,
        cost,
    })
}

/// The chord from `a` to `b`, its length (never nothing) and its direction.
pub(super) fn chord_of(a: Pt, b: Pt) -> (Chord, f64, Pt) {
    let chord = Chord { a, b };
    (chord, chord.length_m().max(1e-3), chord.direction())
}

/// How much the line turns past the start and past the end of the span from node `from` to node `to`, whose chord runs in `dir`.
pub(super) fn turns_at(run: &Run<'_>, (from, to): (usize, usize), dir: Pt) -> (f64, f64) {
    let last = run.len() - 1;
    let window = count_of((TURN_WINDOW_M / run.step).ceil()).max(1);
    let (start, end) = (run.at(from).pos, run.at(to).pos);
    let after = run.at((to + window).min(last)).pos;
    let before = run.at(from.saturating_sub(window)).pos;
    (
        if from > 0 {
            angle_between(dir, (start.0 - before.0, start.1 - before.1))
        } else {
            0.0
        },
        if to < last {
            angle_between(dir, (after.0 - end.0, after.1 - end.1))
        } else {
            0.0
        },
    )
}

/// The ground most places of the block `block` of a reach of `total` metres ask for.
fn block_ground(
    reach: &Reach,
    block: f64,
    total: f64,
    ground: &(dyn Fn(Pt) -> BedGround + Sync),
) -> BedGround {
    let mut votes: std::collections::BTreeMap<BedGround, usize> = std::collections::BTreeMap::new();
    for k in 0..8 {
        let at = (block + (f64::from(k) + 0.5) / 8.0) * streambeds::GROUND_BLOCK_M;
        if let Some(p) = line_at(&reach.points, at.min(total)) {
            *votes.entry(ground(p)).or_default() += 1;
        }
    }
    votes
        .into_iter()
        .max_by(|a, b| a.1.cmp(&b.1).then(b.0.cmp(&a.0)))
        .map_or(BedGround::Sand, |(ground, _)| ground)
}

/// How far a piece `half` metres wide to each side has to reach past a joint where the line turns by `turn` radians.
fn overlap_at(half: f64, turn: f64) -> f64 {
    (half * (turn.min(TURN_MAX) / 2.0).tan()).max(OVERLAP_MIN_M)
}

/// The cost of the surface of a piece on the span from node `from` to node `to` against the profile, over its whole footprint,
/// which reaches `reach_out` metres past either end: its height at the middle and its slope.
fn surface_cost(
    run: &Run<'_>,
    (from, to): (usize, usize),
    reach_out: f64,
    (mid_height, tan_pitch): (f64, f64),
) -> f64 {
    let (start, end) = (run.at(from), run.at(to));
    let last = run.len() - 1;
    let mut cost = 0.0;
    // the surface over the whole footprint, overlaps included, against the profile
    let mid_arc = f64::midpoint(start.arc, end.arc);
    let first_arc = run.at(0).arc;
    let lo = ((start.arc - reach_out - first_arc) / run.step)
        .ceil()
        .max(0.0);
    let hi = ((end.arc + reach_out - first_arc) / run.step)
        .floor()
        .max(0.0);
    let (first_k, last_k) = (count_of(lo), count_of(hi).min(last));
    for k in first_k..=last_k {
        let node = run.at(k);
        let surface = mid_height + tan_pitch * (node.arc - mid_arc);
        let over = surface - node.prof - PROFILE_ABOVE_M;
        let under = node.prof - surface - PROFILE_BELOW_M;
        cost += PENALTY_SURFACE * (over.max(0.0) + under.max(0.0)) * run.step;
    }
    // at the very edges of its footprint a piece may not stand over the profile at all: the neighbour that ends there stands
    // on the profile, and what stands over it would be a rise of the water downstream
    for edge in [start.arc - reach_out, end.arc + reach_out] {
        let surface = mid_height + tan_pitch * (edge - mid_arc);
        let over = surface - run.prof_at(edge);
        cost +=
            PENALTY_EDGE * over.max(0.0) * run.step + PENALTY_LIP * (over - LIP_FREE_M).max(0.0);
    }
    cost
}

/// Whether the sheet of a piece shows over a carriageway: its middle and direction, half its length and width, and its surface
/// at the middle with its slope.
pub(super) fn on_a_road(
    dry: &RTree<DryPlace>,
    (middle, dir): (Pt, Pt),
    (half_length, half_across): (f64, f64),
    (mid_height, tan_pitch, bank): (f64, f64, f64),
) -> bool {
    if dry.size() == 0 {
        return false;
    }
    let out = half_length.hypot(half_across);
    dry.locate_in_envelope(AABB::from_corners(
        [middle.0 - out, middle.1 - out],
        [middle.0 + out, middle.1 + out],
    ))
    .any(|place| {
        let (px, py) = (place.geom()[0] - middle.0, place.geom()[1] - middle.1);
        let along = px * dir.0 + py * dir.1;
        let right = px * dir.1 - py * dir.0;
        along.abs() <= half_length
            && right.abs() <= half_across
            && mid_height + tan_pitch * along + bank * right > place.data + ROAD_WET_TOL_M
    })
}

/// The cost of the line's sideways distance from the chord of a span and of a piece that reaches `reach_out` metres past the
/// end of a run where the water does not go on.
fn line_and_end_cost(
    run: &Run<'_>,
    (from, to): (usize, usize),
    (start, dir): (Pt, Pt),
    reach_out: f64,
) -> f64 {
    let last = run.len() - 1;
    let first_arc = run.at(0).arc;
    let (start_arc, end_arc) = (run.at(from).arc, run.at(to).arc);
    let mut cost = 0.0;
    // the line against the chord, over the span
    for k in from..=to {
        let p = run.at(k).pos;
        let cross = ((p.0 - start.0) * dir.1 - (p.1 - start.1) * dir.0).abs();
        cost += PENALTY_SIDEWAYS * (cross - CHORD_SIDEWAYS_M).max(0.0) * run.step;
    }
    // a piece that reaches past the end of a run where the water does not go on
    if !run.continues[0] {
        cost +=
            PENALTY_OVERSHOOT * (reach_out - (start_arc - first_arc) - END_OVERSHOOT_M).max(0.0);
    }
    if !run.continues[1] {
        cost += PENALTY_OVERSHOOT
            * (reach_out - (run.at(last).arc - end_arc) - END_OVERSHOOT_M).max(0.0);
    }
    cost
}

/// The cost of the nodes of the reach inside the rectangle of a piece, within [`HAIRPIN_WINDOW_M`] of its span, over which
/// its surface stands more than [`HAIRPIN_OVER_M`] over their own profile: where the reach turns back on itself, a wide
/// piece of the upper leg shows its higher water over the lower leg.
fn hairpin_cost(
    run: &Run<'_>,
    (from, to): (usize, usize),
    (dir, middle): (Pt, Pt),
    (plan, across): (f64, f64),
    (mid_height, tan_pitch): (f64, f64),
) -> f64 {
    let last = run.len() - 1;
    let far = count_of((HAIRPIN_WINDOW_M / run.step).ceil());
    let (half_length, half_across) = (plan / 2.0, across / 2.0);
    let mut cost = 0.0;
    for k in from.saturating_sub(far)..=to.saturating_add(far).min(last) {
        let node = run.at(k);
        let (px, py) = (node.pos.0 - middle.0, node.pos.1 - middle.1);
        let along = px * dir.0 + py * dir.1;
        if along.abs() > half_length || (px * dir.1 - py * dir.0).abs() > half_across {
            continue;
        }
        let surface = mid_height + tan_pitch * along;
        cost += PENALTY_HAIRPIN * (surface - node.prof - HAIRPIN_OVER_M).max(0.0) * run.step;
    }
    cost
}

/// The way the cheapest chain came to a node.
#[derive(Debug, Clone, Copy)]
enum Link {
    /// Over this piece, from a node the water had reached (`false`) or one a dry stretch had (`true`).
    Piece(Cand, bool),
    /// Over a node interval without water, from the same.
    Dry(bool),
}

/// The best known way to a node.
#[derive(Debug, Clone, Copy)]
struct Best {
    cost: f64,
    link: Option<Link>,
}

/// The cheapest chain of pieces over a run, as the stretches of water it is made of: a shortest path over its nodes, ties to
/// the first candidate in the fixed order of the nodes, the models (longest first) and the spans (longest first).
///
/// Between two pieces the chain may leave a stretch dry ([`DRY_START`], [`DRY_PER_M`]): where the bed falls steeper than the
/// pieces of the class are tilted, or where every piece would lie on a road. A stretch of water shorter than [`WET_MIN_M`]
/// beside a dry one is left out.
fn chain(run: &Run<'_>, ctx: &Ctx<'_>) -> Vec<Vec<Cand>> {
    let n = run.len();
    let far = Best {
        cost: f64::INFINITY,
        link: None,
    };
    // the best way to each node, over a piece and over a dry interval
    let mut best: Vec<[Best; 2]> = vec![[far; 2]; n];
    if let Some([wet, _]) = best.first_mut() {
        wet.cost = 0.0;
    }
    let improve = |best: &mut Vec<[Best; 2]>, to: usize, dry: usize, cost: f64, link: Link| {
        if let Some(slot) = best.get_mut(to).and_then(|ways| ways.get_mut(dry))
            && cost < slot.cost - 1e-9
        {
            *slot = Best {
                cost,
                link: Some(link),
            };
        }
    };
    let mut found: Vec<Cand> = Vec::new();
    for from in 0..n.saturating_sub(1) {
        let Some(&[wet, dry]) = best.get(from) else {
            continue;
        };
        let start = wet.cost + DRY_START;
        let (cost, after_dry) = if dry.cost <= start {
            (dry.cost, true)
        } else {
            (start, false)
        };
        let gap = DRY_PER_M * (run.at(from + 1).arc - run.at(from).arc);
        improve(&mut best, from + 1, 1, cost + gap, Link::Dry(after_dry));
        let after_dry = dry.cost < wet.cost;
        let have = if after_dry { dry.cost } else { wet.cost };
        if !have.is_finite() {
            continue;
        }
        found.clear();
        for (model, piece) in ctx.models.iter().enumerate() {
            if piece.bed {
                streambeds::candidates(run, ctx, from, model, &mut found);
            } else {
                sheets_from(run, ctx, from, model, &mut found);
            }
        }
        for &piece in &found {
            let link = Link::Piece(piece, after_dry);
            improve(&mut best, piece.to, 0, have + piece.cost, link);
        }
    }
    stretches_of(run, &best)
}

/// The sheets of `model` from node `from` of `run`.
fn sheets_from(run: &Run<'_>, ctx: &Ctx<'_>, from: usize, model: usize, out: &mut Vec<Cand>) {
    // a small stream takes a sheet only over a ford, whose road would lie under the stones of a streambed, and then a narrow
    // one if that hides its edges
    let small = ctx.models.first().is_some_and(|first| first.bed);
    for to in span_ends(run, ctx, from, model) {
        if small && !run.fords_within(from, to) {
            continue;
        }
        let mut any_share = small;
        for share in SHARES {
            match candidate(run, ctx, (from, to), model, share, any_share) {
                Ok(mut found) => {
                    if small {
                        found.cost += SHEET_IN_SMALL + streambeds::sheet_shown(run, ctx, &found);
                    }
                    out.push(found);
                }
                Err(Refused::Road) => any_share = true,
                Err(Refused::Span) => {}
            }
        }
    }
}

/// The stretches of water of the cheapest chain of `run`, read back from the best ways to its nodes.
fn stretches_of(run: &Run<'_>, best: &[[Best; 2]]) -> Vec<Vec<Cand>> {
    let n = run.len();
    let mut stretches: Vec<Vec<Cand>> = Vec::new();
    let mut at = n.saturating_sub(1);
    let mut dry = best.get(at).is_some_and(|[wet, dry]| dry.cost < wet.cost);
    let mut open = false;
    while at > 0 {
        let link = best
            .get(at)
            .and_then(|ways| ways.get(usize::from(dry)))
            .and_then(|way| way.link);
        match link {
            Some(Link::Piece(found, after_dry)) => {
                if !open {
                    stretches.push(Vec::new());
                    open = true;
                }
                if let Some(stretch) = stretches.last_mut() {
                    stretch.push(found);
                }
                at = found.from;
                dry = after_dry;
            }
            Some(Link::Dry(after_dry)) => {
                open = false;
                at -= 1;
                dry = after_dry;
            }
            None => return Vec::new(),
        }
    }
    stretches.reverse();
    for stretch in &mut stretches {
        stretch.reverse();
    }
    let last = n.saturating_sub(1);
    stretches.retain(|stretch| {
        let (Some(first), Some(end)) = (stretch.first(), stretch.last()) else {
            return false;
        };
        (first.from == 0 && end.to == last)
            || run.at(end.to).arc - run.at(first.from).arc >= WET_MIN_M
    });
    stretches
}

/// One piece as it is laid.
#[derive(Debug, Clone)]
struct Laid {
    /// The model path of the piece.
    model: String,
    /// Whether it is a streambed.
    bed: bool,
    /// Whether it is the sheet of a river.
    river: bool,
    /// How much it rises for every metre to the right.
    bank: f64,
    /// How far its origin lies under its surface, in metres.
    below: f64,
    /// Its scale (one number: the game scales water pieces uniformly, ruling 2).
    scale: f64,
    /// Its chord: the span it is centred on.
    chord: Chord,
    /// The metres along the reach where the span starts and where it ends.
    arc: (f64, f64),
    /// Its surface at the span's start and at its end.
    up: f64,
    down: f64,
    /// Its plan length (its model's length at its scale and its pitch), in metres.
    plan: f64,
    /// The number of rows of it side by side and the distance between two of them, in metres.
    rows: usize,
    row_step: f64,
    /// Its half width over all its rows, in metres.
    half_width: f64,
    /// Whether its rows cannot cover what the trough needs.
    short_rows: bool,
    /// What the trough needs to each side, with the surplus.
    need: f64,
    /// How far to the left of its chord its middle lies, in metres.
    aside: f64,
    /// How far its middle lies downstream of the middle of its span, in metres ([`settle`]).
    slide: f64,
}

impl Laid {
    /// Its middle, `across` metres to the left of its direction.
    fn centre(&self, across: f64) -> Pt {
        let (dx, dy) = self.chord.direction();
        let (x, y) = self.chord.middle(self.aside + across);
        (x + dx * self.slide, y + dy * self.slide)
    }

    /// The place `along` metres downstream of its middle and `right` metres to the right of it, and the height of its plane there.
    fn place(&self, along: f64, right: f64) -> (Pt, f64) {
        let (dx, dy) = self.chord.direction();
        let middle = self.centre(0.0);
        (
            (
                middle.0 + dx * along + dy * right,
                middle.1 + dy * along - dx * right,
            ),
            self.mid() + along * self.tan_pitch() + right * self.bank,
        )
    }

    /// The tangent of its pitch.
    fn tan_pitch(&self) -> f64 {
        (self.down - self.up) / self.chord.length_m().max(1e-6)
    }

    /// Makes a streambed `size` times as large about its middle.
    fn resize(&mut self, size: f64) {
        let (middle, half) = (self.mid(), self.chord.length_m() * size / 2.0);
        let tan = self.tan_pitch();
        let (dx, dy) = self.chord.direction();
        let at = self.chord.middle(0.0);
        self.chord = Chord {
            a: (at.0 - dx * half, at.1 - dy * half),
            b: (at.0 + dx * half, at.1 + dy * half),
        };
        let own = middle - self.slide * tan;
        self.up = own - half * tan;
        self.down = own + half * tan;
        self.scale *= size;
        self.plan *= size;
        self.half_width *= size;
        self.need = self.need.min(self.half_width);
        self.below = bed_below(self.scale, tan, self.bank);
    }

    /// Tilts it to the slope `tan` about its upper end (`down`), or about its lower one.
    fn tilt_about_the_other_end(&mut self, tan: f64, down: bool) {
        let before = self.tan_pitch();
        let end = if down { -self.plan } else { self.plan } / 2.0 + self.slide;
        let mid = f64::midpoint(self.up, self.down) + (before - tan) * end;
        let half = self.chord.length_m().max(1e-6) / 2.0;
        self.up = mid - tan * half;
        self.down = mid + tan * half;
        self.plan *= tan.atan().cos() / before.atan().cos();
        if self.bed {
            self.below = bed_below(self.scale, tan, self.bank);
        }
    }

    /// The piece for [`fit`]: only the sheets of a river are moved.
    fn to_fit(&self) -> fit::Fitted {
        let scales = (
            RIVER_FIT_MIN_SCALE / self.scale,
            RIVER_MAX_SCALE / self.scale,
        );
        fit::Fitted {
            plate: fit::Plate {
                middle: self.centre(0.0),
                dir: self.chord.direction(),
                half: (self.plan.max(self.chord.length_m()) / 2.0, self.half_width),
                surface: self.mid(),
                slope: self.tan_pitch(),
                bank: self.bank,
            },
            sizes: self.river.then_some((scales.0.min(1.0), scales.1.max(1.0))),
            row: (self.rows > 1).then_some(self.half_width - self.rows_apart() / 2.0),
            along: true,
            spare: false,
            gone: false,
            span: Some((self.chord.a, self.chord.b)),
        }
    }

    /// Lies as [`fit`] has laid it, which was given `given`.
    fn fit_to(&mut self, new: &fit::Fitted, given: &fit::Fitted) {
        if new.plate == given.plate {
            return;
        }
        let plate = &new.plate;
        let size = plate.size_against(&given.plate);
        self.scale *= size;
        self.row_step *= size;
        if given
            .row
            .is_some_and(|row| (row * size - plate.half.1).abs() < 0.01)
        {
            self.rows = 1;
        }
        self.half_width = plate.half.1;
        self.plan = 2.0 * plate.half.0;
        let half = self.chord.length_m().min(self.plan) / 2.0;
        let at = |along: f64| plate.place(along, 0.0);
        self.chord = Chord {
            a: at(-half),
            b: at(half),
        };
        self.up = plate.surface - half * plate.slope;
        self.down = plate.surface + half * plate.slope;
        self.bank = plate.bank;
        self.aside = 0.0;
        self.slide = 0.0;
    }

    /// How far apart the middles of its first and its last row lie, in metres.
    fn rows_apart(&self) -> f64 {
        f64::from(u32::try_from(self.rows.saturating_sub(1)).unwrap_or(0)) * self.row_step
    }

    /// Its surface at its own middle.
    fn mid(&self) -> f64 {
        f64::midpoint(self.up, self.down) + self.slide * self.tan_pitch()
    }

    /// The height of its origin: its surface at the middle, less what the game puts the origin below it.
    fn height(&self) -> f64 {
        self.mid() - self.below
    }
}

/// How many rows of pieces of `width` metres it takes to cover `half` metres to each side, and how far apart they stand;
/// and whether even [`ROWS_MAX`] of them cannot.
fn rows_for(half: f64, width: f64) -> (usize, f64, bool) {
    let needed = 2.0 * half;
    let overlap_step = (width - ROW_OVERLAP_M).max(width / 2.0);
    let mut rows = 1_usize;
    while rows < ROWS_MAX
        && width + f64::from(u32::try_from(rows.saturating_sub(1)).unwrap_or(0)) * overlap_step
            < needed
    {
        rows += 1;
    }
    let gaps = f64::from(u32::try_from(rows.saturating_sub(1)).unwrap_or(0));
    let covered = width + gaps * overlap_step;
    if rows == 1 {
        return (1, 0.0, covered < needed);
    }
    // the rows are spread over what is needed, no further apart than the overlap allows
    let spread = ((needed - width) / gaps).min(overlap_step);
    (
        rows,
        spread.max(width / 2.0).min(overlap_step),
        covered < needed,
    )
}

/// Half of what the rows of pieces of `width` metres cover that it takes for `half` metres to each side.
fn rows_half(half: f64, width: f64) -> f64 {
    let (rows, row_step, _) = rows_for(half, width);
    width / 2.0 + f64::from(u32::try_from(rows.saturating_sub(1)).unwrap_or(0)) * row_step / 2.0
}

/// Tilts the last piece of a stretch of water that stops on the open bed (`down`), or the first of one that starts there, so
/// that the end of its sheet lies [`END_BURIED_M`] under the ground: the water runs out between the stones instead of ending
/// in an edge. The start is lowered no further than the end of the piece, the water never climbs.
fn bury_end(base: &Heightmap, piece: &mut Laid, down: bool, limit_tan: f64) {
    let d = piece.chord.length_m().max(1e-6);
    let out = f64::midpoint(piece.plan.max(d), d);
    let (dx, dy) = piece.chord.direction();
    let (from, sign) = if down {
        (piece.chord.a, 1.0)
    } else {
        (piece.chord.b, -1.0)
    };
    let end = (from.0 + sign * dx * out, from.1 + sign * dy * out);
    let wanted = base.sample_game(end.0, end.1) - END_BURIED_M;
    if !wanted.is_finite() {
        return;
    }
    let before = piece.tan_pitch();
    if down {
        let tan = ((wanted - piece.up) / out)
            .max(-limit_tan - END_EXTRA_TAN)
            .min(before);
        piece.down = piece.up + tan * d;
    } else {
        let tan = ((piece.down - wanted) / out).max(before).min(0.0);
        piece.up = piece.down - tan * d;
    }
    piece.plan *= piece.tan_pitch().atan().cos() / before.atan().cos();
}

/// Moves every piece of a stretch along itself, on its own plane, off the joints where the water falls away under its end: a
/// short wide piece reaches metres past its span, and where the next one falls steeper its edge would stand over it as a
/// step. It keeps the overlap each joint needs. An end of the stretch may move outwards only where it lies in the bed (`buried`),
/// and no piece is moved onto a road.
fn settle(run: &Run<'_>, laid: &mut [Laid], buried: [bool; 2]) {
    let planes: Vec<(f64, Pt, f64)> = laid
        .iter()
        .map(|piece| {
            let chord = piece.chord;
            (piece.tan_pitch(), chord.direction(), chord.length_m())
        })
        .collect();
    let last = laid.len().saturating_sub(1);
    for (index, piece) in laid.iter_mut().enumerate() {
        let before = index.checked_sub(1).and_then(|i| planes.get(i));
        let after = planes.get(index + 1);
        let (tan, dir, length) = (
            piece.tan_pitch(),
            piece.chord.direction(),
            piece.chord.length_m(),
        );
        let spare = piece.plan - length;
        if piece.bed || !(spare.is_finite() && spare > 2.0 * OVERLAP_MIN_M) {
            continue;
        }
        // how much each end stands over its neighbour for every metre it reaches past the joint, and the least and the most
        // it may reach
        let side = |other: Option<&(f64, Pt, f64)>, fall: f64, open: bool| match other {
            Some(&(slope, turned, reach)) => (
                (fall * (tan - slope)).max(0.0),
                overlap_at(piece.half_width, angle_between(dir, turned)).min(spare / 2.0),
                (reach - OVERLAP_MIN_M).max(spare / 2.0),
            ),
            None if open => (0.0, 0.0, spare),
            None => (0.0, 0.0, spare / 2.0),
        };
        let (over_up, least_up, most_up) = side(before, -1.0, index == 0 && buried[0]);
        let (over_down, least_down, most_down) = side(after, 1.0, index == last && buried[1]);
        if over_up.max(over_down) * spare / 2.0 <= SETTLE_MIN_M {
            continue;
        }
        let up = (spare * over_down / (over_up + over_down))
            .min(most_up)
            .min(spare - least_down)
            .max(least_up)
            .max(spare - most_down);
        piece.slide = spare / 2.0 - up;
        let sheet = (piece.plan / 2.0, piece.half_width);
        if on_a_road(
            &run.dry,
            (piece.centre(0.0), dir),
            sheet,
            (piece.mid(), tan, 0.0),
        ) {
            piece.slide = 0.0;
        }
    }
}

/// How far the origin of a streambed of `scale` lies under its water, plumb down, where it is tilted by `slope` and `bank`.
fn bed_below(scale: f64, slope: f64, bank: f64) -> f64 {
    streambeds::BED_ORIGIN_BELOW_M * scale * slope.hypot(bank).hypot(1.0)
}

/// The pieces of the cheapest chain of `run`, as they are laid (`rows` of them for a river wider than one piece).
fn laid_of(run: &Run<'_>, ctx: &Ctx<'_>, path: &[Cand]) -> Vec<Laid> {
    path.iter()
        .filter_map(|c| {
            let LineModel {
                model,
                length_m: length,
                width_m: width,
                bed,
            } = ctx.models.get(c.model)?;
            let (start, end) = (run.at(c.from), run.at(c.to));
            let across = width * c.scale;
            let (rows, row_step, short_rows) = if ctx.class == WaterClass::River {
                rows_for(c.half, across)
            } else {
                (1, 0.0, false)
            };
            let chord = Chord {
                a: start.pos,
                b: end.pos,
            };
            let slope = (c.down - c.up) / chord.length_m().max(1e-6);
            Some(Laid {
                model: model.clone(),
                bed: *bed,
                river: ctx.class == WaterClass::River,
                bank: c.bank,
                below: if *bed {
                    bed_below(c.scale, slope, c.bank)
                } else {
                    origin_below(ctx.class)
                },
                scale: c.scale,
                chord,
                arc: (start.arc, end.arc),
                up: c.up,
                down: c.down,
                plan: length * c.scale * slope.atan().cos(),
                rows,
                row_step,
                half_width: across / 2.0
                    + f64::from(u32::try_from(rows.saturating_sub(1)).unwrap_or(0)) * row_step
                        / 2.0,
                short_rows,
                need: c.half,
                aside: c.aside,
                slide: 0.0,
            })
        })
        .collect()
}

/// What the edges of the pieces of one reach say about the water standing over the ground.
#[derive(Debug, Default)]
struct Leak {
    /// The metres of the reach (whole metres of its length) where an edge floats over the ground by [`REACH_LEAK_MIN_RISE_M`] or
    /// more.
    bins: BTreeSet<i64>,
    /// The most it floats, and where.
    worst: Option<(f64, Pt)>,
    /// For each end of the water at a culvert that stands more than [`FACE_LEAK_M`] over the ground just inside it, the
    /// places where it does.
    ends: Vec<Vec<Face>>,
}

/// One place at an end of the water that stands over the ground: by how much, where, and the height of the water there.
#[derive(Debug, Clone, Copy)]
struct Face {
    over: f64,
    at: Pt,
    surface: f64,
}

/// What one reach laid and what shows of it over the ground, read once all reaches are laid ([`leak_findings`]).
#[derive(Debug, Default)]
pub(super) struct Sheet {
    pieces: Vec<Laid>,
    /// The small sheets that close the outside of its bends ([`corner_sheets`]).
    closing: Vec<Laid>,
    /// The stretches of water its pieces make, until [`finish_reach`] has laid them.
    stretches: Vec<Stretch>,
    leak: Leak,
    /// The stretches the bed falls too steeply for water along, in metres along the reach.
    steep: Vec<(f64, f64)>,
    /// The joints of its pieces where the water steps down more than [`STEP_JOINT_M`].
    steps: Vec<Step>,
}

/// The pieces of a stretch of water between two places without.
#[derive(Debug)]
struct Stretch {
    laid: Vec<Laid>,
    /// The run it lies in, in metres along the reach.
    run: (f64, f64),
}

/// A step of the water at a joint.
#[derive(Debug, Clone, Copy)]
pub(super) struct Step {
    /// How high it is, in metres.
    pub(super) height_m: f64,
    pub(super) at: Pt,
}

impl Sheet {
    /// Notes the stretch from `from` to `to` metres of `run` that got no water, if it falls steeply: beside a road it is
    /// only left out.
    fn dry_stretch(&mut self, run: &Run<'_>, from: f64, to: f64) {
        if run.prof_at(from) - run.prof_at(to) > (to - from) * STEEP_DRY_MIN {
            self.steep.push((from, to));
        }
    }

    /// Notes the steps at the joints of the pieces `laid` of one stretch of water.
    fn joints(&mut self, laid: &[Laid]) {
        for pair in laid.windows(2) {
            if let [before, after] = pair {
                self.joint(before, after);
            }
        }
    }

    /// Notes the joint of `before` and `after` if the water steps there: at the end of either sheet, how far it stands over
    /// the other one.
    fn joint(&mut self, before: &Laid, after: &Laid) {
        let edge = |piece: &Laid, sign: f64| {
            let out = sign * piece.plan / 2.0;
            let (dx, dy) = piece.chord.direction();
            let middle = piece.centre(0.0);
            (
                (middle.0 + dx * out, middle.1 + dy * out),
                piece.mid() + out * piece.tan_pitch(),
            )
        };
        let height_of = |piece: &Laid, p: Pt| {
            let (dx, dy) = piece.chord.direction();
            let middle = piece.centre(0.0);
            let (x, y) = (p.0 - middle.0, p.1 - middle.1);
            piece.mid() + (x * dx + y * dy) * piece.tan_pitch() + (x * dy - y * dx) * piece.bank
        };
        let worst = [(before, 1.0, after), (after, -1.0, before)]
            .into_iter()
            .map(|(piece, sign, other)| {
                let (at, surface) = edge(piece, sign);
                Step {
                    height_m: surface - height_of(other, at),
                    at,
                }
            })
            .max_by(|a, b| a.height_m.total_cmp(&b.height_m));
        self.steps
            .extend(worst.filter(|step| step.height_m > STEP_JOINT_M));
    }

    /// The steps of its water, with the one down to what it flows into: `below` gives the highest water of others at a
    /// place.
    pub(super) fn steps_to(
        &self,
        reach: &Reach,
        continues: bool,
        below: &dyn Fn(Pt) -> Option<f64>,
    ) -> Vec<Step> {
        let mut out = self.steps.clone();
        if continues
            && let Some(last) = self.pieces.last()
            // one that stops before the mouth, at a steep place or a culvert, does not flow into it
            && last.arc.1 > line_length(&reach.points) - NODE_STEP_M
            && let Some(surface) = below(last.chord.b)
            && last.down - surface > STEP_JOINT_M
        {
            out.push(Step {
                height_m: last.down - surface,
                at: last.chord.b,
            });
        }
        out
    }

    /// The water of the pieces as they are seen, for the reach `id`.
    pub(super) fn water<'a>(&'a self, id: &'a str) -> impl Iterator<Item = WaterSheet> + 'a {
        let waiting = self.stretches.iter().flat_map(|stretch| &stretch.laid);
        self.pieces
            .iter()
            .chain(waiting)
            .chain(&self.closing)
            .map(move |piece| WaterSheet {
                water: id.to_string(),
                centre: piece.centre(0.0),
                along: piece.chord.direction(),
                half_length_m: piece.plan.max(piece.chord.length_m()) / 2.0,
                half_width_m: piece.half_width,
                surface_m: piece.mid(),
                slope: piece.tan_pitch(),
                bank: piece.bank,
            })
    }
}

/// How much lower than the end of a water another sheet may stand over it and still hide the end, in metres.
const COVER_TOL_M: f64 = 0.05;

/// The box around a laid piece, with the indices of its reach and of itself there.
type PieceBox = GeomWithData<Rectangle<[f64; 2]>, (usize, usize)>;

/// How much of `reach` the pieces of `sheet` cover, how much `spans` leave out, and how much is left as a bed: the three
/// add up to the reach's length. Where a piece reaches into a span, the metre counts as the span's.
pub(super) fn lengths(reach: &Reach, sheet: &Sheet, spans: &[ReachSpan]) -> Lengths {
    let total = line_length(&reach.points);
    if !total.is_finite() {
        return Lengths::default();
    }
    let left_out = spans
        .iter()
        .filter(|span| span.kind == SpanKind::LeftOut)
        .map(|span| (span.from_m, span.to_m));
    let culvert_m = covered_m(left_out.clone(), total);
    let either_m = covered_m(
        left_out.chain(sheet.pieces.iter().map(|piece| piece.arc)),
        total,
    );
    Lengths {
        water_m: (either_m - culvert_m).max(0.0),
        bed_m: (total - either_m).max(0.0),
        culvert_m,
    }
}

/// The metres of `0..total` that lie in any of `intervals`.
fn covered_m(intervals: impl Iterator<Item = (f64, f64)>, total: f64) -> f64 {
    let mut sorted: Vec<(f64, f64)> = intervals
        // an end that is not a number takes nothing, as in the carve (`max` and `min` would drop it)
        .filter(|(from, to)| !from.is_nan() && !to.is_nan())
        .map(|(from, to)| (from.max(0.0), to.min(total)))
        .filter(|(from, to)| from < to)
        .collect();
    sorted.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut covered = 0.0;
    let mut reached = 0.0_f64;
    for (from, to) in sorted {
        covered += (to - from.max(reached)).max(0.0);
        reached = reached.max(to);
    }
    covered
}

/// The [`Rule::WaterLeak`] finding of each reach, in the order of `reaches` and their `sheets`. A place at an end of one
/// reach that lies under another piece of water, no lower than [`COVER_TOL_M`] under it, is not open.
pub(super) fn leak_findings(reaches: &[Reach], sheets: &[Sheet]) -> Vec<Option<Violation>> {
    let pieces: Vec<PieceBox> = sheets
        .iter()
        .enumerate()
        .flat_map(|(i, sheet)| {
            sheet.pieces.iter().enumerate().map(move |(k, piece)| {
                let c = piece.centre(0.0);
                let out = (piece.plan.max(piece.chord.length_m()) / 2.0).hypot(piece.half_width);
                GeomWithData::new(
                    Rectangle::from_corners([c.0 - out, c.1 - out], [c.0 + out, c.1 + out]),
                    (i, k),
                )
            })
        })
        .collect();
    let tree = RTree::bulk_load(pieces);
    // the piece whose end it is does not reach the place, so that any piece there is another one
    let covered = |face: &Face| {
        tree.locate_all_at_point([face.at.0, face.at.1])
            .any(|found| {
                let (i, k) = found.data;
                sheets
                    .get(i)
                    .and_then(|sheet| sheet.pieces.get(k))
                    .and_then(|piece| surface_within(piece, face.at))
                    .is_some_and(|surface| surface >= face.surface - COVER_TOL_M)
            })
    };
    reaches
        .iter()
        .zip(sheets)
        .map(|(reach, sheet)| {
            let open: Vec<Face> = sheet
                .leak
                .ends
                .iter()
                .filter_map(|places| {
                    places
                        .iter()
                        .filter(|face| !covered(face))
                        .copied()
                        .max_by(|a, b| a.over.total_cmp(&b.over))
                })
                .collect();
            leak_finding(reach, &sheet.leak, &open)
        })
        .collect()
}

/// How much an end of the water may stand over the ground just inside the culvert it ends at before it is told, in metres.
const FACE_LEAK_M: f64 = 0.3;

/// How far beyond the edge of a sheet, toward the culvert, the ground under its end is read, in metres.
const FACE_INSIDE_M: f64 = 0.25;

/// Reads the two ends of the run of `from` to `to` metres of `reach` that end at a culvert, a span of the reach or (`shut`)
/// its own end where all other water of the node is in one: where the edge of the sheet of `laid` stands over the ground
/// just beyond it.
fn faces_of(
    base: &Heightmap,
    reach: &Reach,
    spans: &[ReachSpan],
    shut: [bool; 2],
    (from, to): (f64, f64),
    laid: &[Laid],
    leak: &mut Leak,
) {
    let total = reach.length_m();
    let culvert = |at: f64, end: fn(&ReachSpan) -> f64| {
        at > 0.5
            && at < total - 0.5
            && spans
                .iter()
                .any(|s| s.kind == SpanKind::LeftOut && (end(s) - at).abs() < 1e-6)
    };
    let ends = [
        (
            laid.first(),
            -1.0,
            culvert(from, |s| s.to_m) || (shut[0] && from <= 0.5),
        ),
        (
            laid.last(),
            1.0,
            culvert(to, |s| s.from_m) || (shut[1] && to >= total - 0.5),
        ),
    ];
    for (piece, into, at_culvert) in ends {
        let (Some(piece), true) = (piece, at_culvert) else {
            continue;
        };
        // the edge of the sheet: a piece reaches past the span it is centred on
        let (dx, dy) = piece.chord.direction();
        let centre = piece.centre(0.0);
        let half_length = into * piece.plan.max(piece.chord.length_m()) / 2.0;
        let beyond = half_length + into * FACE_INSIDE_M;
        let surface = piece.mid() + half_length * piece.tan_pitch();
        let mut places = Vec::new();
        let mut across = -piece.half_width;
        while across <= piece.half_width + 1e-9 {
            let at = (
                centre.0 + dx * beyond - dy * across,
                centre.1 + dy * beyond + dx * across,
            );
            let over = surface - f64::from(base.sample(at.0, at.1).height);
            if over.is_finite() && over > FACE_LEAK_M {
                places.push(Face { over, at, surface });
            }
            across += super::ACROSS_STEP_M;
        }
        if !places.is_empty() {
            leak.ends.push(places);
        }
    }
}

/// The surface of `piece` at `p` when `p` lies within its footprint (its length and its half width), else `None`.
fn surface_within(piece: &Laid, p: Pt) -> Option<f64> {
    let (dx, dy) = piece.chord.direction();
    let centre = piece.centre(0.0);
    let (rx, ry) = (p.0 - centre.0, p.1 - centre.1);
    let along = rx * dx + ry * dy;
    let across = -rx * dy + ry * dx;
    let length = piece.plan.max(piece.chord.length_m());
    (along.abs() <= length / 2.0 && across.abs() <= piece.half_width)
        .then(|| piece.mid() + along * piece.tan_pitch() - across * piece.bank)
}

/// Measures the visible edges of `laid` against `base`: along each long edge of every piece, every metre, leaving out the
/// ends of a piece and what a neighbouring piece that stands as high covers.
fn leaks_of(base: &Heightmap, laid: &[Laid], leak: &mut Leak) {
    for (index, piece) in laid.iter().enumerate() {
        let length = piece.plan.max(piece.chord.length_m());
        let steps = count_of((length / 1.0).ceil()).max(1);
        let tan = piece.tan_pitch();
        let mid_arc = f64::midpoint(piece.arc.0, piece.arc.1) + piece.slide;
        let near = laid
            .get(index.saturating_sub(2)..laid.len().min(index.saturating_add(3)))
            .unwrap_or(&[]);
        for k in 1..steps {
            let t = -length / 2.0
                + length * f64::from(u32::try_from(k).unwrap_or(0))
                    / f64::from(u32::try_from(steps).unwrap_or(1));
            let surface = piece.mid() + t * tan;
            for sign in [1.0_f64, -1.0] {
                let (dx, dy) = piece.chord.direction();
                let centre = piece.centre(0.0);
                let across = sign * piece.half_width;
                let p = (
                    centre.0 + dx * t - dy * across,
                    centre.1 + dy * t + dx * across,
                );
                let surface = surface - across * piece.bank;
                let over = surface - f64::from(base.sample(p.0, p.1).height);
                if over.is_finite() && over > REACH_LEAK_MIN_RISE_M {
                    // an edge a neighbour covers with water at least as high is not seen
                    let hidden = near
                        .iter()
                        .filter(|other| !std::ptr::eq(*other, piece))
                        .filter_map(|other| surface_within(other, p))
                        .any(|height| height >= surface - 0.05);
                    if hidden {
                        continue;
                    }
                    #[expect(
                        clippy::cast_possible_truncation,
                        reason = "a whole metre of a reach's length"
                    )]
                    let bin = (mid_arc + t).floor() as i64;
                    leak.bins.insert(bin);
                    if leak.worst.is_none_or(|(have, _)| over > have) {
                        leak.worst = Some((over, p));
                    }
                }
            }
        }
    }
}

/// The objects of the pieces `laid` of one reach: one per row, with the level and the pitch each stands at. The slot is the
/// place of the piece along the reach, from `first_slot`.
fn lay_objects(reach: &Reach, laid: &[Laid], first_slot: u32, out: &mut Surfaces) -> u32 {
    let mut slot = first_slot;
    for piece in laid {
        for row in 0..piece.rows {
            let rows = f64::from(u32::try_from(piece.rows.saturating_sub(1)).unwrap_or(0));
            let across = (f64::from(u32::try_from(row).unwrap_or(0)) - rows / 2.0) * piece.row_step;
            let at = piece.centre(across);
            let id = ObjectId {
                preset: if row == 0 {
                    "water".to_string()
                } else {
                    format!("water-{row}")
                },
                feature: reach.id.clone(),
                slot,
            };
            out.counts.laid(&piece.model);
            out.levels.insert(
                id.clone(),
                Level {
                    // a row to the left of a sheet that leans stands lower than its middle
                    height: piece.height() - across * piece.bank,
                    pitch: (piece.down - piece.up).atan2(piece.chord.length_m().max(1e-6)),
                    bank: piece.bank,
                },
            );
            out.objects.push(GeneratedObject {
                id,
                model: piece.model.clone(),
                x: at.0,
                y: at.1,
                yaw: piece.chord.yaw(),
                scale: piece.scale,
            });
        }
        slot = slot.saturating_add(1);
    }
    slot
}

/// The runs of `total` metres of a reach that carry water: the whole reach, or a creek's flat stretches, less the `spans` a
/// crossing leaves out, each with whether the water goes on past its start and its end.
fn runs_of(
    reach: &Reach,
    levels: &Levels,
    spans: &[ReachSpan],
    total: f64,
    reach_continues: [bool; 2],
) -> Vec<((f64, f64), [bool; 2])> {
    let base: Vec<(f64, f64)> = if reach.class == WaterClass::Creek {
        creek_runs(levels, reach, total)
    } else {
        vec![(0.0, total)]
    };
    // a ford raises the bed and the water goes on; only a left-out span cuts it
    let mut cuts: Vec<(f64, f64)> = spans
        .iter()
        .filter(|s| s.kind == SpanKind::LeftOut && s.from_m.is_finite() && s.to_m.is_finite())
        .map(|s| (s.from_m.min(s.to_m), s.from_m.max(s.to_m)))
        .collect();
    cuts.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut out = Vec::new();
    for (from, to) in base {
        let mut at = from;
        let mut start_continues = from <= 1e-9 && reach_continues[0];
        for &(cut_from, cut_to) in &cuts {
            if cut_to <= at || cut_from >= to {
                continue;
            }
            if cut_from > at {
                out.push(((at, cut_from), [start_continues, false]));
            }
            at = at.max(cut_to);
            start_continues = false;
        }
        if at < to {
            out.push((
                (at, to),
                [start_continues, to >= total - 1e-9 && reach_continues[1]],
            ));
        }
    }
    out
}

/// The pieces of one reach, for [`close_ends`] and [`finish_reach`].
#[expect(
    clippy::too_many_arguments,
    reason = "one input per source: the ground, the reach, the levels, the models, the leave-outs and the output"
)]
pub(super) fn lay_reach(
    base: &Heightmap,
    reach: &Reach,
    levels: &Levels,
    models: &[LineModel],
    stones: &Stones<'_>,
    spans: &[ReachSpan],
    continues: [bool; 2],
    lakes: [Option<f64>; 2],
    shut: [bool; 2],
    out: &mut Surfaces,
    sheet: &mut Sheet,
) {
    let total = line_length(&reach.points);
    if !(total.is_finite() && total > 0.0) {
        return;
    }
    if !models.is_empty() {
        let top = reach.channel.top_m() / 2.0;
        let ctx = Ctx {
            models,
            class: reach.class,
            scale: scale_bounds(reach.class),
            limit_tan: max_pitch(reach.class).tan(),
            top_half: if top.is_finite() && top > 0.0 {
                top
            } else {
                reach.channel.bed_m / 2.0
            },
            lakes,
        };
        lay_chain(
            base,
            reach,
            levels,
            &ctx,
            stones.keep,
            spans,
            total,
            continues,
            shut,
            out,
            sheet,
        );
    }
}

/// How far the water at an open end may stand over the ground just past it, in metres, before the end is sunk.
const END_OVER_M: f64 = 0.05;

/// The same before a piece that cannot be sunk is left out.
const END_LEFT_OUT_M: f64 = 0.3;

/// How far the end of a streambed and of a river's sheet are sunk at most, in metres.
const BED_SINK_M: f64 = 2.0;
const RIVER_SINK_M: f64 = 2.2;

/// How much a piece may be tilted for that, in degrees.
const SINK_DEG: f64 = 25.0;

/// How much steeper than any other streambed the last one before a wall may lie, in degrees.
const BED_SINK_STEEPER_DEG: f64 = 10.0;

/// How many pieces are left out at an end at most.
const LEFT_OUT_AT_END: usize = 4;

/// How far past the end of a piece the ground is read, in metres.
const PAST_END_M: f64 = 0.25;

/// Brings the open ends of the water of a reach into the ground: where the water stops with nothing beyond its last piece, that
/// piece is tilted about its inner end until its outer one lies under the ground, and a streambed that would have to be tilted
/// too far is left out. `water` is all the water of the map as laid so far: an end over other water falls into it.
pub(super) fn close_ends(base: &Heightmap, sheet: &mut Sheet, water: &Sheets<'_>) {
    let extent = f64::from(base.size.saturating_sub(1)) * f64::from(base.cell_m);
    for stretch in &mut sheet.stretches {
        for down in [false, true] {
            for _ in 0..LEFT_OUT_AT_END {
                let laid = &mut stretch.laid;
                let Some(piece) = (if down {
                    laid.last_mut()
                } else {
                    laid.first_mut()
                }) else {
                    break;
                };
                let river = piece.river;
                let sinks = piece.bed || river;
                let closed = !sinks || sink_end(base, piece, down, extent, water);
                // a river keeps its water
                if closed || river {
                    break;
                }
                if down {
                    laid.pop();
                } else {
                    laid.remove(0);
                }
            }
        }
    }
    sheet.stretches.retain(|stretch| !stretch.laid.is_empty());
}

/// How far under the surface of a lake the edge of a streambed has to lie not to be seen on it, in metres.
const LAKE_OVER_M: f64 = 0.05;

/// How far a streambed is pulled back from a lake at most, and in which steps, in metres.
const BACK_M: f64 = 8.0;
const BACK_STEP_M: f64 = 0.5;

/// The steps it is tilted down in, as rise over run.
const DIP_STEP: f64 = 0.03;

/// The shares of its size it is tried at.
const SMALLER: [f64; 3] = [1.0, 0.85, 0.7];

/// How much of its edges may stay on a lake, in metres, and how much of the piece over its bed, in square metres: where a stream
/// runs down into a lake, a strip of it shows in the lake before it dips into the bed.
const ON_LAKE_MAX_M: f64 = 0.3;
const OVER_LAKE_MAX_M2: f64 = 4.0;

/// How far from its middle the shore of the lake is looked for, in metres.
const SHORE_WITHIN_M: f64 = 20.0;

/// What too much on the lake costs, a metre of an edge on it, a square metre over it, a metre an edge stands over the ground beside it
/// (summed over the metres of the edge) and the same at the end that faces the lake, a metre between the end of the water and the
/// lake, a metre it is pulled back, and making it half as large.
const COST_BAD: f64 = 1000.0;
const COST_ON_LAKE: f64 = 20.0;
const COST_OVER_LAKE: f64 = 1.0;
const COST_OVER_GROUND: f64 = 6.0;
const COST_END_OVER_GROUND: f64 = 40.0;
const COST_DRY: f64 = 2.0;
const COST_BACK: f64 = 0.1;
const COST_SMALLER: f64 = 2.0;

/// Ends the streambeds of `sheet` before the `lakes` they meet: one that would lie on the seen water of a lake is
/// pulled back and tilted about its other end, until its edge lies in the ground of the shore or under the lake. Where
/// neither helps, it is left out if it is the first or the last one.
pub(super) fn end_at_lakes(base: &Heightmap, sheet: &mut Sheet, lakes: &Sheets<'_>) {
    for stretch in &mut sheet.stretches {
        let mut bad = vec![false; stretch.laid.len()];
        for (piece, bad) in stretch.laid.iter_mut().zip(&mut bad) {
            if !piece.bed || !on_lake(base, piece, lakes, true).too_much() {
                continue;
            }
            let mut best: Option<(f64, bool, Laid)> = None;
            for down in [false, true] {
                for (tried, cost) in before_a_lake(piece, down) {
                    let lies = on_lake(base, &tried, lakes, down);
                    let too_much = lies.too_much();
                    let cost = cost
                        + if too_much { COST_BAD } else { 0.0 }
                        + COST_ON_LAKE * lies.edge_m
                        + COST_OVER_LAKE * lies.over_m2
                        + COST_OVER_GROUND * lies.over_ground
                        + COST_END_OVER_GROUND * lies.end_over_ground
                        + COST_DRY * dry_before(base, &tried, down, lakes);
                    if best.as_ref().is_none_or(|(had, _, _)| cost < *had) {
                        best = Some((cost, too_much, tried));
                    }
                }
            }
            if let Some((_, too_much, tried)) = best {
                *piece = tried;
                *bad = too_much;
            }
        }
        let first = bad.iter().take_while(|bad| **bad).count();
        let last = bad.iter().rev().take_while(|bad| **bad).count();
        let kept = stretch.laid.len().saturating_sub(last);
        stretch.laid.truncate(kept);
        stretch.laid.drain(..first.min(kept));
    }
    sheet.stretches.retain(|stretch| !stretch.laid.is_empty());
}

/// `piece` pulled back from the lake at its lower end (`down`) or its upper one and tilted under it, in every step of both,
/// at every size it may have, with what that costs. Its other end stays where it is as it gets smaller.
fn before_a_lake(piece: &Laid, down: bool) -> impl Iterator<Item = (Laid, f64)> {
    let sign = if down { 1.0 } else { -1.0 };
    let steps = |step: f64, most: f64| {
        std::iter::successors(Some(0.0), move |v| Some(v + step)).take_while(move |v| *v <= most)
    };
    let limit = (streambeds::BED_MAX_PITCH_DEG + BED_SINK_STEEPER_DEG)
        .to_radians()
        .tan();
    let tan = piece.tan_pitch();
    steps(DIP_STEP, SINK_DEG.to_radians().tan())
        .filter(move |dip| (tan - sign * dip).abs() <= limit)
        .flat_map(move |dip| steps(BACK_STEP_M, BACK_M).map(move |back| (dip, back)))
        .flat_map(|(dip, back)| SMALLER.map(|size| (dip, back, size)))
        .filter(|(_, _, size)| *size >= 1.0 || piece.scale * size >= streambeds::BED_MIN_SCALE)
        .map(move |(dip, back, size)| {
            let mut tried = piece.clone();
            tried.resize(size);
            tried.slide -= sign * (back + (piece.plan - tried.plan) / 2.0);
            if dip > 0.0 {
                tried.tilt_about_the_other_end(tan - sign * dip, down);
            }
            (tried, COST_BACK * back + 2.0 * COST_SMALLER * (1.0 - size))
        })
}

/// How a streambed lies at a lake.
#[derive(Default)]
struct AtLake {
    /// The metres of its outline on the seen water of the lake.
    edge_m: f64,
    /// The square metres of it over the bed of the lake: the water of the game is so clear that a piece shows under it too.
    over_m2: f64,
    /// How far the rest of its outline stands over the ground, summed over its metres.
    over_ground: f64,
    /// The same of the end that faces the lake.
    end_over_ground: f64,
}

impl AtLake {
    fn too_much(&self) -> bool {
        self.edge_m > ON_LAKE_MAX_M || self.over_m2 > OVER_LAKE_MAX_M2
    }
}

/// How the streambed `piece` lies, its slab and the bent ends beyond it. The lake is at its lower end (`down`) or its upper one.
fn on_lake(base: &Heightmap, piece: &Laid, lakes: &Sheets<'_>, down: bool) -> AtLake {
    const PARTS: i32 = 12;
    let skirt = streambeds::SKIRT_M * piece.scale * piece.tan_pitch().atan().cos();
    let drop = streambeds::SKIRT_DROP_M * piece.scale;
    let flat = piece.plan.max(piece.chord.length_m()) / 2.0;
    // how far the piece lies over the lake, where that is seen, and over the ground
    let over = |along: f64, right: f64, low: f64| {
        let (at, height) = piece.place(along, right);
        let height = height - low;
        let ground = base.sample_game(at.0, at.1);
        match lakes.at(at) {
            Some((level, _)) if level > ground + SEEN_M => (Some(height - level), height - ground),
            _ => (None, height - ground),
        }
    };
    let mut out = AtLake::default();
    let shares = || (-PARTS..=PARTS).map(|k| f64::from(k) / f64::from(PARTS));
    let ends = [(flat + skirt, down), (-flat - skirt, !down)];
    for share in shares() {
        let sides = [piece.half_width, -piece.half_width];
        let edge = ends
            .map(|(along, facing)| {
                (
                    along,
                    share * piece.half_width,
                    drop,
                    piece.half_width,
                    facing,
                )
            })
            .into_iter()
            .chain(sides.map(|right| (share * flat, right, 0.0, flat, false)));
        for (along, right, low, half, facing) in edge {
            let step = half / f64::from(PARTS);
            match over(along, right, low) {
                (Some(lake), _) if lake > -LAKE_OVER_M => out.edge_m += step,
                (Some(_), _) => {}
                (None, ground) if facing => out.end_over_ground += ground.max(0.0) * step,
                (None, ground) => out.over_ground += (ground - END_OVER_M).max(0.0) * step,
            }
        }
        for along in shares() {
            let cell = flat * piece.half_width / f64::from(PARTS * PARTS);
            if matches!(over(along * flat, share * piece.half_width, 0.0), (Some(_), ground) if ground > SEEN_M)
            {
                out.over_m2 += cell;
            }
        }
    }
    out
}

/// How many metres of the line of `piece` from its middle to the water of a lake beyond its lower end (`down`) or its upper one
/// show no water. None where there is no lake.
fn dry_before(base: &Heightmap, piece: &Laid, down: bool, lakes: &Sheets<'_>) -> f64 {
    let sign = if down { 1.0 } else { -1.0 };
    let mut dry = 0.0;
    let mut out = 0.0;
    while out <= SHORE_WITHIN_M {
        let (at, height) = piece.place(sign * out, 0.0);
        let ground = base.sample_game(at.0, at.1);
        if lakes
            .at(at)
            .is_some_and(|(level, _)| level > ground + SEEN_M)
        {
            return dry;
        }
        if out > piece.plan / 2.0 || height < ground + SEEN_M {
            dry += BACK_STEP_M;
        }
        out += BACK_STEP_M;
    }
    0.0
}

/// How much further a streambed is leant sideways to hide a corner, as rise over run, and in how many steps to
/// either side.
const HIDE_LEAN_STEP: f64 = 0.03;
const HIDE_LEAN_STEPS: i32 = 6;

/// How far a side or a corner may stand over the ground after that, in metres: less than what is told as a corner that shows.
const HIDE_OVER_M: f64 = 0.02;

/// How much less of its corners and sides must show for a streambed to be moved for it, in metres summed over them.
const HIDE_MIN_M: f64 = 0.02;

/// Turns the streambeds of `sheet` whose corners show about their own length until the corners lie in the ground, or show
/// the least: the middle of the water stays as it is. `water` is all the water of the map, that of `sheet` from the place `first` of its
/// list on: what lies under other water is hidden already.
pub(super) fn hide_corners(base: &Heightmap, sheet: &mut Sheet, water: &Sheets<'_>, first: usize) {
    let extent = f64::from(base.size.saturating_sub(1)) * f64::from(base.cell_m);
    let laid = sheet
        .stretches
        .iter_mut()
        .flat_map(|stretch| &mut stretch.laid);
    for (own, piece) in (first..).zip(laid).filter(|(_, piece)| piece.bed) {
        let had = sides_over(base, piece, water, own, extent, 0.0);
        if had < HIDE_MIN_M {
            continue;
        }
        let mut best = (had - HIDE_MIN_M, None);
        for step in -HIDE_LEAN_STEPS..=HIDE_LEAN_STEPS {
            let lean = f64::from(step) * HIDE_LEAN_STEP;
            // of two that hide as much the one that leans less
            let shown = sides_over(base, piece, water, own, extent, lean) + 0.1 * lean.abs();
            if shown < best.0 {
                best = (shown, Some(lean));
            }
        }
        if let (_, Some(lean)) = best {
            piece.bank += lean;
            piece.below = bed_below(piece.scale, piece.tan_pitch(), piece.bank);
        }
    }
}

/// How far the sides and corners of `piece` stand over the ground and over other water, added up over five places of each
/// side, where it leans by `lean` more.
fn sides_over(
    base: &Heightmap,
    piece: &Laid,
    water: &Sheets<'_>,
    own: usize,
    extent: f64,
    lean: f64,
) -> f64 {
    let (dx, dy) = piece.chord.direction();
    let middle = piece.centre(0.0);
    let half_length = piece.plan.max(piece.chord.length_m()) / 2.0;
    let mut shown = 0.0;
    for share in [-1.0, -0.5, 0.0, 0.5, 1.0] {
        for right in [piece.half_width, -piece.half_width] {
            let along = share * half_length;
            let at = (
                middle.0 + dx * along + dy * right,
                middle.1 + dy * along - dx * right,
            );
            if !on_map(at, extent) {
                continue;
            }
            let side = piece.mid() + along * piece.tan_pitch() + right * (piece.bank + lean);
            let mut over = side - base.sample_game(at.0, at.1);
            if let Some(other) = water.other_than(at, own) {
                over = over.min(side - other);
            }
            if over.is_finite() {
                shown += (over - HIDE_OVER_M).max(0.0);
            }
        }
    }
    shown
}

/// The piece of a closing sheet that lies as `plate`, at `arc` metres along the reach.
fn closing_piece(plate: &fit::Plate, model: &LineModel, arc: f64) -> Laid {
    let half = plate.half.0;
    let at = |along: f64| plate.place(along, 0.0);
    Laid {
        model: model.model.clone(),
        bed: false,
        river: true,
        bank: plate.bank,
        below: origin_below(WaterClass::River),
        scale: 2.0 * plate.half.1 / model.width_m,
        chord: Chord {
            a: at(-half),
            b: at(half),
        },
        arc: (arc, arc),
        up: plate.surface - half * plate.slope,
        down: plate.surface + half * plate.slope,
        plan: 2.0 * half,
        rows: 1,
        row_step: 0.0,
        half_width: plate.half.1,
        short_rows: false,
        need: plate.half.1,
        aside: 0.0,
        slide: 0.0,
    }
}

/// The tangent of the steepest pitch of a river's sheet.
pub(super) fn river_tan() -> f64 {
    max_pitch(WaterClass::River).tan()
}

/// How much lower than the water that is told beside a road a sheet is kept there, in metres.
const HIGH_ROOM_M: f64 = 0.1;

/// How often what the fitting leaves open is closed with small sheets and fitted again.
const CLOSING_ROUNDS: usize = 3;

/// Fits the sheets of the rivers among `sheets` to each other ([`fit`]), beside the water that stays as it is: that of the
/// streams, and that of the `lakes`. What still hangs gets small sheets of `model`, the shortest river piece.
pub(super) fn fit_rivers(
    base: &Heightmap,
    sheets: &mut [Sheet],
    keep: &Keep<'_>,
    lakes: &[WaterSheet],
    model: &LineModel,
) {
    let mut pieces: Vec<(usize, &mut Laid)> = Vec::new();
    let mut closing: Vec<&mut Vec<Laid>> = Vec::new();
    for (index, sheet) in sheets.iter_mut().enumerate() {
        let laid = sheet.stretches.iter_mut().flat_map(|one| &mut one.laid);
        pieces.extend(laid.map(|piece| (index, piece)));
        closing.push(&mut sheet.closing);
    }
    let given: Vec<fit::Fitted> = pieces
        .iter()
        .map(|(_, piece)| piece.to_fit())
        .chain(lakes.iter().map(fit::Fitted::fixed))
        .collect();
    if given.iter().all(|sheet| sheet.sizes.is_none()) {
        return;
    }
    let (fitted, more) = fit_and_close(base, &given, keep, model);
    for (sheet, (own, down)) in more {
        if let Some((index, piece)) = pieces.get(own)
            && let Some(closing) = closing.get_mut(*index)
        {
            let arc = if down { piece.arc.1 } else { piece.arc.0 };
            closing.push(closing_piece(&sheet.plate, model, arc));
        }
    }
    for ((_, piece), (new, given)) in pieces.iter_mut().zip(fitted.iter().zip(&given)) {
        piece.fit_to(new, given);
    }
}

/// The end of a sheet: its place in a list, and whether it is the one the sheet's direction points to.
type EndOf = (usize, bool);

/// The sheets `given` as they are fitted, and the small sheets that close them, each with the end it is laid for.
fn fit_and_close(
    base: &Heightmap,
    given: &[fit::Fitted],
    keep: &Keep<'_>,
    model: &LineModel,
) -> (Vec<fit::Fitted>, Vec<(fit::Fitted, EndOf)>) {
    let count = given.len();
    let mut given = given.to_vec();
    let mut ends: Vec<EndOf> = Vec::new();
    let mut fitted = fit::fit(base, given.clone(), &beside_roads(base, &given, keep));
    for _ in 0..CLOSING_ROUNDS {
        let more = closing_sheets(base, &fitted, keep, model);
        if more.is_empty() {
            break;
        }
        let fresh = fitted.len();
        for (sheet, end) in more {
            // one that closes the end of a closing one belongs where that does
            let end = end
                .0
                .checked_sub(count)
                .map_or(Some(end), |closing| ends.get(closing).copied());
            if let Some(end) = end {
                ends.push(end);
                given.push(sheet.clone());
                fitted.push(sheet);
            }
        }
        fitted = fit::refit(
            base,
            &given,
            (fitted, fresh),
            &beside_roads(base, &given, keep),
        );
    }
    let closing = fitted.split_off(count);
    let closing = closing
        .into_iter()
        .zip(ends)
        .filter(|(sheet, _)| !sheet.gone);
    (fitted, closing.collect())
}

/// The small sheets that close what hangs at the ends of the sheets of the rivers among `all`, each with the place of the sheet
/// it closes in the list and whether it does so at the end that lies on.
fn closing_sheets(
    base: &Heightmap,
    all: &[fit::Fitted],
    keep: &Keep<'_>,
    model: &LineModel,
) -> Vec<(fit::Fitted, EndOf)> {
    let list: Vec<WaterSheet> = all.iter().map(fit::Fitted::water).collect();
    let water = Sheets::of(&list);
    let found: Vec<Vec<(fit::Fitted, EndOf)>> = all
        .par_iter()
        .enumerate()
        .filter(|(_, sheet)| sheet.sizes.is_some() && !sheet.gone)
        .map(|(own, sheet)| {
            let plate = &sheet.plate;
            let out = plate.half.0 + plate.half.1 + model.width_m;
            // a closing sheet may lean, so it stands higher at its edge than the piece does anywhere: every road beside counts
            let dry = std::cell::LazyCell::new(|| {
                keep.dry_places(base, std::iter::once(plate.middle), out, f64::INFINITY)
            });
            let size = (model.length_m, model.width_m);
            corner_sheets::End::all_of(plate, own)
                .into_iter()
                .zip([true, false, true, true])
                .filter_map(|(end, down)| {
                    let found = corner_sheets::closing(base, &water, &dry, &end, size)?;
                    let scale = 2.0 * found.half.1 / model.width_m;
                    let sizes = (RIVER_FIT_MIN_SCALE / scale, RIVER_MAX_SCALE / scale);
                    Some((fit::Fitted::closing(found, sizes), (own, down)))
                })
                .collect()
        })
        .collect();
    found.into_iter().flatten().collect()
}

/// Whether a sheet of `given`, by its place in the list, would lie on a road, a track or a lot, close beside one, or high over
/// one a cell away, as a plate. What a sheet was given as it may stay.
fn beside_roads<'a>(
    base: &'a Heightmap,
    given: &'a [fit::Fitted],
    keep: &'a Keep<'_>,
) -> impl Fn(usize, &fit::Plate) -> bool + 'a {
    // how far from its edges a sheet counts, and how much is added to its height there: the last is what a build tells as
    // water above a road, with a little room
    let rooms = [
        (0.0, 0.0),
        (streambeds::ROAD_BESIDE_M, streambeds::ROAD_UNDER_M),
        (
            f64::from(base.cell_m),
            HIGH_ROOM_M - crate::water::beside::HIGH_MIN_M,
        ),
    ];
    let on_road = |dry: &RTree<DryPlace>, plate: &fit::Plate, (beside, under): (f64, f64)| {
        on_a_road(
            dry,
            (plate.middle, plate.dir),
            (plate.half.0 + beside, plate.half.1 + beside),
            (plate.surface + under, plate.slope, plate.bank),
        )
    };
    let roads: Vec<std::cell::OnceCell<(RTree<DryPlace>, [bool; 3])>> =
        given.iter().map(|_| std::cell::OnceCell::new()).collect();
    move |index: usize, plate: &fit::Plate| -> bool {
        let Some((roads, given)) = roads.get(index).zip(given.get(index)) else {
            return true;
        };
        let (dry, had) = roads.get_or_init(|| {
            let given = &given.plate;
            let out =
                2.0 * given.half.0.hypot(given.half.1) + fit::MOVED_MAX_M + f64::from(base.cell_m);
            let dry = keep.dry_places(base, std::iter::once(given.middle), out, f64::INFINITY);
            let had = rooms.map(|room| on_road(&dry, given, room));
            (dry, had)
        });
        rooms
            .into_iter()
            .zip(had)
            .enumerate()
            .any(|(k, (room, had))| (k == 0 || !had) && on_road(dry, plate, room))
    }
}

/// How far the water at the end of `piece` (its lower one with `down`) stands over the ground just past it, at the worst place
/// across; nothing where it falls into other water or lies at the edge of the map.
fn end_over(
    base: &Heightmap,
    piece: &Laid,
    down: bool,
    extent: f64,
    water: &Sheets<'_>,
) -> Option<f64> {
    let sign = if down { 1.0 } else { -1.0 };
    let half_length = sign * piece.plan / 2.0;
    let surface = piece.mid() + half_length * piece.tan_pitch();
    let (dx, dy) = piece.chord.direction();
    let centre = piece.centre(0.0);
    let past = half_length + sign * PAST_END_M;
    let mut worst: Option<f64> = None;
    let mut across = -piece.half_width;
    while across <= piece.half_width + 1e-9 {
        let at = (
            centre.0 + dx * past - dy * across,
            centre.1 + dy * past + dx * across,
        );
        if !on_map(at, extent) || water.at(at).is_some() {
            return None;
        }
        let over = surface - across * piece.bank - base.sample_game(at.0, at.1);
        if over.is_finite() {
            worst = Some(worst.map_or(over, |have| have.max(over)));
        }
        across += super::ACROSS_STEP_M;
    }
    worst
}

/// Tilts `piece` so that its end lies in the ground, if it stands over it. Whether the end is as good as in the ground now.
fn sink_end(
    base: &Heightmap,
    piece: &mut Laid,
    down: bool,
    extent: f64,
    water: &Sheets<'_>,
) -> bool {
    let Some(over) = end_over(base, piece, down, extent, water) else {
        return true;
    };
    if over <= END_OVER_M {
        return true;
    }
    let before = piece.clone();
    let most = if piece.river {
        RIVER_SINK_M
    } else {
        BED_SINK_M
    };
    let limit = if piece.bed {
        (streambeds::BED_MAX_PITCH_DEG + BED_SINK_STEEPER_DEG)
            .to_radians()
            .tan()
    } else {
        max_pitch(WaterClass::River).tan() + END_EXTRA_TAN
    };
    let sign = if down { 1.0 } else { -1.0 };
    let tan = before.tan_pitch();
    let mut sunk = over + END_OVER_M;
    // the end comes nearer as the piece is tilted, so the ground there is read again
    for _ in 0..3 {
        let turned = (tan - sign * sunk / before.plan.max(1e-6)).clamp(-limit, limit);
        if sunk > most || (turned.atan() - tan.atan()).abs() > SINK_DEG.to_radians() {
            break;
        }
        *piece = before.clone();
        piece.tilt_about_the_other_end(turned, down);
        match end_over(base, piece, down, extent, water) {
            Some(left) if left > END_OVER_M => sunk += left + END_OVER_M,
            _ => return true,
        }
    }
    let left = end_over(base, piece, down, extent, water).unwrap_or(0.0);
    if left > END_LEFT_OUT_M && piece.river {
        // no better than it was: a river keeps its water
        *piece = before;
    }
    left <= END_LEFT_OUT_M
}

/// Lays the objects of the pieces of one reach once their ends are closed, with the stones along its bed, and notes what they
/// found.
pub(super) fn finish_reach(
    base: &Heightmap,
    reach: &Reach,
    stones: &Stones<'_>,
    spans: &[ReachSpan],
    shut: [bool; 2],
    out: &mut Surfaces,
    sheet: &mut Sheet,
) {
    let total = line_length(&reach.points);
    if !(total.is_finite() && total > 0.0) {
        return;
    }
    let mut slot = 0_u32;
    let mut stretches = std::mem::take(&mut sheet.stretches).into_iter().peekable();
    while let Some(Stretch { mut laid, run }) = stretches.next() {
        sheet.joints(&laid);
        while let Some(mut more) = stretches.next_if(|next| next.run == run) {
            sheet.joints(&more.laid);
            laid.append(&mut more.laid);
        }
        leaks_of(base, &laid, &mut sheet.leak);
        faces_of(base, reach, spans, shut, run, &laid, &mut sheet.leak);
        beds_on_their_ground(&mut laid, reach, total, stones.beside.bed);
        slot = lay_objects(reach, &laid, slot, out);
        sheet.pieces.append(&mut laid);
    }
    let mut closing = std::mem::take(&mut sheet.closing);
    lay_objects(reach, &closing, slot, out);
    // before the others: the last piece is the one that meets the mouth
    closing.append(&mut sheet.pieces);
    sheet.pieces = closing;
    // the stones along a stream's and a creek's bed
    if reach.class != WaterClass::River {
        let beds: Vec<(f64, f64)> = sheet
            .pieces
            .iter()
            .filter(|piece| piece.bed)
            .map(|piece| piece.arc)
            .collect();
        stones.lay(reach, spans, &sheet.steep, &beds, total, out);
    }
}

/// The height of the water a reach flows into, at its mouth.
fn mouth_level(levels: &Levels, reach: &Reach) -> Option<f64> {
    match reach.downstream.as_ref()? {
        NodeRef::Lake(id) => levels.lake_level.get(id).copied(),
        NodeRef::Reach(id, share) => {
            let knots = levels.reach_surface.get(id)?;
            profile_at(knots, share * knots.last()?.0)
        }
    }
}

/// Whether the water of a reach stops or starts on its open bed at `at`, the end of a run where it does not go on
/// (`goes_on`), and not under a road.
fn opens(spans: &[ReachSpan], shut: [bool; 2], total: f64, at: f64, goes_on: bool) -> bool {
    let cut = spans.iter().any(|s| {
        s.kind == SpanKind::LeftOut && ((s.from_m - at).abs() < 1e-6 || (s.to_m - at).abs() < 1e-6)
    });
    !(goes_on || cut || (shut[0] && at <= 0.5) || (shut[1] && at >= total - 0.5))
}

/// What is told of `reach` where `length` metres of water in one run are more than [`NODES_MAX`] nodes can follow.
fn too_long_for_nodes(reach: &Reach, length: f64) -> Option<String> {
    let most = NODE_STEP_M * f64::from(u32::try_from(NODES_MAX - 1).unwrap_or(u32::MAX));
    (length > most).then(|| {
        format!(
            "the reach {} is longer than {most:.0} m between two ends of its water: its pieces are chained over nodes further \
             than {NODE_STEP_M:.0} m apart, so gaps may be left",
            reach.id,
        )
    })
}

/// The chain of every run of a reach, and where a river is wider than its pieces.
#[expect(
    clippy::too_many_arguments,
    reason = "one input per source: the ground, the reach, the levels, the context, the leave-outs and the output"
)]
fn lay_chain(
    base: &Heightmap,
    reach: &Reach,
    levels: &Levels,
    ctx: &Ctx<'_>,
    keep: &Keep<'_>,
    spans: &[ReachSpan],
    total: f64,
    continues: [bool; 2],
    shut: [bool; 2],
    out: &mut Surfaces,
    sheet: &mut Sheet,
) {
    let mut too_long = false;
    // the longest run of a river that its rows cannot cover, and the worst place of it
    let mut short_run = 0.0_f64;
    let mut short_worst: Option<(f64, f64, Pt)> = None;
    let mut short_report: Option<(f64, f64, Pt)> = None;
    let rows_cover = |piece: &Laid| 2.0 * piece.half_width;
    for ((from, to), ends) in runs_of(reach, levels, spans, total, continues) {
        let Some(mut run) = build_run(base, reach, levels, ctx, keep, (from, to), ends) else {
            continue;
        };
        run.fords = streambeds::fords(spans);
        if !too_long && let Some(told) = too_long_for_nodes(reach, to - from) {
            too_long = true;
            out.warnings.push(told);
        }
        // no piece off the map
        let extent = f64::from(base.size.saturating_sub(1)) * f64::from(base.cell_m);
        let first_of_run = sheet.stretches.len();
        // where the water has come to, for the stretches it leaves out
        let mut wet_to = from;
        let mut first = true;
        for path in chain(&run, ctx) {
            let mut stretch = laid_of(&run, ctx, &path);
            let (Some(start), Some(end)) = (stretch.first(), stretch.last()) else {
                continue;
            };
            let (start, end) = (start.arc.0, end.arc.1);
            if start > wet_to + 1e-6 {
                sheet.dry_stretch(&run, wet_to, start);
            }
            wet_to = end;
            // the river's water is too deep to be brought under its bed
            let mut buried = [false; 2];
            if ctx.class != WaterClass::River {
                let open_start =
                    !first || start > from + 1e-6 || opens(spans, shut, total, from, ends[0]);
                if open_start && let Some(piece) = stretch.first_mut().filter(|piece| !piece.bed) {
                    bury_end(base, piece, false, ctx.limit_tan);
                    buried[0] = true;
                }
                // what it flows into may stand lower than its end
                let falls = ends[1]
                    && mouth_level(levels, reach)
                        .is_some_and(|level| run.prof_at(to) - level > STEP_JOINT_M);
                let open_end = end < to - 1e-6 || falls || opens(spans, shut, total, to, ends[1]);
                if open_end && let Some(piece) = stretch.last_mut().filter(|piece| !piece.bed) {
                    bury_end(base, piece, true, ctx.limit_tan);
                    buried[1] = true;
                }
            }
            settle(&run, &mut stretch, buried);
            first = false;
            stretch.retain(|piece| on_map(piece.centre(0.0), extent));
            sheet.stretches.push(Stretch {
                laid: stretch,
                run: (from, to),
            });
        }
        if to > wet_to + 1e-6 {
            sheet.dry_stretch(&run, wet_to, to);
        }
        let of_run = sheet.stretches.get(first_of_run..).unwrap_or(&[]);
        for piece in of_run.iter().flat_map(|stretch| &stretch.laid) {
            // the metres of the piece whose own trough its rows cannot cover: a pool of 10 m inside a longer piece is 10 m
            let wide_m = run
                .nodes
                .iter()
                .filter(|node| node.arc >= piece.arc.0 && node.arc <= piece.arc.1)
                .filter(|node| 2.0 * node.need.unwrap_or(ctx.top_half) > rows_cover(piece))
                .count();
            if piece.short_rows && wide_m > 0 {
                let deficit = 2.0 * piece.need - rows_cover(piece);
                short_run += f64::from(u32::try_from(wide_m).unwrap_or(u32::MAX)) * run.step;
                if short_worst.is_none_or(|(have, _, _)| deficit > have) {
                    short_worst = Some((deficit, piece.need, piece.centre(0.0)));
                }
                if short_run >= RIVER_WIDER_MIN_RUN_M
                    && short_report.is_none_or(|(have, _, _)| deficit > have)
                {
                    short_report = short_worst;
                }
            } else {
                short_run = 0.0;
                short_worst = None;
            }
        }
        short_run = 0.0;
        short_worst = None;
    }
    if reach.class == WaterClass::River
        && let Some((deficit, need, at)) = short_report
    {
        out.findings.push(Violation {
            rule: Rule::RiverWiderThanPieces,
            at,
            message: format!(
                "the water of {} reaches {need:.1} m to one side of its centre line over a run of {RIVER_WIDER_MIN_RUN_M:.0} m or \
                 more, wider than the {ROWS_MAX} rows of water pieces can cover: {deficit:.1} m of it is left without a piece",
                reach.id
            ),
        });
    }
}

/// Gives every streambed of `laid` the model of the ground it lies on, one ground for each block of the reach.
fn beds_on_their_ground(
    laid: &mut [Laid],
    reach: &Reach,
    total: f64,
    ground: &(dyn Fn(Pt) -> BedGround + Sync),
) {
    for piece in laid.iter_mut().filter(|piece| piece.bed) {
        let block = (piece.arc.0 / streambeds::GROUND_BLOCK_M).floor();
        piece.model =
            streambeds::on_ground(&piece.model, block_ground(reach, block, total, ground));
    }
}

/// The one finding of the water of `reach` that shows over the ground: at its edges, at an end at a culvert, or both.
fn leak_finding(reach: &Reach, leak: &Leak, open: &[Face]) -> Option<Violation> {
    // the water that floats over the ground at the edges of its pieces (ruling 13)
    let metres = f64::from(u32::try_from(leak.bins.len()).unwrap_or(u32::MAX));
    let edge = leak
        .worst
        .filter(|_| metres >= REACH_LEAK_MIN_RUN_M)
        .map(|(over, at)| {
            (
                at,
                format!(
                    "the water of {} stands up to {over:.2} m over the ground at the edge of its pieces along {metres:.0} m of \
                     its length: the trough does not close within the pieces' width there, so the edge of the water sheet lies \
                     on the bank",
                    reach.id
                ),
            )
        });
    let worst = open.iter().max_by(|a, b| a.over.total_cmp(&b.over));
    let face = worst.map(|&Face { over, at, .. }| {
        let ends = match open.len() {
            1 => "1 end of the reach is open".to_owned(),
            n => format!("{n} ends of the reach are open"),
        };
        (
            at,
            format!(
                "the water of {} ends in the air at a culvert or where it is left out: its end stands {over:.2} m over the ground at ({:.0}, {:.0}), \
                 which lies below the water there ({ends})",
                reach.id, at.0, at.1
            ),
        )
    });
    let (at, message) = match (face, edge) {
        (Some((at, face)), Some((_, edge))) => (at, format!("{face}; and {edge}")),
        (Some(one), None) | (None, Some(one)) => one,
        (None, None) => return None,
    };
    Some(Violation {
        rule: Rule::WaterLeak,
        at,
        message,
    })
}

/// The [`Rule::WaterStep`] finding of `reach`: how many `steps` its water has, at the highest.
pub(super) fn step_finding(reach: &Reach, steps: &[Step]) -> Option<Violation> {
    let worst = steps
        .iter()
        .max_by(|a, b| a.height_m.total_cmp(&b.height_m))?;
    let joints = match steps.len() {
        1 => "1 joint".to_owned(),
        n => format!("{n} joints"),
    };
    Some(Violation {
        rule: Rule::WaterStep,
        at: worst.at,
        message: format!(
            "the water of {} steps down more than {STEP_JOINT_M:.1} m at {joints} of its pieces, {:.2} m at the worst",
            reach.id, worst.height_m
        ),
    })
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

#[cfg(test)]
mod tests {
    use super::{STREAM_MAX_SCALE, STREAM_MIN_SCALE, WaterClass, rows_for, scale_for};

    #[test]
    fn a_trough_8_8_m_wide_gives_a_scale_of_0_63() {
        // Ruling 3, and the mapping the manual states: a trough reaching 4.1 m to each side of the reach's line is 8.8 m
        // of piece once the 0.3 m each side that hides in the bank is added, and a `stream_14` at the scale 0.63 is 8.8 m
        // wide — the narrowest a stream is laid at on the game's own map (rail-water-objects.md section 9).
        let scale = scale_for(4.1, 14.0, WaterClass::Stream);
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
        assert!(scale > scale_for(2.6, 14.0, WaterClass::Stream));
        assert!(
            (scale_for(80.0, 14.0, WaterClass::Stream) - STREAM_MAX_SCALE).abs() < f64::EPSILON
        );
        assert!((scale_for(0.0, 14.0, WaterClass::Stream) - STREAM_MIN_SCALE).abs() < 0.3);
    }

    #[test]
    fn a_scale_of_no_piece_is_the_class_floor_and_no_panic() {
        // A catalog figure of zero, or a trough that is not a number, gives the class's floor rather than a panic or a
        // scale of infinity (ruling 15).
        assert!((scale_for(4.1, 0.0, WaterClass::Stream) - STREAM_MIN_SCALE).abs() < f64::EPSILON);
        assert!((scale_for(f64::NAN, 14.0, WaterClass::River) - 0.5).abs() < f64::EPSILON);
        assert!(
            (scale_for(f64::INFINITY, 14.0, WaterClass::Stream) - STREAM_MIN_SCALE).abs()
                < f64::EPSILON
        );
    }

    #[test]
    fn a_wide_river_takes_rows_that_overlap_at_least_2_m() {
        // 24 m pieces: one row to 12 m a side, two to 23 m, three to 34 m; and four rows are the most.
        assert_eq!(rows_for(11.0, 24.0).0, 1);
        let (rows, step, short) = rows_for(20.0, 24.0);
        assert_eq!(rows, 2);
        assert!(step <= 22.0 + 1e-9 && !short, "{step} {short}");
        let (rows, _, short) = rows_for(33.0, 24.0);
        assert_eq!(rows, 3);
        assert!(!short);
        let (rows, _, short) = rows_for(80.0, 24.0);
        assert_eq!(rows, 4);
        assert!(short, "80 m a side is more than four rows cover");
    }
}
