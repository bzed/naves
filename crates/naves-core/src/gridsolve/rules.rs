// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The rows of the grid height solve: what a road asks of the terrain under it, as one quadratic program.
//!
//! Every rule is written on the terrain the game reads back, not on a height per road joint. The height of a map
//! point is the affine expression of the corridor unknowns that
//! [`Heightmap::game_weights`](crate::heightmap::Heightmap::game_weights) numbers, with every vertex the solve does
//! not move (a held one, or one outside the corridor) entering as a constant, so a rule holds exactly where a car
//! drives on it.
//!
//! **Task 1 of the plan measured that a road piece follows the terrain along its whole length** — it has no surface
//! of its own, `docs/formats/terrain-cell.md` — and not only at its ends. The grade rows are therefore taken every
//! half terrain cell along the road and not only between the joints of its pieces: a road crosses a crest inside a
//! piece, and the terrain bends there.
//!
//! Every rule that a site can make impossible has a **slack**: a non-negative unknown the row may use, at a cost
//! far above any earthwork, so that an impossible site comes back as a reported slack and never as a failure. The
//! rows of the banks keep the problem convex: whether the ground beside a road is a cutting or an embankment is
//! read from the **input** strips (the height of the nearest strip point against the base ground) and never from the
//! solution, so no limit of a row depends on an unknown and the problem stays a quadratic program with linear rows.

use std::collections::{BTreeMap, BTreeSet};

use crate::catalog::Family;
use crate::conform::{CUT_SLOPE, FILL_SLOPE, Grid};
use crate::heightmap::Heightmap;
use crate::limits;
use crate::profile::RoadStrip;
use crate::qp;
use crate::rail::{RAIL_CUT_SLOPE, RAIL_FILL_SLOPE};
use crate::rail::{RAIL_GRADE_CHANGE, RAIL_GRADE_CHANGE_RUN_M, RAIL_MAX_GRADE};
use crate::roadplace::PlacedNetwork;

use super::constants::{
    EQUAL_TOLERANCE_M, FLAT_TOLERANCE_M, MARGIN_MAX_M, RAIL_SLACK_COST, SLACK_COST, W_GRADE_AIM,
    W_GROUND, W_LEAN_AIM, W_SMOOTH,
};
use super::corridor::{Corridor, near_segment};
use super::{GridSolveError, HeldFootprint, Slack, SlackRule};

/// The lateral offsets of the samples across a road, as fractions of its half width: left edge, left quarter,
/// centre, right quarter, right edge.
const ACROSS: [f64; 5] = [-1.0, -0.5, 0.0, 0.5, 1.0];

/// The shortest arc length a step along a run may have before it is dropped, in metres.
const MIN_STEP_M: f64 = 0.1;

/// A height as an affine expression of the unknowns: `Σ terms + constant`.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Expr {
    /// The `(unknown, coefficient)` terms.
    terms: Vec<(usize, f64)>,
    /// What the vertices the solve does not move add up to.
    constant: f64,
}

impl Expr {
    /// An expression that is just `value`.
    pub(crate) fn constant(value: f64) -> Expr {
        Expr {
            terms: Vec::new(),
            constant: value,
        }
    }

    /// An expression that is the unknown `unknown`.
    pub(crate) fn unknown(unknown: usize) -> Expr {
        Expr {
            terms: vec![(unknown, 1.0)],
            constant: 0.0,
        }
    }

    /// `self + other`.
    pub(crate) fn add(&self, other: &Expr) -> Expr {
        let mut terms = self.terms.clone();
        terms.extend_from_slice(&other.terms);
        Expr {
            terms,
            constant: self.constant + other.constant,
        }
    }

    /// `self − other`.
    pub(crate) fn sub(&self, other: &Expr) -> Expr {
        let mut terms = self.terms.clone();
        terms.extend(other.terms.iter().map(|&(k, c)| (k, -c)));
        Expr {
            terms,
            constant: self.constant - other.constant,
        }
    }

    /// `factor · self`.
    pub(crate) fn scale(&self, factor: f64) -> Expr {
        Expr {
            terms: self.terms.iter().map(|&(k, c)| (k, factor * c)).collect(),
            constant: factor * self.constant,
        }
    }
}

/// Half the width of segment `k` of `strip`: a railway piece's own bed (its `width` in the network: 6 m, 10.5 m for two
/// tracks), the strip's `half_width` for a road.
pub(crate) fn half_width_of(net: &PlacedNetwork, strip: &RoadStrip, k: usize) -> f64 {
    strip
        .slots
        .get(k)
        .and_then(|slot| net.roads.get(*slot))
        .filter(|road| road.family.is_rail())
        .map_or(strip.half_width, |road| road.width / 2.0)
}

/// The heights a road asks about at one point of its line: the centre, and when it has a width the five points
/// across it.
#[derive(Debug, Clone)]
struct Sample {
    /// The point on the road's line, in map metres.
    at: (f64, f64),
    /// Half the road's width, in metres.
    half_width: f64,
    /// The surface of the road the sample lies on.
    family: Family,
    /// That road's index in [`PlacedNetwork::roads`].
    road: usize,
    /// How far along its strip the sample lies, in metres: what the ramp zones are measured against.
    along: f64,
    /// The height at [`Sample::at`].
    centre: Expr,
    /// The heights at [`ACROSS`] times the half width from the centre; empty when the road has no width.
    across: Vec<Expr>,
}

/// One segment of a strip between two joints, with its place along the strip.
#[derive(Debug, Clone)]
struct Seg {
    /// The first joint, in map metres.
    a: (f64, f64),
    /// The second joint, in map metres.
    b: (f64, f64),
    /// The height of the strip at the first joint.
    za: f64,
    /// The height of the strip at the second joint.
    zb: f64,
    /// Half the road's width here, in metres.
    half_width: f64,
    /// The surface of the road this segment belongs to.
    family: Family,
    /// That road's index in [`PlacedNetwork::roads`].
    road: usize,
    /// Whether the segment is a bridge deck: its ground is left to the bridge.
    bridge: bool,
    /// Whether the segment is a junction piece.
    junction: bool,
    /// How far along the strip the segment starts, in metres.
    s0: f64,
    /// How far along the strip the segment ends, in metres.
    s1: f64,
}

impl Seg {
    /// The length of the segment, in metres.
    fn len(&self) -> f64 {
        self.s1 - self.s0
    }

    /// The unit direction of travel along the segment.
    fn direction(&self) -> (f64, f64) {
        let len = self.len();
        ((self.b.0 - self.a.0) / len, (self.b.1 - self.a.1) / len)
    }

    /// The point of the segment `s` metres along the strip.
    fn point(&self, s: f64) -> (f64, f64) {
        let len = self.len();
        let t = ((s - self.s0) / len).clamp(0.0, 1.0);
        (
            self.a.0 + t * (self.b.0 - self.a.0),
            self.a.1 + t * (self.b.1 - self.a.1),
        )
    }
}

/// Where a road may bend more sharply than its family's vertical radius says: near a junction piece or the end of a
/// bridge deck, in the arc length of its strip ([`limits::RAMP_ZONE_M`]).
struct RampZones {
    /// The arc-length ranges of the strip's junction pieces.
    junction: Vec<(f64, f64)>,
    /// The arc lengths where the strip's bridge decks end.
    bridge_ends: Vec<f64>,
}

impl RampZones {
    /// Whether a sample `along` the strip is within a ramp zone.
    fn near(&self, along: f64) -> bool {
        let zone = limits::RAMP_ZONE_M;
        self.junction
            .iter()
            .any(|&(s0, s1)| along >= s0 - zone && along <= s1 + zone)
            || self
                .bridge_ends
                .iter()
                .any(|&end| (along - end).abs() <= zone)
    }
}

/// The quadratic program of the grid height solve under construction.
///
/// The corridor's unknowns are `0 … vertices.len() − 1`, in the corridor's order; every extra unknown (a slack, an
/// aim excess) is appended after them. The rows are added in a fixed order — strips in input order, samples in arc
/// order, bank pairs in sorted vertex order — so the same input always gives the same program.
pub(crate) struct Builder<'a> {
    /// The problem: the corridor's unknowns first, the slacks and the aim excesses after them.
    pub problem: qp::Problem,
    /// One record per slack unknown, in the order the rows made them.
    pub slacks: Vec<Slack>,
    /// The ground the solve started from.
    base: &'a Heightmap,
    /// Vertex index into [`Heightmap::h`] → unknown number.
    unknown_of: BTreeMap<usize, usize>,
    /// The ground height under each of the corridor's unknowns.
    ground: Vec<f64>,
    /// The vertices within a road's half width of one of its segments that is no bridge.
    footprint: BTreeSet<usize>,
    /// The number of unknowns the problem has so far.
    next: usize,
    /// The vertices of the beds of the railways ([`Builder::hold_rail_beds`]).
    rail_bed: BTreeSet<usize>,
    /// The steepest grade of a rail piece: the network's (`[rail] max_grade`) or [`RAIL_MAX_GRADE`].
    rail_grade: f64,
    /// The pieces of the network that are the path of an abandoned railway ([`PlacedNetwork::path_roads`]).
    paths: BTreeSet<usize>,
    /// The segments of every strip, as [`Builder::new`] made them: what the footprints and their heights are read from.
    segments: Vec<Vec<Seg>>,
    /// The ties of the water that snapped to no joint of the road and so make no row: the place, the road's stretch and
    /// the bank top the road was to be held at. The solve only reports them ([`Builder::dropped_water`]).
    dropped_water: Vec<DroppedTie>,
}

/// A tie of the water that holds no row because no joint of the road lies within the snap radius of it.
#[derive(Debug, Clone, PartialEq)]
pub struct DroppedTie {
    /// Where the road crosses or runs beside the water, in map metres.
    pub at: (f64, f64),
    /// The stretch of the road.
    pub stretch: String,
    /// The bank top of the water there, in metres.
    pub bank_top: f64,
}

impl<'a> Builder<'a> {
    /// The problem of `corridor` on `base`, with every rule that `net`'s `strips` ask for.
    ///
    /// # Errors
    ///
    /// [`GridSolveError::Invalid`] when a strip names a road that `net` does not have, or a joint whose height is no
    /// number.
    pub(crate) fn new(
        base: &'a Heightmap,
        net: &PlacedNetwork,
        strips: &[RoadStrip],
        corridor: &Corridor,
    ) -> Result<Builder<'a>, GridSolveError> {
        let ground: Vec<f64> = corridor
            .vertices
            .iter()
            // the corridor checked every one of these heights
            .map(|&vertex| f64::from(base.h.get(vertex).copied().unwrap_or(f32::NAN)))
            .collect();
        let mut builder = Builder {
            problem: qp::Problem::new(corridor.vertices.len()),
            slacks: Vec::new(),
            base,
            unknown_of: corridor.unknown_of.clone(),
            ground,
            footprint: BTreeSet::new(),
            next: corridor.vertices.len(),
            rail_bed: BTreeSet::new(),
            rail_grade: net.rail_max_grade.unwrap_or(RAIL_MAX_GRADE),
            paths: net.path_roads.clone(),
            segments: Vec::new(),
            dropped_water: Vec::new(),
        };
        let segments = builder.add_strips(net, strips)?;
        let footprint = builder.footprints(&segments);
        builder.add_banks(&segments, corridor, &footprint);
        builder.rail_bed = builder.rail_bed_vertices(&segments, corridor);
        builder.footprint = footprint;
        builder.add_edges(corridor);
        builder.add_ground_cost();
        builder.segments = segments;
        Ok(builder)
    }

    /// The vertices within a road's half width of one of its segments that is no bridge, sorted.
    pub(crate) fn footprint(&self) -> &BTreeSet<usize> {
        &self.footprint
    }

    /// The vertices of the footprint that `water` flags (one flag per vertex), with the height the nearest segment of a road
    /// or of a railway wants there, sorted by vertex and then roads before railways. A bridge deck has no footprint.
    pub(crate) fn held_footprint(&self, water: &[bool]) -> Vec<HeldFootprint> {
        let cell = self.cell();
        // per vertex and kind: the distance to the nearest segment and its height there
        let mut nearest: BTreeMap<(usize, bool), (f64, f64)> = BTreeMap::new();
        for seg in self.segments.iter().flatten() {
            if seg.bridge {
                continue;
            }
            let rail = seg.family.is_rail() && !self.paths.contains(&seg.road);
            near_segment(
                self.base,
                cell,
                seg.a,
                seg.b,
                seg.half_width,
                &mut |vertex, distance, along| {
                    if !water.get(vertex).copied().unwrap_or(false) {
                        return;
                    }
                    let height = seg.za + along * (seg.zb - seg.za);
                    let entry = nearest.entry((vertex, rail)).or_insert((distance, height));
                    if distance < entry.0 {
                        *entry = (distance, height);
                    }
                },
            );
        }
        nearest
            .into_iter()
            .map(|((vertex, rail), (_, height))| HeldFootprint {
                vertex,
                height,
                rail,
            })
            .collect()
    }

    /// The ties of the water that made no row for want of a joint ([`DroppedTie`]), in the order of the ties.
    pub(crate) fn dropped_water(&self) -> &[DroppedTie] {
        &self.dropped_water
    }

    /// The map position of the vertex `vertex` of the grid, `None` if the grid has no usable size.
    pub(crate) fn position(&self, vertex: usize) -> Option<(f64, f64)> {
        let size = usize::try_from(self.base.size).ok()?;
        if size == 0 {
            return None;
        }
        Some(position_at(vertex % size, vertex / size, self.cell()))
    }

    /// The rows of the ties of `ties`: the terrain under the nearest points of the two stretches of a tie is at one height,
    /// within [`FLAT_TOLERANCE_M`] and a slack that costs [`SLACK_COST`] per metre.
    pub(crate) fn add_ties(
        &mut self,
        net: &PlacedNetwork,
        strips: &[RoadStrip],
        ties: &[crate::profile::LevelTie],
    ) {
        // the point of the stretch `id` nearest to `at`
        let nearest = |id: &str, at: (f64, f64)| -> Option<(f64, f64)> {
            let mut best: Option<(f64, (f64, f64))> = None;
            for strip in strips {
                for (k, pair) in strip.joints.windows(2).enumerate() {
                    let on_stretch = strip
                        .slots
                        .get(k)
                        .and_then(|slot| net.roads.get(*slot))
                        .is_some_and(|road| road.slot.stretch == id);
                    let [a, b] = pair else { continue };
                    if !on_stretch {
                        continue;
                    }
                    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
                    let length2 = dx * dx + dy * dy;
                    let t = if length2 > 0.0 {
                        (((at.0 - a.0) * dx + (at.1 - a.1) * dy) / length2).clamp(0.0, 1.0)
                    } else {
                        0.0
                    };
                    let foot = (a.0 + t * dx, a.1 + t * dy);
                    let d = distance(foot, at);
                    if best.is_none_or(|(least, _)| d < least) {
                        best = Some((d, foot));
                    }
                }
            }
            best.map(|(_, foot)| foot)
        };
        for tie in ties {
            let (Some(road), Some(rail)) = (nearest(&tie.road, tie.at), nearest(&tie.rail, tie.at))
            else {
                continue;
            };
            let gap = self
                .sample(road.0, road.1)
                .sub(&self.sample(rail.0, rail.1));
            let slack = self.new_slack(SlackRule::BranchTie, tie.at, None, SLACK_COST);
            self.bound(&gap, FLAT_TOLERANCE_M, slack, 1.0);
        }
    }

    /// The rows of the bank ties of `banks` (spec 6.2): the terrain under the two ends of a tie differs by no more than
    /// the slope between them takes, `−below_m ≤ z_a − z_b ≤ above_m`, with two slacks (an upper and a lower, as the
    /// joint solve has) that cost [`SLACK_COST`] as the level ties' does.
    ///
    /// **A railway's height is never pulled toward a road** (the maintainer's decision): the ties are road-sided
    /// ([`crate::corridor::road_sided`]) with the rail's height a constant, and an end of a tie snaps to a joint of a
    /// road strip only, never to a railway's, so that no tie has the terrain under a rail for an unknown. An end snaps
    /// to the nearest joint of its stretch within [`crate::corridor::TIE_SNAP_M`], as the joint solve does, and a tie
    /// with an end that has none is dropped. The bed of a railway is held at the rail's solved height too
    /// ([`Builder::hold_rail_beds`]). A tie of the water ([`crate::corridor::BankTie::water`]) is reported as
    /// [`SlackRule::WaterTie`], the water's own finding.
    pub(crate) fn add_bank_ties(
        &mut self,
        net: &PlacedNetwork,
        strips: &[RoadStrip],
        banks: &[crate::corridor::BankTie],
    ) {
        // the joints of the road strips by stretch id, built once
        let mut joints: BTreeMap<String, Vec<(f64, f64)>> = BTreeMap::new();
        for strip in strips {
            for (k, joint) in strip.joints.iter().enumerate() {
                let roads = [k.checked_sub(1), Some(k)]
                    .into_iter()
                    .flatten()
                    .filter_map(|leg| strip.slots.get(leg))
                    .filter_map(|slot| net.roads.get(*slot))
                    .filter(|road| !road.family.is_rail());
                for road in roads {
                    for id in road.slot.stretch.split('|') {
                        let list = joints.entry(id.to_owned()).or_default();
                        if list.last() != Some(&(joint.0, joint.1)) {
                            list.push((joint.0, joint.1));
                        }
                    }
                }
            }
        }
        let near = |id: &str, at: (f64, f64)| {
            let candidates = joints.get(id).into_iter().flatten().map(|p| (*p, ()));
            crate::corridor::snap_to(at, candidates).map(|(point, ())| point)
        };
        // the soft ties (the band of a road beside water) are the joint solve's: the grid solve snaps a tie to a joint and
        // weighs its ground more than such a tie, so it would neither hold them nor tell them in one place a stretch
        for tie in banks.iter().filter(|tie| !tie.soft) {
            let Some(at_a) = near(&tie.a, tie.at_a) else {
                // a water tie that snaps to no joint still says something, as in the joint solve: the road at its own place
                // may lie under the bank top (water plan Task 5, ruling I2)
                if tie.water
                    && let crate::corridor::TieEnd::Fixed(bank_top) = &tie.b
                {
                    self.dropped_water.push(DroppedTie {
                        at: tie.at_a,
                        stretch: tie.a.clone(),
                        bank_top: *bank_top,
                    });
                }
                continue;
            };
            let a = self.sample(at_a.0, at_a.1);
            let b = match &tie.b {
                crate::corridor::TieEnd::Member(id) => match near(id, tie.at_b) {
                    Some(at) => self.sample(at.0, at.1),
                    None => continue,
                },
                crate::corridor::TieEnd::Fixed(height) => Expr::constant(*height),
            };
            let difference = a.sub(&b);
            // a road the solve does not move (held cells) keeps its height: a tie it already keeps makes no row, and one it
            // does not is a slack the rows below cannot avoid, which is the finding
            let kept = difference.constant <= tie.above_m && difference.constant >= -tie.below_m;
            if difference.terms.is_empty() && kept {
                continue;
            }
            // a tie of the water is the water's finding: it is reported as `road_in_water` and never as a conflict
            // of the corridor's (review finding N3)
            let rule = if tie.water {
                SlackRule::WaterTie
            } else {
                SlackRule::BankTie
            };
            let above = self.new_slack(rule, tie.at_a, None, SLACK_COST);
            self.bound_upper(&difference, tie.above_m, above, 1.0);
            let below = self.new_slack(rule, tie.at_a, None, SLACK_COST);
            self.bound_lower(&difference, -tie.below_m, below, 1.0);
        }
    }

    /// The vertices of the bed of every railway: within the rail's half width of a segment that is no bridge deck and no
    /// abandoned line's path, unknowns of the solve but for the ones the corridor holds to the ground at its edge.
    fn rail_bed_vertices(&self, segments: &[Vec<Seg>], corridor: &Corridor) -> BTreeSet<usize> {
        let cell = self.cell();
        let edge: BTreeSet<usize> = corridor.edge.iter().copied().collect();
        let mut bed = BTreeSet::new();
        for seg in segments.iter().flatten() {
            if seg.bridge || !seg.family.is_rail() || self.paths.contains(&seg.road) {
                continue;
            }
            near_segment(
                self.base,
                cell,
                seg.a,
                seg.b,
                seg.half_width,
                &mut |vertex, _, _| {
                    if self
                        .unknown_of
                        .get(&vertex)
                        .is_some_and(|unknown| !edge.contains(unknown))
                    {
                        bed.insert(vertex);
                    }
                },
            );
        }
        bed
    }

    /// Adds `extra`, the corners of the cells a railway's bed crosses that the water holds one of (see
    /// [`corridor::rail_footprint`]), to the vertices of the railways' beds, unknowns of the solve but for the ones the
    /// corridor holds to the ground at its edge.
    pub(crate) fn widen_rail_beds(&mut self, extra: &BTreeSet<usize>, corridor: &Corridor) {
        let edge: BTreeSet<usize> = corridor.edge.iter().copied().collect();
        for &vertex in extra {
            if self
                .unknown_of
                .get(&vertex)
                .is_some_and(|unknown| !edge.contains(unknown))
            {
                self.rail_bed.insert(vertex);
            }
        }
    }

    /// The rows that hold the bed of every railway at the height the rails alone were solved to (`solved`, the terrain of
    /// a solve of the railways with no road): a railway's height is never pulled toward a road (the maintainer's
    /// decision). Without them the banks of a road beside the track and the track's own rows moved the terrain under the
    /// track by metres toward the road. Each vertex of the bed is an equality row.
    pub(crate) fn hold_rail_beds(&mut self, solved: &Heightmap) {
        for &vertex in &self.rail_bed {
            let (Some(&unknown), Some(&height)) =
                (self.unknown_of.get(&vertex), solved.h.get(vertex))
            else {
                continue;
            };
            let height = f64::from(height);
            if !height.is_finite() {
                continue;
            }
            self.problem.rows.push(qp::Row {
                terms: vec![(unknown, 1.0)],
                lo: height,
                hi: height,
            });
        }
    }

    /// The terrain cell, in metres.
    pub(crate) fn cell(&self) -> f64 {
        f64::from(self.base.cell_m)
    }

    /// The vertex grid of the terrain, as [`crate::conform`] walks it, `None` if it has no usable size.
    pub(crate) fn grid(&self) -> Option<Grid> {
        let size = usize::try_from(self.base.size).ok()?;
        (size > 0).then(|| Grid::new(size, self.cell()))
    }

    /// The height at the map point (`x`, `y`) as an expression of the unknowns.
    pub(crate) fn sample(&self, x: f64, y: f64) -> Expr {
        let mut terms = Vec::new();
        let mut constant = 0.0;
        for (vertex, weight) in self.base.game_weights(x, y) {
            match self.unknown_of.get(&vertex) {
                Some(&unknown) => terms.push((unknown, weight)),
                // a held vertex, or one outside the corridor: the solve does not move it
                None => {
                    constant += weight * f64::from(self.base.h.get(vertex).copied().unwrap_or(0.0));
                }
            }
        }
        Expr { terms, constant }
    }

    /// The height of one grid vertex as an expression of the unknowns.
    pub(crate) fn vertex(&self, vertex: usize) -> Expr {
        match self.unknown_of.get(&vertex) {
            Some(&unknown) => Expr {
                terms: vec![(unknown, 1.0)],
                constant: 0.0,
            },
            None => Expr::constant(f64::from(self.base.h.get(vertex).copied().unwrap_or(0.0))),
        }
    }

    /// A new slack unknown: non-negative, costing `cost` per unit, and recorded as `rule` at `at`.
    pub(crate) fn new_slack(
        &mut self,
        rule: SlackRule,
        at: (f64, f64),
        road: Option<usize>,
        cost: f64,
    ) -> usize {
        let unknown = self.next;
        self.next = self.next.saturating_add(1);
        self.problem.unknowns = self.next;
        self.non_negative(unknown);
        self.problem.add_linear(cost, unknown);
        self.slacks.push(Slack {
            unknown,
            rule,
            at,
            road,
        });
        unknown
    }

    /// A new free unknown: signed, with no row and no cost of its own (a deck's height, a plane's tilt).
    pub(crate) fn new_free(&mut self) -> usize {
        let unknown = self.next;
        self.next = self.next.saturating_add(1);
        self.problem.unknowns = self.next;
        unknown
    }

    /// A new non-negative unknown that is no slack: a grade-aim excess, costing `weight` per square.
    fn new_excess(&mut self, weight: f64) -> usize {
        let unknown = self.next;
        self.next = self.next.saturating_add(1);
        self.problem.unknowns = self.next;
        self.non_negative(unknown);
        self.problem.add_square(weight, &[(unknown, 1.0)], 0.0);
        unknown
    }

    /// The row `unknown ≥ 0`.
    fn non_negative(&mut self, unknown: usize) {
        self.problem.rows.push(qp::Row {
            terms: vec![(unknown, 1.0)],
            lo: 0.0,
            hi: f64::INFINITY,
        });
    }

    /// The two rows `|expression| ≤ limit + rate · slack`.
    pub(crate) fn bound(&mut self, expression: &Expr, limit: f64, slack: usize, rate: f64) {
        self.bound_upper(expression, limit, slack, rate);
        self.bound_upper(&expression.scale(-1.0), limit, slack, rate);
    }

    /// The row `expression ≤ limit + rate · slack`.
    pub(crate) fn bound_upper(&mut self, expression: &Expr, limit: f64, slack: usize, rate: f64) {
        let mut terms = expression.terms.clone();
        terms.push((slack, -rate));
        self.problem.rows.push(qp::Row {
            terms,
            lo: f64::NEG_INFINITY,
            hi: limit - expression.constant,
        });
    }

    /// The row `expression ≥ limit − rate · slack`.
    pub(crate) fn bound_lower(&mut self, expression: &Expr, limit: f64, slack: usize, rate: f64) {
        let mut terms: Vec<(usize, f64)> = expression
            .terms
            .iter()
            .map(|&(unknown, coefficient)| (unknown, -coefficient))
            .collect();
        terms.push((slack, -rate));
        self.problem.rows.push(qp::Row {
            terms,
            lo: f64::NEG_INFINITY,
            hi: -limit + expression.constant,
        });
    }

    /// The rows of every strip: grade, grade break, lean and flat across, and the smoothness of the surface.
    ///
    /// The segments come back so that the bank rows can use them.
    fn add_strips(
        &mut self,
        net: &PlacedNetwork,
        strips: &[RoadStrip],
    ) -> Result<Vec<Vec<Seg>>, GridSolveError> {
        let mut all: Vec<Vec<Seg>> = Vec::new();
        for strip in strips {
            let segments = segments_of(net, strip)?;
            let ramp = RampZones {
                junction: segments
                    .iter()
                    .filter(|seg| seg.junction)
                    .map(|seg| (seg.s0, seg.s1))
                    .collect(),
                bridge_ends: segments
                    .iter()
                    .filter(|seg| seg.bridge)
                    .flat_map(|seg| [seg.s0, seg.s1])
                    .collect(),
            };
            for run in runs_of(&segments) {
                self.add_run(&segments, &run, &ramp);
            }
            all.push(segments);
        }
        Ok(all)
    }

    /// The rows of one run of non-bridge segments of a strip.
    fn add_run(&mut self, segments: &[Seg], run: &[usize], ramp: &RampZones) {
        let Some(first) = run.first().and_then(|&k| segments.get(k)) else {
            return;
        };
        let Some(last) = run.last().and_then(|&k| segments.get(k)) else {
            return;
        };
        let start = first.s0;
        let length = last.s1 - start;
        let samples: Vec<Sample> = stations(length, self.cell() / 2.0)
            .into_iter()
            .filter_map(|along| self.sample_at(segments, run, start + along))
            .collect();
        self.add_grade(&samples);
        self.add_grade_break(&samples, ramp);
        self.add_across(&samples);
    }

    /// The sample of `run` `s` metres along the strip.
    fn sample_at(&self, segments: &[Seg], run: &[usize], s: f64) -> Option<Sample> {
        let seg = run
            .iter()
            .filter_map(|&k| segments.get(k))
            .find(|seg| s >= seg.s0 - 1e-9 && s <= seg.s1 + 1e-9)
            .or_else(|| run.last().and_then(|&k| segments.get(k)))?;
        let half_width = seg.half_width;
        let at = seg.point(s);
        let direction = seg.direction();
        let normal = (-direction.1, direction.0);
        let across = if half_width > 0.0 {
            ACROSS
                .iter()
                .map(|offset| {
                    let o = offset * half_width;
                    self.sample(at.0 + o * normal.0, at.1 + o * normal.1)
                })
                .collect()
        } else {
            Vec::new()
        };
        Some(Sample {
            at,
            half_width,
            family: seg.family,
            road: seg.road,
            along: s,
            centre: self.sample(at.0, at.1),
            across,
        })
    }

    /// The grade rule between consecutive samples of a run, and the aim that pulls it down to the family's grade.
    fn add_grade(&mut self, samples: &[Sample]) {
        for pair in samples.windows(2) {
            let [a, b] = pair else {
                continue;
            };
            // the slack of a pair is placed at the first of its two samples
            let distance = distance(a.at, b.at);
            if !positive(distance) {
                continue;
            }
            let expression = b.centre.sub(&a.centre);
            // a pair that spans two roads (a junction piece of the through road) is held to the tighter ceiling
            let ceiling = self
                .grade_ceiling(a.family)
                .min(self.grade_ceiling(b.family));
            let cost = self.slack_cost(&[a, b]);
            let slack = self.new_slack(SlackRule::Grade, a.at, Some(a.road), cost);
            self.bound(&expression, ceiling * distance, slack, distance);
            let aim = self.grade_aim(a.family).min(self.grade_aim(b.family));
            let excess = self.new_excess(W_GRADE_AIM);
            self.bound(&expression, aim * distance, excess, distance);
        }
    }

    /// The grade-break rule at every inner sample of a run, twice: the softer one at [`SLACK_COST`] and the hard one at
    /// twenty times that, so that a site where a road is bent sharply is reported as what it is. Also the smoothness of
    /// the surface along the run.
    fn add_grade_break(&mut self, samples: &[Sample], ramp: &RampZones) {
        for triple in samples.windows(3) {
            let [a, b, c] = triple else {
                continue;
            };
            let d1 = distance(a.at, b.at);
            let d2 = distance(b.at, c.at);
            if !positive(d1) || !positive(d2) {
                continue;
            }
            let change = c
                .centre
                .sub(&b.centre)
                .scale(1.0 / d2)
                .sub(&b.centre.sub(&a.centre).scale(1.0 / d1));
            // as for the grade: the tightest radius of the families the triple spans allows the smallest break
            let radius = limits::min_vertical_radius(a.family)
                .max(limits::min_vertical_radius(b.family))
                .max(limits::min_vertical_radius(c.family));
            let run = f64::midpoint(d1, d2);
            let allowed = if b.family.is_rail() {
                // a railway has no ramp zones: the change of grade is the same everywhere (see
                // `RAIL_GRADE_CHANGE_RUN_M`)
                RAIL_GRADE_CHANGE * run / RAIL_GRADE_CHANGE_RUN_M
            } else if ramp.near(b.along) {
                (run / radius).max(limits::GRADE_BREAK_MAX)
            } else {
                run / radius
            };
            let cost = self.slack_cost(&[a, b, c]);
            let soft = self.new_slack(SlackRule::GradeBreak, b.at, Some(b.road), cost);
            self.bound(&change, allowed, soft, 1.0);
            let hard = self.new_slack(SlackRule::GradeBreak, b.at, Some(b.road), 20.0 * cost);
            self.bound(&change, limits::GRADE_BREAK_HARD, hard, 1.0);
            // the smoothness of the surface along the road, as across it in `add_across`
            let bend = c.centre.sub(&b.centre.scale(2.0)).add(&a.centre);
            self.square(W_SMOOTH, &bend);
        }
    }

    /// The rows across a road at every sample of a run: the lean from edge to edge, the flatness of the three inner
    /// points, and the smoothness of the surface across.
    fn add_across(&mut self, samples: &[Sample]) {
        for sample in samples {
            let [left, inner_left, mid, inner_right, right] = sample.across.as_slice() else {
                continue;
            };
            let hw = sample.half_width;
            let lean = right.sub(left);
            let slack = self.new_slack(SlackRule::Lean, sample.at, Some(sample.road), SLACK_COST);
            // a railway does not lean across at all
            let fall = if sample.family.is_rail() {
                0.0
            } else {
                limits::CROSS_FALL_LIMIT
            };
            self.bound(&lean, fall * 2.0 * hw, slack, 2.0 * hw);
            // the aim that keeps a road level across, where the ground under it falls away
            self.square(W_LEAN_AIM, &lean);
            let flat = self.new_slack(
                SlackRule::FlatAcross,
                sample.at,
                Some(sample.road),
                SLACK_COST,
            );
            // the line from the left edge to the right edge, and the three inner points on it
            let span = right.sub(left);
            for (height, t) in [(inner_left, 0.25), (mid, 0.5), (inner_right, 0.75)] {
                let offset = height.sub(&left.add(&span.scale(t)));
                self.bound(&offset, FLAT_TOLERANCE_M, flat, 1.0);
            }
            let bend = right.sub(&mid.scale(2.0)).add(left);
            self.square(W_SMOOTH, &bend);
        }
    }

    /// What one unit of slack costs on a row over `samples`: [`RAIL_SLACK_COST`] when one of them lies on a railway that
    /// is built, [`SLACK_COST`] otherwise (a road, or the path of an abandoned railway, which has a rail's limits but no
    /// more weight than a road).
    fn slack_cost(&self, samples: &[&Sample]) -> f64 {
        if samples
            .iter()
            .any(|s| s.family.is_rail() && !self.paths.contains(&s.road))
        {
            RAIL_SLACK_COST
        } else {
            SLACK_COST
        }
    }

    /// The grade ceiling of `family`: a railway's is the network's own.
    fn grade_ceiling(&self, family: Family) -> f64 {
        if family.is_rail() {
            self.rail_grade
        } else {
            limits::grade_ceiling(family)
        }
    }

    /// The grade `family` is aimed at: a railway's is its ceiling.
    fn grade_aim(&self, family: Family) -> f64 {
        if family.is_rail() {
            self.rail_grade
        } else {
            limits::grade_aim(family)
        }
    }

    /// Adds `weight · expression²` to the cost.
    fn square(&mut self, weight: f64, expression: &Expr) {
        self.problem
            .add_square(weight, &expression.terms, expression.constant);
    }

    /// The bank rows: no pair of 4-neighbour vertices, of which at most one lies on a road's footprint, may jump by
    /// more than the cut or the fill slope of the ground allows, or than the ground it found already jumps there.
    ///
    /// A pair of two footprint vertices is the road's own surface and the road's rows hold it; the pair from the
    /// shoulder to the first vertex beside the road is a bank like any other, so the terrain falls away from the
    /// road's edge by the slope limits and does not stand as a wall there.
    ///
    /// Which of the two slopes applies comes from the input strips: a vertex is a *fill* when the height of the
    /// nearest strip point is above the ground it found there, a *cut* otherwise. A pair of two vertices off the
    /// roads is a fill where both are, and the pair beside a road's edge takes the class of the vertex off the road.
    /// Reading it from the solution instead would make the limit of the row depend on an unknown and the problem
    /// non-convex.
    ///
    /// The natural jump of the ground is the larger part of the limit wherever the ground is steeper than either
    /// slope: a cliff or a step beside a road is ground the map has, not a bank the solve made, so the row only
    /// stops the solve from making a bank steeper than that.
    fn add_banks(
        &mut self,
        segments: &[Vec<Seg>],
        corridor: &Corridor,
        footprint: &BTreeSet<usize>,
    ) {
        let Ok(size) = usize::try_from(self.base.size) else {
            return;
        };
        if size == 0 {
            return;
        }
        let cell = self.cell();
        let mut union: BTreeSet<usize> = corridor.vertices.iter().copied().collect();
        union.extend(corridor.fixed.iter().copied());
        let fill = self.fill(segments, &union);
        // a bank beside a railway keeps the rail's slopes (1:2 fill, 1:1.5 cut), any other the road's
        let limits = |rail: bool| {
            if rail {
                (RAIL_FILL_SLOPE * cell, RAIL_CUT_SLOPE * cell)
            } else {
                (FILL_SLOPE * cell, CUT_SLOPE * cell)
            }
        };
        let rail_of = |vertex: usize| fill.get(&vertex).is_some_and(|f| f.1);
        let fill_of = |vertex: usize| fill.get(&vertex).is_some_and(|f| f.0);
        for &first in &union {
            let (col, row) = (first % size, first / size);
            for (dcol, drow) in [(1usize, 0usize), (0, 1)] {
                let (Some(jc), Some(jr)) = (col.checked_add(dcol), row.checked_add(drow)) else {
                    continue;
                };
                if jc >= size || jr >= size {
                    continue;
                }
                let Some(second) = jr.checked_mul(size).and_then(|at| at.checked_add(jc)) else {
                    continue;
                };
                if !union.contains(&second) {
                    continue;
                }
                if !self.unknown_of.contains_key(&first) && !self.unknown_of.contains_key(&second) {
                    continue;
                }
                let slope = match (footprint.contains(&first), footprint.contains(&second)) {
                    // both on a road's own surface: the road's own rows hold them
                    (true, true) => continue,
                    (false, false) => {
                        let (fill_limit, cut_limit) = limits(rail_of(first) && rail_of(second));
                        if fill_of(first) && fill_of(second) {
                            fill_limit
                        } else {
                            cut_limit
                        }
                    }
                    // the drop or the rise from the shoulder to the first vertex beside the road: the vertex off
                    // the road says whether the bank is a fill or a cutting
                    (true, false) => slope_of(second, &fill, limits(rail_of(second))),
                    (false, true) => slope_of(first, &fill, limits(rail_of(first))),
                };
                // the ground the solve started from already jumps here, and a cliff or a step it found is no bank
                // the solve made: the row only stops it from making one steeper than that
                let natural = (height_of(self.base, first) - height_of(self.base, second)).abs();
                if !natural.is_finite() {
                    continue;
                }
                let limit = slope.max(natural);
                let expression = self.vertex(first).sub(&self.vertex(second));
                let (ax, ay) = position_at(col, row, cell);
                let (bx, by) = position_at(jc, jr, cell);
                let at = (f64::midpoint(ax, bx), f64::midpoint(ay, by));
                let slack = self.new_slack(SlackRule::Bank, at, None, SLACK_COST);
                self.bound(&expression, limit, slack, 1.0);
            }
        }
    }

    /// The vertices within a road's half width of one of its non-bridge segments.
    fn footprints(&self, segments: &[Vec<Seg>]) -> BTreeSet<usize> {
        let cell = self.cell();
        let mut set = BTreeSet::new();
        for seg in segments.iter().flatten() {
            if seg.bridge {
                continue;
            }
            near_segment(
                self.base,
                cell,
                seg.a,
                seg.b,
                seg.half_width,
                &mut |vertex, _, _| {
                    set.insert(vertex);
                },
            );
        }
        set
    }

    /// For every vertex of `union`: whether the nearest strip point is above the ground it found there, and whether
    /// that strip is a railway's.
    fn fill(
        &self,
        segments: &[Vec<Seg>],
        union: &BTreeSet<usize>,
    ) -> BTreeMap<usize, (bool, bool)> {
        let cell = self.cell();
        let mut nearest: BTreeMap<usize, (f64, f64, bool)> = BTreeMap::new();
        for seg in segments.iter().flatten() {
            if seg.bridge {
                continue;
            }
            // the widest margin a corridor gets, so that the nearest strip point of every corridor vertex is found
            let radius = seg.half_width + MARGIN_MAX_M;
            near_segment(
                self.base,
                cell,
                seg.a,
                seg.b,
                radius,
                &mut |vertex, distance, along| {
                    if !union.contains(&vertex) {
                        return;
                    }
                    if nearest
                        .get(&vertex)
                        .is_some_and(|&(found, _, _)| found <= distance)
                    {
                        return;
                    }
                    nearest.insert(
                        vertex,
                        (
                            distance,
                            seg.za + along * (seg.zb - seg.za),
                            seg.family.is_rail(),
                        ),
                    );
                },
            );
        }
        union
            .iter()
            .filter_map(|&vertex| {
                let &(_, strip, rail) = nearest.get(&vertex)?;
                let ground = f64::from(self.base.h.get(vertex).copied().unwrap_or(0.0));
                Some((vertex, (strip > ground, rail)))
            })
            .collect()
    }

    /// The rows that hold the corridor's border to the ground it found, so that the corridor has an edge to fall
    /// away from.
    fn add_edges(&mut self, corridor: &Corridor) {
        for &unknown in &corridor.edge {
            let Some(&ground) = self.ground.get(unknown) else {
                continue;
            };
            self.problem.rows.push(qp::Row {
                terms: vec![(unknown, 1.0)],
                lo: ground - EQUAL_TOLERANCE_M,
                hi: ground + EQUAL_TOLERANCE_M,
            });
        }
    }

    /// The cost that keeps every corridor unknown near the ground it found.
    fn add_ground_cost(&mut self) {
        for (unknown, &ground) in self.ground.iter().enumerate() {
            self.problem
                .add_square(W_GROUND, &[(unknown, 1.0)], -ground);
        }
    }
}

/// The segments of one strip, with their place along it. A segment of no length is left out.
fn segments_of(net: &PlacedNetwork, strip: &RoadStrip) -> Result<Vec<Seg>, GridSolveError> {
    let mut segments = Vec::new();
    let mut along = 0.0;
    for k in 0..strip.joints.len().saturating_sub(1) {
        let (Some(a), Some(b)) = (strip.joints.get(k), strip.joints.get(k + 1)) else {
            continue;
        };
        if !a.2.is_finite() || !b.2.is_finite() {
            return Err(invalid(format!(
                "segment {k} of a road runs from height {} to height {}, which is no number",
                a.2, b.2
            )));
        }
        let len = (b.0 - a.0).hypot(b.1 - a.1);
        if !positive(len) {
            continue;
        }
        let Some(&road) = strip.slots.get(k) else {
            return Err(invalid(format!(
                "segment {k} of a road names no road of the network"
            )));
        };
        let Some(family) = net.roads.get(road).map(|placed| placed.family) else {
            return Err(invalid(format!(
                "segment {k} of a road lies on road {road}, which the network does not have"
            )));
        };
        segments.push(Seg {
            a: (a.0, a.1),
            b: (b.0, b.1),
            za: a.2,
            zb: b.2,
            half_width: half_width_of(net, strip, k),
            family,
            road,
            bridge: strip.bridge.get(k) == Some(&true),
            junction: strip.junction.get(k) == Some(&true),
            s0: along,
            s1: along + len,
        });
        along += len;
    }
    Ok(segments)
}

/// The runs of consecutive non-bridge segments of a strip, as indices into `segments`.
fn runs_of(segments: &[Seg]) -> Vec<Vec<usize>> {
    let mut runs: Vec<Vec<usize>> = Vec::new();
    let mut run: Vec<usize> = Vec::new();
    for (k, seg) in segments.iter().enumerate() {
        if seg.bridge {
            if !run.is_empty() {
                runs.push(std::mem::take(&mut run));
            }
            continue;
        }
        run.push(k);
    }
    if !run.is_empty() {
        runs.push(run);
    }
    runs
}

/// The stations along a run of `length` metres: every `step`, the first and the last point of the run, and a final
/// step shorter than [`MIN_STEP_M`] left out.
fn stations(length: f64, step: f64) -> Vec<f64> {
    let mut stations = vec![0.0];
    if !positive(step) || !positive(length) {
        return stations;
    }
    let mut along = 0.0;
    while along + step < length {
        along += step;
        stations.push(along);
    }
    if length - along >= MIN_STEP_M {
        stations.push(length);
    }
    stations
}

/// The ground `base` found at `vertex`, in metres: what a bank row takes its natural jump from.
fn height_of(base: &Heightmap, vertex: usize) -> f64 {
    f64::from(base.h.get(vertex).copied().unwrap_or(f32::NAN))
}

/// The limit a bank takes at `vertex`: the fill slope where the nearest strip point lies above the ground the solve
/// found there, the cut slope otherwise.
fn slope_of(
    vertex: usize,
    fill: &BTreeMap<usize, (bool, bool)>,
    (fill_limit, cut_limit): (f64, f64),
) -> f64 {
    if fill.get(&vertex).is_some_and(|f| f.0) {
        fill_limit
    } else {
        cut_limit
    }
}

/// The map position of the vertex in `col` and `row` of a grid with `cell` metre cells.
#[expect(
    clippy::cast_precision_loss,
    reason = "a heightmap has u32 vertices a side, so a vertex index stays far below 2^53 and the f64 keeps it exact"
)]
fn position_at(col: usize, row: usize, cell: f64) -> (f64, f64) {
    (col as f64 * cell, row as f64 * cell)
}

/// Whether `value` is a positive number: what a length, a distance or a step has to be to be used.
fn positive(value: f64) -> bool {
    value.is_finite() && value > 0.0
}

/// The distance between two map points, in metres.
fn distance(a: (f64, f64), b: (f64, f64)) -> f64 {
    (a.0 - b.0).hypot(a.1 - b.1)
}

/// An invalid input to the solve, saying what and where.
fn invalid(what: String) -> GridSolveError {
    GridSolveError::Invalid { what }
}
