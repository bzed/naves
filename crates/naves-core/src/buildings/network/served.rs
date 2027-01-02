// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The roads that follow the choice of the buildings (design 6.6, rules 2 to 4): farm roads become gravel, service roads
//! and driveways stay only as far as something needs them.
//!
//! What is near to what is a question of the real place: distances between a wall and a road are real metres, with the
//! buildings and the lines of the roads both taken back to their real places. Places along a road are map metres, as in
//! every [`StretchChange`], and so are the lengths of what is built or left out.
//!
//! The rules look at the network as the changes before them left it, and never take out a road that something is joined
//! by. Only roads join: a railway does not. A road that ends at the edge of the map (a node below 0) goes on there.

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use rstar::primitives::{GeomWithData, Rectangle};
use rstar::{AABB, RTree};

use super::{
    Extent, Part, Places, RoadChanges, RoadRule, level_crossings, outcome, real_rect, sum,
};
use crate::buildings::read::boxed;
use crate::buildings::{Group, GroupKind, Site};
use crate::catalog::{Family, LineKind};
use crate::conform::core_reach_m;
use crate::features::{Feature, FeatureKind};
use crate::flat::{LIMIT, Point, Rect, dot, segment_distance};
use crate::lot::{LotArea, contains};
use crate::osm::OsmWays;
use crate::project::Scale;
use crate::roadnet::{EPS_M, RoadGraph, Stretch, bounds, polyline_length, slice_points};

/// A road or driveway further from the wall than this, in real metres, does not serve a building.
pub(crate) const SERVED_M: f64 = 40.0;
/// Two roads are equally near to a building when they differ by less than this, in real metres.
const SAME_M: f64 = 0.01;
/// So far behind the foot point of the last building it serves a dead end goes on, in map metres.
const BEHIND_M: f64 = 2.0;
/// A dead end is never cut shorter than this, in map metres: half the width of the widest road it can hang on (6 m), the
/// shortest piece with its cap, and what the clean-up takes for a stub ([`crate::netclean::STUB_MAX_M`]) is less.
const LEFT_MIN_M: f64 = 15.0;
/// A cut that takes away less than this, in map metres, is not made.
pub(crate) const SAVED_MIN_M: f64 = 10.0;
/// A driveway is not cut for less than this, in map metres; it is painted, so it can have any length.
const PAINTED_MIN_M: f64 = 1.0;
/// Driveways without a building of their own that close a loop with one that stays are a part of it when they are together
/// not longer than this, in real metres; longer ones are a way of their own.
const CLOSING_M: f64 = 50.0;
/// A road that leads on to more stretches than this goes on to another place.
const REGION_MAX: usize = 200;
/// Two ends of a road count as not joined otherwise if this many stretches do not tell. It bounds the work for one road.
const SEARCH_MAX: usize = 5000;

/// What a street is in OpenStreetMap, the least important first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum StreetClass {
    /// `service`.
    Service,
    /// `living_street`.
    LivingStreet,
    /// `residential`, and `pedestrian`, which is built as a residential street is.
    Residential,
    /// `unclassified`.
    Unclassified,
    /// `tertiary`.
    Tertiary,
    /// `track`.
    Track,
    /// `secondary` and above.
    Main,
    /// A footpath, a cycleway, steps or a walk: no road, painted on the ground
    /// ([`FeatureKind::Path`](crate::features::FeatureKind::Path)). Highest, so that no road ever gives way to one.
    Path,
}

/// The class of each way, from the ways after the user's edits. A stretch has the highest class of the ways it is made
/// of ([`Stretch::made_of`]).
///
/// [`StreetClass::Path`] is the one class no stretch ever has: a way of it is no road but a painted path. It tells a
/// footpath of OpenStreetMap from a way no rule has a class for, which is what the user holds and what rule 6.4 of
/// design 6.6 leaves alone. A pedestrian line is no path but a street, a [`StreetClass::Residential`] one.
///
/// A way without a class is never changed by a rule, nor is a stretch that is partly made of one: a way with another
/// `highway` value or none, a way with `naves:keep=yes` (which the editor gives to every way that is drawn or changed), and
/// a parking aisle, which belongs to its car park.
#[must_use]
pub fn street_classes(ways: &OsmWays) -> BTreeMap<i64, StreetClass> {
    let class = |tags: &BTreeMap<String, String>| {
        let get = |key: &str| tags.get(key).map(String::as_str);
        if get("naves:keep") == Some("yes") || get("service") == Some("parking_aisle") {
            return None;
        }
        Some(match get("highway")? {
            "motorway" | "motorway_link" | "trunk" | "trunk_link" | "primary" | "primary_link"
            | "secondary" | "secondary_link" => StreetClass::Main,
            "track" => StreetClass::Track,
            "tertiary" | "tertiary_link" => StreetClass::Tertiary,
            "unclassified" => StreetClass::Unclassified,
            // a pedestrian line is built as a street, and a street beside houses like a residential one
            "residential" | "pedestrian" => StreetClass::Residential,
            "living_street" => StreetClass::LivingStreet,
            "service" => StreetClass::Service,
            "path" | "footway" | "cycleway" | "bridleway" | "steps" => StreetClass::Path,
            _ => return None,
        })
    };
    ways.ways
        .iter()
        .filter_map(|way| Some((way.id, class(&way.tags)?)))
        .collect()
}

/// The buildings that the roads serve.
#[derive(Debug, Clone, Copy)]
pub struct Served<'a> {
    /// The buildings.
    pub sites: &'a [Site],
    /// Their groups.
    pub groups: &'a [Group],
    /// Whether each of the sites is built. One without an entry is not.
    pub chosen: &'a [bool],
    /// The classes of the ways ([`street_classes`]).
    pub classes: &'a BTreeMap<i64, StreetClass>,
    /// The scale of the map: the sites and the roads are at their places on it.
    pub scale: &'a Scale,
}

impl Served<'_> {
    pub(crate) fn is_chosen(&self, site: usize) -> bool {
        self.chosen.get(site) == Some(&true)
    }

    /// The highest class of the ways of a stretch, None if one of them has none.
    pub(crate) fn class(&self, s: &Stretch) -> Option<StreetClass> {
        let mut highest = None;
        for way in s.made_of() {
            highest = highest.max(Some(*self.classes.get(&way)?));
        }
        highest
    }
}

/// Whether a road is not paved.
fn is_track(family: Family) -> bool {
    matches!(family, Family::Grav | Family::Mud)
}

/// Whether `a`-`b` and `c`-`d` cross. Two that only touch are found by the distance of their ends.
fn cross(a: Point, b: Point, c: Point, d: Point) -> bool {
    let side = |p: Point, q: Point, r: Point| (q.0 - p.0) * (r.1 - p.1) - (q.1 - p.1) * (r.0 - p.0);
    side(a, b, c) * side(a, b, d) < 0.0 && side(c, d, a) * side(c, d, b) < 0.0
}

/// Whether no rule may cut a street path: one with no class of its own — the aisle of a car park, or a way the user
/// holds —, one with a point that is not a number, one at the edge of the map, and one at a lot, which it is in or not
/// farther from than its own width.
pub(crate) fn fixed_path(f: &Feature, width_m: f64, served: &Served, lots: &[LotArea]) -> bool {
    let finite = f.points.iter().all(|p| p.0.is_finite() && p.1.is_finite());
    served.classes.get(&f.way_id) != Some(&StreetClass::Service)
        || !finite
        || f.nodes.iter().any(|n| *n < 0)
        || lots.iter().any(|lot| at_lot(lot, &f.points, width_m))
}

/// Whether a line comes within `reach` of the edge of the lot or runs inside it.
pub(crate) fn at_lot(lot: &LotArea, line: &[Point], reach: f64) -> bool {
    let ((low, high), (min, max)) = (bounds(&lot.outer), bounds(line));
    let apart = min.0 > high.0 + reach
        || max.0 < low.0 - reach
        || min.1 > high.1 + reach
        || max.1 < low.1 - reach;
    if apart {
        return false;
    }
    let rings = || std::iter::once(&lot.outer).chain(&lot.holes);
    line.first().is_some_and(|&p| contains(lot, p))
        || line.windows(2).any(|pair| {
            let &[a, b] = pair else { return false };
            rings().flat_map(|ring| ring.windows(2)).any(|edge| {
                let &[c, d] = edge else { return false };
                cross(a, b, c, d)
                    || segment_distance(a, c, d) <= reach
                    || segment_distance(b, c, d) <= reach
                    || segment_distance(c, a, b) <= reach
                    || segment_distance(d, a, b) <= reach
            })
        })
}

/// Whether a stretch is in a lot or as near to one as the lot step looks for the roads that decide its surface (see
/// [`crate::lot::surfaces`]), where a small street counts with the width of a town street.
pub fn at_lots(lots: &[LotArea], cell_m: f64) -> impl Fn(&Stretch) -> bool {
    move |s| {
        let family = if s.small_street {
            Family::City
        } else {
            s.family
        };
        let reach = core_reach_m(family.width_m() / 2.0, cell_m) + cell_m;
        lots.iter().any(|lot| at_lot(lot, &s.points, reach))
    }
}

/// Whether no rule may change a stretch: one that the user holds, a bridge, a tunnel, a part of a roundabout, a main road
/// (the families of `secondary` and above), and one at a lot ([`at_lots`]).
pub fn exempt(lots: &[LotArea], cell_m: f64) -> impl Fn(&Stretch) -> bool {
    let at_lots = at_lots(lots, cell_m);
    move |s| {
        s.held
            || s.bridge
            || s.tunnel
            || s.roundabout
            || matches!(s.family, Family::Asf1 | Family::Asf2)
            || at_lots(s)
    }
}

/// A piece of a line at its real place.
struct Piece {
    line: usize,
    /// Where it starts along the line, in map metres.
    from_m: f64,
    length_m: f64,
    ends: (Point, Point),
}

/// Lines at their real places, to ask which is near to a building. The side of a street a building belongs to asks the
/// same question, with another reach ([`crate::buildings::feet`]).
pub(crate) struct Lines(RTree<GeomWithData<Rectangle<[f64; 2]>, Piece>>);

/// The place on a line that is nearest to a wall.
#[derive(Clone, Copy)]
pub(crate) struct Foot {
    /// In real metres.
    pub(crate) away: f64,
    /// Along the line, in map metres.
    pub(crate) at: f64,
}

impl Lines {
    /// `parts`: each line with its number and the part of it that is there.
    pub(crate) fn new<'a>(
        parts: impl Iterator<Item = (usize, &'a [Point], Part)>,
        horizontal: f64,
    ) -> Lines {
        let mut pieces = Vec::new();
        for (line, points, (from, to)) in parts {
            let mut run = from;
            for pair in slice_points(points, from, to).windows(2) {
                let &[a, b] = pair else { continue };
                let length_m = polyline_length(pair);
                let ends = [a, b].map(|p| (p.0 / horizontal, p.1 / horizontal));
                if ends
                    .iter()
                    .all(|p| p.0.abs() <= LIMIT && p.1.abs() <= LIMIT)
                {
                    let piece = Piece {
                        line,
                        from_m: run,
                        length_m,
                        ends: (ends[0], ends[1]),
                    };
                    pieces.push(boxed(&ends, piece));
                }
                run += length_m;
            }
        }
        Lines(RTree::bulk_load(pieces))
    }

    /// The lines within `reach` real metres of a building at its real place, each with its nearest place.
    pub(crate) fn near(&self, rect: &Rect, reach: f64) -> BTreeMap<usize, Foot> {
        let mut feet: BTreeMap<usize, Foot> = BTreeMap::new();
        let corners = rect.grown(reach).corners();
        if !corners
            .iter()
            .all(|p| p.0.abs() <= LIMIT && p.1.abs() <= LIMIT)
        {
            return feet;
        }
        let around = AABB::from_points(&corners.map(|p| [p.0, p.1]));
        for found in self.0.locate_in_envelope_intersecting(around) {
            let piece = &found.data;
            let (away, share) = foot(rect, piece.ends.0, piece.ends.1);
            if away > reach {
                continue;
            }
            let own = Foot {
                away,
                at: piece.from_m + share * piece.length_m,
            };
            feet.entry(piece.line)
                .and_modify(|best| {
                    // of two pieces that are equally near the first one, whatever the order of the tree
                    if (own.away, own.at) < (best.away, best.at) {
                        *best = own;
                    }
                })
                .or_insert(own);
        }
        feet
    }
}

/// How near a line piece comes to a rectangle, and where, as a share of its length. Where the wall runs along it, the
/// place is the one beside the middle of the building.
fn foot(rect: &Rect, a: Point, b: Point) -> (f64, f64) {
    let way = (b.0 - a.0, b.1 - a.1);
    let square = dot(way, way);
    let beside = |p: Point| {
        if square > 0.0 {
            (dot((p.0 - a.0, p.1 - a.1), way) / square).clamp(0.0, 1.0)
        } else {
            0.0
        }
    };
    let through = rect.chord(a, b, 0.0).map(|(from, to)| from.midpoint(to));
    let mut best = (f64::INFINITY, 0.0);
    // the distance has no dents, so its smallest value is at one of these
    let shares = [through, Some(beside(rect.centre)), Some(0.0), Some(1.0)];
    let shares = shares.into_iter().flatten();
    for share in shares.chain(rect.corners().map(beside)) {
        let away = rect.distance((a.0 + share * way.0, a.1 + share * way.1));
        if away < best.0 - 1e-6 {
            best = (away, share);
        }
    }
    best
}

/// What is left of a road.
#[derive(Clone, Copy)]
pub(crate) struct Left {
    pub(crate) part: Part,
    /// The nodes at the start and the end of the stretch, None where it was cut.
    pub(crate) ends: [Option<i64>; 2],
}

/// The road network as the changes so far leave it.
pub(crate) struct Network<'a> {
    graph: &'a RoadGraph,
    served: &'a Served<'a>,
    pub(crate) class: Vec<Option<StreetClass>>,
    /// Whether a road is not paved, or not any more.
    track: Vec<bool>,
    /// None for a road that is gone and for a railway.
    pub(crate) left: Vec<Option<Left>>,
    /// The roads at each node, each once.
    at: BTreeMap<i64, BTreeSet<usize>>,
}

impl<'a> Network<'a> {
    pub(crate) fn new(
        graph: &'a RoadGraph,
        served: &'a Served<'a>,
        changes: &RoadChanges,
    ) -> Network<'a> {
        let mut net = Network {
            graph,
            served,
            class: graph.stretches.iter().map(|s| served.class(s)).collect(),
            track: (graph.stretches.iter())
                .map(|s| {
                    let change = changes.stretches.get(&s.id);
                    is_track(s.family) || change.is_some_and(|c| c.gravel.is_some())
                })
                .collect(),
            left: Vec::with_capacity(graph.stretches.len()),
            at: BTreeMap::new(),
        };
        for (i, s) in graph.stretches.iter().enumerate() {
            let total = polyline_length(&s.points);
            let part = match changes.stretches.get(&s.id) {
                _ if s.family.line_kind() != LineKind::Road => None,
                Some(change) => outcome(s, change).map(|o| o.kept),
                None => Some((0.0, total)),
            };
            let left = part.map(|part| Left {
                part,
                ends: [
                    (part.0 <= EPS_M).then_some(s.start),
                    (total - part.1 <= EPS_M).then_some(s.end),
                ],
            });
            for node in left.iter().flat_map(|l| l.ends).flatten() {
                net.at.entry(node).or_default().insert(i);
            }
            net.left.push(left);
        }
        net
    }

    pub(crate) fn left(&self, i: usize) -> Option<Left> {
        self.left.get(i).copied().flatten()
    }

    /// The other roads at a node.
    pub(crate) fn others(&self, node: i64, but: usize) -> impl Iterator<Item = usize> + '_ {
        let here = self.at.get(&node).into_iter().flatten().copied();
        here.filter(move |&i| i != but)
    }

    /// Whether something goes on at a node without the road `but`.
    pub(crate) fn goes_on(&self, node: i64, but: usize) -> bool {
        node < 0 || self.others(node, but).next().is_some()
    }

    /// Whether at a node without the road `but` a bridge or a tunnel would end in nothing.
    pub(crate) fn leaves_a_bridge(&self, node: i64, but: usize) -> bool {
        let mut others = self.others(node, but);
        let only = others.next().filter(|_| others.next().is_none());
        only.and_then(|i| self.graph.stretches.get(i))
            .is_some_and(|s| s.bridge || s.tunnel)
    }

    /// Takes a road out; the roads at its ends are judged again.
    pub(crate) fn remove(&mut self, i: usize) -> BTreeSet<usize> {
        let mut touched = BTreeSet::new();
        let gone = self.left.get_mut(i).and_then(Option::take);
        for node in gone.iter().flat_map(|l| l.ends).flatten() {
            if let Some(here) = self.at.get_mut(&node) {
                here.remove(&i);
                touched.extend(here.iter().copied());
            }
        }
        touched
    }

    /// Whether the other roads join the two ends `a` and `b` of the road `but`: for a paved road only the paved ones, a
    /// track is no way round.
    /// The search goes on from both in turn, so it ends as soon as the smaller side is known, and gives up after
    /// [`SEARCH_MAX`] stretches.
    fn joined(&self, a: i64, b: i64, but: usize) -> bool {
        let start = |node| (BTreeSet::from([node]), VecDeque::from([node]));
        let (mut own, mut other) = (start(a), start(b));
        let mut looked = 0_usize;
        let is_track = |i: usize| self.track.get(i) != Some(&false);
        let any = is_track(but);
        while looked <= SEARCH_MAX {
            let Some(node) = own.1.pop_front() else {
                return false;
            };
            for i in self.others(node, but) {
                looked += 1;
                if !any && is_track(i) {
                    continue;
                }
                let ends = self.left(i).map(|l| l.ends);
                for next in ends.into_iter().flatten().flatten() {
                    if other.0.contains(&next) {
                        return true;
                    }
                    if own.0.insert(next) {
                        own.1.push_back(next);
                    }
                }
            }
            std::mem::swap(&mut own, &mut other);
        }
        false
    }

    /// The road each building stands at, and where: the nearest one that vehicles use, at most [`SERVED_M`] away; of
    /// some that are equally near, as at a crossing, the most important. No deck and no tunnel serves a building.
    pub(crate) fn feet(&self) -> Vec<Option<(usize, f64)>> {
        let horizontal = self.served.scale.horizontal;
        let roads = self
            .graph
            .stretches
            .iter()
            .enumerate()
            .filter(|(_, s)| s.drivable && !s.bridge && !s.tunnel)
            .filter_map(|(i, s)| Some((i, &s.points[..], self.left(i)?.part)));
        let lines = Lines::new(roads, horizontal);
        let class = |i: usize| self.class.get(i).copied().flatten();
        self.served
            .sites
            .iter()
            .map(|site| {
                let near = lines.near(&real_rect(site, horizontal), SERVED_M);
                let nearest = near.values().map(|f| f.away).fold(f64::INFINITY, f64::min);
                near.into_iter()
                    .filter(|(_, f)| f.away <= nearest + SAME_M)
                    .max_by(|(i, _), (k, _)| class(*i).cmp(&class(*k)).then(k.cmp(i)))
                    .map(|(i, f)| (i, f.at))
            })
            .collect()
    }
}

/// Farm roads (design 6.6, rule 2): a `service`, `residential` or `unclassified` road that a building of a
/// [`GroupKind::Farm`] stands at, and that ends there, becomes gravel.
///
/// It ends there if all that can be reached from it without passing one of its two ends serves this farm or nothing:
/// that end is where the farm hangs on the network. Then everything behind it is judged at once, so that a yard with a ring
/// of roads is of one surface. The road goes on if it leads to a building of another group, to a `tertiary` road or above,
/// to a lot, out of the map or to very many roads. All buildings count, chosen or not: the surface of a road does not
/// depend on the choice. `graph` is the one of [`crate::roadnet::build_graph`]; `untouched` tells the roads that no rule
/// may change ([`exempt`]), `at_lots` those that lead to a lot ([`at_lots`]), also where the user holds them.
pub fn farm_roads(
    graph: &RoadGraph,
    served: &Served,
    untouched: &dyn Fn(&Stretch) -> bool,
    at_lots: &dyn Fn(&Stretch) -> bool,
    out: &mut RoadChanges,
) {
    if !served.groups.iter().any(|g| g.kind == GroupKind::Farm) {
        return;
    }
    let net = Network::new(graph, served, out);
    let mut group_of = vec![None; served.sites.len()];
    for (g, group) in served.groups.iter().enumerate() {
        for &i in &group.members {
            if let Some(slot) = group_of.get_mut(i) {
                *slot = Some(g);
            }
        }
    }
    let mut at_roads: BTreeMap<usize, BTreeSet<usize>> = BTreeMap::new();
    for (foot, group) in net.feet().iter().zip(&group_of) {
        if let (Some((road, _)), Some(group)) = (foot, group) {
            at_roads.entry(*road).or_default().insert(*group);
        }
    }
    let farm = |i: usize| match at_roads.get(&i).map(|of| of.iter().collect::<Vec<_>>()) {
        Some(of) if of.len() == 1 => of.first().map(|g| **g).filter(|g| {
            let group = served.groups.get(*g);
            group.is_some_and(|group| group.kind == GroupKind::Farm)
        }),
        _ => None,
    };
    let road = |i: usize| graph.stretches.get(i);
    let eligible = |i: usize| {
        let class = net.class.get(i).copied().flatten();
        matches!(
            class,
            Some(StreetClass::Service | StreetClass::Residential | StreetClass::Unclassified)
        ) && road(i).is_some_and(|s| !untouched(s))
    };
    // whether a road leads on to another place than the farm
    let mut known: BTreeMap<usize, bool> = BTreeMap::new();
    let mut leads_on = |i: usize, farm: usize| {
        let elsewhere = at_roads
            .get(&i)
            .is_some_and(|of| of.iter().any(|g| *g != farm));
        elsewhere
            || *known.entry(i).or_insert_with(|| {
                let class = net.class.get(i).copied().flatten();
                matches!(class, Some(StreetClass::Tertiary | StreetClass::Main))
                    || road(i).is_some_and(|s| {
                        matches!(s.family, Family::Asf1 | Family::Asf2) || at_lots(s)
                    })
            })
    };
    let mut gravel: BTreeSet<usize> = BTreeSet::new();
    for &i in at_roads.keys() {
        let Some(farm_here) = farm(i).filter(|_| !gravel.contains(&i) && eligible(i)) else {
            continue;
        };
        let Some(left) = net.left(i) else { continue };
        let [Some(start), Some(end)] = left.ends else {
            // it was cut, so it ends there
            gravel.insert(i);
            continue;
        };
        let region = [(start, end), (end, start)]
            .into_iter()
            .find_map(|(gate, from)| net.behind(i, gate, from, &mut |k| leads_on(k, farm_here)));
        let behind = region.into_iter().flatten();
        gravel.extend(behind.filter(|&k| farm(k) == Some(farm_here) && eligible(k)));
    }
    for s in gravel.iter().filter_map(|&i| road(i)) {
        out.stretches.entry(s.id.clone()).or_default().gravel = Some(RoadRule::FarmRoad);
    }
}

impl Network<'_> {
    /// All roads that can be reached from the node `from` of road `i` without passing its other node `gate`, with `i`
    /// itself; None if one of them leads on, or there are very many.
    fn behind(
        &self,
        i: usize,
        gate: i64,
        from: i64,
        leads_on: &mut dyn FnMut(usize) -> bool,
    ) -> Option<BTreeSet<usize>> {
        let mut roads = BTreeSet::from([i]);
        let mut seen = BTreeSet::from([gate, from]);
        let mut waiting = VecDeque::from([from]);
        if gate < 0 || leads_on(i) {
            return None;
        }
        if gate == from {
            return Some(roads);
        }
        while let Some(node) = waiting.pop_front() {
            if node < 0 || roads.len() > REGION_MAX {
                return None;
            }
            for k in self.others(node, i) {
                if !roads.insert(k) {
                    continue;
                }
                if leads_on(k) {
                    return None;
                }
                let ends = self.left(k).map(|l| l.ends);
                for next in ends.into_iter().flatten().flatten() {
                    if seen.insert(next) {
                        waiting.push_back(next);
                    }
                }
            }
        }
        Some(roads)
    }
}

/// Service roads (design 6.6, rule 3): in farms, villages and towns a `service` road goes unless a chosen building
/// stands at it, a path that stays begins at it, or it joins roads that are not joined otherwise ([`crate::netclean::components`] never grows). A dead
/// end goes back to 2 m behind the last chosen building at it.
///
/// A path that stays (a driveway, or an aisle of a car park, which leads to its lot) needs the road it begins at like a
/// building does: the road is not cut before that place, and the last road at a node where such a path begins stays. So
/// this rule comes after [`driveways`], which tells in `out` which of the driveways among `features` go.
///
/// Only what lies at least half beside buildings of a farm, village or town, chosen or not, is taken away, or a dead end
/// that ends at such buildings of which none near is chosen. So a road from a village into the mountains stays, and a
/// long lane to a farm that is built, also where a track is nearer to its houses. A track is no way round that would make
/// a paved road needless. The roads are judged in the order of the stretch ids, on the network as it is
/// then; when one goes, those at its ends are judged again. A road to a bridge or a tunnel stays, and none ends on a
/// level crossing. `graph` is the one of [`crate::roadnet::build_graph`], with the railways; a stretch that another rule
/// has removed or cut is left as it is. `untouched` tells the roads that no rule may change ([`exempt`]).
pub fn service_roads(
    graph: &RoadGraph,
    features: &[Feature],
    served: &Served,
    untouched: &dyn Fn(&Stretch) -> bool,
    out: &mut RoadChanges,
) {
    let horizontal = served.scale.horizontal;
    let places = Places::new(served.sites, served.groups, horizontal, |kind| {
        kind != GroupKind::Single
    });
    if places.is_empty() {
        return;
    }
    let mut net = Network::new(graph, served, out);
    let mut feet: BTreeMap<usize, Vec<f64>> = BTreeMap::new();
    for (site, foot) in net.feet().into_iter().enumerate() {
        if let Some((road, at)) = foot.filter(|_| served.is_chosen(site)) {
            feet.entry(road).or_default().push(at);
        }
    }
    let mut paths = Paths::new(graph, features, out);
    for (road, places) in std::mem::take(&mut paths.midway) {
        feet.entry(road).or_default().extend(places);
    }
    let built: Vec<Rect> = (served.sites.iter().enumerate())
        .filter(|(i, _)| served.is_chosen(*i))
        .map(|(_, site)| real_rect(site, horizontal))
        .collect();
    let built = Places::of(built);
    let crossings = level_crossings(graph);
    let is_open = |i: usize, s: &Stretch| {
        net.class.get(i) == Some(&Some(StreetClass::Service))
            && net.left(i).is_some()
            && out.stretches.get(&s.id).is_none_or(|c| c.extent.is_none())
            && !untouched(s)
    };
    let open: BTreeSet<usize> = graph
        .stretches
        .iter()
        .enumerate()
        .filter(|(i, s)| is_open(*i, s))
        .map(|(i, _)| i)
        .collect();
    let mut waiting = open.clone();
    // the roads that join what nothing else joins: taking out others never changes that
    let mut needed: BTreeSet<usize> = BTreeSet::new();
    while let Some(i) = waiting.pop_first() {
        let (Some(s), Some(left)) = (graph.stretches.get(i), net.left(i)) else {
            continue;
        };
        let total = left.part.1;
        let on = left.ends.map(|n| n.is_some_and(|n| net.goes_on(n, i)));
        // whether the part of it that would go is one of a farm, a village or a town
        let of_a_place = |part: Part, free: Option<Point>| {
            let line = slice_points(&s.points, part.0, part.1);
            2.0 * sum(&places.along(&line, horizontal)) >= part.1 - part.0
                || free.is_some_and(|p| places.near(p, horizontal) && !built.near(p, horizontal))
        };
        let free = match on {
            [_, false] => s.points.last().copied(),
            [false, true] => s.points.first().copied(),
            [true, true] => None,
        };
        let mut needs = feet.get(&i).cloned().unwrap_or_default();
        // a path that has no other road at an end of this one
        for (node, at) in left.ends.into_iter().zip([0.0, total]) {
            let last = |n: i64| net.others(n, i).next().is_none();
            if node.is_some_and(|n| last(n) && paths.nodes.contains(&n)) {
                needs.push(at);
            }
        }
        let extent = if needs.is_empty() {
            let nodes = left.ends.into_iter().flatten();
            if !of_a_place(left.part, free)
                || nodes.clone().any(|n| net.leaves_a_bridge(n, i))
                || needed.contains(&i) && on == [true, true]
            {
                continue;
            }
            if let ([true, true], [Some(a), Some(b)]) = (on, left.ends)
                && a != b
                && !net.joined(a, b, i)
            {
                needed.insert(i);
                continue;
            }
            waiting.extend(net.remove(i).intersection(&open));
            Extent::Remove
        } else {
            let on_rails = crossings.get(&i).map_or(&[][..], Vec::as_slice);
            let Some((kept, gone)) = shortened(on, total, &needs, on_rails) else {
                continue;
            };
            if gone.1 - gone.0 < SAVED_MIN_M || !of_a_place(gone, free) {
                continue;
            }
            if let Some(slot) = net.left.get_mut(i).and_then(Option::as_mut) {
                slot.part = kept;
            }
            Extent::Cut {
                from_m: kept.0,
                to_m: kept.1,
            }
        };
        out.stretches.entry(s.id.clone()).or_default().extent =
            Some((RoadRule::ServiceRoad, extent));
    }
}

/// Where the street paths that stay (driveways, and the aisles of car parks) begin or end at a road, or pass one.
pub(crate) struct Paths {
    pub(crate) nodes: BTreeSet<i64>,
    /// Those within a stretch, in map metres along it.
    pub(crate) midway: BTreeMap<usize, Vec<f64>>,
}

impl Paths {
    /// `changes` tells which driveways go, and which part of the others stays.
    pub(crate) fn new(graph: &RoadGraph, features: &[Feature], changes: &RoadChanges) -> Paths {
        let mut nodes = BTreeSet::new();
        for f in features {
            if !matches!(f.kind, FeatureKind::Path { street: true, .. }) {
                continue;
            }
            let part = match changes.driveways.get(&f.id) {
                Some(Extent::Remove) => continue,
                Some(&Extent::Cut { from_m, to_m }) => Some((from_m - EPS_M, to_m + EPS_M)),
                None => None,
            };
            let stays = |at: f64| part.is_none_or(|(from, to)| from <= at && at <= to);
            let here = places_of_nodes(f).into_iter().filter(|n| stays(n.1));
            nodes.extend(here.map(|n| n.0));
        }
        // a stretch does not know its inner nodes, only the points of the way
        let mut points: BTreeMap<i64, Vec<Point>> = BTreeMap::new();
        for f in features {
            if matches!(f.kind, FeatureKind::Road { .. }) {
                let shared = f.nodes.iter().zip(&f.points);
                for (_, &p) in shared.filter(|(node, _)| nodes.contains(node)) {
                    points.entry(f.way_id).or_default().push(p);
                }
            }
        }
        let mut midway: BTreeMap<usize, Vec<f64>> = BTreeMap::new();
        for (i, s) in graph.stretches.iter().enumerate() {
            let ways = s.made_of();
            let wanted: Vec<Point> = (ways.iter().filter_map(|way| points.get(way)))
                .flatten()
                .copied()
                .collect();
            if wanted.is_empty() || s.family.line_kind() != LineKind::Road {
                continue;
            }
            let mut at = 0.0;
            // the ends of a stretch are nodes of the network, which may have other roads
            let inner = s.points.len().saturating_sub(2);
            for pair in s.points.windows(2).take(inner) {
                let &[_, b] = pair else { continue };
                at += polyline_length(pair);
                if wanted.iter().any(|&p| polyline_length(&[p, b]) <= EPS_M) {
                    midway.entry(i).or_default().push(at);
                }
            }
        }
        Paths { nodes, midway }
    }
}

/// The nodes of a feature, each with its place along it, in map metres.
fn places_of_nodes(feature: &Feature) -> Vec<(i64, f64)> {
    let mut length = 0.0;
    let mut last: Option<Point> = None;
    let nodes = feature.nodes.iter().zip(&feature.points);
    nodes
        .map(|(&node, &p)| {
            length += last.map_or(0.0, |q| polyline_length(&[q, p]));
            last = Some(p);
            (node, length)
        })
        .collect()
}

/// What stays of a dead end and what goes, None for a road that is none. `on` tells at which of its ends the network goes
/// on, `feet` where the buildings stand at it, and `on_rails` the parts on level crossings, on which it must not end.
pub(crate) fn shortened(
    on: [bool; 2],
    total: f64,
    feet: &[f64],
    on_rails: &[Part],
) -> Option<(Part, Part)> {
    let from_start = match on {
        [true, false] => true,
        [false, true] => false,
        _ => return None,
    };
    // measured from the end that stays
    let turned = |at: f64| if from_start { at } else { total - at };
    let far = feet.iter().map(|&at| turned(at)).fold(0.0, f64::max);
    let mut to = (far + BEHIND_M).max(LEFT_MIN_M);
    let mut on_rails: Vec<Part> = (on_rails.iter())
        .map(|part| (turned(part.0), turned(part.1)))
        .map(|(a, b)| (a.min(b), a.max(b)))
        .collect();
    on_rails.sort_by(|a, b| a.0.total_cmp(&b.0));
    for (from, end) in on_rails {
        if from < to && to < end {
            to = end;
        }
    }
    Some(if from_start {
        ((0.0, to), (to, total))
    } else {
        ((total - to, total), (0.0, total - to))
    })
}

/// Driveways (design 6.6, rule 4; the painted paths of `service=driveway`): one stays from the road to the foot point of
/// the last chosen building at it, or to the last driveway that leaves it and stays; without any it goes.
///
/// A building stands at the driveway nearest to it, at most 40 real metres from the wall, unless a road is nearer. A
/// driveway that starts at another one hangs on that. One that comes back to the road, such as a turning circle, and one
/// that is joined to no road stays whole for a chosen building. None is cut within a loop: one that comes back to
/// itself is cut before the loop or behind it, two that stay and meet both go on to that place, and a short one that
/// closes the loop of one that stays (at most 50 real metres) stays with it.
///
/// Which ones stay depends on the buildings and on all roads of `features`, not on what [`service_roads`] takes away: that
/// rule comes after this one and leaves the roads these need.
///
/// Untouched, and needed whole by what they hang on, are those at one of `lots`, those at the edge of the map and those
/// without a class ([`street_classes`]). A driveway is at a lot when it is in it or not farther from it than its own
/// width. The roads have a longer reach ([`at_lots`]) because the lot step takes the surface of a lot from the roads
/// beside it; it does not look at painted paths, so here it only counts whether the driveway leads to the lot. One that
/// ends before the lot and goes on as an aisle is held by that aisle.
pub fn driveways(features: &[Feature], served: &Served, lots: &[LotArea], out: &mut RoadChanges) {
    let horizontal = served.scale.horizontal;
    let mut list: Vec<Drive> = Vec::new();
    let (mut paved, mut tracks) = (BTreeSet::new(), BTreeSet::new());
    let mut roads: Vec<&Feature> = Vec::new();
    for f in features {
        match f.kind {
            FeatureKind::Path {
                street: true,
                width_m,
                ..
            } => {
                list.push(Drive::new(f, fixed_path(f, width_m, served, lots)));
            }
            FeatureKind::Road {
                family,
                drivable,
                bridge,
                tunnel,
                ..
            } => {
                let nodes = if is_track(family) {
                    &mut tracks
                } else {
                    &mut paved
                };
                nodes.extend(&f.nodes);
                if drivable && !bridge && !tunnel {
                    roads.push(f);
                }
            }
            _ => {}
        }
    }
    let whole = |points: &'_ [Point]| (0.0, polyline_length(points));
    let near_roads = Lines::new(
        roads
            .iter()
            .enumerate()
            .map(|(i, f)| (i, &f.points[..], whole(&f.points))),
        horizontal,
    );
    let near_drives = Lines::new(
        list.iter()
            .enumerate()
            .map(|(i, d)| (i, &d.feature.points[..], (0.0, d.length))),
        horizontal,
    );
    for (_, site) in (served.sites.iter().enumerate()).filter(|(i, _)| served.is_chosen(*i)) {
        let rect = real_rect(site, horizontal);
        let nearest = |lines: &Lines| {
            let near = lines.near(&rect, SERVED_M).into_iter();
            near.min_by(|a, b| a.1.away.total_cmp(&b.1.away).then(a.0.cmp(&b.0)))
        };
        let road = nearest(&near_roads).map_or(f64::INFINITY, |r| r.1.away);
        if let Some((i, foot)) = nearest(&near_drives).filter(|(_, foot)| foot.away <= road)
            && let Some(drive) = list.get_mut(i)
        {
            drive.needs.push(foot.at);
        }
    }
    let nodes = [paved, tracks];
    for i in hang(&mut list, &nodes).into_iter().rev() {
        // what hangs on another one is judged first, so that this one knows how far it is needed
        let Some(drive) = list.get(i) else { continue };
        let stays = drive.fixed || !drive.needs.is_empty();
        if let Some((on, at)) = drive.hangs_on.filter(|_| stays)
            && let Some(parent) = list.get_mut(on)
        {
            parent.needs.push(at);
        }
    }
    let [paved, _] = nodes;
    keep_closing(&mut list, &paved, CLOSING_M * horizontal);
    close_loops(&mut list);
    for drive in list.iter().filter(|d| !d.fixed) {
        // a rule that ran before, such as the narrow blocks, has its word on a driveway
        if let Some(extent) = drive.extent() {
            out.driveways
                .entry(drive.feature.id.clone())
                .or_insert(extent);
        }
    }
}

/// A driveway while it is judged. Places are map metres along it.
struct Drive<'a> {
    feature: &'a Feature,
    length: f64,
    /// Each of its nodes with its place.
    nodes: Vec<(i64, f64)>,
    fixed: bool,
    /// Where one gets onto it from a road, or from the driveway it hangs on.
    access: Vec<f64>,
    hangs_on: Option<(usize, f64)>,
    /// The places it has to reach.
    needs: Vec<f64>,
}

impl Drive<'_> {
    fn new(feature: &Feature, fixed: bool) -> Drive<'_> {
        let nodes = places_of_nodes(feature);
        Drive {
            feature,
            length: nodes.last().map_or(0.0, |n| n.1),
            nodes,
            fixed,
            access: Vec::new(),
            hangs_on: None,
            needs: Vec::new(),
        }
    }

    /// The parts in which it comes back to a node.
    fn loops(&self) -> Vec<Part> {
        let mut nodes: BTreeMap<i64, Part> = BTreeMap::new();
        for &(node, at) in &self.nodes {
            nodes.entry(node).or_insert((at, at)).1 = at;
        }
        nodes.into_values().filter(|(a, b)| b > a).collect()
    }

    /// From where to where it is needed; None for one that is needed whole or not at all.
    fn needed(&self) -> Option<Part> {
        // one that comes back to the road, and one that is joined to none, has no end behind the building
        let &[access] = &self.access[..] else {
            return None;
        };
        if self.needs.is_empty() {
            return None;
        }
        let places = || self.needs.iter().copied().chain([access]);
        let mut part = (
            places().fold(f64::INFINITY, f64::min),
            places().fold(f64::NEG_INFINITY, f64::max),
        );
        // where it would end within a loop of its own it goes round it; loops can overlap
        let loops = self.loops();
        for _ in &loops {
            for &(from, to) in &loops {
                if within(part.0, (from, to)) {
                    part.0 = from;
                }
                if within(part.1, (from, to)) {
                    part.1 = to;
                }
            }
        }
        Some(part)
    }

    /// What stays of it, None for all.
    fn extent(&self) -> Option<Extent> {
        if self.needs.is_empty() {
            return Some(Extent::Remove);
        }
        let (from_m, to_m) = self.needed()?;
        if to_m - from_m < PAINTED_MIN_M {
            Some(Extent::Remove)
        } else if self.length - (to_m - from_m) < PAINTED_MIN_M {
            None
        } else {
            Some(Extent::Cut { from_m, to_m })
        }
    }
}

/// Whether a place is inside a part, and not at one of its ends.
fn within(at: f64, part: Part) -> bool {
    part.0 + EPS_M < at && at < part.1 - EPS_M
}

/// A turning loop can be made of more than one way: keeps the driveways that no building needs where they close, over at
/// most `most_m` map metres, a loop in which one that stays would end. They lead from that one to a road (a node among
/// `paved`), to another one that stays, or back to it.
fn keep_closing(list: &mut [Drive], paved: &BTreeSet<i64>, most_m: f64) {
    // from each node of those that go to the next one on the same driveway
    let mut steps: BTreeMap<i64, Vec<Step>> = BTreeMap::new();
    let goes = |d: &Drive| !d.fixed && d.needs.is_empty();
    for (drive, d) in list.iter().enumerate().filter(|(_, d)| goes(d)) {
        for pair in d.nodes.windows(2) {
            let &[(a, from), (b, to)] = pair else {
                continue;
            };
            for (node, next, places) in [(a, b, [from, to]), (b, a, [to, from])] {
                steps.entry(node).or_default().push(Step {
                    from: node,
                    to: next,
                    drive,
                    places,
                });
            }
        }
    }
    // where one gets to the roads: at a road, or at a driveway that stays
    let staying = list.iter().filter(|d| !goes(d)).flat_map(|d| &d.nodes);
    let mut joined: BTreeSet<i64> = staying.map(|n| n.0).collect();
    joined.extend(paved);
    let mut kept: Vec<Step> = Vec::new();
    for d in list.iter().filter(|d| !d.fixed) {
        let Some(part) = d.needed() else { continue };
        let ends_in = |a: f64, b: f64| {
            let round = (a.min(b), a.max(b));
            within(part.0, round) || within(part.1, round)
        };
        for &(start, place) in &d.nodes {
            let closed = |node: i64| {
                let mut own = d.nodes.iter().filter(|n| n.0 == node).peekable();
                if node == start {
                    false
                } else if own.peek().is_some() {
                    own.any(|n| ends_in(n.1, place))
                } else {
                    joined.contains(&node) && d.access.iter().any(|&a| ends_in(a, place))
                }
            };
            kept.extend(shortest(&steps, start, &closed, most_m));
        }
    }
    for step in kept {
        if let Some(d) = list.get_mut(step.drive) {
            d.needs.extend(step.places);
        }
    }
}

/// A piece of a driveway between two of its nodes.
#[derive(Clone, Copy)]
struct Step {
    from: i64,
    to: i64,
    drive: usize,
    /// In map metres along the driveway.
    places: [f64; 2],
}

/// The shortest way from a node to one that is `wanted`, at most `most_m` long; empty if there is none.
fn shortest(
    steps: &BTreeMap<i64, Vec<Step>>,
    start: i64,
    wanted: &dyn Fn(i64) -> bool,
    most_m: f64,
) -> Vec<Step> {
    let mut best: BTreeMap<i64, (f64, Option<Step>)> = BTreeMap::from([(start, (0.0, None))]);
    let mut waiting = VecDeque::from([start]);
    while let Some(node) = waiting.pop_front() {
        let Some(&(so_far, _)) = best.get(&node) else {
            continue;
        };
        for &step in steps.get(&node).into_iter().flatten() {
            let length = so_far + (step.places[1] - step.places[0]).abs();
            let better = best.get(&step.to).is_none_or(|b| length < b.0);
            if length <= most_m && better {
                best.insert(step.to, (length, Some(step)));
                waiting.push_back(step.to);
            }
        }
    }
    let found = best.iter().filter(|(node, _)| wanted(**node));
    let nearest = found.min_by(|a, b| a.1.0.total_cmp(&b.1.0));
    let mut last = nearest.and_then(|(_, (_, step))| *step);
    let mut way = Vec::new();
    while let Some(step) = last {
        way.push(step);
        last = best.get(&step.from).and_then(|b| b.1);
    }
    way
}

/// Two driveways that stay and meet make a loop with the roads they come from: both go on to where they meet, so that it
/// is not left open. Where one hangs on the other they do so already.
fn close_loops(list: &mut [Drive]) {
    let mut at: BTreeMap<i64, Vec<(usize, f64)>> = BTreeMap::new();
    for (i, drive) in list.iter().enumerate() {
        if drive.fixed || !drive.needs.is_empty() {
            for &(node, place) in &drive.nodes {
                at.entry(node).or_default().push((i, place));
            }
        }
    }
    for met in at.into_values() {
        let first = met.first().map(|m| m.0);
        if met.iter().any(|m| Some(m.0) != first) {
            for (i, place) in met {
                if let Some(drive) = list.get_mut(i) {
                    drive.needs.push(place);
                }
            }
        }
    }
}

/// Finds for each driveway where one gets onto it: from a paved road, else from the driveway it hangs on, else from a
/// track (the two sets of nodes in `roads`). The answer is the order from the roads on: each one after the one it hangs
/// on. Those joined to no road are not in it.
fn hang(list: &mut [Drive], roads: &[BTreeSet<i64>; 2]) -> Vec<usize> {
    let mut at: BTreeMap<i64, Vec<usize>> = BTreeMap::new();
    for (i, drive) in list.iter().enumerate() {
        for &(node, _) in &drive.nodes {
            at.entry(node).or_default().push(i);
        }
    }
    let mut order: Vec<usize> = Vec::new();
    let mut next = 0;
    for road_nodes in roads {
        for (i, drive) in list.iter_mut().enumerate() {
            if drive.access.is_empty() {
                let on_road = drive.nodes.iter().filter(|n| road_nodes.contains(&n.0));
                drive.access = on_road.map(|n| n.1).collect();
                if !drive.access.is_empty() {
                    order.push(i);
                }
            }
        }
        while let Some(&i) = order.get(next) {
            next += 1;
            let nodes = list.get(i).map(|d| d.nodes.clone()).unwrap_or_default();
            for (node, place) in nodes {
                for &k in at.get(&node).into_iter().flatten() {
                    if let Some(drive) = list.get_mut(k)
                        && drive.access.is_empty()
                    {
                        // a ring is there twice
                        let here = drive.nodes.iter().filter(|n| n.0 == node);
                        drive.access = here.map(|n| n.1).collect();
                        drive.hangs_on = Some((i, place));
                        order.push(k);
                    }
                }
            }
        }
    }
    order
}
