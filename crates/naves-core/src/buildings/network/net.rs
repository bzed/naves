// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Which streets of a village or a town stay on a map at a scale under 1:1 (design 6.6, rule 6). At 1:2 a place has a
//! quarter of its ground but half of its street length, and a house keeps its real size: between all its streets there is
//! no room for a row of houses. So the streets that stay are chosen anew, and [`crate::buildings::plan`] chooses the houses at them.
//!
//! The choice has one rule that is never broken: **two roads that stay and were joined before are joined by roads that
//! stay**. It follows from the order of the work, in which a street only ever comes in as the end of a chain that begins
//! at the net:
//!
//! 1. **What stays anyway**: every road outside the places, and inside them what the user holds, the main roads and the
//!    through roads (`tertiary`).
//! 2. **They are joined** where taking the streets out parted them, along the shortest streets there are.
//! 3. **Farms and points of interest** get one connection each, the shortest to a street they stand at.
//! 4. **The place grows**: again and again the street whose houses bring the most ground per metre of new street, until
//!    the place has [`GROWN_SHARE`] times the street per hectare it has in reality. A street that would run too close to
//!    one that stays is passed over, and one that closes a loop is preferred to a dead end. Where no whole street fits
//!    any more and the place has less than in reality, it gets the beginning of one.
//!
//! A bridge or a tunnel goes with the only street behind it, also outside the place.
//!
//! Roads at a place that the data join to no road that leads anywhere go: nobody could drive to them. Only where no
//! road near a place leads anywhere, on a map cut out of its surroundings, its longest street is what the others are
//! joined to.
//!
//! The answer depends on the ids of the roads and of the buildings, not on their order.

use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet, BinaryHeap};

use rstar::primitives::{GeomWithData, Rectangle};
use rstar::{AABB, RTree};

use super::served::{Lines, Served, StreetClass, at_lot};
use super::{Extent, RoadChanges, RoadRule, real_rect};
use crate::buildings::read::boxed;
use crate::buildings::{BuildingId, Group, GroupKind, Role, Site};
use crate::catalog::{Family, LineKind};
use crate::flat::{LIMIT, Point, Rect};
use crate::lot::LotArea;
use crate::project::Scale;
use crate::roadnet::{EPS_M, RoadGraph, Stretch, polyline_length, slice_points};

/// A place grows until it has this many times the metres of street per hectare that it has in reality.
pub const GROWN_SHARE: f64 = 1.15;
/// A road counts for a place, on the map and in reality, as far as it runs this near to a building of it, in metres.
const NEAR_M: f64 = 40.0;
/// So far from its real street, in map metres, a house may be given a place at another one: as far as the placing
/// moves it ([`crate::buildings::REACH_M`]).
pub(crate) const MOVE_M: f64 = 60.0;
/// A point of interest or a building of a farm this near to a street, in real metres, stands at it.
const AT_M: f64 = 40.0;
/// What a house counts for a street [`MOVE_M`] further away than the one nearest to it, against that one. Between them
/// it counts by its distance, so that it wants its own street first and another one rather than none.
const FAR_WORTH: f64 = 0.2;
/// The ground of houses that fits beside a metre of street, both sides together, in square metres: a row of houses 10 m
/// deep with as much gap as front on every third metre.
const ROW_M2: f64 = 14.0;
/// What a junction costs besides the street, in metres: no house stands at it.
const JUNCTION_M: f64 = 20.0;
/// A metre of way that a street saves between its two ends counts like this much ground of houses, in square metres, so
/// that a town stays a net; at most [`SAVES_MAX`] metres for each of its own.
const SAVES_M2: f64 = 2.0;
/// See [`SAVES_M2`].
const SAVES_MAX: f64 = 2.0;
/// So far behind what it was laid for a street goes on, in map metres.
const BEHIND_M: f64 = 4.0;
/// A street is never shorter than this, in map metres: the clean-up takes a shorter one for a stub.
const SHORTEST_M: f64 = 15.0;
/// A street is not cut for less than this, in map metres.
const SAVED_MIN_M: f64 = 10.0;
/// The beginning of a street is worth having from this length on, in map metres: two houses on each side.
const BEGIN_M: f64 = 30.0;
/// The free ground two streets keep between them, in map metres: two rows of houses back to back.
const APART_M: f64 = 30.0;
/// Half the width of the widest road, in metres.
const WIDEST_HALF_M: f64 = 6.0;
/// So near to a junction, in map metres, two streets may be closer: two that part at 45 degrees are [`APART_M`] apart
/// after 1.4 times as much.
const MEET_M: f64 = 1.5 * APART_M;
/// The share of a street that may run closer to another than [`APART_M`]: one that comes near to another once still has
/// two rows of houses along the most of it.
const CLOSE_SHARE: f64 = 0.3;
/// The distance between two places a street is looked at, in map metres.
const STEP_M: f64 = 4.0;
/// What a lot without a street counts for the street that reaches it: as much as two houses, in square metres.
const LOT_M2: f64 = 300.0;
/// So near to a lot, in map metres, a street reaches it.
const LOT_REACH_M: f64 = 10.0;

/// What [`street_net`] reads.
#[derive(Debug, Clone, Copy)]
pub struct NetInput<'a> {
    /// The road network of the features.
    pub graph: &'a RoadGraph,
    /// The buildings of OpenStreetMap at their places on the map.
    pub sites: &'a [Site],
    /// Their groups.
    pub groups: &'a [Group],
    /// The part each building plays.
    pub roles: &'a [Role],
    /// The class of each way ([`super::street_classes`]).
    pub classes: &'a BTreeMap<i64, StreetClass>,
    /// The lots.
    pub lots: &'a [LotArea],
    /// The scale of the map.
    pub scale: &'a Scale,
}

/// The streets of one village or town, in map metres near its buildings, as the steps of the choice left them.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct PlaceNet {
    /// The place, by its number among the groups.
    pub group: usize,
    /// All its streets before the choice.
    pub all_m: f64,
    /// What it would have with as many metres per hectare as in reality.
    pub real_m: f64,
    /// The roads that stay anyway.
    pub through_m: f64,
    /// The same with the streets that join them.
    pub joined_m: f64,
    /// The same with the connections of the farms.
    pub farms_m: f64,
    /// The same with the connections of the points of interest.
    pub marks_m: f64,
    /// What stays in the end.
    pub street_m: f64,
}

/// What [`street_net`] chose.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct StreetNet {
    /// The villages and towns, by the number of their group.
    pub places: Vec<PlaceNet>,
    /// The ids of the streets of a place that stay.
    pub streets: BTreeSet<String>,
}

/// The road network with its nodes numbered in the order of their ids, and the stretches in the order of theirs.
struct Net<'a> {
    graph: &'a RoadGraph,
    /// The numbers of the road stretches, by their ids.
    order: Vec<usize>,
    /// The two nodes of every stretch.
    ends: Vec<(usize, usize)>,
    /// The roads at every node, by their ids.
    at: Vec<Vec<usize>>,
    /// The length of every stretch.
    length: Vec<f64>,
    /// The ring of a roundabout a stretch is a part of: its stretches stay or go together.
    ring: Vec<Vec<usize>>,
    /// What stays of a stretch.
    kept: Vec<Kept>,
}

/// What stays of a stretch, in map metres along it.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
enum Kept {
    /// Nothing.
    #[default]
    Out,
    /// The part from its start to here: nothing needs the rest.
    To(f64),
    /// The part from here to its end.
    From(f64),
    /// All of it.
    All,
}

fn is_road(s: &Stretch) -> bool {
    s.family.line_kind() == LineKind::Road
}

impl<'a> Net<'a> {
    fn new(graph: &'a RoadGraph) -> Net<'a> {
        let n = graph.stretches.len();
        let road = |i: usize| graph.stretches.get(i).filter(|s| is_road(s));
        let mut order: Vec<usize> = (0..n).filter(|&i| road(i).is_some()).collect();
        let id = |i: usize| graph.stretches.get(i).map(|s| s.id.as_str());
        order.sort_by(|&a, &b| id(a).cmp(&id(b)));
        let nodes: BTreeSet<i64> = (order.iter().filter_map(|&i| road(i)))
            .flat_map(|s| [s.start, s.end])
            .collect();
        let number: BTreeMap<i64, usize> = nodes.iter().enumerate().map(|(k, &n)| (n, k)).collect();
        let mut net = Net {
            graph,
            ends: vec![(0, 0); n],
            at: vec![Vec::new(); number.len()],
            length: graph
                .stretches
                .iter()
                .map(|s| polyline_length(&s.points))
                .collect(),
            ring: vec![Vec::new(); n],
            kept: vec![Kept::Out; n],
            order,
        };
        for &i in &net.order {
            let Some(s) = road(i) else { continue };
            let (Some(&a), Some(&b)) = (number.get(&s.start), number.get(&s.end)) else {
                continue;
            };
            set(&mut net.ends, i, (a, b));
            for node in BTreeSet::from([a, b]) {
                if let Some(here) = net.at.get_mut(node) {
                    here.push(i);
                }
            }
        }
        net.find_rings();
        net
    }

    /// The stretches of every roundabout: those that hang together and are tagged so.
    fn find_rings(&mut self) {
        let round = |i: usize| self.graph.stretches.get(i).is_some_and(|s| s.roundabout);
        let mut seen: BTreeSet<usize> = BTreeSet::new();
        let mut rings: Vec<Vec<usize>> = Vec::new();
        for &first in &self.order {
            if !round(first) || !seen.insert(first) {
                continue;
            }
            let mut ring = vec![first];
            let mut next = 0;
            while let Some(&i) = ring.get(next) {
                next += 1;
                let (a, b) = get(&self.ends, i);
                for &other in [a, b].iter().flat_map(|&node| self.roads_at(node)) {
                    if round(other) && seen.insert(other) {
                        ring.push(other);
                    }
                }
            }
            rings.push(ring);
        }
        for ring in rings {
            for &i in &ring {
                if let Some(slot) = self.ring.get_mut(i) {
                    slot.clone_from(&ring);
                }
            }
        }
    }

    fn roads_at(&self, node: usize) -> &[usize] {
        self.at.get(node).map_or(&[], Vec::as_slice)
    }

    /// Whether all of a road stays.
    fn stays(&self, i: usize) -> bool {
        get(&self.kept, i) == Kept::All
    }

    /// What stays of a road, in metres along it.
    fn part(&self, i: usize) -> Option<(f64, f64)> {
        let total = get(&self.length, i);
        match get(&self.kept, i) {
            Kept::Out => None,
            Kept::To(to) => Some((0.0, to)),
            Kept::From(from) => Some((from, total)),
            Kept::All => Some((0.0, total)),
        }
    }

    /// The share of a road that does not stay yet.
    fn fresh(&self, i: usize) -> f64 {
        let total = get(&self.length, i);
        let has = self.part(i).map_or(0.0, |(from, to)| to - from);
        if total > 0.0 {
            ((total - has) / total).clamp(0.0, 1.0)
        } else {
            0.0
        }
    }

    /// The stretches `keep(chain)` would take in: `chain`, each with the whole roundabout it is a part of, once each.
    fn retains(&self, chain: &[usize]) -> Vec<usize> {
        let mut seen: BTreeSet<usize> = BTreeSet::new();
        for &i in chain {
            let ring = self.ring.get(i).map_or(&[][..], Vec::as_slice);
            for k in std::iter::once(i).chain(ring.iter().copied()) {
                let _ = seen.insert(k);
            }
        }
        seen.into_iter().collect()
    }

    /// Keeps `chain`, a ring with all its stretches. The answer is what came in.
    fn keep(&mut self, chain: &[usize]) -> Vec<usize> {
        let mut came = Vec::new();
        for &i in chain {
            let ring = self.ring.get(i).cloned().unwrap_or_default();
            for k in std::iter::once(i).chain(ring) {
                if !self.stays(k) {
                    set(&mut self.kept, k, Kept::All);
                    came.push(k);
                }
            }
        }
        came
    }

    /// Keeps road `i` from its node `from` to a little behind `at`, or all of it where that saves nothing.
    fn keep_to(&mut self, i: usize, from: usize, at: f64) {
        let total = get(&self.length, i);
        let (start, end) = get(&self.ends, i);
        let ring = self.ring.get(i).is_some_and(|ring| !ring.is_empty());
        let to = if from == start {
            (at + BEHIND_M).max(SHORTEST_M)
        } else {
            (total - at + BEHIND_M).max(SHORTEST_M)
        };
        if ring || self.is_deck(i) || start == end || total - to < SAVED_MIN_M {
            self.keep(&[i]);
            return;
        }
        let new = match (get(&self.kept, i), from == start) {
            (Kept::All, _) => return,
            (Kept::Out, true) => Kept::To(to),
            (Kept::Out, false) => Kept::From(total - to),
            (Kept::To(had), true) => Kept::To(had.max(to)),
            (Kept::From(had), false) => Kept::From(had.min(total - to)),
            (Kept::To(_), false) | (Kept::From(_), true) => Kept::All,
        };
        set(&mut self.kept, i, new);
    }

    fn is_deck(&self, i: usize) -> bool {
        (self.graph.stretches.get(i)).is_some_and(|s| s.bridge || s.tunnel)
    }

    /// Takes out every bridge and tunnel that led on and leads to nothing now, but for what the user holds. Nothing else
    /// hangs on such an end, so what stays is as joined as before.
    fn drop_empty_decks(&mut self) {
        loop {
            let empty: Vec<usize> = (self.order.iter().copied())
                .filter(|&i| self.stays(i) && self.is_deck(i))
                .filter(|&i| self.graph.stretches.get(i).is_some_and(|s| !s.held))
                .filter(|&i| {
                    <[usize; 2]>::from(get(&self.ends, i)).iter().any(|&node| {
                        let mut others = self.roads_at(node).iter().filter(|&&k| k != i);
                        others.clone().next().is_some() && others.all(|&k| !self.reaches(k, node))
                    })
                })
                .collect();
            if empty.is_empty() {
                return;
            }
            for i in empty {
                set(&mut self.kept, i, Kept::Out);
            }
        }
    }

    /// Whether what stays of road `i` begins at its node `node`.
    fn reaches(&self, i: usize, node: usize) -> bool {
        let (start, end) = get(&self.ends, i);
        match get(&self.kept, i) {
            Kept::Out => false,
            Kept::To(_) => node == start,
            Kept::From(_) => node == end,
            Kept::All => true,
        }
    }

    fn nodes_of<'b>(&'b self, stretches: &'b [usize]) -> impl Iterator<Item = usize> + 'b {
        (stretches.iter()).flat_map(|&i| <[usize; 2]>::from(get(&self.ends, i)))
    }

    /// The roads that stay as a whole, in the order of their ids.
    fn whole(&self) -> Vec<usize> {
        (self.order.iter().copied())
            .filter(|&i| self.stays(i))
            .collect()
    }

    /// The way between two nodes along the roads that stay, when it is not longer than `most`.
    fn way(&self, from: usize, to: usize, most: f64) -> Option<f64> {
        let mut best: BTreeMap<usize, f64> = BTreeMap::from([(from, 0.0)]);
        let mut waiting = BinaryHeap::from([Reverse((0_u64, from))]);
        while let Some(Reverse((bits, node))) = waiting.pop() {
            if node == to {
                return Some(f64::from_bits(bits));
            }
            if best.get(&node).is_some_and(|own| bits > own.to_bits()) {
                continue;
            }
            for &i in self.roads_at(node).iter().filter(|&&i| self.stays(i)) {
                let (a, b) = get(&self.ends, i);
                let over = if a == node { b } else { a };
                let far = f64::from_bits(bits) + get(&self.length, i);
                if far <= most && best.get(&over).is_none_or(|own| far < *own) {
                    best.insert(over, far);
                    waiting.push(Reverse((far.to_bits(), over)));
                }
            }
        }
        None
    }

    /// The part of the network every node is in, over the roads that `with` lets through.
    fn parts(&self, with: impl Fn(usize) -> bool) -> Vec<usize> {
        let mut part: Vec<usize> = vec![usize::MAX; self.at.len()];
        for first in 0..self.at.len() {
            if get_or(&part, first, 0) != usize::MAX {
                continue;
            }
            set(&mut part, first, first);
            let mut waiting = vec![first];
            while let Some(node) = waiting.pop() {
                for &i in self.roads_at(node).iter().filter(|&&i| with(i)) {
                    let (a, b) = get(&self.ends, i);
                    for next in [a, b] {
                        if get_or(&part, next, 0) == usize::MAX {
                            set(&mut part, next, first);
                            waiting.push(next);
                        }
                    }
                }
            }
        }
        part
    }
}

/// The entry of a list, or its zero where there is none.
fn get<T: Copy + Default>(list: &[T], at: usize) -> T {
    list.get(at).copied().unwrap_or_default()
}

fn get_or<T: Copy>(list: &[T], at: usize, or: T) -> T {
    list.get(at).copied().unwrap_or(or)
}

fn set<T>(list: &mut [T], at: usize, to: T) {
    if let Some(slot) = list.get_mut(at) {
        *slot = to;
    }
}

/// The shortest way from the nearest of the nodes the search began at to every other one. The search goes on when more
/// nodes are of the net.
struct Ways {
    metres: Vec<f64>,
    /// The road that leads to a node.
    by: Vec<Option<usize>>,
    /// The node the way began at.
    from: Vec<usize>,
}

impl Ways {
    fn new(net: &Net<'_>, begin: impl Iterator<Item = usize>) -> Ways {
        let mut ways = Ways {
            metres: vec![f64::INFINITY; net.at.len()],
            by: vec![None; net.at.len()],
            from: (0..net.at.len()).collect(),
        };
        ways.begin_at(net, begin);
        ways
    }

    fn begin_at(&mut self, net: &Net<'_>, begin: impl Iterator<Item = usize>) {
        // no length is below 0, and the bits of such numbers are in their order
        let mut waiting: BinaryHeap<Reverse<(u64, usize)>> = BinaryHeap::new();
        for node in begin {
            if self.at(node) > 0.0 {
                set(&mut self.metres, node, 0.0);
                set(&mut self.by, node, None);
                set(&mut self.from, node, node);
                waiting.push(Reverse((0, node)));
            }
        }
        while let Some(Reverse((bits, node))) = waiting.pop() {
            let so_far = self.at(node);
            if bits > so_far.to_bits() {
                continue;
            }
            for &i in net.roads_at(node) {
                let (a, b) = get(&net.ends, i);
                let over = if a == node { b } else { a };
                let metres = so_far + get(&net.length, i);
                if metres < self.at(over) {
                    set(&mut self.metres, over, metres);
                    set(&mut self.by, over, Some(i));
                    let from = get(&self.from, node);
                    set(&mut self.from, over, from);
                    waiting.push(Reverse((metres.to_bits(), over)));
                }
            }
        }
    }

    fn at(&self, node: usize) -> f64 {
        get_or(&self.metres, node, f64::INFINITY)
    }

    /// The roads from `node` back to where the way began.
    fn back(&self, net: &Net<'_>, mut node: usize) -> Vec<usize> {
        let mut chain = Vec::new();
        while let Some(i) = get(&self.by, node) {
            chain.push(i);
            let (a, b) = get(&net.ends, i);
            node = if a == node { b } else { a };
            if chain.len() > net.order.len() {
                break;
            }
        }
        chain
    }

    /// The metres it takes to have the whole of road `i` at the net, and at which of its nodes the way to it ends.
    fn to_road(&self, net: &Net<'_>, i: usize) -> (f64, usize) {
        let (a, b) = get(&net.ends, i);
        let node = if self.at(b) < self.at(a) { b } else { a };
        (self.at(node) + get(&net.length, i), node)
    }

    /// The roads of that way, `i` the first.
    fn chain_to(&self, net: &Net<'_>, i: usize) -> Vec<usize> {
        let mut chain = vec![i];
        let way = self.back(net, self.to_road(net, i).1);
        chain.extend(way.into_iter().filter(|&k| k != i));
        chain
    }

    /// The roads of the way from the net to both nodes of `i` and through it, and how many metres they save between the two
    /// places where it leaves the net; `None` when that is one place.
    fn chain_through(&self, net: &Net<'_>, i: usize) -> Option<(Vec<usize>, f64)> {
        let (a, b) = get(&net.ends, i);
        let (from, to) = (get(&self.from, a), get(&self.from, b));
        if from == to || !self.at(a).is_finite() || !self.at(b).is_finite() {
            return None;
        }
        let mut chain = vec![i];
        chain.extend(self.back(net, a));
        chain.extend(self.back(net, b));
        let length: f64 = chain.iter().map(|&k| get(&net.length, k)).sum();
        let most = (1.0 + SAVES_MAX) * length;
        let saves = (net.way(from, to, most)).map_or(SAVES_MAX * length, |way| way - length);
        (saves > 0.0).then_some((chain, saves))
    }
}

/// Things in the boxes around them.
type Boxes<T> = RTree<GeomWithData<Rectangle<[f64; 2]>, T>>;

/// The buildings of the villages and towns, each with the number of its group, to ask which place a point is of.
pub(super) struct Homes(Boxes<(usize, BuildingId, Rect)>);

impl Homes {
    fn new(rects: impl Iterator<Item = (usize, BuildingId, Rect)>) -> Homes {
        let usable = |p: &Point| p.0.abs() <= LIMIT && p.1.abs() <= LIMIT;
        let boxes = rects
            .filter(|(.., rect)| rect.corners().iter().all(usable))
            .map(|one| boxed(&one.2.corners(), one))
            .collect();
        Homes(RTree::bulk_load(boxes))
    }

    /// The villages and towns of `served`, at their places on the map or at their real ones.
    pub(super) fn of_places(served: &Served<'_>, real: bool) -> Homes {
        Self::of_groups(served.sites, served.groups, served.scale.horizontal, real)
    }

    fn of_groups(sites: &[Site], groups: &[Group], horizontal: f64, real: bool) -> Homes {
        let of = (groups.iter().enumerate()).filter(|(_, g)| is_place(g));
        Homes::new(of.flat_map(|(n, g)| {
            (g.members.iter().filter_map(|&i| sites.get(i))).map(move |site| {
                let rect = if real {
                    real_rect(site, horizontal)
                } else {
                    site.rect
                };
                (n, site.id, rect)
            })
        }))
    }

    /// The place whose building is nearest to `p`, at most [`NEAR_M`] away.
    fn place_at(&self, p: Point) -> Option<usize> {
        if !(p.0.abs() <= LIMIT && p.1.abs() <= LIMIT) {
            return None;
        }
        let around = AABB::from_corners([p.0 - NEAR_M, p.1 - NEAR_M], [p.0 + NEAR_M, p.1 + NEAR_M]);
        self.0
            .locate_in_envelope_intersecting(around)
            .map(|found| (found.data.2.distance(p), found.data.1, found.data.0))
            .filter(|(away, ..)| *away <= NEAR_M)
            .min_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)))
            .map(|(.., group)| group)
    }

    /// The metres of a line near each place, where a metre of the map is `of_map` metres of the question.
    pub(super) fn metres(&self, line: &[Point], of_map: f64) -> BTreeMap<usize, f64> {
        let mut found: BTreeMap<usize, f64> = BTreeMap::new();
        for pair in line.windows(2) {
            let &[a, b] = pair else { continue };
            let length = polyline_length(pair);
            for (share, of) in steps(length) {
                let p = between(a, b, share);
                if let Some(group) = self.place_at((p.0 * of_map, p.1 * of_map)) {
                    *found.entry(group).or_default() += of * length;
                }
            }
        }
        found
    }
}

/// The point at a share of the way from `a` to `b`.
fn between(a: Point, b: Point, share: f64) -> Point {
    (a.0 + share * (b.0 - a.0), a.1 + share * (b.1 - a.1))
}

/// The places a piece of `length` metres is looked at, as shares of it, each with the share it stands for.
fn steps(length: f64) -> impl Iterator<Item = (f64, f64)> {
    let many = (length / STEP_M).ceil().clamp(1.0, 1.0e6);
    let mut at = 0.0;
    std::iter::from_fn(move || {
        (at < many).then(|| {
            let share = (at + 0.5) / many;
            at += 1.0;
            (share, 1.0 / many)
        })
    })
}

/// What needs one street: the roads it stands at, each with the place beside it, in map metres along the road.
type Mark = Vec<(usize, f64)>;

/// What a house or a lot brings to the streets near it.
struct Wants {
    /// For every stretch what stands near it: the number of the house or lot, and what of it counts, in square metres.
    at: Vec<Vec<(usize, f64)>>,
    /// What of each house and lot the streets that stay have already.
    has: Vec<f64>,
}

impl Wants {
    /// What the roads of `chain` bring that the net has not, in square metres.
    fn gain(&self, net: &Net<'_>, chain: &[usize]) -> f64 {
        let mut best: BTreeMap<usize, f64> = BTreeMap::new();
        let mut room = 0.0;
        for &i in chain.iter().filter(|&&i| !net.stays(i)) {
            room += ROW_M2 * net.fresh(i) * get(&net.length, i);
            for &(who, what) in self.at.get(i).into_iter().flatten() {
                let more = what - get(&self.has, who);
                if more > 0.0 {
                    let own = best.entry(who).or_insert(0.0);
                    *own = own.max(more);
                }
            }
        }
        best.values().sum::<f64>().min(room)
    }

    fn took(&mut self, came: &[usize]) {
        for &i in came {
            for &(who, what) in self.at.get(i).into_iter().flatten() {
                let had = get(&self.has, who);
                set(&mut self.has, who, had.max(what));
            }
        }
    }
}

/// Chooses the streets of every village and town of a map at a scale under 1:1, and notes in `out` the ones that go
/// ([`RoadRule::StreetNet`]). The answer tells what each place has, by the number of its group; at 1:1 and above nothing
/// changes and it is empty.
///
/// A stretch belongs to a place when at least half of it runs within 40 m of its buildings.
#[must_use]
pub fn street_net(input: &NetInput<'_>, out: &mut RoadChanges) -> StreetNet {
    let horizontal = input.scale.horizontal;
    if horizontal >= 1.0 || horizontal.is_nan() || horizontal <= 0.0 {
        return StreetNet::default();
    }
    let class: Vec<Option<StreetClass>> = (input.graph.stretches.iter())
        .map(|s| class_of(s, input.classes))
        .collect();
    let mut net = Net::new(input.graph);
    let mut town = Town::new(input, &net);
    if town.places.is_empty() {
        return StreetNet::default();
    }
    let note = |net: &Net<'_>, town: &mut Town, of: fn(&mut PlaceNet) -> &mut f64| {
        let has = town.metres(net);
        for place in town.places.values_mut() {
            *of(place) = has.get(&place.group).copied().unwrap_or(0.0);
        }
    };
    // 1. what stays anyway; a part of the network without any of it goes as a whole
    let nowhere = town.nowhere(&net, &class);
    let mut anyway: Vec<usize> = (net.order.iter().copied())
        .filter(|&i| {
            let Some(s) = input
                .graph
                .stretches
                .get(i)
                .filter(|_| !nowhere.contains(&i))
            else {
                return false;
            };
            get(&town.place_of, i).is_none()
                || s.held
                || get(&class, i).is_none()
                || matches!(s.family, Family::Asf1 | Family::Asf2)
                || get(&class, i) == Some(StreetClass::Main)
                || get(&class, i) == Some(StreetClass::Tertiary) && !s.small_street
        })
        .collect();
    anyway.extend(town.alone(&net, &anyway));
    net.keep(&anyway);
    note(&net, &mut town, |p| &mut p.through_m);
    // 2. joined where they were joined, but for the lanes that are shorter than the way to them
    let leads: BTreeSet<usize> = (town.farms.iter().flatten().map(|&(i, _)| i))
        .chain(net.order.iter().copied().filter(|&i| {
            get(&class, i).is_none()
                || input
                    .graph
                    .stretches
                    .get(i)
                    .is_some_and(|s| goes_on(s, get(&class, i)))
        }))
        .collect();
    join(&mut net, &leads);
    note(&net, &mut town, |p| &mut p.joined_m);
    // 3. the farms and the points of interest
    let begin = net.whole();
    let mut ways = Ways::new(&net, net.nodes_of(&begin));
    connect(&mut net, &mut ways, town.farms.clone());
    note(&net, &mut town, |p| &mut p.farms_m);
    connect(&mut net, &mut ways, town.marks.clone());
    note(&net, &mut town, |p| &mut p.marks_m);
    // 4. the streets with the most houses per metre
    grow(&mut net, &mut ways, &mut town);
    net.drop_empty_decks();
    note(&net, &mut town, |p| &mut p.street_m);
    let mut streets = BTreeSet::new();
    for &i in &net.order {
        let Some(s) = input.graph.stretches.get(i) else {
            continue;
        };
        let extent = match net.part(i) {
            None => Some(Extent::Remove),
            Some(_) if net.stays(i) => None,
            Some((from_m, to_m)) => Some(Extent::Cut { from_m, to_m }),
        };
        if extent != Some(Extent::Remove) && get(&town.place_of, i).is_some() {
            streets.insert(s.id.clone());
        }
        if let Some(extent) = extent {
            out.stretches.entry(s.id.clone()).or_default().extent =
                Some((RoadRule::StreetNet, extent));
        }
    }
    StreetNet {
        places: town.places.into_values().collect(),
        streets,
    }
}

/// Whether a road leads somewhere by itself: a through road, one cut at the edge of the map, where its node has a number
/// under 0, and one the user holds.
fn goes_on(s: &Stretch, class: Option<StreetClass>) -> bool {
    s.held
        || s.start < 0
        || s.end < 0
        || matches!(s.family, Family::Asf1 | Family::Asf2)
        || matches!(class, Some(StreetClass::Main | StreetClass::Tertiary))
}

/// The highest class of the ways a stretch is made of, `None` when one of them has none.
fn class_of(s: &Stretch, classes: &BTreeMap<i64, StreetClass>) -> Option<StreetClass> {
    let of: Option<Vec<StreetClass>> = (s.made_of().iter())
        .map(|way| classes.get(way).copied())
        .collect();
    of?.into_iter().max()
}

/// Joins the roads that stay wherever all the roads joined them: a tree over the parts of what stays, along the shortest
/// streets. Every node is given to the part nearest to it, and of the roads between two parts the shortest come first
/// (Mehlhorn, "A faster approximation algorithm for the Steiner problem in graphs", 1988).
///
/// A part without a road of `leads` that is shorter than the way to it is not worth the way, and goes before that.
fn join(net: &mut Net<'_>, leads: &BTreeSet<usize>) {
    loop {
        let (part, _, joints) = joints(net);
        let mut lanes: BTreeMap<usize, f64> = BTreeMap::new();
        for i in net.whole() {
            *lanes.entry(get(&part, get(&net.ends, i).0)).or_default() += get(&net.length, i);
        }
        for &i in leads {
            lanes.remove(&get(&part, get(&net.ends, i).0));
        }
        // the joints are in the order of their length, so the first of a part is its shortest
        let mut gone: BTreeSet<usize> = BTreeSet::new();
        for joint in &joints {
            for own in [joint.parts.0, joint.parts.1] {
                if lanes
                    .remove(&own)
                    .is_some_and(|metres| metres < joint.metres)
                {
                    gone.insert(own);
                }
            }
        }
        if gone.is_empty() {
            break;
        }
        for i in net.whole() {
            if gone.contains(&get(&part, get(&net.ends, i).0)) {
                set(&mut net.kept, i, Kept::Out);
            }
        }
    }
    let (mut part, ways, joints) = joints(net);
    for joint in joints {
        let (one, other) = (root(&part, joint.parts.0), root(&part, joint.parts.1));
        if one == other {
            continue;
        }
        set(&mut part, one.max(other), one.min(other));
        let (a, b) = get(&net.ends, joint.road);
        let mut chain = ways.back(net, a);
        chain.push(joint.road);
        chain.extend(ways.back(net, b));
        net.keep(&chain);
    }
}

/// A road between two parts of the roads that stay, with the shortest way from both to it.
struct Joint {
    road: usize,
    metres: f64,
    /// The parts, by their first nodes.
    parts: (usize, usize),
}

/// The part every node is in over the roads that stay, the ways from those roads to all nodes, and the roads between two
/// of the parts, the shortest first.
fn joints(net: &Net<'_>) -> (Vec<usize>, Ways, Vec<Joint>) {
    let part = net.parts(|i| net.stays(i));
    let ways = Ways::new(net, net.nodes_of(&net.whole()));
    let mut found: Vec<Joint> = Vec::new();
    for &road in net.order.iter().filter(|&&i| !net.stays(i)) {
        let (a, b) = get(&net.ends, road);
        let metres = ways.at(a) + ways.at(b) + get(&net.length, road);
        let of = |node: usize| get(&part, get(&ways.from, node));
        let parts = (of(a), of(b));
        if metres.is_finite() && parts.0 != parts.1 {
            found.push(Joint {
                road,
                metres,
                parts,
            });
        }
    }
    // a stable sort keeps the order of the ids
    found.sort_by(|a, b| a.metres.total_cmp(&b.metres));
    (part, ways, found)
}

/// The first node of the part a node is in.
fn root(part: &[usize], mut node: usize) -> usize {
    while let Some(&up) = part.get(node).filter(|&&up| up != node) {
        node = up;
    }
    node
}

/// Joins everything in `marks` to the net by the shortest street of it, always the one that needs least next, and no
/// further than to the place it stands at. One that no street reaches is left out.
fn connect(net: &mut Net<'_>, ways: &mut Ways, mut marks: Vec<Mark>) {
    // the metres to the place `at` on road `i`, and from which of its nodes
    let reach = |net: &Net<'_>, ways: &Ways, i: usize, at: f64| {
        let (a, b) = get(&net.ends, i);
        let length = get(&net.length, i);
        let share = if length > 0.0 { at / length } else { 0.0 };
        let (from_a, from_b) = (
            ways.at(a) + share * length,
            ways.at(b) + (1.0 - share) * length,
        );
        if from_b < from_a {
            (from_b, b)
        } else {
            (from_a, a)
        }
    };
    loop {
        marks.retain(|mark| {
            !mark.iter().any(|&(i, at)| {
                (net.part(i)).is_some_and(|(from, to)| from <= at + EPS_M && at <= to + EPS_M)
            })
        });
        let nearest = (marks.iter().flatten())
            .map(|&(i, at)| (reach(net, ways, i, at), i, at))
            .filter(|((metres, _), ..)| metres.is_finite())
            .min_by(|x, y| x.0.0.total_cmp(&y.0.0));
        let Some(((_, node), i, at)) = nearest else {
            return;
        };
        let way = ways.back(net, node);
        let came = net.keep(&way);
        ways.begin_at(net, net.nodes_of(&came));
        net.keep_to(i, node, at);
        if net.stays(i) {
            ways.begin_at(net, net.nodes_of(&[i]));
        }
    }
}

/// Lets every place grow by the streets that bring the most ground of houses per metre, the largest place first.
fn grow(net: &mut Net<'_>, ways: &mut Ways, town: &mut Town) {
    town.wants.took(&net.whole());
    let mut near = Close::new(net);
    let mut order: Vec<PlaceNet> = town.places.values().copied().collect();
    order.sort_by(|a, b| {
        let first = |place: &PlaceNet| town.first(place.group);
        b.all_m.total_cmp(&a.all_m).then(first(a).cmp(&first(b)))
    });
    for place in order {
        let limit = GROWN_SHARE * place.real_m;
        let mut has = town.metres(net).get(&place.group).copied().unwrap_or(0.0);
        let mine: Vec<usize> = (net.order.iter().copied())
            .filter(|&i| get(&town.place_of, i) == Some(place.group))
            .collect();
        loop {
            let mut best: Option<(f64, f64, Vec<usize>)> = None;
            for &i in mine.iter().filter(|&&i| !net.stays(i)) {
                if !ways.to_road(net, i).0.is_finite() || get(&town.in_lot, i) {
                    continue;
                }
                for (chain, saves) in [
                    ways.chain_through(net, i),
                    Some((ways.chain_to(net, i), 0.0)),
                ]
                .into_iter()
                .flatten()
                {
                    let gain = town.wants.gain(net, &chain);
                    // what `keep` takes in is the chain with the whole of every roundabout in it: the room of the place
                    // is judged by all of it, and the same metres are the ones it then has
                    let taken = net.retains(&chain);
                    let length: f64 = (taken.iter())
                        .map(|&k| net.fresh(k) * get(&net.length, k))
                        .sum();
                    let more: f64 = (taken.iter())
                        .filter_map(|&k| Some(net.fresh(k) * town.near.get(k)?.get(&place.group)?))
                        .sum();
                    if has + more > limit || gain <= 0.0 {
                        continue;
                    }
                    let junction = if saves > 0.0 { 0.0 } else { JUNCTION_M };
                    let worth = (gain + SAVES_M2 * saves) / (length + junction).max(1.0);
                    if best.as_ref().is_some_and(|(own, ..)| worth <= *own)
                        || near.too_close(net, &chain)
                    {
                        continue;
                    }
                    best = Some((worth, more, chain));
                }
            }
            let Some((_, more, chain)) = best else { break };
            let came = net.keep(&chain);
            has += more;
            ways.begin_at(net, net.nodes_of(&came));
            town.wants.took(&came);
            near.took(net, &came);
        }
        begin_a_street(
            net,
            ways,
            town,
            &mut near,
            &mine,
            place.group,
            place.real_m - has,
        );
    }
}

/// Gives a place that has `room` metres of street less than in reality the beginning of one more street: a village with
/// one long street would have none of it otherwise. It is the street with the most ground of houses per metre again.
fn begin_a_street(
    net: &mut Net<'_>,
    ways: &mut Ways,
    town: &mut Town,
    near: &mut Close,
    mine: &[usize],
    group: usize,
    room: f64,
) {
    // the metres of a road that count for the place
    let counts = |town: &Town, i: usize| {
        (town.near.get(i)).map_or(0.0, |of| of.get(&group).copied().unwrap_or(0.0))
    };
    // the worth, the road, its node, and the metres of it
    let mut best: Option<(f64, usize, usize, f64)> = None;
    for &i in mine.iter().filter(|&&i| !net.stays(i)) {
        let (way_m, node) = ways.to_road(net, i);
        let (length, of_place) = (get(&net.length, i), counts(town, i));
        if !way_m.is_finite() || get(&town.in_lot, i) || of_place <= 0.0 {
            continue;
        }
        let way = ways.back(net, node);
        let taken: f64 = way.iter().map(|&k| net.fresh(k) * counts(town, k)).sum();
        let part = ((room - taken) * length / of_place).min(length);
        let chain = ways.chain_to(net, i);
        if part < BEGIN_M || near.too_close(net, &chain) {
            continue;
        }
        let gain = town.wants.gain(net, &chain) * part / length;
        let metres: f64 = part
            + (way.iter())
                .map(|&k| net.fresh(k) * get(&net.length, k))
                .sum::<f64>();
        let worth = gain / (metres + JUNCTION_M);
        if gain > 0.0 && best.is_none_or(|(own, ..)| worth > own) {
            best = Some((worth, i, node, part));
        }
    }
    let Some((_, i, node, part)) = best else {
        return;
    };
    let way = ways.back(net, node);
    let mut came = net.keep(&way);
    let from_start = get(&net.ends, i).0 == node;
    let behind = (part - BEHIND_M).max(0.0);
    let at = if from_start {
        behind
    } else {
        get(&net.length, i) - behind
    };
    lay_to(net, near, i, node, at);
    came.extend(net.stays(i).then_some(i));
    ways.begin_at(net, net.nodes_of(&came));
    town.wants.took(&came);
    near.took(net, &came);
}

/// [`Net::keep_to`] for a road laid while the places grow: also what is only a part of it keeps its free ground against
/// the streets of the places after this one.
fn lay_to(net: &mut Net<'_>, near: &mut Close, i: usize, node: usize, at: f64) {
    net.keep_to(i, node, at);
    near.took(net, &[i]);
}

/// The streets that stay, to ask whether another one runs too close.
struct Close {
    pieces: Boxes<(usize, Point, Point)>,
}

impl Close {
    fn new(net: &Net<'_>) -> Close {
        let mut near = Close {
            pieces: RTree::new(),
        };
        let roads: Vec<usize> = net.order.clone();
        near.took(net, &roads);
        near
    }

    /// Takes in the ground of what stays of `came`: a street cut short keeps its free ground as a stub does, and one that
    /// grows is taken in again with the metres it has now.
    fn took(&mut self, net: &Net<'_>, came: &[usize]) {
        for &i in came {
            let Some(s) = net.graph.stretches.get(i) else {
                continue;
            };
            let Some((from, to)) = net.part(i) else {
                continue;
            };
            let line = slice_points(&s.points, from, to);
            for pair in line.windows(2) {
                let &[a, b] = pair else { continue };
                if [a.0, a.1, b.0, b.1].iter().all(|v| v.abs() <= LIMIT) {
                    self.pieces.insert(boxed(&[a, b], (i, a, b)));
                }
            }
        }
    }

    /// Whether more than [`CLOSE_SHARE`] of the new roads of `chain` leave less than [`APART_M`] of free ground to a
    /// road that stays, away from where they meet it.
    fn too_close(&self, net: &Net<'_>, chain: &[usize]) -> bool {
        let half =
            |i: usize| (net.graph.stretches.get(i)).map_or(0.0, |s| s.family.width_m() / 2.0);
        let (mut close, mut all) = (0.0, 0.0);
        for &i in chain.iter().filter(|&&i| !net.stays(i)) {
            let Some(s) = net.graph.stretches.get(i) else {
                continue;
            };
            let meets: Vec<Point> = [(s.start, s.points.first()), (s.end, s.points.last())]
                .into_iter()
                .filter_map(|(_, p)| p.copied())
                .collect();
            for pair in s.points.windows(2) {
                let &[a, b] = pair else { continue };
                let length = polyline_length(pair);
                for (share, of) in steps(length) {
                    let p = between(a, b, share);
                    all += of * length;
                    if !(p.0.abs() <= LIMIT && p.1.abs() <= LIMIT)
                        || meets.iter().any(|q| (p.0 - q.0).hypot(p.1 - q.1) < MEET_M)
                    {
                        continue;
                    }
                    let most = APART_M + 2.0 * WIDEST_HALF_M;
                    let around =
                        AABB::from_corners([p.0 - most, p.1 - most], [p.0 + most, p.1 + most]);
                    let near = self
                        .pieces
                        .locate_in_envelope_intersecting(around)
                        .any(|found| {
                            let (other, from, to) = found.data;
                            // a street is never too close to itself: the chain it was laid along stays as it is
                            other != i
                                && crate::flat::segment_distance(p, from, to)
                                    - half(i)
                                    - half(other)
                                    < APART_M
                        });
                    if near {
                        close += of * length;
                    }
                }
            }
        }
        close > CLOSE_SHARE * all
    }
}

/// Whether a group is a village or a town.
fn is_place(group: &Group) -> bool {
    matches!(group.kind, GroupKind::Village | GroupKind::Town)
}

/// The places of a map as the choice needs them.
struct Town {
    /// The villages and towns, by the number of their group.
    places: BTreeMap<usize, PlaceNet>,
    /// The place every stretch belongs to.
    place_of: Vec<Option<usize>>,
    /// The metres of every stretch near each place.
    near: Vec<BTreeMap<usize, f64>>,
    /// Whether a street lies in a lot for the most part: the lot has its own ground.
    in_lot: Vec<bool>,
    /// The lowest building of every group: the number of a group is no more than its place in the input.
    firsts: Vec<Option<BuildingId>>,
    /// The farms and hamlets, each by the streets one of its buildings stands at.
    farms: Vec<Mark>,
    /// The points of interest, each by the streets it stands at.
    marks: Vec<Mark>,
    /// The houses and the lots, and what they bring.
    wants: Wants,
}

impl Town {
    fn new(input: &NetInput<'_>, net: &Net<'_>) -> Town {
        let horizontal = input.scale.horizontal;
        let stretches = &input.graph.stretches;
        let homes = |real| Homes::of_groups(input.sites, input.groups, horizontal, real);
        let (on_map, in_reality) = (homes(false), homes(true));
        let mut town = Town {
            places: BTreeMap::new(),
            place_of: vec![None; stretches.len()],
            near: vec![BTreeMap::new(); stretches.len()],
            in_lot: vec![false; stretches.len()],
            firsts: (input.groups.iter())
                .map(|g| {
                    (g.members
                        .iter()
                        .filter_map(|&i| Some(input.sites.get(i)?.id)))
                    .min()
                })
                .collect(),
            farms: Vec::new(),
            marks: Vec::new(),
            wants: Wants {
                at: vec![Vec::new(); stretches.len()],
                has: Vec::new(),
            },
        };
        for (group, _) in input.groups.iter().enumerate().filter(|(_, g)| is_place(g)) {
            let place = PlaceNet {
                group,
                ..PlaceNet::default()
            };
            town.places.insert(group, place);
        }
        for &i in &net.order {
            let Some(s) = stretches.get(i) else { continue };
            let near = on_map.metres(&s.points, 1.0);
            for (group, metres) in &near {
                if let Some(place) = town.places.get_mut(group) {
                    place.all_m += metres;
                }
            }
            // as many metres per hectare as in reality: reality is 1 / h as long on 1 / h² of the ground
            for (group, metres) in in_reality.metres(&s.points, 1.0 / horizontal) {
                if let Some(place) = town.places.get_mut(&group) {
                    place.real_m += metres * horizontal;
                }
            }
            let all: f64 = near.values().sum();
            if 2.0 * all >= get(&net.length, i) {
                let most = (near.iter()).max_by(|a, b| {
                    a.1.total_cmp(b.1)
                        .then(town.first(*b.0).cmp(&town.first(*a.0)))
                });
                set(&mut town.place_of, i, most.map(|(&group, _)| group));
            }
            set(&mut town.near, i, near);
        }
        town.find_marks_and_wants(input, net);
        town
    }

    fn first(&self, group: usize) -> Option<BuildingId> {
        get(&self.firsts, group)
    }

    fn find_marks_and_wants(&mut self, input: &NetInput<'_>, net: &Net<'_>) {
        let horizontal = input.scale.horizontal;
        let stretches = &input.graph.stretches;
        let lines = Lines::new(
            (net.order.iter())
                .filter_map(|&i| Some((i, stretches.get(i)?)))
                .filter(|(_, s)| s.drivable && !s.bridge && !s.tunnel)
                .map(|(i, s)| (i, &s.points[..], (0.0, polyline_length(&s.points)))),
            horizontal,
        );
        let far = MOVE_M / horizontal;
        // by the ids of the buildings: the sums must not depend on the order they come in
        let mut of: Vec<(usize, usize, GroupKind)> = (input.groups.iter().enumerate())
            .flat_map(|(n, g)| g.members.iter().map(move |&i| (i, n, g.kind)))
            .collect();
        of.sort_by_key(|&(i, ..)| input.sites.get(i).map(|site| site.id));
        let mut farms: BTreeMap<Option<BuildingId>, Mark> = BTreeMap::new();
        for (i, group, kind) in of {
            let Some(site) = input.sites.get(i) else {
                continue;
            };
            let role = input.roles.get(i).copied().unwrap_or(Role::Main);
            let rect = real_rect(site, horizontal);
            if !matches!(kind, GroupKind::Village | GroupKind::Town) {
                let near = lines.near(&rect, AT_M);
                farms
                    .entry(self.first(group))
                    .or_default()
                    .extend(near.iter().map(|(&i, foot)| (i, foot.at)));
            } else if role == Role::Landmark {
                let near = lines.near(&rect, AT_M);
                self.marks
                    .push(near.into_iter().map(|(i, foot)| (i, foot.at)).collect());
            } else if role == Role::Main && site.area_m2.is_finite() {
                let who = self.wants.has.len();
                self.wants.has.push(0.0);
                let near = lines.near(&rect, far);
                let own = (near.values()).fold(f64::INFINITY, |own, foot| own.min(foot.away));
                for (road, foot) in near {
                    let past = ((foot.away - own) / far).clamp(0.0, 1.0);
                    let what = site.area_m2.max(0.0) * (1.0 - (1.0 - FAR_WORTH) * past);
                    if let Some(here) = self.wants.at.get_mut(road) {
                        here.push((who, what));
                    }
                }
            }
        }
        self.farms = farms.into_values().collect();
        for lot in input.lots {
            let who = self.wants.has.len();
            self.wants.has.push(0.0);
            for &i in &net.order {
                let Some(s) = stretches.get(i) else { continue };
                if get(&self.place_of, i).is_none() || !at_lot(lot, &s.points, LOT_REACH_M) {
                    continue;
                }
                if let Some(here) = self.wants.at.get_mut(i) {
                    here.push((who, LOT_M2));
                }
                let (mut inside, mut all) = (0.0, 0.0);
                for pair in s.points.windows(2) {
                    let &[a, b] = pair else { continue };
                    let length = polyline_length(pair);
                    for (share, of) in steps(length) {
                        let p = between(a, b, share);
                        all += of * length;
                        if crate::lot::contains(lot, p) {
                            inside += of * length;
                        }
                    }
                }
                if 2.0 * inside >= all {
                    set(&mut self.in_lot, i, true);
                }
            }
        }
    }

    /// The roads in the parts of the network that lead nowhere: every road of such a part touches a place, and none of
    /// them goes on ([`goes_on`]).
    fn nowhere(&self, net: &Net<'_>, class: &[Option<StreetClass>]) -> BTreeSet<usize> {
        let part = net.parts(|_| true);
        let of = |i: usize| get(&part, get(&net.ends, i).0);
        let leads: BTreeSet<usize> = (net.order.iter().copied())
            .filter(|&i| {
                self.near.get(i).is_none_or(BTreeMap::is_empty)
                    || (net.graph.stretches.get(i)).is_some_and(|s| goes_on(s, get(class, i)))
            })
            .map(of)
            .collect();
        (net.order.iter().copied())
            .filter(|&i| !leads.contains(&of(i)))
            .collect()
    }

    /// The longest street of every place of which no street leads to one of the roads `anyway`, in the part of its streets
    /// with the most metres. A place that a road from there runs by has that one, also when the road is none of its own.
    fn alone(&self, net: &Net<'_>, anyway: &[usize]) -> Vec<usize> {
        let part = net.parts(|_| true);
        let of = |i: usize| get(&part, get(&net.ends, i).0);
        let led: BTreeSet<usize> = anyway.iter().map(|&i| of(i)).collect();
        let mut streets: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
        for &i in &net.order {
            if let Some(place) = get(&self.place_of, i) {
                streets.entry(place).or_default().push(i);
            }
        }
        for &i in net.order.iter().filter(|&&i| led.contains(&of(i))) {
            for place in self.near.get(i).into_iter().flat_map(BTreeMap::keys) {
                streets.remove(place);
            }
        }
        (streets.into_values())
            .filter_map(|list| {
                let mut metres: BTreeMap<usize, f64> = BTreeMap::new();
                for &i in &list {
                    *metres.entry(of(i)).or_default() += get(&net.length, i);
                }
                let of_part = |i: usize| metres.get(&of(i)).copied().unwrap_or(0.0);
                // of two as long the first by its id
                (list.iter().copied()).rev().max_by(|&a, &b| {
                    (of_part(a).total_cmp(&of_part(b)))
                        .then(get(&net.length, a).total_cmp(&get(&net.length, b)))
                })
            })
            .collect()
    }

    /// The metres of the streets that stay, near each place.
    fn metres(&self, net: &Net<'_>) -> BTreeMap<usize, f64> {
        let mut found: BTreeMap<usize, f64> = BTreeMap::new();
        for &i in &net.order {
            let share = 1.0 - net.fresh(i);
            for (&group, metres) in self.near.get(i).into_iter().flatten() {
                *found.entry(group).or_default() += share * metres;
            }
        }
        found
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::features::{Feature, Source, classify};
    use crate::roadnet::build_graph;

    /// A way: its id, its nodes with their places, and whether it is part of a roundabout.
    type Way<'a> = (i64, &'a [(i64, Point)], bool);

    /// The graph of `ways`, each a residential street.
    fn graph(ways: &[Way<'_>]) -> RoadGraph {
        let features: Vec<Feature> = (ways.iter())
            .map(|&(id, nodes, round)| {
                let mut tags = BTreeMap::from([("highway".to_string(), "residential".to_string())]);
                if round {
                    tags.insert("junction".to_string(), "roundabout".to_string());
                }
                Feature {
                    id: format!("osm/way/{id}/0"),
                    way_id: id,
                    source: Source::Osm,
                    kind: classify(&tags).unwrap(),
                    points: nodes.iter().map(|&(_, p)| p).collect(),
                    nodes: nodes.iter().map(|&(node, _)| node).collect(),
                }
            })
            .collect();
        build_graph(&features)
    }

    /// The stretch of a way that is one stretch.
    fn of_way(net: &Net<'_>, way: i64) -> usize {
        (net.graph.stretches.iter())
            .position(|s| crate::roadnet::stretch_ways(&s.id).contains(&way))
            .unwrap()
    }

    /// Two streets of 200 m, 20 m from each other.
    fn two() -> RoadGraph {
        graph(&[
            (71, &[(1, (0.0, 0.0)), (2, (0.0, 200.0))], false),
            (82, &[(3, (20.0, 0.0)), (4, (20.0, 200.0))], false),
        ])
    }

    #[test]
    fn what_stays_of_a_cut_street_keeps_others_off_but_not_itself() {
        let graph = two();
        let mut net = Net::new(&graph);
        let (one, other) = (of_way(&net, 71), of_way(&net, 82));
        assert!(
            !Close::new(&net).too_close(&net, &[other]),
            "nothing stays yet"
        );
        set(&mut net.kept, one, Kept::To(150.0));
        let near = Close::new(&net);
        assert!(near.too_close(&net, &[other]));
        assert!(
            !near.too_close(&net, &[one]),
            "the rest of the street itself"
        );
    }

    #[test]
    fn the_beginning_of_a_street_keeps_the_later_ones_off() {
        let graph = two();
        let mut net = Net::new(&graph);
        let (one, other) = (of_way(&net, 71), of_way(&net, 82));
        let mut near = Close::new(&net);
        let (node, _) = get(&net.ends, one);
        lay_to(&mut net, &mut near, one, node, 140.0);
        assert!(!net.stays(one), "only its beginning was laid");
        assert!(near.too_close(&net, &[other]));
    }

    #[test]
    fn a_chain_is_weighed_with_all_that_keeping_it_takes_in() {
        // a street to a roundabout of two ways, and one on from it
        let (south, north) = ((0.0, 0.0), (0.0, 40.0));
        let graph = graph(&[
            (71, &[(1, (0.0, -100.0)), (2, south)], false),
            (82, &[(2, south), (5, (20.0, 20.0)), (3, north)], true),
            (93, &[(3, north), (6, (-20.0, 20.0)), (2, south)], true),
            (64, &[(3, north), (4, (0.0, 140.0))], false),
        ]);
        let mut net = Net::new(&graph);
        let chain = [of_way(&net, 71), of_way(&net, 82)];
        let weighed = net.retains(&chain);
        let mut came = net.keep(&chain);
        came.sort_unstable();
        assert_eq!(weighed, came);
        assert!(
            came.contains(&of_way(&net, 93)),
            "the other half of the ring"
        );
    }
}
