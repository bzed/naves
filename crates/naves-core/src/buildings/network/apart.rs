// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Fewer streets in villages and towns on a map at a scale under 1:1 (design 6.6, rule 6). At 1:2 a place has a quarter
//! of its ground but half of its street length, so it has twice the streets per hectare it has in reality, and they lie
//! 15 to 40 m apart where a row of houses needs more. The maintainer, 2026-12-29, on the picture of Berchtesgaden:
//! "from the 1:2 scale, there are still too many streets. we need to simplify them more, maybe have a minimum distance.
//! remove redundant ways if they are too close."
//!
//! The rule has four parts, and every change it makes carries a name of its own in the report
//! ([`RoadRule::StreetApart`], [`RoadRule::DeadEnd`], [`RoadRule::PathApart`]):
//!
//! 1. **Streets too close** ([`apart_streets`]): rule 5 with a wider block, [`STREET_APART_M`], also for a block that
//!    holds no building — the two blocks of a town that holds streets 25 m apart are joined and measured anew as rule 5
//!    does it. The pass itself is [`super::narrow::narrow_blocks`]'s, not a copy of it.
//! 2. **Landmarks** (in [`apart_streets`]): a street beside a landmark may go here when another street stays within
//!    [`LANDMARK_REACH_M`] of the landmark's outline; without one it stays. Rule 5 itself keeps every such street.
//! 3. **Dead ends** ([`dead_ends`]): a dead end of a small street goes, or is cut back to the last building it serves,
//!    when no chosen building has it as its nearest street, again until nothing changes.
//! 4. **Paths** ([`apart_paths`]): a footpath of a place that runs within [`PATH_APART_M`] of a road or of another path
//!    that stays for at least [`PATH_SHARE`] of its length goes, and of two paths side by side the shorter one does.
//!
//! All four hold back what the other rules hold back: what the user edited or marked `naves:keep`, a lot, a bridge, a
//! tunnel, a roundabout, a level crossing, and a way another rule has changed already. The number of connected parts of
//! the network never grows, and the buildings whose street goes belong to the next street that stays, as in rule 5.

use std::collections::{BTreeMap, BTreeSet};

use super::narrow::{TOUCH_M, at_point, drop_paths_hanging_on, road_lines, small_street};
use super::served::{
    Lines, Network, Paths, SAVED_MIN_M, SERVED_M, Served, StreetClass, at_lot, shortened,
};
use super::{Extent, Places, RoadChanges, RoadRule, level_crossings, real_rect, sum};
use crate::buildings::group::GroupKind;
use crate::buildings::sides::SideId;
use crate::catalog::LineKind;
use crate::features::{Feature, FeatureKind};
use crate::flat::{Point, Rect};
use crate::lot::LotArea;
use crate::roadnet::{EPS_M, RoadGraph, Stretch, polyline_length, slice_points};

/// Two streets of a village or a town whose blocks leave less free ground between them than this, in map metres, are too
/// close: rule 6.1 takes the less important of them. It is two rows of houses back to back with the ground between them,
/// and it is the value the comparison of `docs/research/2026-12-29-buildings-towns.md` found best.
pub const STREET_APART_M: f64 = 30.0;

/// A footpath of a village or a town that runs this near to a road or to another path that stays, in map metres, for
/// [`PATH_SHARE`] of its length, is no way of its own (rule 6.4).
pub const PATH_APART_M: f64 = 15.0;

/// The share of its length a path must run beside a road or another path that stays to go (rule 6.4).
pub const PATH_SHARE: f64 = 0.70;

/// A street beside a landmark may go when another street that stays runs this near to the landmark's outline, in map
/// metres (rule 6.2).
pub const LANDMARK_REACH_M: f64 = 40.0;

/// A path is measured every this many metres, in map metres, for the share of it that runs beside something.
const STEP_M: f64 = 2.0;

/// A landmark of a village or a town, as rule 6 reads it.
#[derive(Debug, Clone, PartialEq)]
pub struct Landmark {
    /// The side of the street it stands beside ([`crate::buildings::feet`]).
    pub side: SideId,
    /// Its outline at its place on the map, in map metres.
    pub rect: Rect,
}

/// Rule 6.1 and 6.2 of design 6.6 for every village and town on a map at a scale under 1:1: the street that goes where
/// two blocks leave less than [`STREET_APART_M`] of free ground between them, also where a block holds no building, the
/// least important street first and the narrowest block first, as rule 5 does it.
///
/// A street that goes must be one of a village or a town — at least half its length lies in one — so that two lanes
/// beside a field never lose one. `landmarks` are the landmarks of the place with their outlines: a street beside one
/// may go here when another street stays within [`LANDMARK_REACH_M`] of that outline, and stays otherwise. What no rule
/// may change, a lot, a bridge, a tunnel, a roundabout and a level crossing keep their street as in rule 5, and so does
/// a way another rule has changed already.
///
/// At 1:1 and above nothing changes: there the streets of a place are as many per hectare as they are in reality.
#[must_use]
pub fn apart_streets(
    graph: &RoadGraph,
    features: &[Feature],
    served: &Served,
    lots: &[LotArea],
    landmarks: &[Landmark],
    exempt: &dyn Fn(&Stretch) -> bool,
    out: &mut RoadChanges,
) -> super::NarrowBlocks {
    if served.scale.horizontal >= 1.0 {
        return super::NarrowBlocks::default();
    }
    let horizontal = served.scale.horizontal;
    let places = Places::new(served.sites, served.groups, horizontal, |kind| {
        kind != GroupKind::Single
    });
    let of_a_place = |s: &Stretch| {
        let total = polyline_length(&s.points);
        total > 0.0 && 2.0 * sum(&places.along(&s.points, horizontal)) >= total
    };
    super::narrow::take_closer(
        graph,
        features,
        served,
        lots,
        &kept_by_landmark(graph, landmarks),
        exempt,
        STREET_APART_M,
        true,
        &of_a_place,
        RoadRule::StreetApart,
        out,
    )
}

/// The stretches a landmark keeps for rule 6.2: those whose landmark has no other street within [`LANDMARK_REACH_M`] of
/// its outline. Only the nearest street of a landmark is kept by it, and the others of a place need not be.
fn kept_by_landmark(graph: &RoadGraph, landmarks: &[Landmark]) -> BTreeSet<usize> {
    let mut keeps: BTreeSet<usize> = BTreeSet::new();
    if landmarks.is_empty() {
        return keeps;
    }
    let index: BTreeMap<&str, usize> = graph
        .stretches
        .iter()
        .enumerate()
        .map(|(i, s)| (s.id.as_str(), i))
        .collect();
    let lines = road_lines(graph);
    for one in landmarks {
        let Some(&own) = index.get(one.side.stretch.as_str()) else {
            continue;
        };
        if !lines
            .near(&one.rect, LANDMARK_REACH_M)
            .keys()
            .any(|&i| i != own)
        {
            keeps.insert(own);
        }
    }
    keeps
}

/// Rule 6.3 of design 6.6: a dead end of a small street of a village or a town goes, or is cut back to the last building
/// it serves, when no chosen building has it as its nearest street — again until nothing changes.
///
/// It stays whole when a chosen building has it as its nearest street, when a landmark stands on it, when it leads to a
/// lot, a bridge, a tunnel or a level crossing, and when it mostly lies outside the place: a lane from a village into the
/// mountains is no dead end of the village. It goes back only to the last chosen building at it, go 2 m behind it and
/// never shorter than the shortest stub the rule keeps, and a cut that would save less than the least saving it makes is
/// not made. A path that stays and begins at the stub's end keeps the last road there, as rule 3 asks it. The street paths
/// that hang on a street that went and on no road that stays go with it.
///
/// At 1:1 and above nothing changes.
#[expect(
    clippy::too_many_arguments,
    reason = "one parameter for each word of the design's rule 6.3"
)]
pub fn dead_ends(
    graph: &RoadGraph,
    features: &[Feature],
    served: &Served,
    lots: &[LotArea],
    untouched: &dyn Fn(&Stretch) -> bool,
    at_lots: &dyn Fn(&Stretch) -> bool,
    landmarks: &[Landmark],
    out: &mut RoadChanges,
) {
    if served.scale.horizontal >= 1.0 {
        return;
    }
    let horizontal = served.scale.horizontal;
    let places = Places::new(served.sites, served.groups, horizontal, |kind| {
        kind != GroupKind::Single
    });
    if places.is_empty() {
        return;
    }
    let mut net = Network::new(graph, served, out);
    let Needs {
        nearest,
        feet,
        marks,
        path_nodes,
    } = needs_of(graph, features, served, landmarks, &net, out);
    let crossings = level_crossings(graph);
    let open: BTreeSet<usize> = graph
        .stretches
        .iter()
        .enumerate()
        .filter(|(i, s)| {
            small_street(net.class.get(*i).copied().flatten())
                && net.left(*i).is_some()
                && out.stretches.get(&s.id).is_none_or(|c| c.extent.is_none())
                && !untouched(s)
        })
        .map(|(i, _)| i)
        .collect();
    let mut waiting = open.clone();
    let mut removed: BTreeSet<usize> = BTreeSet::new();
    while let Some(i) = waiting.pop_first() {
        let (Some(s), Some(left)) = (graph.stretches.get(i), net.left(i)) else {
            continue;
        };
        let total = left.part.1;
        // a dead end only: the network goes on at one end and not at the other
        let on = left
            .ends
            .map(|node| node.is_some_and(|node| net.goes_on(node, i)));
        let ([true, false] | [false, true]) = on else {
            continue;
        };
        if nearest.contains(&i) || marks.contains(&i) || at_lots(s) {
            continue;
        }
        if crossings.contains_key(&i) || s.bridge || s.tunnel {
            continue;
        }
        let nodes = left.ends.into_iter().flatten();
        if nodes.clone().any(|node| net.leaves_a_bridge(node, i)) {
            continue;
        }
        let free = match on {
            [_, false] => s.points.last().copied(),
            _ => s.points.first().copied(),
        };
        let mut needs = feet.get(&i).cloned().unwrap_or_default();
        for (node, at) in left.ends.into_iter().zip([0.0, total]) {
            let last = |n: i64| net.others(n, i).next().is_none();
            if node.is_some_and(|n| last(n) && path_nodes.contains(&n)) {
                needs.push(at);
            }
        }
        // back to the last building that stands at it, or the whole stub when that saves nothing worth keeping
        let cut = if needs.is_empty() {
            None
        } else {
            shortened(on, total, &needs, &[])
                .filter(|(kept, gone)| gone.1 - gone.0 >= SAVED_MIN_M && kept.1 < total - EPS_M)
        };
        let extent = if let Some((kept, gone)) = cut {
            if !mostly_in_place(&places, horizontal, &s.points, gone, free) {
                continue;
            }
            if let Some(slot) = net.left.get_mut(i).and_then(Option::as_mut) {
                slot.part = kept;
            }
            Extent::Cut {
                from_m: kept.0,
                to_m: kept.1,
            }
        } else {
            if !mostly_in_place(&places, horizontal, &s.points, left.part, free) {
                continue;
            }
            waiting.extend(net.remove(i).intersection(&open));
            removed.insert(i);
            Extent::Remove
        };
        out.stretches.entry(s.id.clone()).or_default().extent = Some((RoadRule::DeadEnd, extent));
    }
    drop_paths_hanging_on(&removed, features, served, lots, &road_lines(graph), out);
}

/// What rule 6.3 reads before it judges a dead end.
struct Needs {
    /// The street each chosen building has as its nearest one: a dead end one of them needs stays.
    nearest: BTreeSet<usize>,
    /// Where along every road the chosen buildings and the held paths stand at it, in map metres: how far back a dead
    /// end is cut.
    feet: BTreeMap<usize, Vec<f64>>,
    /// The stretches a landmark stands on: a dead end with one stays.
    marks: BTreeSet<usize>,
    /// The nodes a held path begins at: the dead end there stays whole.
    path_nodes: BTreeSet<i64>,
}

fn needs_of(
    graph: &RoadGraph,
    features: &[Feature],
    served: &Served,
    landmarks: &[Landmark],
    net: &Network<'_>,
    out: &mut RoadChanges,
) -> Needs {
    let horizontal = served.scale.horizontal;
    let mut nearest: BTreeSet<usize> = BTreeSet::new();
    for (site, foot) in net.feet().iter().enumerate() {
        if let Some((road, _)) = foot.filter(|_| served.is_chosen(site)) {
            nearest.insert(road);
        }
    }
    let mut feet: BTreeMap<usize, Vec<f64>> = BTreeMap::new();
    let roads = Lines::new(
        (graph.stretches.iter().enumerate())
            .filter(|(_, s)| s.drivable && !s.bridge && !s.tunnel)
            .filter_map(|(i, s)| Some((i, &s.points[..], net.left(i)?.part))),
        horizontal,
    );
    for (site, site_at) in served.sites.iter().enumerate() {
        if !served.is_chosen(site) {
            continue;
        }
        for (road, foot) in roads.near(&real_rect(site_at, horizontal), SERVED_M) {
            feet.entry(road).or_default().push(foot.at);
        }
    }
    // a path that stays keeps the last road at the node it begins at
    let mut paths = Paths::new(graph, features, out);
    for (road, list) in std::mem::take(&mut paths.midway) {
        feet.entry(road).or_default().extend(list);
    }
    let path_nodes = paths.nodes.clone();
    let marks: BTreeSet<usize> = landmarks
        .iter()
        .filter_map(|one| {
            graph
                .stretches
                .iter()
                .position(|s| s.id == one.side.stretch)
        })
        .collect();
    Needs {
        nearest,
        feet,
        marks,
        path_nodes,
    }
}

/// Whether at least half of a part of a stretch lies in a village or a town, or the free end it leads to does.
fn mostly_in_place(
    places: &Places,
    horizontal: f64,
    points: &[Point],
    part: super::Part,
    free: Option<Point>,
) -> bool {
    let line = slice_points(points, part.0, part.1);
    2.0 * sum(&places.along(&line, horizontal)) >= part.1 - part.0
        || free.is_some_and(|p| places.near(p, horizontal))
}

/// Rule 6.4 of design 6.6: a footpath of a village or a town that runs within [`PATH_APART_M`] of a road that stays or of
/// another path that stays for at least [`PATH_SHARE`] of its length goes, and of two paths side by side the shorter one
/// goes. So does a dead end that leads to no chosen building and no landmark.
///
/// It stays when it leaves the place, when it is the only way between two parts of the network, when it runs to a chosen
/// building or a landmark, and when it is one the user holds, one at a lot or one at the edge of the map. A driveway is
/// rule 4's and is left alone here: a short one runs within reach of the street it begins at for all of its length.
///
/// What the data do not tell is kept: a path that leads to a summit, a view point or another named place is not known
/// here, so it stays only through the tests above.
///
/// At 1:1 and above nothing changes.
pub fn apart_paths(
    graph: &RoadGraph,
    features: &[Feature],
    served: &Served,
    lots: &[LotArea],
    landmarks: &[Landmark],
    out: &mut RoadChanges,
) {
    if served.scale.horizontal >= 1.0 {
        return;
    }
    let horizontal = served.scale.horizontal;
    let places = Places::new(served.sites, served.groups, horizontal, |kind| {
        kind != GroupKind::Single
    });
    if places.is_empty() {
        return;
    }
    // what a path may lead to and stay
    let built: Vec<Rect> = (served.sites.iter().enumerate())
        .filter(|(i, _)| served.is_chosen(*i))
        .map(|(_, site)| real_rect(site, horizontal))
        .collect();
    let built = Places::of(built);
    let reaches_mark = |p: Point| {
        landmarks
            .iter()
            .any(|one| one.rect.distance(p) <= LANDMARK_REACH_M)
    };
    // the roads that stay, in map metres, and the parts each stretch keeps
    let net = Network::new(graph, served, out);
    let roads = Lines::new(
        (graph.stretches.iter().enumerate())
            .filter(|(_, s)| s.family.line_kind() == LineKind::Road)
            .filter_map(|(i, s)| Some((i, &s.points[..], net.left(i)?.part))),
        1.0,
    );
    let parts = parts_of(graph);
    let list = paths_to_judge(features, served, lots);
    if list.is_empty() {
        return;
    }
    let paths = Lines::new(
        list.iter().filter_map(|&i| {
            let f = features.get(i)?;
            Some((i, &f.points[..], (0.0, polyline_length(&f.points))))
        }),
        1.0,
    );
    let mut stays: BTreeSet<usize> = BTreeSet::new();
    for &i in &list {
        let Some(f) = features.get(i) else { continue };
        let total = polyline_length(&f.points);
        if total <= 0.0 {
            continue;
        }
        // a path that leaves the place stays
        if 2.0 * sum(&places.along(&f.points, horizontal)) < total {
            stays.insert(i);
            continue;
        }
        let ends: Vec<Point> = [f.points.first(), f.points.last()]
            .into_iter()
            .flatten()
            .copied()
            .collect();
        // the parts of the network the two ends join, by the stretch each touches
        let at_ends: Vec<BTreeSet<usize>> = ends
            .iter()
            .map(|&p| {
                roads
                    .near(&at_point(p), TOUCH_M)
                    .into_keys()
                    .filter_map(|road| parts.get(road).copied().flatten())
                    .collect()
            })
            .collect();
        let joined = at_ends.iter().filter(|roads| !roads.is_empty()).count();
        // the only way between two parts of the network
        if let [one, other] = at_ends.as_slice()
            && !one.is_empty()
            && !other.is_empty()
            && one.is_disjoint(other)
        {
            stays.insert(i);
            continue;
        }
        if joined <= 1 {
            // a dead end: the end that touches no road is the one it leads to, and it goes unless something that stays
            // stands there
            let far = if at_ends.first().is_some_and(BTreeSet::is_empty) {
                ends.first()
            } else {
                ends.last()
            };
            if far.is_some_and(|&p| built.near(p, horizontal) || reaches_mark(p)) {
                stays.insert(i);
            } else {
                out.driveways.insert(f.id.clone(), Extent::Remove);
            }
            continue;
        }
        // most of it beside a road that stays, or beside another path that stays
        if beside_staying(f, i, &roads, &paths, &stays) < PATH_SHARE * total {
            stays.insert(i);
            continue;
        }
        out.driveways.insert(f.id.clone(), Extent::Remove);
    }
}

/// The footpaths of a place that no rule holds, longest first, so that of two paths side by side the shorter one goes.
fn paths_to_judge(features: &[Feature], served: &Served, lots: &[LotArea]) -> Vec<usize> {
    let mut list: Vec<usize> = (features.iter().enumerate())
        .filter(|(_, f)| matches!(f.kind, FeatureKind::Path { street: false, .. }))
        .filter(|(_, f)| served.classes.get(&f.way_id) == Some(&StreetClass::Path))
        .filter(|(_, f)| {
            let width = match f.kind {
                FeatureKind::Path { width_m, .. } => width_m,
                _ => 0.0,
            };
            f.points.iter().all(|p| p.0.is_finite() && p.1.is_finite())
                && !f.nodes.iter().any(|node| *node < 0)
                && !lots.iter().any(|lot| at_lot(lot, &f.points, width))
        })
        .map(|(i, _)| i)
        .collect();
    list.sort_by(|&one, &other| {
        let length = |i: usize| features.get(i).map_or(0.0, |f| polyline_length(&f.points));
        length(other).total_cmp(&length(one)).then_with(|| {
            features
                .get(one)
                .map(|f| &f.id)
                .cmp(&features.get(other).map(|f| &f.id))
        })
    });
    list
}

/// The metres of a path that run within [`PATH_APART_M`] of a road that stays or of another path that stays, measured
/// every [`STEP_M`] along it: the share of it that has a way beside it already.
fn beside_staying(
    f: &Feature,
    at: usize,
    roads: &Lines,
    paths: &Lines,
    stays: &BTreeSet<usize>,
) -> f64 {
    let mut beside = 0.0;
    for pair in f.points.windows(2) {
        let &[a, b] = pair else { continue };
        let length = polyline_length(pair);
        let mut from = 0.0;
        while from < length {
            let to = (from + STEP_M).min(length);
            let share = f64::midpoint(from, to) / length;
            let p = (a.0 + share * (b.0 - a.0), a.1 + share * (b.1 - a.1));
            let near_a_road = !roads.near(&at_point(p), PATH_APART_M).is_empty();
            let near_a_path = paths
                .near(&at_point(p), PATH_APART_M)
                .into_keys()
                .any(|other| other != at && stays.contains(&other));
            if near_a_road || near_a_path {
                beside += to - from;
            }
            from = to;
        }
    }
    beside
}

/// The part of the network each road stretch belongs to, `None` for a railway.
pub(super) fn parts_of(graph: &RoadGraph) -> Vec<Option<usize>> {
    let mut index: BTreeMap<i64, usize> = BTreeMap::new();
    let roads = || {
        graph
            .stretches
            .iter()
            .filter(|s| s.family.line_kind() == LineKind::Road)
    };
    for s in roads() {
        for node in [s.start, s.end] {
            let next = index.len();
            index.entry(node).or_insert(next);
        }
    }
    let mut parent: Vec<usize> = (0..index.len()).collect();
    for s in roads() {
        let (Some(&a), Some(&b)) = (index.get(&s.start), index.get(&s.end)) else {
            continue;
        };
        let (one, other) = (root_of(&mut parent, a), root_of(&mut parent, b));
        if let Some(slot) = parent.get_mut(one.max(other)) {
            *slot = one.min(other);
        }
    }
    graph
        .stretches
        .iter()
        .map(|s| {
            if s.family.line_kind() != LineKind::Road {
                return None;
            }
            index.get(&s.start).map(|&node| root_of(&mut parent, node))
        })
        .collect()
}

/// The root of a part, by the union of its parents.
fn root_of(parent: &mut [usize], mut at: usize) -> usize {
    loop {
        let up = parent.get(at).copied().unwrap_or(at);
        if up == at {
            return at;
        }
        at = up;
    }
}
