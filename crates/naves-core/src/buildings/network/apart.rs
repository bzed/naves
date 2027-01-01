// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! What the net of a village or a town loses once its buildings are chosen, on a map at a scale under 1:1 (design 6.6,
//! rule 6). Its streets are chosen before, by [`super::street_net`]; this is what no chosen building needs of them and
//! of the paths:
//!
//! 1. **Dead ends** ([`dead_ends`]): a dead end of a small street goes, or is cut back to the last building it serves,
//!    when no chosen building has it as its nearest street, again until nothing changes.
//! 2. **Paths beside a road** ([`apart_paths`]): a footpath of a place that runs within [`PATH_APART_M`] of a road or of
//!    another path that stays for at least [`PATH_SHARE`] of its length goes, and of two paths side by side the shorter
//!    one does.
//! 3. **Few paths** ([`few_paths`]): no place keeps more than [`PATH_SHARE_OF_REAL`] times the metres of path per
//!    hectare it has in reality, as far as the paths that no rule holds allow it.
//!
//! All three hold back what the other rules hold back: what the user edited or marked `naves:keep`, a lot, a bridge, a
//! tunnel, a roundabout, a level crossing, and a way another rule has changed already. The number of connected parts of
//! the network never grows. The changes carry [`RoadRule::DeadEnd`] and [`RoadRule::PathApart`] in the report.

use std::collections::{BTreeMap, BTreeSet};

use super::narrow::{TOUCH_M, at_point, drop_paths_hanging_on, road_lines, small_street};
use super::net::Homes;
use super::served::{
    Lines, Network, Paths, SAVED_MIN_M, SERVED_M, Served, StreetClass, at_lot, shortened,
};
use super::{Extent, Places, RoadChanges, RoadRule, level_crossings, real_rect, sum};
use crate::buildings::group::GroupKind;
use crate::buildings::sides::{Foot, SideId};
use crate::catalog::LineKind;
use crate::features::{Feature, FeatureKind};
use crate::flat::{Point, Rect};
use crate::lot::LotArea;
use crate::roadnet::{RoadGraph, Stretch, polyline_length, slice_points};

/// A footpath of a village or a town that runs this near to a road or to another path that stays, in map metres, for
/// [`PATH_SHARE`] of its length, is no way of its own (rule 6.4).
pub const PATH_APART_M: f64 = 15.0;

/// The share of its length a path must run beside a road or another path that stays to go (rule 6.4).
pub const PATH_SHARE: f64 = 0.70;

/// A village or a town keeps at most this many times the metres of path per hectare that it has in reality (rule 6.5).
pub const PATH_SHARE_OF_REAL: f64 = 1.25;

/// A path that ends this near to the outline of a landmark leads to it, in map metres.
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
    beside: &[Option<Foot>],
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
    } = needs_of(graph, features, served, landmarks, beside, &net, out);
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
        // a held path that begins at an end of the stub needs that end: the stub may not lose it
        let mut required = false;
        for (node, at) in left.ends.into_iter().zip([0.0, total]) {
            let last = |n: i64| net.others(n, i).next().is_none();
            if node.is_some_and(|n| last(n) && path_nodes.contains(&n)) {
                needs.push(at);
                required = true;
            }
        }
        // back to the last building that stands at it: the metres the cut saves decide, at whichever end of the stretch
        // the part that stays then lies
        let cut = if needs.is_empty() {
            None
        } else {
            shortened(on, total, &needs, &[]).filter(|(_, gone)| gone.1 - gone.0 >= SAVED_MIN_M)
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
        } else if required {
            // what needs the street cannot do without it and no cut of it is worth making: it stays as it is
            continue;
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
    beside: &[Option<Foot>],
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
    // the house of a street that went stands at the one the choice gave it to, which may be further away
    let index: BTreeMap<&str, usize> = (graph.stretches.iter().enumerate())
        .map(|(i, s)| (s.id.as_str(), i))
        .collect();
    for (site, foot) in beside.iter().enumerate() {
        if let Some(foot) = foot.as_ref().filter(|_| served.is_chosen(site))
            && let Some(&road) = index.get(foot.side.stretch.as_str())
        {
            nearest.insert(road);
            feet.entry(road).or_default().push(foot.along_m);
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
    // what the ways are, each of them alone before the rule judges it
    let mut stays: BTreeSet<usize> = BTreeSet::new();
    for way in joined_paths(features, &list, &roads, &parts) {
        let total = way.total;
        if total <= 0.0 {
            continue;
        }
        // a way that leaves the place stays
        let (mut within, mut beside) = (0.0, 0.0);
        for &i in &way.at {
            let Some(f) = features.get(i) else {
                continue;
            };
            within += sum(&places.along(&f.points, horizontal));
            beside += beside_staying(f, i, &roads, &paths, &stays);
        }
        if 2.0 * within < total {
            stays.extend(way.at.iter().copied());
            continue;
        }
        // the only way between two parts of the network
        if connectors(&way) {
            stays.extend(way.at.iter().copied());
            continue;
        }
        let joined = way
            .ends
            .iter()
            .filter(|(_, parts)| !parts.is_empty())
            .count();
        let gone = if joined <= 1 {
            // a dead end: the ends that touch no road are the ones it leads to, and it goes unless something that
            // stays stands there
            !way.ends
                .iter()
                .filter(|(_, parts)| parts.is_empty())
                .any(|&(p, _)| built.near(p, horizontal) || reaches_mark(p))
        } else {
            // most of it beside a road that stays, or beside another path that stays
            beside >= PATH_SHARE * total
        };
        if gone {
            for &i in &way.at {
                if let Some(f) = features.get(i) {
                    out.driveways.insert(f.id.clone(), Extent::Remove);
                }
            }
        } else {
            stays.extend(way.at.iter().copied());
        }
    }
}

/// Whether `way` is the only way between two parts of the road network: its two ends touch two of them that nothing
/// else joins.
fn connectors(way: &JoinedPath) -> bool {
    if let [(_, one), (_, other)] = way.ends.as_slice() {
        !one.is_empty() && !other.is_empty() && one.is_disjoint(other)
    } else {
        false
    }
}

/// One way of the footpaths of a place: the ways of OpenStreetMap that make it together, because they meet at a node
/// that no road touches, and where that way ends.
struct JoinedPath {
    /// Its paths, by their place among the features.
    at: Vec<usize>,
    /// Its length, in map metres.
    total: f64,
    /// Its loose ends, each with the parts of the network it touches: an end a road reaches is a loose one.
    ends: Vec<(Point, BTreeSet<usize>)>,
}

/// The ways that the footpaths `list` make together, each with its loose ends and the parts of the network they touch.
/// Two footpaths that meet at a node no road touches are one way: a boundary of OpenStreetMap's ways turns no through
/// path into a dead end.
fn joined_paths(
    features: &[Feature],
    list: &[usize],
    roads: &Lines,
    parts: &[Option<usize>],
) -> Vec<JoinedPath> {
    let mut parent: Vec<usize> = (0..list.len()).collect();
    let mut at: BTreeMap<i64, usize> = BTreeMap::new();
    for (k, &i) in list.iter().enumerate() {
        let Some(f) = features.get(i) else {
            continue;
        };
        for (&node, &p) in f.nodes.iter().zip(&f.points) {
            // a node a road touches is where a way may begin or end
            if !roads.near(&at_point(p), TOUCH_M).is_empty() {
                continue;
            }
            match at.get(&node).copied() {
                Some(other) => meet(&mut parent, other, k),
                None => {
                    let _ = at.insert(node, k);
                }
            }
        }
    }
    let mut of: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    for k in 0..list.len() {
        of.entry(root(&mut parent, k)).or_default().push(k);
    }
    of.into_values()
        .map(|of| {
            let at_of: Vec<usize> = (of.iter()).filter_map(|&k| list.get(k).copied()).collect();
            // how many of the ways of this one each node of it is in: a node of two of them is no loose end
            let mut in_ways: BTreeMap<i64, BTreeSet<usize>> = BTreeMap::new();
            for &i in &at_of {
                if let Some(f) = features.get(i) {
                    for &node in &f.nodes {
                        in_ways.entry(node).or_default().insert(i);
                    }
                }
            }
            let mut ends: Vec<(Point, BTreeSet<usize>)> = Vec::new();
            let mut total = 0.0;
            for &i in &at_of {
                let Some(f) = features.get(i) else {
                    continue;
                };
                total += polyline_length(&f.points);
                let shared = |node: &i64| in_ways.get(node).is_some_and(|at| at.len() > 1);
                for (node, p) in [
                    (f.nodes.first(), f.points.first()),
                    (f.nodes.last(), f.points.last()),
                ] {
                    let (Some(node), Some(&p)) = (node, p) else {
                        continue;
                    };
                    if shared(node) {
                        continue;
                    }
                    let touched = roads
                        .near(&at_point(p), TOUCH_M)
                        .into_keys()
                        .filter_map(|road| parts.get(road).copied().flatten())
                        .collect();
                    ends.push((p, touched));
                }
            }
            JoinedPath {
                at: at_of,
                total,
                ends,
            }
        })
        .collect()
}

/// Whether the ways `a` and `b` are one, by the root of the one.
fn meet(parent: &mut [usize], a: usize, b: usize) {
    let (a, b) = (root(parent, a), root(parent, b));
    if let Some(slot) = parent.get_mut(a.max(b)) {
        *slot = a.min(b);
    }
}

/// The root of a way, by the union of its parents.
fn root(parent: &mut [usize], mut at: usize) -> usize {
    loop {
        let up = parent.get(at).copied().unwrap_or(at);
        if up == at {
            return at;
        }
        at = up;
    }
}

/// Rule 6.5 of design 6.6: a village or a town keeps at most [`PATH_SHARE_OF_REAL`] times the metres of path per hectare
/// that it has in reality. The paths that no rule holds come back one after the other as long as that lasts: always one
/// that hangs on a road or a path that stays, one that joins two such places before a dead end, and the longer one
/// first. What is left goes, and so does a path that hangs on nothing. A path that is the only way between two parts of
/// the network stays whatever the place has room for, and counts against it: the free paths get what is left.
///
/// At 1:1 and above nothing changes.
pub fn few_paths(
    graph: &RoadGraph,
    features: &[Feature],
    served: &Served,
    lots: &[LotArea],
    out: &mut RoadChanges,
) {
    let horizontal = served.scale.horizontal;
    if horizontal >= 1.0 {
        return;
    }
    let is_path = |f: &Feature| matches!(f.kind, FeatureKind::Path { .. });
    let stays = |f: &Feature, out: &RoadChanges| out.driveways.get(&f.id) != Some(&Extent::Remove);
    let (on_map, in_reality) = (
        Homes::of_places(served, false),
        Homes::of_places(served, true),
    );
    // what each place has and may have, in map metres
    let mut has: BTreeMap<usize, f64> = BTreeMap::new();
    let mut may: BTreeMap<usize, f64> = BTreeMap::new();
    for f in features.iter().filter(|f| is_path(f)) {
        for (place, metres) in in_reality.metres(&f.points, 1.0 / horizontal) {
            *may.entry(place).or_default() += PATH_SHARE_OF_REAL * horizontal * metres;
        }
        if stays(f, out) {
            for (place, metres) in on_map.metres(&f.points, 1.0) {
                *has.entry(place).or_default() += metres;
            }
        }
    }
    let open: Vec<(usize, BTreeMap<usize, f64>)> = paths_to_judge(features, served, lots)
        .into_iter()
        .filter_map(|i| Some((i, features.get(i).filter(|f| stays(f, out))?)))
        .map(|(i, f)| (i, on_map.metres(&f.points, 1.0)))
        // a path of no place is none of this rule
        .filter(|(_, near)| !near.is_empty())
        .collect();
    let judged: Vec<usize> = open.iter().map(|(i, _)| *i).collect();
    for (_, near) in &open {
        for (place, metres) in near {
            *has.entry(*place).or_default() -= metres;
        }
    }
    let net = Network::new(graph, served, out);
    let roads = Lines::new(
        (graph.stretches.iter().enumerate())
            .filter(|(_, s)| s.family.line_kind() == LineKind::Road)
            .filter_map(|(i, s)| Some((i, &s.points[..], net.left(i)?.part))),
        1.0,
    );
    // a path that is the only way between two parts of the network stays, whatever the place has room for: it counts
    // against what a place may have, and the free paths get what is left
    let mut required: BTreeSet<usize> = BTreeSet::new();
    for way in joined_paths(features, &judged, &roads, &parts_of(graph)) {
        if connectors(&way) {
            required.extend(way.at.iter().copied());
        }
    }
    let mut nodes: BTreeSet<i64> = (features.iter().enumerate())
        .filter(|(i, f)| is_path(f) && stays(f, out) && !judged.contains(i))
        .flat_map(|(_, f)| f.nodes.iter().copied())
        .collect();
    let mut waiting: Vec<(usize, BTreeMap<usize, f64>)> = Vec::new();
    for (i, near) in open {
        let Some(f) = features.get(i) else {
            continue;
        };
        if required.contains(&i) {
            for (place, metres) in near {
                *has.entry(place).or_default() += metres;
            }
            nodes.extend(f.nodes.iter().copied());
        } else {
            waiting.push((i, near));
        }
    }
    for both in [true, false] {
        // the longest first, and from the start again once one came in: others may hang on it
        let mut at = 0;
        while let Some((i, near)) = waiting.get(at) {
            at += 1;
            let Some(f) = features.get(*i) else { continue };
            let hangs = |node: Option<&i64>, p: Option<&Point>| {
                node.is_some_and(|node| nodes.contains(node))
                    || p.is_some_and(|&p| !roads.near(&at_point(p), TOUCH_M).is_empty())
            };
            let ends = [
                hangs(f.nodes.first(), f.points.first()),
                hangs(f.nodes.last(), f.points.last()),
            ];
            let fits = (near.iter()).all(|(place, metres)| {
                let limit = may.get(place).copied().unwrap_or(0.0);
                has.get(place).copied().unwrap_or(0.0) + metres <= limit
            });
            if !fits || !ends.contains(&true) || (both && ends.contains(&false)) {
                continue;
            }
            for (place, metres) in near {
                *has.entry(*place).or_default() += metres;
            }
            nodes.extend(f.nodes.iter().copied());
            waiting.remove(at - 1);
            at = 0;
        }
    }
    for (i, _) in waiting {
        if let Some(f) = features.get(i) {
            out.driveways.insert(f.id.clone(), Extent::Remove);
        }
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
