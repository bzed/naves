// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The streets of a lot that carry a road over a bridge: a driveway or a parking aisle is painted on the ground, but
//! OpenStreetMap also tags the bridge in the middle of a road that way, and without it the road ends at the water on
//! both sides.
//!
//! A bridge on a loop through a car park or on a drive that comes back to its own road joins nothing: it stays paint.
//!
//! No input makes it panic, and the search from each end of a bridge is bounded by [`LINK_WAYS_MAX`].

use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet, BinaryHeap, VecDeque};

use super::{Feature, FeatureKind, classify, flagged};
use crate::osm::OsmWay;
use crate::roadnet::{polyline_length, slice_points};

/// The metres of one degree of latitude.
const METRES_PER_DEGREE: f64 = 111_320.0;

/// How many streets may lie between a bridge and the road it leads to, on each side of it.
pub const LINK_WAYS_MAX: usize = 4;

/// How long the way along the roads between the two places a bridge leads to may be for them to count as joined
/// already, in metres on the ground.
pub const JOINED_ROAD_M: f64 = 300.0;

/// The same as a multiple of the way over the bridge, streets included: the larger of the two holds.
pub const JOINED_ROAD_TIMES: f64 = 3.0;

/// The ids of the driveways and parking aisles of `ways` that are built as roads: a bridge (`bridge=*` other than `no`)
/// that leads from one road to another, and the streets it takes to get there. From each end of the
/// bridge it is the way over the fewest streets, [`LINK_WAYS_MAX`] at most, the lower ids first. A bridge with a road on
/// one side only is none of them, nor is one whose two sides come out at places that the roads join by a short way
/// themselves ([`JOINED_ROAD_M`], [`JOINED_ROAD_TIMES`]), nor one with a street that lies `in_lot`.
#[must_use]
pub fn streets_over_bridges(ways: &[OsmWay], in_lot: &dyn Fn(&OsmWay) -> bool) -> BTreeSet<i64> {
    let mut on_road: BTreeSet<i64> = BTreeSet::new();
    let mut streets: BTreeMap<i64, &OsmWay> = BTreeMap::new();
    for way in ways {
        match classify(&way.tags) {
            Some(FeatureKind::Road { .. }) => on_road.extend(&way.nodes),
            Some(FeatureKind::Path { street: true, .. }) => {
                streets.insert(way.id, way);
            }
            _ => {}
        }
    }
    let mut at: BTreeMap<i64, BTreeSet<i64>> = BTreeMap::new();
    for (id, way) in &streets {
        for node in &way.nodes {
            at.entry(*node).or_default().insert(*id);
        }
    }
    let net = Streets {
        on_road,
        ways: streets,
        at,
    };
    let mut linked = BTreeSet::new();
    // read once a bridge asks for it
    let mut roads = None;
    for (id, way) in &net.ways {
        let (Some(&first), Some(&last)) = (way.nodes.first(), way.nodes.last()) else {
            continue;
        };
        if !flagged(&way.tags, "bridge") {
            continue;
        }
        let mut taken = BTreeSet::from([*id]);
        let Some((from_road, before)) = net.to_road(first, &taken) else {
            continue;
        };
        taken.extend(before);
        let Some((onto_road, after)) = net.to_road(last, &taken) else {
            continue;
        };
        taken.extend(after);
        let link: Vec<&OsmWay> = taken
            .iter()
            .filter_map(|id| net.ways.get(id).copied())
            .collect();
        let over: f64 = link.iter().flat_map(|way| steps(way)).map(|s| s.2).sum();
        let near = JOINED_ROAD_M.max(over * JOINED_ROAD_TIMES);
        let roads = roads.get_or_insert_with(|| road_steps(ways));
        if !joined_within(roads, from_road, onto_road, near) && !link.iter().any(|way| in_lot(way))
        {
            linked.extend(taken);
        }
    }
    linked
}

/// The steps from node to node of `way`, each with its length in metres on the ground.
fn steps(way: &OsmWay) -> impl Iterator<Item = (i64, i64, f64)> + '_ {
    let places = way.nodes.iter().zip(&way.points);
    places
        .clone()
        .zip(places.skip(1))
        .map(|((&a, from), (&b, to))| {
            let east = (to.1 - from.1) * f64::midpoint(from.0, to.0).to_radians().cos();
            (a, b, (to.0 - from.0).hypot(east) * METRES_PER_DEGREE)
        })
}

/// The nodes next to each node along the roads of `ways`, with the metres to each.
fn road_steps(ways: &[OsmWay]) -> BTreeMap<i64, Vec<(i64, f64)>> {
    let mut next: BTreeMap<i64, Vec<(i64, f64)>> = BTreeMap::new();
    for way in ways {
        if matches!(classify(&way.tags), Some(FeatureKind::Road { .. })) {
            for (a, b, length) in steps(way) {
                next.entry(a).or_default().push((b, length));
                next.entry(b).or_default().push((a, length));
            }
        }
    }
    next
}

/// Whether a way of at most `near` metres leads along the `roads` from the node `from` to `to`.
fn joined_within(roads: &BTreeMap<i64, Vec<(i64, f64)>>, from: i64, to: i64, near: f64) -> bool {
    // whole millimetres, which have an order
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "a cast of a float saturates, and a length is never negative"
    )]
    let millimetres = |metres: f64| (metres * 1000.0) as u64;
    let near = millimetres(near);
    let mut best: BTreeMap<i64, u64> = BTreeMap::from([(from, 0)]);
    let mut todo = BinaryHeap::from([Reverse((0_u64, from))]);
    while let Some(Reverse((so_far, node))) = todo.pop() {
        if node == to {
            return true;
        }
        for &(next, length) in roads.get(&node).into_iter().flatten() {
            let there = so_far.saturating_add(millimetres(length));
            if there <= near && best.get(&next).is_none_or(|&have| there < have) {
                best.insert(next, there);
                todo.push(Reverse((there, next)));
            }
        }
    }
    false
}

/// The bridges of `ways` that are only painted on the ground although a car drives over them in OpenStreetMap, as the way
/// and the middle of each stretch of it on the map: a driveway or parking aisle that joins no two roads, a track that a
/// demanding grade (`sac_scale=demanding_mountain_hiking`) makes a trail. A grade of `hiking` or `mountain_hiking` leaves
/// a track what it is. `features` are those [`super::road_features`] made of the ways. A footbridge is no such bridge.
#[must_use]
pub fn painted_bridges(ways: &[OsmWay], features: &[Feature]) -> Vec<(i64, (f64, f64))> {
    let for_cars: BTreeSet<i64> = ways
        .iter()
        .filter(|way| flagged(&way.tags, "bridge"))
        .filter(|way| {
            let mut tags = way.tags.clone();
            tags.remove("service");
            tags.remove("sac_scale");
            matches!(classify(&tags), Some(FeatureKind::Road { .. }))
        })
        .map(|way| way.id)
        .collect();
    features
        .iter()
        .filter(|f| matches!(f.kind, FeatureKind::Path { .. }) && for_cars.contains(&f.way_id))
        .filter_map(|f| {
            let half = polyline_length(&f.points) / 2.0;
            let middle = slice_points(&f.points, half, half * 2.0).first().copied()?;
            Some((f.way_id, middle))
        })
        .collect()
}

/// The streets of the map and the nodes of its roads.
struct Streets<'a> {
    /// The nodes of the roads.
    on_road: BTreeSet<i64>,
    /// The streets by way id.
    ways: BTreeMap<i64, &'a OsmWay>,
    /// The streets at each node.
    at: BTreeMap<i64, BTreeSet<i64>>,
}

impl Streets<'_> {
    /// The node of a road that the fewest streets lead to from the node `from`, none of them in `taken`, and those
    /// streets.
    fn to_road(&self, from: i64, taken: &BTreeSet<i64>) -> Option<(i64, Vec<i64>)> {
        if self.on_road.contains(&from) {
            return Some((from, Vec::new()));
        }
        let mut seen = taken.clone();
        let mut todo: VecDeque<(i64, Vec<i64>)> = VecDeque::from([(from, Vec::new())]);
        while let Some((node, so_far)) = todo.pop_front() {
            if so_far.len() >= LINK_WAYS_MAX {
                continue;
            }
            for next in self.at.get(&node).into_iter().flatten() {
                let Some(street) = self.ways.get(next) else {
                    continue;
                };
                if !seen.insert(*next) {
                    continue;
                }
                let there: Vec<i64> = so_far.iter().copied().chain([*next]).collect();
                if let Some(&road) = street.nodes.iter().find(|n| self.on_road.contains(n)) {
                    return Some((road, there));
                }
                todo.extend(street.nodes.iter().map(|n| (*n, there.clone())));
            }
        }
        None
    }
}
