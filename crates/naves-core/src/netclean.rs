// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The clean-up of the road graph before anything is built on it: sidepaths, stubs, close junctions and bridge
//! approaches, in this order (see `docs/superpowers/specs/2026-11-18-network-cleanup-design.md`).
//!
//! Every step is `fn(&RoadGraph, ...) -> (RoadGraph, reports)`, deterministic, and never makes the graph fall
//! apart: the number of its connected components never grows. A step that is switched off (its `..._ENABLED`
//! constant) returns the graph unchanged, bit for bit. Steps 1 (sidepaths), 2 (stubs and specks) and 3 (close
//! junctions) and 4 (bridge approaches) are done. With lots, [`clean_with`] runs a step 0 first: the roads inside a
//! lot are taken out and its access roads cut at the edge (module [`lot`]).

mod approach;
pub mod bypass;
pub mod carriageway;
pub mod face;
pub mod island;
pub mod lot;
mod sidepath;
pub mod square;

use lot::components_each;
pub use lot::{
    CutAccess, DroppedInLot, LotGroup, LotStep, components_with, drop_lot_roads,
    entries_without_road, lost_entries, surviving_entries,
};

use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet};

use crate::catalog::{Family, LineKind};
use crate::netclean::bypass::{DroppedBypass, KeptBypass, drop_bypasses};
use crate::netclean::carriageway::{KeptCarriageways, MergedCarriageways, merge_carriageways};
use crate::netclean::island::{CollapsedIsland, KeptIsland, collapse_islands};
use crate::netclean::square::{NotSquared, SquaredJoin, square_joins};
use crate::roadnet::{
    Ring, RoadGraph, Stretch, crossings_of, join_rails, line_crossings, polyline_length,
    split_rails, stretch_rank, through_arms,
};

/// The furthest a sidepath runs from its road, in map metres.
pub const SIDEPATH_MAX_M: f64 = 15.0;
/// The shortest parallel run that counts as a sidepath without a tag that says so, in map metres.
pub const SIDEPATH_MIN_RUN_M: f64 = 30.0;
/// The longest dead-end stub that is removed, in map metres.
pub const STUB_MAX_M: f64 = 6.0;
/// A piece shorter than this is a speck, in map metres.
pub const SPECK_M: f64 = 0.5;
/// Junctions closer than this are merged into one, in map metres.
pub const JUNCTION_MERGE_M: f64 = 6.0;
/// Junction pairs closer than this (and not closer than [`JUNCTION_MERGE_M`]) are merged by the second pass, in map
/// metres: two junctions that cannot both get a junction piece.
pub const STAGGER_MAX_M: f64 = 12.5;
/// A pair of the staggered pass whose connecting stretch is the through road at both junctions (a staggered
/// crossing of a road that runs on) is merged only up to this distance, in map metres; where it is the side road of
/// a T at one of them, [`STAGGER_MAX_M`] applies (in-game check 2026-12-09).
pub const STAGGER_THROUGH_MAX_M: f64 = 10.0;
/// The most a road that is re-aimed in the staggered pass may turn where it is re-aimed, in degrees.
pub const STAGGER_BEND_MAX_DEG: f64 = 30.0;
/// How far from a bridge's end a junction is moved, in map metres.
pub const APPROACH_M: f64 = 8.0;

/// Whether sidepaths are removed (step 1).
pub const SIDEPATHS_ENABLED: bool = true;
/// Whether stubs are removed (step 2).
pub const STUBS_ENABLED: bool = true;
/// Whether traffic islands are collapsed (before the junction merge). Switched on after the in-game check of
/// 2026-12-09.
pub const ISLANDS_ENABLED: bool = true;
/// Whether short loops that leave a road and come back to it are dropped (after the islands, before the junction
/// merge). Switched on 2026-12-18 after the measurement on Berchtesgaden (maintainer decision: no in-game check).
pub const BYPASSES_ENABLED: bool = true;
/// Whether the two carriageways of a divided road that disturb each other are merged into one road (before the
/// sidepath step). Switched off: in the in-game check of 2026-12-09 the merged roads looked worse (a bridge end cut
/// off with a parallel road left beside it, a clean curve turned into a cramped crossing).
pub const CARRIAGEWAYS_ENABLED: bool = false;
/// Whether close junctions are merged (step 3).
pub const MERGE_ENABLED: bool = true;
/// Whether pairs of junctions 6 to 12.5 m apart are merged (after the junction merge). Switched on after the in-game
/// check of 2026-12-09.
pub const STAGGER_ENABLED: bool = true;
/// Whether bridge approaches are made (step 4).
pub const APPROACHES_ENABLED: bool = true;
/// Whether a side road that meets a through road at a flat angle is bent to meet it square (after the clean-up,
/// by [`square_into`]; it needs the catalogue's arcs, so the export runs it). Switched on after the in-game check of
/// 2026-12-09.
pub const SQUARE_ENABLED: bool = true;

/// A part of a stretch that runs beside a road and was removed.
#[derive(Debug, Clone, PartialEq)]
pub struct DroppedSidepath {
    /// The id of the stretch the part was removed from.
    pub stretch: String,
    /// The id of the road it ran beside.
    pub road: String,
    /// Where the removed part starts, in metres along the stretch.
    pub from_m: f64,
    /// Where it ends.
    pub to_m: f64,
    /// The middle of the removed part, in map metres.
    pub at: (f64, f64),
    /// The stretches that met the removed part and were joined to the road instead: the id of each and the node
    /// that was put into the road for it, in map metres.
    pub connectors: Vec<(String, (f64, f64))>,
}

/// A candidate for removal as a sidepath that was left as it is.
#[derive(Debug, Clone, PartialEq)]
pub struct KeptSidepath {
    /// The id of the stretch that runs beside a road.
    pub stretch: String,
    /// The id of the road it runs beside.
    pub road: String,
    /// Why it stays: `"clear"` (the two earthworks keep their distance and no bridge is near), `"would_disconnect"`
    /// (the road is out of reach, cannot be joined there, or a connector to it would be too long), `"loops_back"`
    /// (a joint would land on an end node of the run's own stretch that the run does not reach, as on the lower leg of
    /// a switchback), `"would_split"`
    /// (the removal would cut a connected piece off from the rest of the network) or `"crosses"` (a straight
    /// connector to the road would cross a third road).
    pub reason: &'static str,
    /// The middle of the part, in map metres.
    pub at: (f64, f64),
}

/// A short dead end that was removed.
#[derive(Debug, Clone, PartialEq)]
pub struct DroppedStub {
    /// The id of the stretch.
    pub stretch: String,
    /// Its length in metres.
    pub length_m: f64,
    /// Its middle, in map metres.
    pub at: (f64, f64),
}

/// A point of a line that was closer than [`SPECK_M`] to the point before and was removed.
#[derive(Debug, Clone, PartialEq)]
pub struct DroppedSpeck {
    /// The id of the stretch.
    pub stretch: String,
    /// Where the point was, in map metres.
    pub at: (f64, f64),
}

/// Close junctions that were made one.
#[derive(Debug, Clone, PartialEq)]
pub struct MergedJunction {
    /// The node that stays.
    pub kept: i64,
    /// The nodes that went into it.
    pub merged: Vec<i64>,
    /// The ids of the stretches that were removed on the way.
    pub removed: Vec<String>,
    /// Where the junction is now, in map metres.
    pub at: (f64, f64),
}

/// A cluster of close junctions that was left as it is, with the reason.
#[derive(Debug, Clone, PartialEq)]
pub struct NotMerged {
    /// The nodes of the cluster, in ascending order.
    pub nodes: Vec<i64>,
    /// Why it was not merged.
    pub reason: &'static str,
    /// The middle of the cluster, in map metres.
    pub at: (f64, f64),
}

/// What was done at the end of a bridge.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ApproachKind {
    /// The road goes on beyond the bridge: the roads that met the deck's end were joined to it further on.
    SideRoadsMoved,
    /// The road ends at the junction: the last [`APPROACH_M`] of the bridge became an ordinary stretch.
    BridgeShortened,
}

/// A junction that was moved off the end of a bridge.
#[derive(Debug, Clone, PartialEq)]
pub struct Approach {
    /// The id of the bridge stretch.
    pub bridge: String,
    /// Which end of the bridge: 0 for its start, 1 for its end, as the stretch had them in the graph the step took
    /// as input. The graph the step leaves can differ: a cut made at the other end gives the stretch a new node
    /// there, which is why an end is followed by its node.
    pub end: u8,
    /// What was done.
    pub kind: ApproachKind,
    /// The ids of the stretches whose end was moved off the deck end (empty for a shortened bridge).
    pub moved: Vec<String>,
    /// Where the junction is now, in map metres.
    pub at: (f64, f64),
}

/// A bridge end with a junction on it that could not be moved off.
#[derive(Debug, Clone, PartialEq)]
pub struct NoApproach {
    /// The id of the bridge stretch.
    pub bridge: String,
    /// Which end of the bridge: 0 for its start, 1 for its end, as the stretch had them in the graph the step took
    /// as input.
    pub end: u8,
    /// Why not: `"bridge_too_short"` (the bridge would be shorter than three times [`APPROACH_M`]), `"road_below"`
    /// (a road passes under the part that would be cut off) or `"no_room"` (another bridge deck, tunnel or loop ends
    /// at the same node, the road beyond is too short, or the roads cannot be joined to it) or `"held"` (a stretch that
    /// would have to be cut, re-aimed or moved is held, `naves:keep=yes`).
    pub reason: &'static str,
    /// The end of the deck, in map metres.
    pub at: (f64, f64),
}

/// What the clean-up did. Nothing is changed that is not reported.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct CleanReport {
    /// Parts of stretches removed as sidepaths of a road.
    pub sidepaths: Vec<DroppedSidepath>,
    /// Candidates for removal that stayed, with the reason.
    pub sidepaths_kept: Vec<KeptSidepath>,
    /// Dead-end stubs removed.
    pub stubs: Vec<DroppedStub>,
    /// Pairs of carriageways that were merged into one road.
    pub carriageways: Vec<MergedCarriageways>,
    /// Pairs of carriageways that disturb each other and were left as they are, with the reason.
    pub carriageways_kept: Vec<KeptCarriageways>,
    /// Traffic islands that were collapsed onto the through road.
    pub islands: Vec<CollapsedIsland>,
    /// Traffic islands that were left as they are, with the reason.
    pub islands_kept: Vec<KeptIsland>,
    /// Short loops that leave a road and come back to it, and were dropped.
    pub bypasses: Vec<DroppedBypass>,
    /// Loops that leave a road and come back to it and were left as they are, with the reason.
    pub bypasses_kept: Vec<KeptBypass>,
    /// Junctions merged.
    pub merged: Vec<MergedJunction>,
    /// Clusters of close junctions that were left as they are.
    pub not_merged: Vec<NotMerged>,
    /// Points that were closer than [`SPECK_M`] to the point before and were removed.
    pub specks: Vec<DroppedSpeck>,
    /// Bridge ends that got an approach.
    pub approaches: Vec<Approach>,
    /// Bridge ends with a junction on them that stay as they are, with the reason.
    pub no_approach: Vec<NoApproach>,
    /// Side roads that were bent to meet a through road square (set by [`square_into`]).
    pub squared: Vec<SquaredJoin>,
    /// Side roads that meet a through road at a flat angle and were left as they are, with the reason (set by
    /// [`square_into`]).
    pub not_squared: Vec<NotSquared>,
    /// Roundabouts that were turned into plain junctions (set by the caller that collapses them).
    pub roundabouts: Vec<Ring>,
    /// Stretches wholly inside a lot that were removed (step 0, only with lot groups).
    pub lot_roads: Vec<DroppedInLot>,
    /// Access roads that were cut at the edge of a lot.
    pub lot_access: Vec<CutAccess>,
    /// Stretches inside a lot that stay because they are part of a road through it (between two nodes that roads
    /// leave the lot from).
    pub lot_through_kept: usize,
    /// The ids of those stretches, sorted.
    pub lot_through: Vec<String>,
    /// The groups whose removal would have split a component and that were left as they are.
    pub lots_split: Vec<usize>,
    /// Access roads that get no entry junction at all: those whose entry node a later step of the clean-up took away
    /// (a junction merge or a bridge approach moved it) and those whose remainder behind the cut the placement
    /// dropped (shorter than half a piece is wide, or ending under other roads, see
    /// [`CleanReport::lot_access_unplaced`]). Each is a `road_in_lot_dropped` finding and the lot loses that access
    /// road.
    pub lot_entries_lost: usize,
    /// Access roads whose remainder behind the cut the placement dropped (shorter than half a piece is wide, or
    /// ending under other roads): they get no entry junction, so the lot loses this access road. The build counts
    /// them in [`CleanReport::lot_entries_lost`] and keeps them here for the finding.
    pub lot_access_unplaced: Vec<CutAccess>,
    /// The junctions (three or more stretch ends) at which a removed stretch ended and that are no junction after
    /// the lot step.
    pub junctions_in_lots: usize,
    /// The connected components of the graph before the clean-up (with lot groups, each counted as one node).
    pub components_before: usize,
    /// The connected components of the graph after it.
    pub components_after: usize,
    /// The connected components after each step, in the order of the steps (no step makes more): 4 entries (sidepaths,
    /// stubs, merge, approaches) without lot groups, 5 with them, the lot step's first; the island step adds one entry
    /// after the stubs when it is switched on, the bypass step one after that when it is switched on, the carriageway step one after the lot step (before the
    /// sidepaths) when it is switched on, and the staggered-junction pass one after the merge when it is switched on.
    pub components_by_step: Vec<usize>,
    /// The length of the drivable stretches before the clean-up, in metres.
    pub drivable_m_before: f64,
    /// The length of the drivable stretches after it, in metres.
    pub drivable_m_after: f64,
}

/// The root of `i` in the union-find `parent`.
pub(super) fn root(parent: &mut [usize], mut i: usize) -> usize {
    while let Some(&p) = parent.get(i) {
        if p == i {
            break;
        }
        // path halving
        let up = parent.get(p).copied().unwrap_or(p);
        if let Some(slot) = parent.get_mut(i) {
            *slot = up;
        }
        i = up;
    }
    i
}

/// The number of connected components of the graph: stretches that share a node are in one. An empty graph has
/// none.
#[must_use]
pub fn components(graph: &RoadGraph) -> usize {
    let mut index: BTreeMap<i64, usize> = BTreeMap::new();
    for s in &graph.stretches {
        for node in [s.start, s.end] {
            let next = index.len();
            index.entry(node).or_insert(next);
        }
    }
    let mut parent: Vec<usize> = (0..index.len()).collect();
    for s in &graph.stretches {
        if let (Some(&a), Some(&b)) = (index.get(&s.start), index.get(&s.end)) {
            let (ra, rb) = (root(&mut parent, a), root(&mut parent, b));
            if let Some(slot) = parent.get_mut(ra.max(rb)) {
                *slot = ra.min(rb);
            }
        }
    }
    (0..parent.len())
        .filter(|&i| root(&mut parent, i) == i)
        .count()
}

/// Step 1: the parts of stretches that run beside a road of higher rank and disturb it, removed, and what joined
/// them joined to the road (see the module `sidepath`).
#[must_use]
pub fn drop_sidepaths(
    graph: &RoadGraph,
    widths: &dyn Fn(Family) -> f64,
    cell_m: f64,
) -> (RoadGraph, Vec<DroppedSidepath>, Vec<KeptSidepath>) {
    drop_sidepaths_if(SIDEPATHS_ENABLED, graph, widths, cell_m)
}

fn drop_sidepaths_if(
    enabled: bool,
    graph: &RoadGraph,
    widths: &dyn Fn(Family) -> f64,
    cell_m: f64,
) -> (RoadGraph, Vec<DroppedSidepath>, Vec<KeptSidepath>) {
    if !enabled {
        return (graph.clone(), Vec::new(), Vec::new());
    }
    sidepath::drop_sidepaths(graph, widths, cell_m)
}

/// Whether `a` is a number below `b`: false if either is not a number (a point that is not a number is never
/// taken for close to another).
fn known_less(a: f64, b: f64) -> bool {
    a.partial_cmp(&b) == Some(Ordering::Less)
}

/// The number of stretch ends at every node (a stretch that starts and ends at one node counts twice).
fn degrees(graph: &RoadGraph) -> BTreeMap<i64, usize> {
    let mut degree: BTreeMap<i64, usize> = BTreeMap::new();
    for s in &graph.stretches {
        for node in [s.start, s.end] {
            *degree.entry(node).or_default() += 1;
        }
    }
    degree
}

/// The indices of the stretches in the order of their ids (then of their place, so the order is total).
fn by_id(graph: &RoadGraph) -> Vec<usize> {
    let mut order: Vec<usize> = (0..graph.stretches.len()).collect();
    order.sort_by(|&a, &b| {
        let (sa, sb) = (graph.stretches.get(a), graph.stretches.get(b));
        sa.map(|s| &s.id).cmp(&sb.map(|s| &s.id)).then(a.cmp(&b))
    });
    order
}

/// The graph with `stretches` (put in the order of their ids) and the crossings that follow from them.
pub(crate) fn rebuilt(mut stretches: Vec<Stretch>) -> RoadGraph {
    stretches.sort_by(|a, b| a.id.cmp(&b.id));
    let crossings = crossings_of(&stretches);
    RoadGraph {
        stretches,
        crossings,
    }
}

/// The point half way along the line.
fn middle(points: &[(f64, f64)]) -> (f64, f64) {
    let half = polyline_length(points) / 2.0;
    let mut run = 0.0;
    for pair in points.windows(2) {
        if let [a, b] = pair {
            let len = (b.0 - a.0).hypot(b.1 - a.1);
            if len > 0.0 && run + len >= half {
                let t = (half - run) / len;
                return (a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t);
            }
            run += len;
        }
    }
    points.first().copied().unwrap_or_default()
}

/// A position in map metres.
type Point = (f64, f64);

/// The points without those closer than [`SPECK_M`] to the one before; the first and the last point stay (a line
/// of two points is kept whole). A point that is not a number is kept. Also the points that were removed.
fn without_specks(points: &[Point]) -> (Vec<Point>, Vec<Point>) {
    let (Some(&first), Some(&last)) = (points.first(), points.last()) else {
        return (Vec::new(), Vec::new());
    };
    if points.len() < 3 {
        return (points.to_vec(), Vec::new());
    }
    let apart = |a: (f64, f64), b: (f64, f64)| !known_less((a.0 - b.0).hypot(a.1 - b.1), SPECK_M);
    let mut kept = vec![first];
    let mut removed = Vec::new();
    for &p in points.iter().skip(1).take(points.len() - 2) {
        if kept.last().is_none_or(|&q| apart(q, p)) {
            kept.push(p);
        } else {
            removed.push(p);
        }
    }
    // the last point stays where it is: a point just before it goes instead
    if kept.len() > 1
        && let Some(&q) = kept.last()
        && !apart(q, last)
    {
        kept.pop();
        removed.push(q);
    }
    kept.push(last);
    (kept, removed)
}

/// Step 2: dead ends shorter than [`STUB_MAX_M`] that are not drivable, or drivable and shorter than their own
/// width, and points closer than [`SPECK_M`] to the point before. A dead end is a stretch with one free end whose
/// other end is a node where something else is joined; a stretch that stands alone, a bridge, a tunnel and a
/// roundabout stretch are not stubs. The graph is looked at in the order of the ids, and a stub that is taken away
/// is no longer there for the next one, so two stubs that are the whole of a piece of road do not go both.
///
/// What is a stub is decided on the input graph, not on what earlier removals left (a stretch that becomes a dead end
/// because its neighbour went is not looked at again). A road cut at the edge of the map is no dead end: a free end
/// on the map edge is not a stub.
#[must_use]
pub fn drop_stubs(
    graph: &RoadGraph,
    widths: &dyn Fn(Family) -> f64,
) -> (RoadGraph, Vec<DroppedStub>) {
    let (out, stubs, _) = stubs_and_specks_if(STUBS_ENABLED, graph, widths, &BTreeSet::new());
    (out, stubs)
}

/// [`drop_stubs`] with the specks that were removed, and the switch as an argument.
fn stubs_and_specks_if(
    enabled: bool,
    graph: &RoadGraph,
    widths: &dyn Fn(Family) -> f64,
    protected: &BTreeSet<i64>,
) -> (RoadGraph, Vec<DroppedStub>, Vec<DroppedSpeck>) {
    if !enabled {
        return (graph.clone(), Vec::new(), Vec::new());
    }
    // a dead end is decided on the graph as it was given; the count that goes down as stubs go only keeps the
    // pieces that are left of one road together
    let input = degrees(graph);
    let mut degree = input.clone();
    let mut gone: Vec<bool> = vec![false; graph.stretches.len()];
    let mut stubs = Vec::new();
    for i in by_id(graph) {
        let Some(s) = graph.stretches.get(i) else {
            continue;
        };
        let length = polyline_length(&s.points);
        let short = length < STUB_MAX_M && (!s.drivable || length < widths(s.family));
        if !short || s.held || s.bridge || s.tunnel || s.roundabout || s.start == s.end {
            continue;
        }
        let was = |n: i64| input.get(&n).copied().unwrap_or(0);
        // a free end that is a node of the map: a negative id is a road cut at the edge, which goes on outside
        // (and the new end of an access road that was cut at the edge of a lot: it goes on into the lot)
        let free = |n: i64| was(n) == 1 && n > 0 && !protected.contains(&n);
        let hangs_on = if free(s.start) {
            s.end
        } else if free(s.end) {
            s.start
        } else {
            continue;
        };
        if degree.get(&hangs_on).copied().unwrap_or(0) < 2 {
            continue;
        }
        if let Some(d) = degree.get_mut(&hangs_on) {
            *d -= 1;
        }
        if let Some(flag) = gone.get_mut(i) {
            *flag = true;
        }
        stubs.push(DroppedStub {
            stretch: s.id.clone(),
            length_m: length,
            at: middle(&s.points),
        });
    }
    let mut specks = Vec::new();
    let mut stretches = Vec::new();
    for (s, &dropped) in graph.stretches.iter().zip(&gone) {
        if dropped {
            continue;
        }
        // a held line keeps every point it was drawn with
        let (points, removed) = if s.held {
            (s.points.clone(), Vec::new())
        } else {
            without_specks(&s.points)
        };
        specks.extend(removed.into_iter().map(|at| DroppedSpeck {
            stretch: s.id.clone(),
            at,
        }));
        stretches.push(
            Stretch {
                points,
                ..s.clone()
            }
            .rescaled(polyline_length(&s.points)),
        );
    }
    if stubs.is_empty() && specks.is_empty() {
        return (graph.clone(), stubs, specks);
    }
    specks.sort_by(|a, b| {
        a.stretch
            .cmp(&b.stretch)
            .then(a.at.0.total_cmp(&b.at.0))
            .then(a.at.1.total_cmp(&b.at.1))
    });
    (rebuilt(stretches), stubs, specks)
}

/// The union-find root of `node`, the lowest node id of its set.
fn find(parent: &mut BTreeMap<i64, i64>, node: i64) -> i64 {
    let mut at = node;
    while let Some(&up) = parent.get(&at) {
        if up == at {
            break;
        }
        at = up;
    }
    at
}

/// Replaces the start of `points` by `to`, dropping the points within [`JUNCTION_MERGE_M`] of it along the line
/// (the last point is never dropped), so that the new end runs straight to the first point that is further away.
fn reaimed(points: &[(f64, f64)], to: (f64, f64)) -> Vec<(f64, f64)> {
    reaimed_over(points, to, JUNCTION_MERGE_M)
}

/// [`reaimed`] over `over_m` metres instead of [`JUNCTION_MERGE_M`].
fn reaimed_over(points: &[(f64, f64)], to: (f64, f64), over_m: f64) -> Vec<(f64, f64)> {
    let mut out = vec![to];
    let mut run = 0.0;
    let last = points.len().saturating_sub(1);
    for (i, pair) in points.windows(2).enumerate() {
        if let [a, b] = pair {
            run += (b.0 - a.0).hypot(b.1 - a.1);
            if i + 1 == last || !known_less(run, over_m) {
                out.push(*b);
            }
        }
    }
    out
}

/// Junction nodes (three or more stretch ends) that are joined, one to the next, by short stretches.
struct Cluster {
    nodes: BTreeSet<i64>,
}

/// Step 3: junctions joined by a stretch shorter than [`JUNCTION_MERGE_M`] become one. A cluster of them is merged
/// only if all its nodes lie within twice that distance of each other, no roundabout node and no end of a held
/// stretch (`naves:keep=yes`) is among them, at most
/// one of them is the end of a bridge or a tunnel, and no longer stretch joins two of them; otherwise it is left as
/// it is and reported. The node that stays is the bridge end, or else the node whose roads rank highest (lowest id on
/// a tie); the short stretches between the nodes go, and every other stretch that ended at one of them ends at the
/// node that stays, its last [`JUNCTION_MERGE_M`] re-aimed in a straight line.
#[must_use]
pub fn merge_junctions(graph: &RoadGraph) -> (RoadGraph, Vec<MergedJunction>, Vec<NotMerged>) {
    merge_junctions_if(MERGE_ENABLED, graph)
}

/// The lengths of the stretches that join the junctions of a cluster: at least `min_m` and below `max_m`.
#[derive(Debug, Clone, Copy)]
struct Reach {
    min_m: f64,
    max_m: f64,
}

/// The first pass: junctions closer than [`JUNCTION_MERGE_M`].
const FIRST: Reach = Reach {
    min_m: 0.0,
    max_m: JUNCTION_MERGE_M,
};

/// The second pass: junctions [`JUNCTION_MERGE_M`] to [`STAGGER_MAX_M`] apart.
const STAGGERED: Reach = Reach {
    min_m: JUNCTION_MERGE_M,
    max_m: STAGGER_MAX_M,
};

/// What is known of the nodes of a graph.
struct NodeFacts {
    at: BTreeMap<i64, (f64, f64)>,
    degree: BTreeMap<i64, usize>,
    bridge_end: BTreeSet<i64>,
    /// For a node joined to a bridge or tunnel end by a stretch of its own shorter than [`JUNCTION_MERGE_M`]: those
    /// ends.
    near_deck: BTreeMap<i64, BTreeSet<i64>>,
    roundabout: BTreeSet<i64>,
    /// The nodes that end a held stretch.
    held_end: BTreeSet<i64>,
}

fn node_facts(graph: &RoadGraph, order: &[usize], near_m: f64) -> NodeFacts {
    let mut at = BTreeMap::new();
    let mut bridge_end = BTreeSet::new();
    let mut roundabout = BTreeSet::new();
    let mut held_end = BTreeSet::new();
    for s in order.iter().filter_map(|&i| graph.stretches.get(i)) {
        for (node, point) in [(s.start, s.points.first()), (s.end, s.points.last())] {
            if let Some(&p) = point {
                at.entry(node).or_insert(p);
            }
            if s.bridge || s.tunnel {
                bridge_end.insert(node);
            }
            if s.roundabout {
                roundabout.insert(node);
            }
            if s.held {
                held_end.insert(node);
            }
        }
    }
    let mut near_deck: BTreeMap<i64, BTreeSet<i64>> = BTreeMap::new();
    for s in &graph.stretches {
        if s.start == s.end
            || s.bridge
            || s.tunnel
            || !known_less(polyline_length(&s.points), near_m)
        {
            continue;
        }
        for (node, deck) in [(s.start, s.end), (s.end, s.start)] {
            if bridge_end.contains(&deck) {
                near_deck.entry(node).or_default().insert(deck);
            }
        }
    }
    NodeFacts {
        at,
        degree: degrees(graph),
        bridge_end,
        near_deck,
        roundabout,
        held_end,
    }
}

/// The cluster's nodes that are, or hang by a short stretch on, a bridge or tunnel end that is not itself in the
/// cluster: a junction there is as good as the end of the deck, and none may be moved off it.
fn deck_nodes(facts: &NodeFacts, cluster: &Cluster) -> Vec<i64> {
    cluster
        .nodes
        .iter()
        .copied()
        .filter(|n| {
            facts.bridge_end.contains(n)
                || facts
                    .near_deck
                    .get(n)
                    .is_some_and(|decks| decks.iter().any(|d| !cluster.nodes.contains(d)))
        })
        .collect()
}

/// Why a cluster is not merged, or the node that stays if it is.
fn judge(
    graph: &RoadGraph,
    facts: &NodeFacts,
    cluster: &Cluster,
    reach: Reach,
) -> Result<i64, &'static str> {
    if cluster.nodes.iter().any(|n| facts.roundabout.contains(n)) {
        return Err("a roundabout is among the junctions");
    }
    if cluster.nodes.iter().any(|n| facts.held_end.contains(n)) {
        return Err("a held road line ends at one of the junctions");
    }
    let deck_nodes = deck_nodes(facts, cluster);
    if deck_nodes.len() > 1 {
        return Err(
            "two ends of bridges or tunnels, or junctions next to them, are among the junctions",
        );
    }
    let place = |n: &i64| facts.at.get(n).copied();
    let limit = 2.0 * reach.max_m;
    for a in &cluster.nodes {
        for b in &cluster.nodes {
            if let (Some(p), Some(q)) = (place(a), place(b))
                && !matches!(
                    (p.0 - q.0).hypot(p.1 - q.1).partial_cmp(&limit),
                    Some(Ordering::Less | Ordering::Equal)
                )
            {
                return Err("the junctions are further apart than twice the merge distance");
            }
        }
    }
    let inside = |s: &Stretch| cluster.nodes.contains(&s.start) && cluster.nodes.contains(&s.end);
    for s in graph.stretches.iter().filter(|s| inside(s)) {
        if s.start == s.end || !known_less(polyline_length(&s.points), reach.max_m) {
            return Err("a longer stretch joins junctions of the cluster");
        }
    }
    if let Some(&deck) = deck_nodes.first() {
        return Ok(deck);
    }
    // the node whose roads rank highest (the others' stretches within the cluster do not count), lowest id on a tie
    let rank = |n: i64| {
        graph
            .stretches
            .iter()
            .filter(|s| (s.start == n || s.end == n) && !inside(s))
            .map(stretch_rank)
            .min()
            .unwrap_or(u8::MAX)
    };
    cluster
        .nodes
        .iter()
        .copied()
        .min_by_key(|&n| (rank(n), n))
        .ok_or("no junction")
}

/// The clusters of junction nodes joined, one to the next, by a stretch of their own that is shorter than
/// [`JUNCTION_MERGE_M`], by the lowest node id of each.
fn clusters_of(graph: &RoadGraph, facts: &NodeFacts, reach: Reach) -> BTreeMap<i64, Cluster> {
    let junction = |n: i64| facts.degree.get(&n).copied().unwrap_or(0) >= 3;
    let mut parent: BTreeMap<i64, i64> = BTreeMap::new();
    for s in graph.stretches.iter().filter(|s| {
        s.start != s.end
            && !s.roundabout
            && junction(s.start)
            && junction(s.end)
            && known_less(polyline_length(&s.points), reach.max_m)
            && !known_less(polyline_length(&s.points), reach.min_m)
    }) {
        parent.entry(s.start).or_insert(s.start);
        parent.entry(s.end).or_insert(s.end);
        let (ra, rb) = (find(&mut parent, s.start), find(&mut parent, s.end));
        if let Some(slot) = parent.get_mut(&ra.max(rb)) {
            *slot = ra.min(rb);
        }
    }
    let nodes: Vec<i64> = parent.keys().copied().collect();
    let mut clusters: BTreeMap<i64, Cluster> = BTreeMap::new();
    for node in nodes {
        let root = find(&mut parent, node);
        clusters
            .entry(root)
            .or_insert_with(|| Cluster {
                nodes: BTreeSet::new(),
            })
            .nodes
            .insert(node);
    }
    clusters
}

/// The mean of `places` (the origin for none).
fn mean_of(places: &[(f64, f64)]) -> (f64, f64) {
    let count = f64::from(u32::try_from(places.len()).unwrap_or(u32::MAX)).max(1.0);
    (
        places.iter().map(|p| p.0).sum::<f64>() / count,
        places.iter().map(|p| p.1).sum::<f64>() / count,
    )
}

/// Where the nodes of `cluster` that go (`moved`: node to the node that stays and its place) are moved to, the
/// stretch as it is after: its ends at the kept nodes, the last `over(n)` metres at each straight, in the order of
/// its node ids.
fn moved_stretch_with(
    s: &Stretch,
    moved: &BTreeMap<i64, (i64, (f64, f64))>,
    over: &dyn Fn(i64) -> f64,
) -> Stretch {
    let before = polyline_length(&s.points);
    let mut s = s.clone();
    let (old_start, old_end) = (s.start, s.end);
    if let Some(&(node, at)) = moved.get(&old_start) {
        s.start = node;
        s.points = reaimed_over(&s.points, at, over(old_start));
    }
    if let Some(&(node, at)) = moved.get(&old_end) {
        s.end = node;
        let mut back: Vec<(f64, f64)> = s.points.iter().rev().copied().collect();
        back = reaimed_over(&back, at, over(old_end));
        back.reverse();
        s.points = back;
    }
    if s.start > s.end {
        s.turn_around();
    }
    s.rescaled(before)
}

/// Whether straightening the ends of the stretches that meet the nodes in `moved` (over `over(node)` metres) makes
/// one of them cross a road it did not cross before: the crossings with the stretches that share no node with it are
/// counted before and after. Only the stretches `judged` accepts are judged.
fn crosses_more_with(
    graph: &RoadGraph,
    moved: &BTreeMap<i64, (i64, (f64, f64))>,
    over: &dyn Fn(i64) -> f64,
    judged: &dyn Fn(&Stretch) -> bool,
) -> bool {
    let kept: BTreeSet<i64> = moved.values().map(|v| v.0).collect();
    let count = |line: &[(f64, f64)], nodes: [i64; 2], own: &str| {
        graph
            .stretches
            .iter()
            .filter(|o| {
                o.id != own
                    && ![o.start, o.end]
                        .iter()
                        .any(|n| nodes.contains(n) || kept.contains(n) || moved.contains_key(n))
            })
            .map(|o| line_crossings(line, &o.points).len())
            .sum::<usize>()
    };
    graph
        .stretches
        .iter()
        .filter(|s| moved.contains_key(&s.start) || moved.contains_key(&s.end))
        .filter(|s| judged(s))
        .any(|s| {
            let now = moved_stretch_with(s, moved, over);
            let nodes = [s.start, s.end];
            count(&now.points, nodes, &s.id) > count(&s.points, nodes, &s.id)
        })
}

fn merge_junctions_if(
    enabled: bool,
    graph: &RoadGraph,
) -> (RoadGraph, Vec<MergedJunction>, Vec<NotMerged>) {
    if !enabled {
        return (graph.clone(), Vec::new(), Vec::new());
    }
    merge_pass(graph, FIRST, false)
}

/// The second pass of the junction merge: pairs of junctions [`JUNCTION_MERGE_M`] to [`STAGGER_MAX_M`] apart
/// (staggered junctions, which cannot both get a junction piece) become one, with the refusals of
/// [`merge_junctions`] and these more: a node in more than one such pair, or a cluster of three or more, is left
/// (reason `"cluster"`); a merged node with more than four arms is not made (`"arms"`); a pair whose connecting
/// stretch runs through both nodes (it continues a road at each, see [`STAGGER_THROUGH_MAX_M`]) and is longer than
/// that is left (`"through"`); no arm that is re-aimed may
/// turn by more than [`STAGGER_BEND_MAX_DEG`] where it is (`"bend"`). The node that stays is the one whose roads rank
/// highest and its roads do not move; the arms of the other are re-aimed over [`JUNCTION_MERGE_M`] or twice the
/// distance moved, whichever is more. Run on its own, whatever [`STAGGER_ENABLED`] says.
#[must_use]
pub fn merge_staggered(graph: &RoadGraph) -> (RoadGraph, Vec<MergedJunction>, Vec<NotMerged>) {
    merge_pass(graph, STAGGERED, true)
}

/// The angle in degrees between the directions of `a` and `b` (0 if one has no direction).
fn angle_between_deg(a: (f64, f64), b: (f64, f64)) -> f64 {
    if a.0.hypot(a.1) <= f64::EPSILON || b.0.hypot(b.1) <= f64::EPSILON {
        return 0.0;
    }
    let cross = a.0 * b.1 - a.1 * b.0;
    let dot = a.0 * b.0 + a.1 * b.1;
    cross.atan2(dot).abs().to_degrees()
}

/// The point `along_m` metres along `points` from the first (the last point if the line is shorter).
fn point_along(points: &[(f64, f64)], along_m: f64) -> Option<(f64, f64)> {
    let mut run = 0.0;
    for pair in points.windows(2) {
        if let [a, b] = pair {
            let len = (b.0 - a.0).hypot(b.1 - a.1);
            if len > 0.0 && run + len >= along_m {
                let t = (along_m - run) / len;
                return Some((a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t));
            }
            run += len;
        }
    }
    points.last().copied()
}

/// The greatest turn in degrees of the arms of `node` (not the stretches inside the cluster) where they are
/// re-aimed over `over_m` metres to end at `to`, measured on what remains if an arm is shorter than that.
fn greatest_bend_deg(
    graph: &RoadGraph,
    cluster: &Cluster,
    node: i64,
    to: (f64, f64),
    over_m: f64,
) -> f64 {
    let mut worst = 0.0_f64;
    for s in graph
        .stretches
        .iter()
        .filter(|s| !(cluster.nodes.contains(&s.start) && cluster.nodes.contains(&s.end)))
    {
        for from_start in [true, false] {
            if (if from_start { s.start } else { s.end }) != node {
                continue;
            }
            let mut points = s.points.clone();
            if !from_start {
                points.reverse();
            }
            let (Some(&first), Some(far)) = (points.first(), point_along(&points, over_m)) else {
                continue;
            };
            let now = reaimed_over(&points, to, over_m);
            if let [a, b, ..] = now.as_slice() {
                worst = worst.max(angle_between_deg(
                    (far.0 - first.0, far.1 - first.1),
                    (b.0 - a.0, b.1 - a.1),
                ));
            }
        }
    }
    worst
}

/// The length each node of `here` that goes is re-aimed over: [`JUNCTION_MERGE_M`], or in the staggered pass that or
/// twice the distance to `at` if that is more.
fn reaim_lengths(
    facts: &NodeFacts,
    here: &BTreeMap<i64, (i64, (f64, f64))>,
    at: (f64, f64),
    stagger: bool,
) -> BTreeMap<i64, f64> {
    here.keys()
        .map(|&n| {
            let far = facts
                .at
                .get(&n)
                .map_or(0.0, |p| (p.0 - at.0).hypot(p.1 - at.1));
            let over = if stagger {
                JUNCTION_MERGE_M.max(2.0 * far)
            } else {
                JUNCTION_MERGE_M
            };
            (n, over)
        })
        .collect()
}

/// Why a pair of the staggered pass is not merged beyond the refusals of the first pass: more than four arms or a
/// bend over [`STAGGER_BEND_MAX_DEG`] (`over_m` the re-aim length of each node that goes), or a connecting stretch
/// longer than [`STAGGER_THROUGH_MAX_M`] that is the through road at both ends (`through`: the chain rule's pairs).
fn stagger_refusal(
    graph: &RoadGraph,
    facts: &NodeFacts,
    cluster: &Cluster,
    here: &BTreeMap<i64, (i64, (f64, f64))>,
    over_m: &BTreeMap<i64, f64>,
    through: &BTreeMap<(usize, bool), (usize, bool)>,
) -> Option<&'static str> {
    let inside = graph
        .stretches
        .iter()
        .filter(|s| cluster.nodes.contains(&s.start) && cluster.nodes.contains(&s.end))
        .count();
    let ends: usize = cluster
        .nodes
        .iter()
        .map(|n| facts.degree.get(n).copied().unwrap_or(0))
        .sum();
    if ends.saturating_sub(2 * inside) > 4 {
        return Some("arms");
    }
    let runs_through = graph.stretches.iter().enumerate().any(|(i, s)| {
        cluster.nodes.contains(&s.start)
            && cluster.nodes.contains(&s.end)
            && known_less(STAGGER_THROUGH_MAX_M, polyline_length(&s.points))
            && through.contains_key(&(i, true))
            && through.contains_key(&(i, false))
    });
    if runs_through {
        return Some("through");
    }
    here.iter()
        .any(|(&n, &(_, to))| {
            let over = over_m.get(&n).copied().unwrap_or(JUNCTION_MERGE_M);
            greatest_bend_deg(graph, cluster, n, to, over) > STAGGER_BEND_MAX_DEG
        })
        .then_some("bend")
}

/// The chain rule's pairs of stretch ends ([`through_arms`]) for the staggered pass, nothing for the first.
fn through_if(stagger: bool, graph: &RoadGraph) -> BTreeMap<(usize, bool), (usize, bool)> {
    if stagger {
        through_arms(graph)
    } else {
        BTreeMap::new()
    }
}

/// One pass of the junction merge over the clusters of `reach`; `stagger` makes it the second pass (pairs only, at
/// most four arms, bend limit, re-aiming over twice the move).
fn merge_pass(
    graph: &RoadGraph,
    reach: Reach,
    stagger: bool,
) -> (RoadGraph, Vec<MergedJunction>, Vec<NotMerged>) {
    let order = by_id(graph);
    let facts = node_facts(graph, &order, reach.max_m);
    let clusters = clusters_of(graph, &facts, reach);
    let through = through_if(stagger, graph);
    let mut merged = Vec::new();
    let mut not_merged = Vec::new();
    // node -> the node that stays and its place
    let mut moved: BTreeMap<i64, (i64, (f64, f64))> = BTreeMap::new();
    // node -> the length its roads are re-aimed over
    let mut overs: BTreeMap<i64, f64> = BTreeMap::new();
    let mut removed_ids: BTreeSet<String> = BTreeSet::new();
    for cluster in clusters.values() {
        let places: Vec<(f64, f64)> = cluster
            .nodes
            .iter()
            .filter_map(|n| facts.at.get(n).copied())
            .collect();
        let verdict = (if stagger && cluster.nodes.len() > 2 {
            Err("cluster")
        } else {
            judge(graph, &facts, cluster, reach)
        })
        .and_then(|kept| {
            let at = *facts.at.get(&kept).ok_or("a junction has no place")?;
            let here: BTreeMap<i64, (i64, (f64, f64))> = cluster
                .nodes
                .iter()
                .filter(|&&n| n != kept)
                .map(|&n| (n, (kept, at)))
                .collect();
            let over_m = reaim_lengths(&facts, &here, at, stagger);
            let over = |n: i64| over_m.get(&n).copied().unwrap_or(JUNCTION_MERGE_M);
            if stagger
                && let Some(reason) =
                    stagger_refusal(graph, &facts, cluster, &here, &over_m, &through)
            {
                return Err(reason);
            }
            if crosses_more_with(graph, &here, &over, &|_| true) {
                return Err("a straightened road would cross another road");
            }
            Ok((kept, at, here, over_m))
        });
        match verdict {
            Err(reason) => not_merged.push(NotMerged {
                nodes: cluster.nodes.iter().copied().collect(),
                reason,
                at: mean_of(&places),
            }),
            Ok((kept, at, here, over_m)) => {
                let removed: Vec<String> = order
                    .iter()
                    .filter_map(|&i| graph.stretches.get(i))
                    .filter(|s| cluster.nodes.contains(&s.start) && cluster.nodes.contains(&s.end))
                    .map(|s| s.id.clone())
                    .collect();
                merged.push(MergedJunction {
                    kept,
                    merged: here.keys().copied().collect(),
                    removed: removed.clone(),
                    at,
                });
                removed_ids.extend(removed);
                moved.extend(here);
                overs.extend(over_m);
            }
        }
    }
    if merged.is_empty() {
        return (graph.clone(), merged, not_merged);
    }
    let over = |n: i64| overs.get(&n).copied().unwrap_or(JUNCTION_MERGE_M);
    let stretches: Vec<Stretch> = graph
        .stretches
        .iter()
        .filter(|s| !removed_ids.contains(&s.id))
        .map(|s| moved_stretch_with(s, &moved, &over))
        .collect();
    merged.sort_by_key(|m| m.kept);
    let out = rebuilt(stretches);
    // short pairs that the merge made (a straightened road got shorter): reported, not merged again, so that a
    // cluster never grows past what was measured on the input
    let after = node_facts(&out, &by_id(&out), reach.max_m);
    for cluster in clusters_of(&out, &after, reach).values() {
        if not_merged
            .iter()
            .any(|n| cluster.nodes.iter().all(|c| n.nodes.contains(c)))
        {
            continue;
        }
        let places: Vec<(f64, f64)> = cluster
            .nodes
            .iter()
            .filter_map(|n| after.at.get(n).copied())
            .collect();
        not_merged.push(NotMerged {
            nodes: cluster.nodes.iter().copied().collect(),
            reason: "junctions that a merge made close to each other",
            at: mean_of(&places),
        });
    }
    (out, merged, not_merged)
}

/// Step 4: a junction on the end of a bridge is moved [`APPROACH_M`] off the deck (see the module `approach`).
#[must_use]
pub fn make_approaches(graph: &RoadGraph) -> (RoadGraph, Vec<Approach>, Vec<NoApproach>) {
    make_approaches_if(APPROACHES_ENABLED, graph)
}

fn make_approaches_if(
    enabled: bool,
    graph: &RoadGraph,
) -> (RoadGraph, Vec<Approach>, Vec<NoApproach>) {
    if !enabled {
        return (graph.clone(), Vec::new(), Vec::new());
    }
    approach::make_approaches(graph)
}

/// The length of the drivable stretches, in metres.
fn drivable_m(graph: &RoadGraph) -> f64 {
    graph
        .stretches
        .iter()
        .filter(|s| s.drivable)
        .map(|s| polyline_length(&s.points))
        .sum()
}

/// Cleans the graph: sidepaths, stubs, close junctions and bridge approaches, in this order. `widths` is the
/// road width of a family and `cell_m` the cell of the terrain, both in map metres. The report's `roundabouts`
/// are left empty; whoever collapsed the roundabouts sets them.
#[must_use]
pub fn clean(
    graph: &RoadGraph,
    widths: &dyn Fn(Family) -> f64,
    cell_m: f64,
) -> (RoadGraph, CleanReport) {
    clean_with(graph, widths, cell_m, &[])
}

/// [`clean`] with lots: the roads inside the `groups` are taken out first and the access roads cut at the lot's edge
/// (step 0, see [`drop_lot_roads`]); the stub step then leaves every node the lot step left with one stretch alone
/// ([`LotStep::entries`]: the new ends of the cut access roads and the nodes where a removed road met one road). The
/// connected components are counted with each group as one node ([`components_with`]), and
/// [`CleanReport::components_by_step`] has the lot step as its first entry. Without groups this is [`clean`]
/// exactly: the lot step is not run and the report has no lot entry.
#[must_use]
pub fn clean_with(
    graph: &RoadGraph,
    widths: &dyn Fn(Family) -> f64,
    cell_m: f64,
    groups: &[LotGroup],
) -> (RoadGraph, CleanReport) {
    clean_with_switches(graph, widths, cell_m, groups, Switches::DEFAULT)
}

/// The square-join step after [`clean_with_switches`] ([`square::square_joins`]): the graph with the side roads bent
/// to meet their through road square, the report with `squared` and `not_squared` filled in, the length of the
/// drivable roads after the step and one entry more in `components_by_step`. `radius` is the radius of the
/// tightest arc of a family, `None` for a family without an arc.
#[must_use]
pub fn square_into(
    graph: &RoadGraph,
    mut report: CleanReport,
    radius: &dyn Fn(Family) -> Option<f64>,
) -> (RoadGraph, CleanReport) {
    let (out, squared, not_squared) = square_joins(graph, radius);
    report.squared = squared;
    report.not_squared = not_squared;
    report.components_by_step.push(components(&out));
    report.drivable_m_after = drivable_m(&out);
    (out, report)
}

/// The switches of the simplification steps, as arguments (the constants are read only by [`clean_with`]). For
/// tests and measurement: there is no command line or project option for them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "one independent switch for each step"
)]
pub struct Switches {
    /// The traffic island step (`ISLANDS_ENABLED`).
    pub islands: bool,
    /// The step that drops short loops back to the same road (`BYPASSES_ENABLED`).
    pub bypasses: bool,
    /// The step that merges the two carriageways of a divided road (`CARRIAGEWAYS_ENABLED`).
    pub carriageways: bool,
    /// The staggered junction pass after the junction merge (`STAGGER_ENABLED`).
    pub stagger: bool,
    /// The square-join step (`SQUARE_ENABLED`). [`clean_with_switches`] does not read it: the step needs the
    /// catalogue and is run by the export with [`square_into`].
    pub square: bool,
}

impl Switches {
    /// The switches as the constants say.
    pub const DEFAULT: Switches = Switches {
        islands: ISLANDS_ENABLED,
        bypasses: BYPASSES_ENABLED,
        carriageways: CARRIAGEWAYS_ENABLED,
        stagger: STAGGER_ENABLED,
        square: SQUARE_ENABLED,
    };
}

/// The junction merge and, if `stagger`, the staggered pass after it: the graph after the first, the graph after
/// both, and the reports of both.
fn merge_steps(
    graph: &RoadGraph,
    stagger: bool,
) -> (RoadGraph, RoadGraph, Vec<MergedJunction>, Vec<NotMerged>) {
    let (first, mut merged, mut not_merged) = merge_junctions(graph);
    if !stagger {
        return (first.clone(), first, merged, not_merged);
    }
    let (second, merged2, not_merged2) = merge_staggered(&first);
    merged.extend(merged2);
    not_merged.extend(not_merged2);
    (first, second, merged, not_merged)
}

/// [`clean_with`] with the switches of the simplification steps as an argument, for tests and measurement.
#[must_use]
pub fn clean_with_switches(
    graph: &RoadGraph,
    widths: &dyn Fn(Family) -> f64,
    cell_m: f64,
    groups: &[LotGroup],
    on: Switches,
) -> (RoadGraph, CleanReport) {
    // Railways get none of the steps (no sidepath, stub, merged junction, planning or smoothing): they are put aside, and
    // put back as they were. Their joining into stretches and the cut at the map's edge were made when the graph was built.
    if graph
        .stretches
        .iter()
        .any(|s| s.family.line_kind() == LineKind::Rail)
    {
        let (roads, rails) = split_rails(graph);
        let (cleaned, report) = clean_roads_with_switches(&roads, widths, cell_m, groups, on);
        return (join_rails(&cleaned, &rails), report);
    }
    clean_roads_with_switches(graph, widths, cell_m, groups, on)
}

/// [`clean_with_switches`] for a graph of roads only.
fn clean_roads_with_switches(
    graph: &RoadGraph,
    widths: &dyn Fn(Family) -> f64,
    cell_m: f64,
    groups: &[LotGroup],
    on: Switches,
) -> (RoadGraph, CleanReport) {
    let islands_on = on.islands;
    let step = if groups.is_empty() {
        LotStep {
            graph: graph.clone(),
            dropped: Vec::new(),
            access: Vec::new(),
            unchanged: Vec::new(),
            through: Vec::new(),
            entries: BTreeSet::new(),
        }
    } else {
        drop_lot_roads(graph, groups)
    };
    let graph0 = &step.graph;
    let protected = &step.entries;
    let (graph0b, carriageways, carriageways_kept) = if on.carriageways {
        merge_carriageways(graph0, widths, cell_m)
    } else {
        (graph0.clone(), Vec::new(), Vec::new())
    };
    let (graph1, sidepaths, sidepaths_kept) = drop_sidepaths(&graph0b, widths, cell_m);
    let (graph2, stubs, specks) = stubs_and_specks_if(STUBS_ENABLED, &graph1, widths, protected);
    let (graph2b, islands, islands_kept) = if islands_on {
        collapse_islands(&graph2, widths)
    } else {
        (graph2.clone(), Vec::new(), Vec::new())
    };
    let (graph_loops, loops, loops_kept) = if on.bypasses {
        drop_bypasses(&graph2b, protected)
    } else {
        (graph2b.clone(), Vec::new(), Vec::new())
    };
    let (graph_merged, graph3, merged, not_merged) = merge_steps(&graph_loops, on.stagger);
    let (graph4, approaches, no_approach) = make_approaches(&graph3);
    let mut steps: Vec<&RoadGraph> = if groups.is_empty() {
        Vec::new()
    } else {
        vec![graph0]
    };
    if on.carriageways {
        steps.push(&graph0b);
    }
    steps.extend([&graph1, &graph2]);
    if islands_on {
        steps.push(&graph2b);
    }
    if on.bypasses {
        steps.push(&graph_loops);
    }
    steps.push(&graph_merged);
    if on.stagger {
        steps.push(&graph3);
    }
    steps.push(&graph4);
    // the graph before, the graph after, then the graph after each step
    let counted = components_each(
        &[graph, &graph4]
            .into_iter()
            .chain(steps)
            .collect::<Vec<_>>(),
        groups,
    );
    let (components_before, components_after) = (counted.first().copied(), counted.get(1).copied());
    let report = CleanReport {
        carriageways,
        carriageways_kept,
        sidepaths,
        sidepaths_kept,
        stubs,
        islands,
        islands_kept,
        bypasses: loops,
        bypasses_kept: loops_kept,
        merged,
        not_merged,
        specks,
        approaches,
        no_approach,
        squared: Vec::new(),
        not_squared: Vec::new(),
        roundabouts: Vec::new(),
        junctions_in_lots: lot::junctions_removed(graph, graph0, &step.dropped),
        lot_through_kept: step.through.len(),
        lot_through: step.through.clone(),
        lot_roads: step.dropped.clone(),
        lot_access: step.access.clone(),
        lots_split: step.unchanged.clone(),
        lot_entries_lost: lost_entries(&graph4, &step.access),
        lot_access_unplaced: Vec::new(),
        components_before: components_before.unwrap_or_default(),
        components_after: components_after.unwrap_or_default(),
        components_by_step: counted.iter().skip(2).copied().collect(),
        drivable_m_before: drivable_m(graph),
        drivable_m_after: drivable_m(&graph4),
    };
    (graph4, report)
}

#[cfg(test)]
mod tests {
    //! The switches of the steps are constants, so the switched-off path is tested on the private variants.
    use super::*;

    fn graph() -> RoadGraph {
        RoadGraph {
            stretches: vec![Stretch {
                service: false,
                id: "1:1-2".to_string(),
                family: Family::Asf3,
                drivable: true,
                bridge: false,
                tunnel: false,
                roundabout: false,
                layer: 0,
                points: vec![(0.0, 0.0), (5.0, 0.0)],
                start: 1,
                end: 2,
                bridge_kind: None,
                bridge_offset: 0.0,
                use_sidepath: false,
                oneway: crate::features::Oneway::No,
                paved_m: 0.0,
                unpaved_m: 0.0,
                held: false,
                plan: false,
                earthwork: true,
                link: false,
                unclassified: false,
                small_street: false,
                look: crate::catalog::RoadLook::Own,
                path: false,
                ways: Vec::new(),
            }],
            crossings: Vec::new(),
        }
    }

    fn with_stub_and_close_junctions() -> RoadGraph {
        let stretch = |id: &str, family, drivable, points: Vec<(f64, f64)>, start, end| Stretch {
            id: id.to_string(),
            family,
            drivable,
            points,
            start,
            end,
            ..graph().stretches[0].clone()
        };
        let mut stretches = vec![
            stretch(
                "1:1-2",
                Family::Asf1,
                true,
                vec![(0.0, 0.0), (50.0, 0.0)],
                1,
                2,
            ),
            stretch(
                "1:2-3",
                Family::Asf1,
                true,
                vec![(50.0, 0.0), (54.0, 0.0)],
                2,
                3,
            ),
            stretch(
                "1:3-4",
                Family::Asf1,
                true,
                vec![(54.0, 0.0), (100.0, 0.0)],
                3,
                4,
            ),
            stretch(
                "2:2-5",
                Family::Grav,
                true,
                vec![(50.0, 0.0), (50.0, 40.0)],
                2,
                5,
            ),
            stretch(
                "3:3-6",
                Family::Grav,
                true,
                vec![(54.0, 0.0), (54.0, -40.0)],
                3,
                6,
            ),
            stretch(
                "4:4-7",
                Family::Mud,
                false,
                vec![(100.0, 0.0), (100.0, 3.0)],
                4,
                7,
            ),
        ];
        stretches.sort_by(|a, b| a.id.cmp(&b.id));
        let crossings = crossings_of(&stretches);
        RoadGraph {
            stretches,
            crossings,
        }
    }

    #[test]
    fn a_step_that_is_switched_off_returns_the_graph_unchanged_though_it_would_change_it() {
        let g = with_stub_and_close_junctions();
        let w = |f: Family| f.width_m();
        let (out, stubs, specks) = stubs_and_specks_if(true, &g, &w, &BTreeSet::new());
        assert_eq!((stubs.len(), specks.len(), out.stretches.len()), (1, 0, 5));
        let (out, stubs, specks) = stubs_and_specks_if(false, &g, &w, &BTreeSet::new());
        assert_eq!((&out, stubs.len(), specks.len()), (&g, 0, 0));
        let (out, merged, _) = merge_junctions_if(true, &g);
        assert_eq!((merged.len(), out.stretches.len()), (1, 5));
        let (out, merged, not_merged) = merge_junctions_if(false, &g);
        assert_eq!((&out, merged.len(), not_merged.len()), (&g, 0, 0));
    }

    /// A road and a gravel road that runs 5 m beside it for 100 m, free at both ends.
    fn with_a_sidepath() -> RoadGraph {
        let stretch = |id: &str, family, points: Vec<(f64, f64)>, start, end| Stretch {
            id: id.to_string(),
            family,
            points,
            start,
            end,
            ..graph().stretches[0].clone()
        };
        let stretches = vec![
            stretch("1:1-2", Family::Asf3, vec![(0.0, 0.0), (100.0, 0.0)], 1, 2),
            stretch("2:3-4", Family::Grav, vec![(0.0, 5.0), (100.0, 5.0)], 3, 4),
        ];
        let crossings = crossings_of(&stretches);
        RoadGraph {
            stretches,
            crossings,
        }
    }

    #[test]
    fn the_sidepath_step_that_is_switched_off_returns_the_graph_unchanged_though_it_would_change_it()
     {
        let g = with_a_sidepath();
        let w = |f: Family| f.width_m();
        let (out, dropped, kept) = drop_sidepaths_if(true, &g, &w, 4.0);
        assert_eq!((out.stretches.len(), dropped.len(), kept.len()), (1, 1, 0));
        let (out, dropped, kept) = drop_sidepaths_if(false, &g, &w, 4.0);
        assert_eq!((&out, dropped.len(), kept.len()), (&g, 0, 0));
    }

    /// A 40 m deck from the origin east that ends in a T at x = 40.
    fn with_a_deck_that_ends_in_a_t() -> RoadGraph {
        let stretch = |id: &str, bridge, points: Vec<(f64, f64)>, start, end| Stretch {
            id: id.to_string(),
            family: Family::Asf3,
            bridge,
            points,
            start,
            end,
            ..graph().stretches[0].clone()
        };
        let stretches = vec![
            stretch("1:1-2", true, vec![(0.0, 0.0), (40.0, 0.0)], 1, 2),
            stretch("2:2-5", false, vec![(40.0, 0.0), (40.0, -50.0)], 2, 5),
            stretch("2:2-6", false, vec![(40.0, 0.0), (40.0, 50.0)], 2, 6),
        ];
        let crossings = crossings_of(&stretches);
        RoadGraph {
            stretches,
            crossings,
        }
    }

    #[test]
    fn the_approach_step_that_is_switched_off_returns_the_graph_unchanged_though_it_would_change_it()
     {
        let g = with_a_deck_that_ends_in_a_t();
        let (out, report, none) = make_approaches_if(true, &g);
        assert_eq!((report.len(), none.len(), out.stretches.len()), (1, 0, 4));
        let (out, report, none) = make_approaches_if(false, &g);
        assert_eq!((&out, report.len(), none.len()), (&g, 0, 0));
    }

    /// The through road of `triangle_t` with a side road that splits into two legs around a slip triangle.
    fn with_a_slip_triangle() -> RoadGraph {
        let stretch = |id: &str, family, points: Vec<(f64, f64)>, start, end| Stretch {
            id: id.to_string(),
            family,
            points,
            start,
            end,
            ..graph().stretches[0].clone()
        };
        let mut stretches = vec![
            stretch("1:1-2", Family::Asf1, vec![(0.0, -50.0), (0.0, -5.0)], 1, 2),
            stretch("1:2-3", Family::Asf1, vec![(0.0, -5.0), (0.0, 5.0)], 2, 3),
            stretch("1:3-4", Family::Asf1, vec![(0.0, 5.0), (0.0, 50.0)], 3, 4),
            stretch(
                "2:5-6",
                Family::Asf2,
                vec![(-60.0, 0.0), (-12.0, 0.0)],
                5,
                6,
            ),
            stretch("3:6-2", Family::Asf2, vec![(-12.0, 0.0), (0.0, -5.0)], 6, 2),
            stretch("4:6-3", Family::Asf2, vec![(-12.0, 0.0), (0.0, 5.0)], 6, 3),
        ];
        stretches.sort_by(|a, b| a.id.cmp(&b.id));
        let crossings = crossings_of(&stretches);
        RoadGraph {
            stretches,
            crossings,
        }
    }

    #[test]
    fn the_island_step_runs_between_the_stubs_and_the_merge() {
        let g = with_a_slip_triangle();
        let w = |f: Family| f.width_m();
        let (_, off) = clean_with_switches(
            &g,
            &w,
            4.0,
            &[],
            Switches {
                islands: false,
                bypasses: false,
                carriageways: false,
                stagger: false,
                square: false,
            },
        );
        let (out, on) = clean_with_switches(
            &g,
            &w,
            4.0,
            &[],
            Switches {
                islands: true,
                bypasses: false,
                carriageways: false,
                stagger: false,
                square: false,
            },
        );
        assert_eq!((off.islands.len(), off.components_by_step.len()), (0, 4));
        assert_eq!((on.islands.len(), on.components_by_step.len()), (1, 5));
        assert!(out.stretches.len() < g.stretches.len());
        assert_eq!(clean_with(&g, &w, 4.0, &[]).1.islands.len(), 1);
    }

    fn with_a_divided_road() -> RoadGraph {
        let stretch = |id: &str, start, end, points: Vec<(f64, f64)>| Stretch {
            id: id.to_string(),
            family: Family::Asf1,
            oneway: crate::features::Oneway::Forward,
            points,
            start,
            end,
            ..graph().stretches[0].clone()
        };
        let mut stretches = vec![
            stretch("1:1-2", 1, 2, vec![(0.0, 3.0), (100.0, 3.0)]),
            stretch("2:3-4", 3, 4, vec![(100.0, -3.0), (0.0, -3.0)]),
        ];
        stretches.sort_by(|a, b| a.id.cmp(&b.id));
        let crossings = crossings_of(&stretches);
        RoadGraph {
            stretches,
            crossings,
        }
    }

    #[test]
    fn the_carriageway_step_runs_after_the_lot_step_and_before_the_sidepaths() {
        let g = with_a_divided_road();
        let w = |f: Family| f.width_m();
        let switches = |carriageways| Switches {
            islands: false,
            bypasses: false,
            carriageways,
            stagger: false,
            square: false,
        };
        let (_, off) = clean_with_switches(&g, &w, 4.0, &[], switches(false));
        let (out, on) = clean_with_switches(&g, &w, 4.0, &[], switches(true));
        assert_eq!(
            (off.carriageways.len(), off.components_by_step.len()),
            (0, 4)
        );
        assert_eq!((on.carriageways.len(), on.components_by_step.len()), (1, 5));
        assert_eq!(out.stretches.len(), 1);
        assert_eq!(clean_with(&g, &w, 4.0, &[]).1.carriageways.len(), 0);
    }

    fn with_staggered_junctions() -> RoadGraph {
        let stretch = |id: &str, start, end, points: Vec<(f64, f64)>| Stretch {
            id: id.to_string(),
            family: Family::Asf1,
            points,
            start,
            end,
            ..graph().stretches[0].clone()
        };
        let mut stretches = vec![
            stretch("1:1-2", 1, 2, vec![(-100.0, 0.0), (-5.0, 0.0)]),
            stretch("1:2-3", 2, 3, vec![(-5.0, 0.0), (5.0, 0.0)]),
            stretch("1:3-4", 3, 4, vec![(5.0, 0.0), (100.0, 0.0)]),
            stretch("2:2-5", 2, 5, vec![(-5.0, 0.0), (-5.0, 60.0)]),
            stretch("3:3-6", 3, 6, vec![(5.0, 0.0), (5.0, -60.0)]),
        ];
        stretches.sort_by(|a, b| a.id.cmp(&b.id));
        let crossings = crossings_of(&stretches);
        RoadGraph {
            stretches,
            crossings,
        }
    }

    #[test]
    fn the_staggered_pass_runs_after_the_merge_and_adds_its_reports() {
        let g = with_staggered_junctions();
        let w = |f: Family| f.width_m();
        let switches = |stagger| Switches {
            islands: false,
            bypasses: false,
            carriageways: false,
            stagger,
            square: false,
        };
        let (_, off) = clean_with_switches(&g, &w, 4.0, &[], switches(false));
        let (out, on) = clean_with_switches(&g, &w, 4.0, &[], switches(true));
        assert_eq!((off.merged.len(), off.components_by_step.len()), (0, 4));
        assert_eq!((on.merged.len(), on.components_by_step.len()), (1, 5));
        assert_eq!(out.stretches.len(), 4);
        assert_eq!(clean_with(&g, &w, 4.0, &[]).1.merged.len(), 1);
    }
}
