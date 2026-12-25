// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The streets of a lot that carry a road over a bridge: a driveway or a parking aisle is painted on the ground, but
//! OpenStreetMap also tags the bridge in the middle of a road that way, and without it the road ends at the water on
//! both sides.
//!
//! No input makes it panic, and the search from each end of a bridge is bounded by [`LINK_WAYS_MAX`].

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use super::{Feature, FeatureKind, classify, flagged};
use crate::osm::OsmWay;
use crate::roadnet::{polyline_length, slice_points};

/// How many streets may lie between a bridge and the road it leads to, on each side of it.
pub const LINK_WAYS_MAX: usize = 4;

/// The ids of the driveways and parking aisles of `ways` that are built as roads: a bridge (`bridge=*` other than `no`)
/// that leads from one road to another place on a road, and the streets it takes to get there. From each end of the
/// bridge it is the way over the fewest streets, [`LINK_WAYS_MAX`] at most, the lower ids first. A bridge with a road on
/// one side only, or one whose two sides come out at the same node, is none of them.
#[must_use]
pub fn streets_over_bridges(ways: &[OsmWay]) -> BTreeSet<i64> {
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
        if from_road != onto_road {
            linked.extend(taken);
            linked.extend(after);
        }
    }
    linked
}

/// The bridges of `ways` that are only painted on the ground although a car drives over them in OpenStreetMap, as the way
/// and the middle of each stretch of it on the map: a driveway that leads to a yard, a track tagged as a hiking trail
/// (`sac_scale`). `features` are those [`super::road_features`] made of the ways. A footbridge is no such bridge.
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
