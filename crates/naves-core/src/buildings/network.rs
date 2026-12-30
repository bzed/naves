// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The roads that change with the buildings (design 6.6): the list of changes and how it is applied to the road graph,
//! and the rules that fill it: the grey roads inside villages and towns, and those that follow the choice of the
//! buildings (`served`).
//!
//! All lengths along a stretch are map metres from its start, as the stretch was before any change.

use std::collections::{BTreeMap, BTreeSet};

use rstar::primitives::{GeomWithData, Rectangle};
use rstar::{AABB, RTree};

use super::read::boxed;
use super::{Group, GroupKind, Site};
use crate::catalog::{Family, LineKind, RoadLook};
use crate::features::{Feature, FeatureKind};
use crate::flat::{LIMIT, Point, Rect};
use crate::netclean::{SPECK_M, rebuilt};
use crate::project::Scale;
use crate::rail::along_line;
use crate::reroute::PLAN_CROSSING_END_M;
use crate::roadnet::{
    Chain, EPS_M, RoadGraph, Stretch, angle_between, chains, first_free_node, polyline_length,
    rings, slice_points,
};
use crate::surround::{BuiltLine, LineKind as BuiltLineKind, ring_contains, segment_distance};

mod apart;
mod grown;
mod narrow;
mod served;

/// The search for the lines near a building, which the sides of the streets ask with another reach
/// ([`super::feet`]).
pub(crate) use served::Lines;

pub use apart::{
    LANDMARK_REACH_M, Landmark, PATH_APART_M, PATH_SHARE, STREET_APART_M, apart_paths,
    apart_streets, dead_ends,
};
pub use grown::{
    Ending, GrownNet, HOMES_CELL_M, Homes, LOOP_LOOK_M, LOOP_MIN_M, LOOP_TIMES, NetInput, PlaceNet,
    REALITY_SHARE, grown_net, metres_near,
};
pub use narrow::{NARROW_M, NarrowBlocks, narrow_blocks};
pub use served::{
    Served, StreetClass, at_lots, driveways, exempt, farm_roads, service_roads, street_classes,
};

/// So near to a building of a village or town, in real metres from the wall, a road is inside.
const INSIDE_M: f64 = 40.0;
/// A shorter gap between two parts inside, in real metres along the road, is grey too.
const GAP_M: f64 = 200.0;
/// A shorter part, in map metres along the road, keeps the colour of the road around it, and so does a shorter road that
/// joins only roads of the other colour.
const SHORT_M: f64 = 50.0;
/// An edge nearer than this to an end of its stretch, in map metres, moves to that end.
const END_M: f64 = 25.0;
/// A closed loop shorter than this, in map metres, is of one colour: split, it would no longer be found as a turning
/// loop that is too small to be built ([`crate::roadnet::collapse_small_rings`]).
const LOOP_M: f64 = 200.0;
/// An edge moves by up to twice this, in map metres, away from a place where the road turns back.
const HAIRPIN_STEP_M: f64 = 5.0;

/// A part of a line, in metres along it.
type Part = (f64, f64);

/// Why a road is changed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RoadRule {
    /// Every 7 m road inside a village or town is laid with the grey pieces.
    GreyRoad,
    /// A road that ends in a farm or hamlet is gravel.
    FarmRoad,
    /// A service road stays only as far as something needs it.
    ServiceRoad,
    /// A driveway stays only up to a building that stays.
    Driveway,
    /// A street that leaves a block too narrow for houses goes.
    NarrowBlock,
    /// Two streets of a village or a town are too close together for the scale the map is built at.
    StreetApart,
    /// A dead end of a small street that no chosen building has as its nearest street goes, or is cut back.
    DeadEnd,
    /// A path of a village or a town that runs beside a road or another path goes.
    PathApart,
    /// A street of a village or a town that the study of the net grown up from the main roads takes away.
    StreetNet,
}

impl RoadRule {
    /// The name in the report.
    #[must_use]
    pub fn id(self) -> &'static str {
        match self {
            Self::GreyRoad => "grey_road",
            Self::FarmRoad => "farm_road",
            Self::ServiceRoad => "service_road",
            Self::Driveway => "driveway",
            Self::NarrowBlock => "narrow_block",
            Self::StreetApart => "street_apart",
            Self::DeadEnd => "dead_end",
            Self::PathApart => "path_apart",
            Self::StreetNet => "street_net",
        }
    }
}

/// The name in the report of the rule that makes town streets small ([`crate::features::small_streets`]).
const SMALL_STREET: &str = "small_street";

/// What stays of a stretch.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Extent {
    /// Nothing.
    Remove,
    /// Only this part. An empty part removes the stretch; one that is no number changes nothing.
    Cut {
        /// Where it starts.
        from_m: f64,
        /// Where it ends.
        to_m: f64,
    },
}

/// What changes on one stretch.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct StretchChange {
    /// It becomes gravel.
    pub gravel: Option<RoadRule>,
    /// It is removed or cut.
    pub extent: Option<(RoadRule, Extent)>,
    /// The parts laid with the grey pieces ([`RoadRule::GreyRoad`]). One with an end that is not finite is left out.
    pub grey: Vec<(f64, f64)>,
}

/// The changes of the roads and driveways.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct RoadChanges {
    /// By the ids of the stretches of [`crate::roadnet::build_graph`].
    pub stretches: BTreeMap<String, StretchChange>,
    /// What stays of the driveways, by the ids of their features ([`Feature::id`]), in metres along the points of the
    /// feature. [`apply`] does not read them: a driveway is a painted path and in no road graph. [`cut_driveways`]
    /// does.
    pub driveways: BTreeMap<String, Extent>,
}

impl RoadChanges {
    /// Adds what `other` changes to this list: the grey parts of the small streets, which are decided before the plan,
    /// and the roads and driveways the buildings change.
    ///
    /// What this list already says of a stretch or of a driveway stays — it was decided first — and what is new is
    /// added. The grey parts of both are one list, in ascending order and without a part that is in it twice. A change
    /// of neither kind that is in `other` (a [`StretchChange`] of defaults) adds no entry to this list.
    pub fn merge(&mut self, other: &RoadChanges) {
        for (id, change) in &other.stretches {
            if change == &StretchChange::default() {
                continue;
            }
            let mine = self.stretches.entry(id.clone()).or_default();
            if mine.gravel.is_none() {
                mine.gravel = change.gravel;
            }
            if mine.extent.is_none() {
                mine.extent = change.extent;
            }
            if !change.grey.is_empty() {
                let mut grey = std::mem::take(&mut mine.grey);
                grey.extend(change.grey.iter().copied());
                mine.grey = joined(grey, 0.0);
            }
        }
        for (id, extent) in &other.driveways {
            self.driveways.entry(id.clone()).or_insert(*extent);
        }
    }
}

/// A road that changed, for the report.
#[derive(Debug, Clone, PartialEq)]
pub struct ChangedRoad {
    /// The way: `osm/way/<id>` or `user/way/<n>`.
    pub road: String,
    /// Its name.
    pub name: Option<String>,
    /// The metres each rule changed, by rule.
    pub rules: BTreeMap<&'static str, f64>,
}

/// `parts` in ascending order, those less than `gap` apart made one. Empty parts are left out.
fn joined(parts: impl IntoIterator<Item = Part>, gap: f64) -> Vec<Part> {
    let mut sorted: Vec<Part> = parts.into_iter().filter(|(a, b)| b - a > EPS_M).collect();
    sorted.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.total_cmp(&b.1)));
    let mut out: Vec<Part> = Vec::new();
    for (from, to) in sorted {
        match out.last_mut() {
            Some(last) if from - last.1 < gap.max(EPS_M) => last.1 = last.1.max(to),
            _ => out.push((from, to)),
        }
    }
    out
}

/// What of `parts` lies between two places. A part with an end that is not finite is left out.
fn clipped(parts: &[Part], (low, high): Part) -> impl Iterator<Item = Part> + '_ {
    parts
        .iter()
        .filter(|(from, to)| from.is_finite() && to.is_finite())
        .map(move |&(from, to)| (from.max(low), to.min(high)))
}

/// The length of `parts` together.
fn sum(parts: &[Part]) -> f64 {
    parts.iter().map(|(from, to)| to - from).sum()
}

/// Whether the colour never changes on a stretch: a deck, a tunnel, a part of a roundabout and a small loop.
fn is_whole(s: &Stretch, total: f64) -> bool {
    s.bridge || s.tunnel || s.roundabout || (s.start == s.end && total < LOOP_M)
}

/// What a change makes of a stretch.
struct Outcome {
    /// What stays of it.
    kept: Part,
    gravel: Option<RoadRule>,
    /// The grey parts of what stays, ascending and apart from each other.
    grey: Vec<Part>,
}

/// What `change` makes of `s`, None if nothing of it stays. A held road stays as it is.
fn outcome(s: &Stretch, change: &StretchChange) -> Option<Outcome> {
    let total = polyline_length(&s.points);
    let mut kept = (0.0, total);
    if s.held {
        return Some(Outcome {
            kept,
            gravel: None,
            grey: Vec::new(),
        });
    }
    match change.extent {
        Some((_, Extent::Remove)) => return None,
        Some((_, Extent::Cut { from_m, to_m })) if from_m.is_finite() && to_m.is_finite() => {
            kept = (from_m.max(0.0), to_m.min(total));
            if kept.1 - kept.0 <= EPS_M {
                return None;
            }
        }
        _ => {}
    }
    // only the 7 m family has grey pieces
    let grey = if change.gravel.is_some() || s.family != Family::Asf3 {
        Vec::new()
    } else {
        joined(clipped(&change.grey, kept), 0.0)
    };
    let grey = match grey[..] {
        [] => grey,
        // the edge moves to the nearer end
        _ if is_whole(s, total) && 2.0 * sum(&grey) < kept.1 - kept.0 => Vec::new(),
        _ if is_whole(s, total) => vec![kept],
        _ => grey,
    };
    Some(Outcome {
        kept,
        gravel: change.gravel,
        grey,
    })
}

/// The graph with the changes made, for right after [`crate::roadnet::build_graph`] and
/// [`crate::roadnet::split_rails`], before anything else reads it.
///
/// Of one stretch, a removal wins over everything else; then it is cut; then it becomes gravel, which also makes it no
/// small street and drops its grey parts; then it is split at the ends of the grey parts. The parts of a split stretch
/// are `<id>`, `<id>/look1`, `<id>/look2` in its direction. A bridge, a tunnel, a part of a roundabout and a small loop
/// are never split: they are grey if at least half of what stays of them is. New ends get node ids above all others, in
/// the order of the stretch ids and along each stretch. A held road is never changed. Changes that name no stretch are
/// ignored; without changes the graph is the same.
#[must_use]
pub fn apply(graph: &RoadGraph, changes: &RoadChanges) -> RoadGraph {
    if changes.stretches.is_empty() {
        return graph.clone();
    }
    let mut next = first_free_node(graph);
    let mut new_node = || {
        let node = next;
        next = next.saturating_add(1);
        node
    };
    let mut stretches = Vec::with_capacity(graph.stretches.len());
    for s in &graph.stretches {
        let Some(change) = changes.stretches.get(&s.id) else {
            stretches.push(s.clone());
            continue;
        };
        let Some(Outcome { kept, gravel, grey }) = outcome(s, change) else {
            continue;
        };
        let total = polyline_length(&s.points);
        let mut s = s.clone();
        if gravel.is_some() {
            s.family = Family::Grav;
            s.small_street = false;
            s.look = RoadLook::Own;
        }
        // where the parts meet, and what each is
        let mut edges: Vec<f64> = grey.iter().flat_map(|&(from, to)| [from, to]).collect();
        edges.retain(|d| d - kept.0 > EPS_M && kept.1 - d > EPS_M);
        edges.push(kept.1);
        let mut start = if kept.0 > EPS_M { new_node() } else { s.start };
        let mut from = kept.0;
        for (n, to) in edges.into_iter().enumerate() {
            let end = if total - to > EPS_M {
                new_node()
            } else {
                s.end
            };
            let middle = f64::midpoint(from, to);
            let mut part = s.clone();
            if grey.iter().any(|&(a, b)| a < middle && middle < b) {
                part.look = RoadLook::Grey;
            }
            if n > 0 {
                part.id = format!("{}/look{n}", s.id);
            }
            (part.start, part.end) = (start, end);
            if from > EPS_M || total - to > EPS_M {
                part.points = slice_points(&s.points, from, to);
                part.rescale(total);
            }
            if part.start > part.end {
                part.turn_around();
            }
            stretches.push(part);
            (start, from) = (end, to);
        }
    }
    rebuilt(stretches)
}

/// The node id of the first end a driveway cut makes: below every node id of OpenStreetMap (positive) and below every
/// end that a cut at the edge of the map makes (`-(way * 4096 + n + 1)`, which needs a way id of 2^48 to get here).
const DRIVEWAY_END_BASE: i64 = -(1 << 62);

/// How many such ends `features` hold already: the first end of a cut goes below the lowest of them, so that a second
/// cut of the same driveway cannot hand out the id of the first.
fn ends_taken(features: &[Feature]) -> i64 {
    features
        .iter()
        .flat_map(|feature| &feature.nodes)
        .filter(|&&node| node <= DRIVEWAY_END_BASE)
        .map(|&node| DRIVEWAY_END_BASE.saturating_sub(node))
        .max()
        .map_or(0, |last| last.saturating_add(1))
}

/// Cuts the driveways of `features` where [`RoadChanges::driveways`] says: what the change removes goes, what it cuts
/// keeps the part between the two places, in metres along the points of the feature.
///
/// Only a [`FeatureKind::Path`] is a driveway; a change that names a road changes nothing of it, and a change whose
/// places are no numbers (`Cut` with a NaN or an infinity) changes nothing either. A cut end that is no point of the
/// line gets a node id of its own, negative so that it cannot be an OpenStreetMap node; the
/// part of the line that is kept keeps the nodes of the points of the feature it holds, and the feature keeps its id
/// and its way. What has nothing left of it goes, as with [`Extent::Remove`].
///
/// Nothing of the build may see the uncut driveways: the paths are painted, the walkability checked and the vegetation
/// decided on what this leaves, and the buildings that stay end at the wall of the part that goes.
pub fn cut_driveways(features: &mut Vec<Feature>, changes: &RoadChanges) {
    if changes.driveways.is_empty() {
        return;
    }
    let mut next = ends_taken(features);
    features.retain_mut(|feature| {
        if !matches!(feature.kind, FeatureKind::Path { .. }) {
            return true;
        }
        let Some(extent) = changes.driveways.get(&feature.id).copied() else {
            return true;
        };
        let (from, to) = match extent {
            Extent::Remove => return false,
            Extent::Cut { from_m, to_m } => {
                if !from_m.is_finite() || !to_m.is_finite() {
                    return true;
                }
                let total = polyline_length(&feature.points);
                (from_m.max(0.0), to_m.min(total))
            }
        };
        if to - from <= EPS_M {
            return false;
        }
        let total = polyline_length(&feature.points);
        if from <= 0.0 && to >= total {
            return true;
        }
        let (points, nodes) = cut_run(feature, from, to, &mut next);
        feature.points = points;
        feature.nodes = nodes;
        true
    });
}

/// The part of `feature` between `from` and `to` metres along its points, with the node id of each point: that of the
/// point of the feature it is, and one of its own ([`DRIVEWAY_END_BASE`]) where it is a cut end.
fn cut_run(feature: &Feature, from: f64, to: f64, next: &mut i64) -> (Vec<Point>, Vec<i64>) {
    let mut points: Vec<Point> = Vec::new();
    let mut nodes: Vec<i64> = Vec::new();
    let mut at = 0.0_f64;
    for (i, pair) in feature.points.windows(2).enumerate() {
        let &[a, b] = pair else { continue };
        let seg = (b.0 - a.0).hypot(b.1 - a.1);
        let (s0, s1) = (at, at + seg);
        at = s1;
        // a segment that ends on `from`, or starts on `to`, is before or after the run: taking it would make a node
        // of one of its own at a point of the feature that has one
        if seg <= 0.0 || s1 <= from + EPS_M || s0 > to + EPS_M {
            continue;
        }
        let lerp = |d: f64| {
            let f = ((d - s0) / seg).clamp(0.0, 1.0);
            (a.0 + (b.0 - a.0) * f, a.1 + (b.1 - a.1) * f)
        };
        if points.is_empty() {
            if from <= s0 + EPS_M {
                add_point(&mut points, &mut nodes, a, feature.nodes.get(i), next);
            } else {
                add_point(&mut points, &mut nodes, lerp(from), None, next);
            }
        }
        let done = to <= s1;
        if done && to + EPS_M < s1 {
            add_point(&mut points, &mut nodes, lerp(to), None, next);
        } else {
            add_point(&mut points, &mut nodes, b, feature.nodes.get(i + 1), next);
        }
        if done {
            break;
        }
    }
    (points, nodes)
}

/// Adds `p` to `points`, with `node` for its id or one of its own, unless it is the last point already.
fn add_point(
    points: &mut Vec<Point>,
    nodes: &mut Vec<i64>,
    p: Point,
    node: Option<&i64>,
    next: &mut i64,
) {
    if points.last() == Some(&p) {
        return;
    }
    let id = node.copied().unwrap_or_else(|| {
        let id = DRIVEWAY_END_BASE.saturating_sub(*next);
        *next = next.saturating_add(1);
        id
    });
    points.push(p);
    nodes.push(id);
}

/// The least length a driveway keeps at a wall, in map metres: what is shorter goes (design 6.7).
const DRIVEWAY_MIN_M: f64 = 2.0;

/// What the walls of the buildings that stand made of the driveways ([`cut_at_walls`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct WallCuts {
    /// The driveways that end at a wall and keep the part at their road.
    pub cut: usize,
    /// Those that go altogether: fewer than the two metres a driveway keeps would have been left, or the road end
    /// itself stands in a building.
    pub gone: usize,
}

/// Cuts the driveways of `features` where they run into a building that stands: a building may stand up to 60 m from
/// its place, so a driveway that the plan keeps can run through a house.
///
/// Kept is the part that starts at the road end of the driveway — the end nearer to a built road of `roads`, or the
/// first one when both are equally near or there is none — up to the first wall of any of `walls` (the outlines of the
/// buildings, in map metres) that it meets. A driveway whose road end stands in a building goes, and so does one of
/// which less than two metres are left; a driveway that only touches a wall at its corner does not enter it and stays
/// as it is.
///
/// Only a [`FeatureKind::Path`] that the plan counts as a driveway (`street`) is cut, and a footpath is left as it is.
/// A cut end that is no point of the feature gets a node id of its own, as in [`cut_driveways`], and the points that
/// stay keep theirs. Answers how many driveways it cut and how many it took away.
///
/// What keeps a path free of trees, and the lines the forest closes over, have to be made again after this:
/// [`crate::surround::paths_as_built`] has the paths as they are now.
#[must_use]
pub fn cut_at_walls(
    features: &mut Vec<Feature>,
    walls: &[&[Point]],
    roads: &[BuiltLine],
) -> WallCuts {
    let mut next = ends_taken(features);
    let mut cuts = WallCuts::default();
    features.retain_mut(|feature| {
        let FeatureKind::Path { street: true, .. } = feature.kind else {
            return true;
        };
        if feature.points.len() < 2 {
            return true;
        }
        let total = polyline_length(&feature.points);
        let from_road_end = road_end_is_last(&feature.points, roads);
        let Some(at) = first_wall(&feature.points, from_road_end, walls) else {
            return true;
        };
        // the part that keeps runs from the road end to the wall
        let (from, to) = if from_road_end {
            (total - at, total)
        } else {
            (0.0, at)
        };
        if to - from < DRIVEWAY_MIN_M {
            cuts.gone += 1;
            return false;
        }
        cuts.cut += 1;
        let (points, nodes) = cut_run(feature, from, to, &mut next);
        feature.points = points;
        feature.nodes = nodes;
        true
    });
    cuts
}

/// Whether the road end of a driveway is its last point: the end nearer to a built road of `roads`, the first one when
/// both are equally near or when there is none.
fn road_end_is_last(line: &[Point], roads: &[BuiltLine]) -> bool {
    let (Some(&first), Some(&last)) = (line.first(), line.last()) else {
        return false;
    };
    let near = |p: Point| {
        roads
            .iter()
            .filter(|line| line.kind == BuiltLineKind::Road)
            .flat_map(|line| &line.built)
            .map(|run| distance_to_line(run, p))
            .fold(f64::INFINITY, f64::min)
    };
    let (first, last) = (near(first), near(last));
    last.is_finite() && last < first
}

/// The distance of `at` from the line `run`, or infinite for a line without a point.
fn distance_to_line(run: &[Point], at: Point) -> f64 {
    match run {
        [only] => (at.0 - only.0).hypot(at.1 - only.1),
        _ => run
            .windows(2)
            .filter_map(|pair| match pair {
                &[a, b] => Some(segment_distance(at, a, b)),
                _ => None,
            })
            .fold(f64::INFINITY, f64::min),
    }
}

/// How far along `line` the first wall of `walls` is met, walking from its first point or back from its last one: the
/// place where the line starts to run inside a building. `None` when it never does.
fn first_wall(line: &[Point], from_end: bool, walls: &[&[Point]]) -> Option<f64> {
    let mut segments: Vec<(Point, Point)> = Vec::new();
    for pair in line.windows(2) {
        if let &[a, b] = pair {
            segments.push(if from_end { (b, a) } else { (a, b) });
        }
    }
    if from_end {
        segments.reverse();
    }
    let mut walked = 0.0;
    for (a, b) in segments {
        let length = (b.0 - a.0).hypot(b.1 - a.1);
        let mut first: Option<f64> = None;
        for wall in walls {
            if let Some(share) = enter_share(a, b, wall)
                && first.is_none_or(|earliest| share < earliest)
            {
                first = Some(share);
            }
        }
        if let Some(share) = first {
            return Some(walked + share * length);
        }
        walked += length;
    }
    None
}

/// The share of the segment `a`-`b` from which it runs inside `wall`, if it does: the start of the first piece of it
/// that the even-odd rule calls inside. A segment that only touches a corner is inside nowhere.
fn enter_share(a: Point, b: Point, wall: &[Point]) -> Option<f64> {
    let length = (b.0 - a.0).hypot(b.1 - a.1);
    if length <= 0.0 || !length.is_finite() {
        return ring_contains(wall, a).then_some(0.0);
    }
    let mut cuts: Vec<f64> = Vec::new();
    for edge in ring_edges(wall) {
        if let Some(share) = crossing_share(a, b, edge.0, edge.1) {
            cuts.push(share);
        }
    }
    cuts.sort_by(f64::total_cmp);
    let mut bounds = Vec::with_capacity(cuts.len() + 2);
    bounds.push(0.0);
    for cut in cuts {
        if cut > 0.0 && cut < 1.0 && bounds.last().is_none_or(|last| cut - last > EPS_M / length) {
            bounds.push(cut);
        }
    }
    bounds.push(1.0);
    for pair in bounds.windows(2) {
        let &[start, end] = pair else { continue };
        if end <= start {
            continue;
        }
        let middle = f64::midpoint(start, end);
        let inside = (a.0 + (b.0 - a.0) * middle, a.1 + (b.1 - a.1) * middle);
        if ring_contains(wall, inside) {
            return Some(start);
        }
    }
    None
}

/// The sides of a ring, closing it when it does not end where it started.
fn ring_edges(ring: &[Point]) -> impl Iterator<Item = (Point, Point)> + '_ {
    ring.iter()
        .copied()
        .zip(ring.iter().copied().cycle().skip(1))
        .take(ring.len())
}

/// Where the segment `a`-`b` crosses the segment `p`-`q`, as the share along `a`-`b`; `None` when they do not cross or
/// are parallel.
fn crossing_share(a: Point, b: Point, p: Point, q: Point) -> Option<f64> {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let (ex, ey) = (q.0 - p.0, q.1 - p.1);
    let across = dx * ey - dy * ex;
    if !(across.is_finite() && across.abs() > 1e-12) {
        return None;
    }
    let (fx, fy) = (p.0 - a.0, p.1 - a.1);
    let share = (fx * ey - fy * ex) / across;
    let other = (fx * dy - fy * dx) / across;
    ((0.0..=1.0).contains(&share) && (0.0..=1.0).contains(&other)).then_some(share)
}

/// A place on a road: how far along its line, and where.
type Place = (f64, Point);

/// A road that [`one_piece`] put together again.
#[derive(Debug, Clone, PartialEq)]
struct Coloured {
    /// Its length then.
    length: f64,
    /// The two ends of each grey part.
    grey: Vec<(Place, Place)>,
}

impl Coloured {
    /// The grey parts on the line the road has now. Its length changed only a little and its ends are the same, so a
    /// place is looked for near its share of the length: the nearest one of the whole line can be the other end of a
    /// loop, or another leg of a line that comes near itself.
    fn on(&self, points: &[Point]) -> Vec<Part> {
        let total = polyline_length(points);
        let place = |(at, point): Place| {
            if at <= EPS_M {
                0.0
            } else if self.length - at <= EPS_M {
                total
            } else {
                let share = at / self.length * total;
                let from = (share - SHORT_M).max(0.0);
                let near = slice_points(points, from, (share + SHORT_M).min(total));
                from + along_line(&near, point)
            }
        };
        let parts = self.grey.iter();
        parts.map(|&(from, to)| (place(from), place(to))).collect()
    }

    /// The grey parts on what is left of a road that was cut. Its share of the length is not known, so each end is at the
    /// nearest place.
    fn on_a_rest(&self, points: &[Point]) -> Vec<Part> {
        let place = |(_, point): Place| along_line(points, point);
        let parts = self.grey.iter();
        parts.map(|&(from, to)| (place(from), place(to))).collect()
    }
}

/// Where the colour changes on the roads that [`one_piece`] put together again.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Colours {
    /// The roads by id.
    roads: BTreeMap<String, Coloured>,
    /// The ids of the stretches that are none of these roads.
    others: BTreeSet<String>,
}

/// The id of the stretch that a part of a split one was, as [`apply`] names the parts.
fn whole_id(id: &str) -> &str {
    match id.rsplit_once("/look") {
        Some((whole, n)) if n.parse::<u32>().is_ok() => whole,
        _ => id,
    }
}

/// Whether two parts that meet differ in nothing but their place and colour.
fn alike(a: &Stretch, b: &Stretch) -> bool {
    let plain = |s: &Stretch| Stretch {
        id: String::new(),
        points: Vec::new(),
        start: 0,
        end: 0,
        look: RoadLook::Own,
        paved_m: 0.0,
        unpaved_m: 0.0,
        ..s.clone()
    };
    plain(a) == plain(b)
}

/// The parts of a split stretch as one, and where it is grey. None where they no longer are one road that only changes
/// its colour: a part is gone or was changed alone, or another road joins where two of them meet.
fn in_one_piece(
    id: &str,
    parts: &[&Stretch],
    arms: &BTreeMap<i64, usize>,
) -> Option<(Stretch, Coloured)> {
    let (first, rest) = parts.split_first()?;
    let next = rest.first()?;
    let plain = |node: i64| arms.get(&node) == Some(&2);
    let mut whole = (*first).clone();
    // it runs towards the next part; of a loop in two parts, where both ends meet it, it already does
    let meets = |node: i64| [next.start, next.end].contains(&node);
    if plain(whole.start) && meets(whole.start) && !meets(whole.end) {
        whole.turn_around();
    }
    let mut length = 0.0;
    let mut grey = Vec::new();
    let mut add = |s: &Stretch| {
        let from = length;
        length += polyline_length(&s.points);
        if let (RoadLook::Grey, Some(&a), Some(&b)) = (s.look, s.points.first(), s.points.last()) {
            grey.push(((from, a), (length, b)));
        }
    };
    add(&whole);
    for part in rest {
        let mut part = (*part).clone();
        if part.start != whole.end {
            part.turn_around();
        }
        if part.start != whole.end || !plain(whole.end) || !alike(&whole, &part) {
            return None;
        }
        add(&part);
        whole.points.pop();
        // the point that only the split made is no point of the road
        if let (Some(&a), Some(&at), Some(&b)) =
            (whole.points.last(), part.points.first(), part.points.get(1))
        {
            let straight = polyline_length(&[a, at, b]) - polyline_length(&[a, b]);
            if straight > EPS_M {
                whole.points.push(at);
            }
        }
        whole.points.extend(part.points.iter().skip(1));
        whole.end = part.end;
        whole.paved_m += part.paved_m;
        whole.unpaved_m += part.unpaved_m;
    }
    id.clone_into(&mut whole.id);
    whole.look = RoadLook::Own;
    if whole.start > whole.end {
        whole.turn_around();
        for (from, to) in &mut grey {
            (*from, *to) = ((length - to.0, to.1), (length - from.0, from.1));
        }
    }
    Some((whole, Coloured { length, grey }))
}

/// The graph with every road that [`apply`] split only for its colour in one piece again, for a stage that would treat
/// two parts another way than one road although the colour is no matter to it: the corridor step solves the lines of all roads
/// together, sampled by the stretch. [`in_colours`] splits them again. Without such a road the graph is the same.
#[must_use]
pub fn one_piece(graph: &RoadGraph) -> (RoadGraph, Colours) {
    let mut families: BTreeMap<&str, Vec<&Stretch>> = BTreeMap::new();
    let mut arms: BTreeMap<i64, usize> = BTreeMap::new();
    for s in &graph.stretches {
        families.entry(whole_id(&s.id)).or_default().push(s);
        for node in [s.start, s.end] {
            *arms.entry(node).or_default() += 1;
        }
    }
    let mut colours = Colours::default();
    let mut stretches = Vec::with_capacity(graph.stretches.len());
    for (id, mut parts) in families {
        // the parts are numbered along the road
        parts.sort_by_key(|s| {
            let n = s.id.strip_prefix(id).and_then(|n| n.strip_prefix("/look"));
            n.and_then(|n| n.parse::<u32>().ok()).unwrap_or(0)
        });
        if let Some((whole, coloured)) = in_one_piece(id, &parts, &arms) {
            stretches.push(whole);
            colours.roads.insert(id.to_string(), coloured);
        } else {
            if parts.len() > 1 || parts.iter().any(|s| s.id != id) {
                tracing::debug!(stretch = id, "a road split for its colour stays in parts");
            }
            colours.others.extend(parts.iter().map(|s| s.id.clone()));
            stretches.extend(parts.into_iter().cloned());
        }
    }
    if colours.roads.is_empty() {
        return (graph.clone(), Colours::default());
    }
    (rebuilt(stretches), colours)
}

/// The graph with the roads of [`one_piece`] split at their colours again, wherever their lines are now. A road that
/// was cut meanwhile (`<id>/...`) keeps the colours of what is left.
#[must_use]
pub fn in_colours(graph: &RoadGraph, colours: &Colours) -> RoadGraph {
    if colours.roads.is_empty() {
        return graph.clone();
    }
    // each road and the stretches it is now
    let mut now: BTreeMap<&str, (&Coloured, Vec<&Stretch>)> = BTreeMap::new();
    for s in &graph.stretches {
        let own = |id: &str| {
            s.id.strip_prefix(id)
                .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
        };
        if let Some((id, road)) = colours.roads.iter().find(|(id, _)| own(id))
            && !colours.others.contains(&s.id)
        {
            let (_, list) = now.entry(id).or_insert_with(|| (road, Vec::new()));
            list.push(s);
        }
    }
    let mut changes = RoadChanges::default();
    let all = now
        .iter()
        .flat_map(|(id, (road, list))| list.iter().map(move |s| (*s, *road, *id, list.len())));
    for (s, road, id, count) in all {
        let parts = if s.id == id && count == 1 {
            road.on(&s.points)
        } else {
            road.on_a_rest(&s.points)
        };
        let total = polyline_length(&s.points);
        let grey: Vec<Part> = parts
            .into_iter()
            .map(|(a, b)| (a.min(b), a.max(b)))
            .filter(|(from, to)| to - from > EPS_M)
            .map(|(from, to)| {
                // an end that moved with the line
                let from = if from < END_M { 0.0 } else { from };
                let to = if total - to < END_M { total } else { to };
                (from, to)
            })
            .collect();
        if !grey.is_empty() {
            let change = StretchChange {
                grey,
                ..StretchChange::default()
            };
            changes.stretches.insert(s.id.clone(), change);
        }
    }
    apply(graph, &changes)
}

/// The rectangle of a building at its real place.
pub(crate) fn real_rect(site: &Site, horizontal: f64) -> Rect {
    let (x, y) = site.rect.centre;
    Rect {
        centre: (x / horizontal, y / horizontal),
        ..site.rect
    }
}

/// The buildings of the places a road can be inside of, at their real places.
struct Places(RTree<GeomWithData<Rectangle<[f64; 2]>, usize>>, Vec<Rect>);

impl Places {
    /// The buildings of the groups of the kinds that `is_place` names.
    fn new(
        sites: &[Site],
        groups: &[Group],
        horizontal: f64,
        is_place: impl Fn(GroupKind) -> bool,
    ) -> Places {
        let rects: Vec<Rect> = groups
            .iter()
            .filter(|g| is_place(g.kind))
            .flat_map(|g| &g.members)
            .filter_map(|&i| sites.get(i))
            .map(|site| real_rect(site, horizontal))
            .collect();
        Self::of(rects)
    }

    /// Buildings at their real places.
    fn of(rects: Vec<Rect>) -> Places {
        let boxes = rects
            .iter()
            .enumerate()
            .filter(|(_, r)| {
                let usable = |p: &Point| p.0.abs() <= LIMIT && p.1.abs() <= LIMIT;
                r.corners().iter().all(usable)
            })
            .map(|(i, r)| boxed(&r.corners(), i))
            .collect();
        Places(RTree::bulk_load(boxes), rects)
    }

    fn is_empty(&self) -> bool {
        self.0.size() == 0
    }

    /// Whether a point (map metres) is inside.
    fn near(&self, p: Point, horizontal: f64) -> bool {
        let p = (p.0 / horizontal, p.1 / horizontal);
        if !(p.0.abs() <= LIMIT && p.1.abs() <= LIMIT) {
            return false;
        }
        let around = AABB::from_corners(
            [p.0 - INSIDE_M, p.1 - INSIDE_M],
            [p.0 + INSIDE_M, p.1 + INSIDE_M],
        );
        self.0
            .locate_in_envelope_intersecting(around)
            .filter_map(|r| self.1.get(r.data))
            .any(|rect| rect.distance(p) <= INSIDE_M)
    }

    /// The parts of `line` (map metres) that are inside.
    fn along(&self, line: &[Point], horizontal: f64) -> Vec<Part> {
        let mut found = Vec::new();
        let mut run = 0.0;
        for pair in line.windows(2) {
            let &[p, q] = pair else { continue };
            let length = polyline_length(pair);
            let [a, b] = [p, q].map(|p| (p.0 / horizontal, p.1 / horizontal));
            if [a.0, a.1, b.0, b.1].iter().all(|v| v.abs() <= LIMIT) {
                let near = AABB::from_corners(
                    [a.0.min(b.0) - INSIDE_M, a.1.min(b.1) - INSIDE_M],
                    [a.0.max(b.0) + INSIDE_M, a.1.max(b.1) + INSIDE_M],
                );
                found.extend(
                    self.0
                        .locate_in_envelope_intersecting(near)
                        .filter_map(|r| self.1.get(r.data)?.chord(a, b, INSIDE_M))
                        .map(|(from, to)| (run + from * length, run + to * length)),
                );
            }
            run += length;
        }
        joined(found, 0.0)
    }
}

/// How sharply the line turns `at` metres along it, in radians, looking 4 m each way as the search for through roads
/// does.
fn turn(line: &[Point], total: f64, at: f64) -> f64 {
    let heading = |from: f64, to: f64| {
        let part = slice_points(line, from, to);
        match (part.first(), part.last()) {
            (Some(a), Some(b)) => (b.0 - a.0).atan2(b.1 - a.1),
            _ => 0.0,
        }
    };
    angle_between(
        heading((at - 4.0).max(0.0), at),
        heading(at, (at + 4.0).min(total)),
    )
}

/// `at`, or where the nearest point of the line lies if that is less than [`SPECK_M`] away: the clean-up takes out a
/// point so near to the end of a stretch, and then the road has another line than it has in one piece.
fn on_a_point(line: &[Point], at: f64) -> f64 {
    let mut run = 0.0;
    let mut nearest = f64::INFINITY;
    for pair in line.windows(2) {
        run += polyline_length(pair);
        if (run - at).abs() < (nearest - at).abs() {
            nearest = run;
        }
    }
    if (nearest - at).abs() <= SPECK_M {
        nearest
    } else {
        at
    }
}

/// The place where the colour may change for an edge that is `at` metres along the stretch.
fn settled(s: &Stretch, total: f64, crossings: &[Part], at: f64) -> f64 {
    let nearer = |(low, high): Part| if at - low <= high - at { low } else { high };
    let at = crossings
        .iter()
        .find(|c| c.0 < at && at < c.1)
        .map_or(at, |&c| nearer(c));
    if at < END_M || total - at < END_M {
        return if at <= total - at { 0.0 } else { total };
    }
    [0.0, -1.0, 1.0, -2.0, 2.0]
        .into_iter()
        .map(|k| on_a_point(&s.points, at + k * HAIRPIN_STEP_M))
        .find(|&d| turn(&s.points, total, d) < std::f64::consts::FRAC_PI_2)
        .unwrap_or(at)
}

/// The parts of each road within [`PLAN_CROSSING_END_M`] of a level crossing, by the index of its stretch.
fn level_crossings(graph: &RoadGraph) -> BTreeMap<usize, Vec<Part>> {
    let mut crossings: BTreeMap<usize, Vec<Part>> = BTreeMap::new();
    for crossing in &graph.crossings {
        if let (&(LineKind::Road, LineKind::Rail), Some(&road)) =
            (&crossing.kinds, crossing.stretches.first())
            && let Some(s) = graph.stretches.get(road)
        {
            let at = along_line(&s.points, crossing.point);
            let around = (at - PLAN_CROSSING_END_M, at + PLAN_CROSSING_END_M);
            crossings.entry(road).or_default().push(around);
        }
    }
    crossings
}

/// The grey roads inside villages and towns (design 6.6, rule 1): the parts of the 7 m roads near a building of a
/// [`GroupKind::Village`] or [`GroupKind::Town`], whether it is chosen or not.
///
/// `graph` is the one of [`crate::roadnet::build_graph`], with the railways. Gaps and lengths are measured along the
/// through road, not the stretch, so that a crossing changes nothing: a short gap between two parts is grey as well,
/// and a short part is left brown unless it is at least half of its road. The colour changes neither on a bridge, in a
/// tunnel, in a roundabout or in a small loop, which get the colour of their larger part, nor within
/// [`PLAN_CROSSING_END_M`] of a level crossing, nor near an end of a stretch: the edge moves to the end of it.
///
/// Two more rules keep small remains from standing out, by the stretch: a short brown rest between a grey part and an
/// end of its stretch becomes grey, whatever the rest of the stretch is, unless the road goes on there as a brown one;
/// and a short stretch that joins only 7 m roads of the other colour takes theirs. A held road is left out and counts as
/// brown.
pub fn grey_roads(
    graph: &RoadGraph,
    sites: &[Site],
    groups: &[Group],
    scale: &Scale,
    out: &mut RoadChanges,
) {
    let places = Places::new(sites, groups, scale.horizontal, |kind| {
        matches!(kind, GroupKind::Village | GroupKind::Town)
    });
    if places.is_empty() {
        return;
    }
    let mut crossings = level_crossings(graph);
    let mut grey = Grey::new();
    let mut meetings = Meetings::new(graph);
    for chain in chains(graph) {
        meetings.go_through(&chain);
        // the stretches with where each starts along the road
        let mut links: Vec<(usize, &Stretch, bool, f64, f64)> = Vec::new();
        let mut length = 0.0;
        for link in &chain.links {
            if let Some(s) = graph.stretches.get(link.stretch) {
                let total = polyline_length(&s.points);
                links.push((link.stretch, s, link.reversed, length, total));
                length += total;
            }
        }
        if !length.is_finite() || links.iter().any(|l| l.1.family != Family::Asf3) {
            continue;
        }
        let turned = |reversed: bool, total: f64, (from, to): Part| {
            if reversed {
                (total - to, total - from)
            } else {
                (from, to)
            }
        };
        let inside = links.iter().flat_map(|&(_, s, reversed, start, total)| {
            let parts = places.along(&s.points, scale.horizontal);
            parts.into_iter().map(move |part| {
                let (from, to) = turned(reversed, total, part);
                (start + from, start + to)
            })
        });
        // what is of one colour, such as a ring, is judged by what is inside alone
        let road = if links.iter().all(|l| is_whole(l.1, l.4)) {
            joined(inside, 0.0)
        } else {
            // a gap is never shorter than a part has to be, whatever the scale
            let mut road = joined(inside, (GAP_M * scale.horizontal).max(SHORT_M));
            road.retain(|(from, to)| to - from >= SHORT_M || 2.0 * (to - from) >= length);
            road
        };
        for &(index, s, reversed, start, total) in &links {
            let around = joined(crossings.remove(&index).unwrap_or_default(), 0.0);
            let parts = clipped(&road, (start, start + total)).filter(|(from, to)| from < to);
            let parts = parts.map(|(from, to)| {
                let (from, to) = turned(reversed, total, (from - start, to - start));
                if is_whole(s, total) {
                    (from, to)
                } else {
                    let edge = |at| settled(s, total, &around, at);
                    (edge(from), edge(to))
                }
            });
            grey.insert(index, joined(parts, 0.0));
        }
    }
    of_one_colour(graph, &mut grey);
    grey.retain(|i, parts| !parts.is_empty() && graph.stretches.get(*i).is_some_and(|s| !s.held));
    let grey = meetings.with_short_roads(&meetings.with_short_rests(&grey));
    for (index, parts) in grey {
        if let Some(s) = graph.stretches.get(index) {
            out.stretches.entry(s.id.clone()).or_default().grey = parts;
        }
    }
}

/// The grey parts by stretch. Only roads that may change have an entry.
type Grey = BTreeMap<usize, Vec<Part>>;

/// An end of a stretch: its index, and whether it is the last point of its line.
type End = (usize, bool);

/// Where the roads of a graph meet.
struct Meetings<'a> {
    graph: &'a RoadGraph,
    /// The ends of roads of any family at each node.
    at: BTreeMap<i64, Vec<End>>,
    /// The end a through road goes on with, for each end that is not the last of its road.
    through: BTreeMap<End, End>,
}

impl<'a> Meetings<'a> {
    fn new(graph: &'a RoadGraph) -> Self {
        let mut at: BTreeMap<i64, Vec<End>> = BTreeMap::new();
        for (i, s) in graph.stretches.iter().enumerate() {
            if s.family.line_kind() == LineKind::Road {
                at.entry(s.start).or_default().push((i, false));
                at.entry(s.end).or_default().push((i, true));
            }
        }
        Self {
            graph,
            at,
            through: BTreeMap::new(),
        }
    }

    fn go_through(&mut self, chain: &Chain) {
        for pair in chain.links.windows(2) {
            if let [a, b] = pair {
                let (leaves, enters) = ((a.stretch, !a.reversed), (b.stretch, b.reversed));
                self.through.insert(leaves, enters);
                self.through.insert(enters, leaves);
            }
        }
    }

    /// The stretch, if it is a 7 m road.
    fn road(&self, i: usize) -> Option<&'a Stretch> {
        self.graph
            .stretches
            .get(i)
            .filter(|s| s.family == Family::Asf3)
    }

    /// The other ends at the node of an end.
    fn others(&self, (i, last): End) -> Vec<End> {
        let node = self
            .graph
            .stretches
            .get(i)
            .map(|s| if last { s.end } else { s.start });
        node.and_then(|n| self.at.get(&n))
            .into_iter()
            .flatten()
            .filter(|&&end| end != (i, last))
            .copied()
            .collect()
    }

    /// Whether a 7 m road is grey at an end, None for another family.
    fn is_grey(&self, grey: &Grey, (i, last): End) -> Option<bool> {
        let total = polyline_length(&self.road(i)?.points);
        Some(grey.get(&i).is_some_and(|parts| {
            parts.iter().any(|&(from, to)| {
                if last {
                    total - to <= EPS_M
                } else {
                    from <= EPS_M
                }
            })
        }))
    }

    /// Whether the road goes on behind an end as a brown 7 m road: at a node where only two roads meet, or as the
    /// through road.
    fn goes_on_brown(&self, grey: &Grey, end: End) -> bool {
        let others = self.others(end);
        let plain = if others.len() == 1 { &others[..] } else { &[] };
        plain
            .iter()
            .chain(self.through.get(&end))
            .any(|&other| self.is_grey(grey, other) == Some(false))
    }

    /// A road that is brown for less than [`SHORT_M`] between a grey part and its end is grey there too, unless it goes
    /// on brown. Each end is judged on its own, whatever the colour of the rest of the road.
    fn with_short_rests(&self, grey: &Grey) -> Grey {
        let mut out = grey.clone();
        for (&i, parts) in &mut out {
            let Some(s) = self.road(i) else {
                continue;
            };
            let total = polyline_length(&s.points);
            if let Some((from, _)) = parts.first_mut()
                && *from < SHORT_M
                && !self.goes_on_brown(grey, (i, false))
            {
                *from = 0.0;
            }
            if let Some((_, to)) = parts.last_mut()
                && total - *to < SHORT_M
                && !self.goes_on_brown(grey, (i, true))
            {
                *to = total;
            }
        }
        out
    }

    /// A road shorter than [`SHORT_M`] takes the colour of the 7 m roads at its ends if none of them has its own. All
    /// are judged by the colours before.
    fn with_short_roads(&self, grey: &Grey) -> Grey {
        let mut out = grey.clone();
        for (i, s) in self.graph.stretches.iter().enumerate() {
            let total = polyline_length(&s.points);
            if self.road(i).is_none() || s.held || total >= SHORT_M {
                continue;
            }
            let (Some(own), Some(at_end)) = (
                self.is_grey(grey, (i, false)),
                self.is_grey(grey, (i, true)),
            ) else {
                continue;
            };
            let mut around = [(i, false), (i, true)]
                .into_iter()
                .flat_map(|end| self.others(end))
                .filter(|other| other.0 != i)
                .filter_map(|other| self.is_grey(grey, other))
                .peekable();
            if own != at_end || around.peek().is_none() || around.any(|colour| colour == own) {
                continue;
            }
            if own {
                out.remove(&i);
            } else {
                out.insert(i, vec![(0.0, total)]);
            }
        }
        out
    }
}

/// Gives every stretch that is not split, and the stretches of a roundabout together, the colour of the larger part.
fn of_one_colour(graph: &RoadGraph, grey: &mut Grey) {
    let mut units: Vec<Vec<usize>> = rings(graph).into_iter().map(|r| r.stretches).collect();
    let in_ring: BTreeSet<usize> = units.iter().flatten().copied().collect();
    units.extend(
        grey.keys()
            .filter(|i| !in_ring.contains(i))
            .map(|&i| vec![i]),
    );
    for unit in units {
        let of = |i: &usize| {
            graph
                .stretches
                .get(*i)
                .map(|s| (s, polyline_length(&s.points)))
        };
        let whole = unit
            .iter()
            .filter_map(of)
            .all(|(s, total)| is_whole(s, total));
        if !whole {
            continue;
        }
        let total: f64 = unit.iter().filter_map(of).map(|(_, total)| total).sum();
        let inside: f64 = unit
            .iter()
            .filter_map(|i| grey.get(i))
            .map(|p| sum(p))
            .sum();
        for i in &unit {
            if let (Some(parts), Some((_, length))) = (grey.get_mut(i), of(i)) {
                *parts = if 2.0 * inside >= total && inside > 0.0 {
                    vec![(0.0, length)]
                } else {
                    Vec::new()
                };
            }
        }
    }
}

/// The bits of the two ends of a segment.
type SegmentKey = ((u64, u64), (u64, u64));

/// The metres of `line` in each of `rules`, given to the ways its segments come from.
fn tell(
    line: &[Point],
    ways: &[i64],
    owners: &BTreeMap<SegmentKey, BTreeSet<i64>>,
    rules: &[(RoadRule, Vec<Part>)],
    told: &mut BTreeMap<i64, BTreeMap<&'static str, f64>>,
) {
    let mut run = 0.0;
    for pair in line.windows(2) {
        let &[p, q] = pair else { continue };
        let own = (run, run + polyline_length(pair));
        run = own.1;
        // two ways drawn over each other share the segment: the one this stretch is made of
        let Some(way) = owners
            .get(&segment_key(p, q))
            .and_then(|of| of.iter().find(|way| ways.contains(way)))
        else {
            continue;
        };
        for (rule, parts) in rules {
            let metres = sum(&joined(clipped(parts, own), 0.0));
            if metres > 0.0 {
                *told.entry(*way).or_default().entry(rule.id()).or_default() += metres;
            }
        }
    }
}

/// The two ends of a segment, whichever way it is drawn.
fn segment_key(p: Point, q: Point) -> SegmentKey {
    let key = |p: Point| (p.0.to_bits(), p.1.to_bits());
    (key(p).min(key(q)), key(p).max(key(q)))
}

/// Every road that the rules changed, once, with the metres of each rule, in the order of the features (which is the
/// order of the ways). `features` are those `graph` was built from, after [`crate::features::small_streets`], and
/// `graph` is the one the `changes` were made for. `name` gives the name of a way. The rule that makes streets small
/// is told as `small_street`. A driveway is told with the metres that go.
#[must_use]
pub fn changed_roads(
    features: &[Feature],
    graph: &RoadGraph,
    changes: &RoadChanges,
    name: &dyn Fn(i64) -> Option<String>,
) -> Vec<ChangedRoad> {
    let roads = || {
        features.iter().filter_map(|f| match f.kind {
            FeatureKind::Road { small_street, .. } => Some((f, small_street)),
            _ => None,
        })
    };
    let mut told: BTreeMap<i64, BTreeMap<&'static str, f64>> = BTreeMap::new();
    let mut owners: BTreeMap<SegmentKey, BTreeSet<i64>> = BTreeMap::new();
    for (f, small) in roads() {
        if small {
            let metres = told.entry(f.way_id).or_default();
            *metres.entry(SMALL_STREET).or_default() += polyline_length(&f.points);
        }
        for pair in f.points.windows(2) {
            if let &[p, q] = pair {
                owners
                    .entry(segment_key(p, q))
                    .or_default()
                    .insert(f.way_id);
            }
        }
    }
    for s in &graph.stretches {
        let Some(change) = changes.stretches.get(&s.id).filter(|_| !s.held) else {
            continue;
        };
        let total = polyline_length(&s.points);
        let mut rules = Vec::new();
        if let Some((rule, _)) = change.extent {
            let gone = match outcome(s, change) {
                None => vec![(0.0, total)],
                Some(o) => vec![(0.0, o.kept.0), (o.kept.1, total)],
            };
            rules.push((rule, gone));
        }
        if let Some(o) = outcome(s, change) {
            rules.extend(o.gravel.map(|rule| (rule, vec![o.kept])));
            rules.push((RoadRule::GreyRoad, o.grey));
        }
        tell(&s.points, &s.made_of(), &owners, &rules, &mut told);
    }
    let paths = features
        .iter()
        .filter(|f| matches!(f.kind, FeatureKind::Path { .. }));
    for f in paths {
        let total = polyline_length(&f.points);
        let gone = match changes.driveways.get(&f.id) {
            Some(Extent::Remove) => total,
            Some(&Extent::Cut { from_m, to_m }) if from_m.is_finite() && to_m.is_finite() => {
                total - (to_m.min(total) - from_m.max(0.0)).max(0.0)
            }
            _ => continue,
        };
        let metres = told.entry(f.way_id).or_default();
        *metres.entry(RoadRule::Driveway.id()).or_default() += gone;
    }
    let mut list = Vec::with_capacity(told.len());
    for f in features {
        // the first part of a way takes what is told of all of it
        if let Some(rules) = told.remove(&f.way_id) {
            let road = f.id.rsplit_once('/').map_or(f.id.as_str(), |(way, _)| way);
            list.push(ChangedRoad {
                road: road.to_string(),
                name: name(f.way_id),
                rules,
            });
        }
    }
    list
}
