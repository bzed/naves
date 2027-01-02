// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The streets a village or a town keeps on a map at a scale under 1:1 (design 6.6, rule 6): every one of them is
//! joined to a main road, and they are about as many per hectare as in reality.

#![expect(
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "test code; failing loudly is the point"
)]

use std::collections::{BTreeMap, BTreeSet};

use naves_core::buildings::network::{
    GROWN_SHARE, NetInput, PlaceNet, RoadChanges, StreetNet, apply, street_classes, street_net,
};
use naves_core::buildings::{BuildingId, Group, Role, Site, groups, roles};
use naves_core::features::{Feature, Source, classify, small_streets};
use naves_core::flat::{Rect, segment_distance};
use naves_core::osm::{OsmWay, OsmWays};
use naves_core::project::Scale;
use naves_core::roadnet::{RoadGraph, Stretch, build_graph, polyline_length, stretch_ways};
use proptest::prelude::*;

const FULL: Scale = Scale {
    horizontal: 1.0,
    height: 1.0,
};
/// 1:2: two real metres are one on the map.
const HALF: Scale = Scale {
    horizontal: 0.5,
    height: 0.5,
};
/// The scales every shape of a town is tried at.
const SCALES: [f64; 4] = [1.0 / 3.0, 0.5, 1.0 / 1.5, 0.8];
const PRIMARY: &[(&str, &str)] = &[("highway", "primary")];
const RESIDENTIAL: &[(&str, &str)] = &[("highway", "residential")];
const UNCLASSIFIED: &[(&str, &str)] = &[("highway", "unclassified")];
const TRACK: &[(&str, &str)] = &[("highway", "track")];
/// The lane of a car park, as some are tagged: a way no rule has a class for.
const AISLE: &[(&str, &str)] = &[("highway", "track"), ("service", "parking_aisle")];
/// A bridge of a road no place has as its own.
const BRIDGE: &[(&str, &str)] = &[("highway", "service"), ("bridge", "yes")];
const ROUND: &[(&str, &str)] = &[("highway", "residential"), ("junction", "roundabout")];

type P = (f64, f64);

/// A way in real metres; its nodes are named by their places, so that two ways meet where they have a place in common.
#[derive(Debug, Clone)]
struct Way {
    id: i64,
    tags: &'static [(&'static str, &'static str)],
    points: Vec<P>,
}

fn way(id: i64, tags: &'static [(&'static str, &'static str)], points: &[P]) -> Way {
    Way {
        id,
        tags,
        points: points.to_vec(),
    }
}

/// The node at a place of whole metres.
fn node(p: P) -> i64 {
    #[expect(
        clippy::cast_possible_truncation,
        reason = "whole metres of a small map"
    )]
    let of = |v: f64| v.round() as i64;
    1 + (of(p.0) + 5_000) * 100_000 + of(p.1) + 5_000
}

/// A house of 10 m by 8 m in reality with its centre at `centre`, which is a place of the ground, on a map.
fn house(n: usize, centre: P, building: &str) -> Site {
    Site {
        id: BuildingId::Way(10_000 + i64::try_from(n).unwrap()),
        rect: Rect {
            centre,
            along: (1.0, 0.0),
            half: (5.0, 4.0),
        },
        long_m: 10.0,
        area_m2: 80.0,
        tags: BTreeMap::from([("building".to_string(), building.to_string())]),
        around: None,
        farmyard: None,
        setting: naves_core::buildings::Setting::default(),
        inside: Vec::new(),
    }
}

/// A place: its roads and its buildings.
struct Case {
    features: Vec<Feature>,
    ways: OsmWays,
    sites: Vec<Site>,
    group_list: Vec<Group>,
    role_list: Vec<Role>,
    scale: Scale,
}

impl Case {
    /// The ways and the houses, and the churches after them, all in real metres.
    fn new(scale: &Scale, ways: &[Way], houses: &[P], churches: &[P]) -> Case {
        let k = scale.horizontal;
        let buildings = houses.iter().map(|&at| (at, "house"));
        let buildings = buildings.chain(churches.iter().map(|&at| (at, "church")));
        let sites = (buildings.enumerate())
            .map(|(n, (at, what))| house(n, (at.0 * k, at.1 * k), what))
            .collect();
        Case::of(scale, ways, sites)
    }

    fn of(scale: &Scale, ways: &[Way], sites: Vec<Site>) -> Case {
        let k = scale.horizontal;
        let tags = |way: &Way| -> BTreeMap<String, String> {
            (way.tags.iter())
                .map(|(k, v)| ((*k).to_string(), (*v).to_string()))
                .collect()
        };
        let mut features: Vec<Feature> = (ways.iter())
            .map(|way| Feature {
                id: format!("osm/way/{}/0", way.id),
                way_id: way.id,
                source: Source::Osm,
                kind: classify(&tags(way)).unwrap(),
                points: way.points.iter().map(|p| (p.0 * k, p.1 * k)).collect(),
                nodes: way.points.iter().map(|&p| node(p)).collect(),
            })
            .collect();
        small_streets(&mut features);
        let group_list = groups(&sites, scale);
        let role_list = roles(&sites, &group_list, scale);
        Case {
            features,
            ways: OsmWays {
                ways: (ways.iter())
                    .map(|way| OsmWay {
                        id: way.id,
                        tags: tags(way),
                        nodes: Vec::new(),
                        points: Vec::new(),
                    })
                    .collect(),
                skipped: 0,
            },
            sites,
            group_list,
            role_list,
            scale: scale.clone(),
        }
    }

    fn graph(&self) -> RoadGraph {
        build_graph(&self.features)
    }

    /// What the choice answers, what it changes, and the roads it leaves.
    fn chosen(&self) -> (StreetNet, RoadChanges, RoadGraph) {
        let graph = self.graph();
        let mut changes = RoadChanges::default();
        let net = street_net(
            &NetInput {
                graph: &graph,
                sites: &self.sites,
                groups: &self.group_list,
                roles: &self.role_list,
                classes: &street_classes(&self.ways),
                lots: &[],
                scale: &self.scale,
            },
            &mut changes,
        );
        let left = apply(&graph, &changes);
        (net, changes, left)
    }

    /// The ways that have a road left.
    fn left(&self) -> BTreeSet<i64> {
        ways_of(&self.chosen().2)
    }
}

fn ways_of(graph: &RoadGraph) -> BTreeSet<i64> {
    (graph.stretches.iter())
        .flat_map(|s| stretch_ways(&s.id))
        .collect()
}

fn place(net: &StreetNet) -> PlaceNet {
    *net.places.first().expect("one village or town")
}

/// The houses on both sides of a street from `a` to `b`, `step` metres apart, 14 m from its line, in real metres.
fn rows(a: P, b: P, step: f64) -> Vec<P> {
    let length = (b.0 - a.0).hypot(b.1 - a.1);
    let along = ((b.0 - a.0) / length, (b.1 - a.1) / length);
    let mut out = Vec::new();
    let mut at = step;
    while at < length {
        for side in [14.0, -14.0] {
            out.push((
                a.0 + along.0 * at - along.1 * side,
                a.1 + along.1 * at + along.0 * side,
            ));
        }
        at += step;
    }
    out
}

/// For every stretch the lowest stretch it is joined to over the roads of the graph.
fn parts(graph: &RoadGraph) -> Vec<usize> {
    let mut part: Vec<usize> = (0..graph.stretches.len()).collect();
    loop {
        let mut lowest: BTreeMap<i64, usize> = BTreeMap::new();
        for (s, &own) in graph.stretches.iter().zip(&part) {
            for end in [s.start, s.end] {
                let slot = lowest.entry(end).or_insert(own);
                *slot = own.min(*slot);
            }
        }
        let next: Vec<usize> = (graph.stretches.iter())
            .filter_map(|s| Some(*lowest.get(&s.start)?.min(lowest.get(&s.end)?)))
            .collect();
        if next == part {
            return part;
        }
        part = next;
    }
}

fn is_main(s: &Stretch) -> bool {
    stretch_ways(&s.id).contains(&MAIN)
}

/// The roads one can drive to from the main road.
fn joined_to_main(graph: &RoadGraph) -> BTreeSet<String> {
    let part = parts(graph);
    let of = |i: usize| part.get(i).copied();
    let main = graph.stretches.iter().position(is_main).and_then(of);
    (graph.stretches.iter().enumerate())
        .filter(|(i, _)| of(*i) == main)
        .map(|(_, s)| s.id.clone())
        .collect()
}

/// The main road of every case.
const MAIN: i64 = 1;

/// A town of 400 m by 300 m with a street every 50 m both ways over a main road, and houses along all of them.
fn town() -> (Vec<Way>, Vec<P>) {
    let xs: Vec<f64> = (0..9).map(|n| 50.0 * f64::from(n)).collect();
    let ys: Vec<f64> = (0..7).map(|n| 50.0 * f64::from(n)).collect();
    let mut ways = Vec::new();
    let mut houses = Vec::new();
    for (&y, id) in ys.iter().zip(1..) {
        // the main road leaves the town on both sides
        let mut line: Vec<P> = xs.iter().map(|&x| (x, y)).collect();
        let tags = if id == MAIN {
            line.insert(0, (-900.0, y));
            line.push((1300.0, y));
            PRIMARY
        } else {
            RESIDENTIAL
        };
        ways.push(way(id, tags, &line));
        houses.extend(rows((0.0, y), (400.0, y), 25.0));
    }
    for (&x, id) in xs.iter().zip(20..) {
        let line: Vec<P> = ys.iter().map(|&y| (x, y)).collect();
        ways.push(way(id, RESIDENTIAL, &line));
    }
    (ways, houses)
}

#[test]
fn a_street_that_no_road_reaches_goes() {
    // the houses of way 3 are as good as those of way 2, but nobody could drive to them
    let ways = [
        way(MAIN, PRIMARY, &[(-900.0, 0.0), (0.0, 0.0), (900.0, 0.0)]),
        way(2, RESIDENTIAL, &[(0.0, 0.0), (0.0, 300.0)]),
        way(3, RESIDENTIAL, &[(60.0, 40.0), (60.0, 640.0)]),
    ];
    let mut houses = rows((0.0, 0.0), (0.0, 300.0), 20.0);
    houses.extend(rows((60.0, 40.0), (60.0, 640.0), 20.0));
    let case = Case::new(&HALF, &ways, &houses, &[]);
    assert_eq!(case.left(), BTreeSet::from([MAIN, 2]));
}

#[test]
fn a_road_that_leads_nowhere_goes_when_it_touches_a_place() {
    // joined to nothing: a track with its beginning at the village and the most of it outside, the lane of a car park,
    // and a track in the fields
    let ways = [
        way(MAIN, PRIMARY, &[(-900.0, 0.0), (0.0, 0.0), (900.0, 0.0)]),
        way(2, RESIDENTIAL, &[(0.0, 0.0), (0.0, 600.0)]),
        way(3, TRACK, &[(60.0, 280.0), (300.0, 280.0)]),
        way(4, AISLE, &[(60.0, 60.0), (60.0, 120.0)]),
        way(5, TRACK, &[(700.0, 600.0), (900.0, 600.0)]),
    ];
    let houses = rows((0.0, 0.0), (0.0, 600.0), 20.0);
    let left = Case::new(&HALF, &ways, &houses, &[]).left();
    // the one in the fields is of no place, and nothing of the net changes it
    assert_eq!(left, BTreeSet::from([MAIN, 2, 5]));
}

#[test]
fn a_lone_lane_goes_when_a_road_runs_through_the_village() {
    // the road is so long that it is no street of the village, and the lane is joined to nothing
    let ways = [
        way(MAIN, PRIMARY, &[(-900.0, 0.0), (900.0, 0.0)]),
        way(2, RESIDENTIAL, &[(-60.0, 50.0), (60.0, 50.0)]),
    ];
    let houses = rows((-150.0, 0.0), (150.0, 0.0), 15.0);
    let left = Case::new(&HALF, &ways, &houses, &[]).left();
    assert_eq!(left, BTreeSet::from([MAIN]));
}

#[test]
fn a_bridge_goes_with_the_only_street_behind_it() {
    // three bridges of the main road outside the village: behind the first one lies a street that runs too close to the
    // main road to stay, behind the second one a track of the fields, and the third one ends in nothing already
    let ways = [
        way(
            MAIN,
            PRIMARY,
            &[
                (-900.0, 0.0),
                (-500.0, 0.0),
                (150.0, 0.0),
                (700.0, 0.0),
                (900.0, 0.0),
            ],
        ),
        way(2, BRIDGE, &[(150.0, 0.0), (150.0, -60.0)]),
        way(
            3,
            RESIDENTIAL,
            &[(150.0, -60.0), (80.0, -50.0), (-300.0, -50.0)],
        ),
        way(4, BRIDGE, &[(-500.0, 0.0), (-500.0, -60.0)]),
        way(5, TRACK, &[(-500.0, -60.0), (-500.0, -400.0)]),
        way(6, BRIDGE, &[(700.0, 0.0), (700.0, -60.0)]),
    ];
    let houses = rows((-300.0, 0.0), (0.0, 0.0), 20.0);
    let left = Case::new(&HALF, &ways, &houses, &[]).left();
    assert_eq!(left, BTreeSet::from([MAIN, 4, 5, 6]));
}

#[test]
fn a_village_no_road_leads_to_keeps_its_longest_street() {
    // a village cut out of its surroundings: there is no road its streets could be joined to, and it is no empty field
    let ways = [
        way(2, RESIDENTIAL, &[(0.0, 0.0), (300.0, 0.0)]),
        way(3, RESIDENTIAL, &[(300.0, 0.0), (300.0, 100.0)]),
        way(4, RESIDENTIAL, &[(200.0, 60.0), (100.0, 60.0)]),
    ];
    let mut houses = rows((0.0, 0.0), (300.0, 0.0), 20.0);
    houses.extend(rows((300.0, 0.0), (300.0, 100.0), 20.0));
    let left = Case::new(&HALF, &ways, &houses, &[]).left();
    assert!(left.contains(&2) && !left.contains(&4), "{left:?}");
}

#[test]
fn nothing_changes_at_full_scale() {
    let (ways, houses) = town();
    let (net, changes, _) = Case::new(&FULL, &ways, &houses, &[]).chosen();
    assert_eq!(
        (net, changes),
        (StreetNet::default(), RoadChanges::default())
    );
}

#[test]
fn a_town_keeps_about_the_streets_of_reality_and_stays_a_net() {
    let (ways, houses) = town();
    let case = Case::new(&HALF, &ways, &houses, &[]);
    let (net, _, left) = case.chosen();
    let place = place(&net);
    assert!(
        place.all_m > 1.8 * place.real_m,
        "the town is too dense before: {place:?}"
    );
    assert!(
        (0.6 * place.real_m..=1.15 * place.real_m + 0.1).contains(&place.street_m),
        "{place:?}"
    );
    // a net has more roads than a tree over its junctions
    let nodes: BTreeSet<i64> = (left.stretches.iter())
        .flat_map(|s| [s.start, s.end])
        .collect();
    assert!(
        left.stretches.len() >= nodes.len() + 2,
        "{} roads, {} junctions",
        left.stretches.len(),
        nodes.len()
    );
}

#[test]
fn a_village_with_one_long_street_keeps_the_beginning_of_it() {
    // all of the street is more than the village has per hectare in reality, and none of it would leave a village
    // without houses
    let ways = [
        way(MAIN, PRIMARY, &[(-900.0, 0.0), (0.0, 0.0), (900.0, 0.0)]),
        way(2, RESIDENTIAL, &[(0.0, 0.0), (0.0, 800.0)]),
    ];
    let case = Case::new(&HALF, &ways, &rows((0.0, 0.0), (0.0, 800.0), 20.0), &[]);
    let (net, _, left) = case.chosen();
    let of_street = |graph: &RoadGraph| -> f64 {
        (graph.stretches.iter())
            .filter(|s| !is_main(s))
            .map(|s| polyline_length(&s.points))
            .sum()
    };
    let (all, kept) = (of_street(&case.graph()), of_street(&left));
    assert!(kept > 0.3 * all && kept < 0.7 * all, "{kept} of {all}");
    let place = place(&net);
    assert!((place.street_m - place.real_m).abs() < 10.0, "{place:?}");
    let main = joined_to_main(&left);
    assert!(left.stretches.iter().all(|s| main.contains(&s.id)));
}

#[test]
fn two_streets_side_by_side_do_not_both_stay() {
    // 24 real metres apart are 12 on the map: no row of houses stands between them
    let ways = [
        way(
            MAIN,
            PRIMARY,
            &[(-900.0, 0.0), (0.0, 0.0), (24.0, 0.0), (900.0, 0.0)],
        ),
        way(2, RESIDENTIAL, &[(0.0, 0.0), (0.0, 1200.0)]),
        way(3, RESIDENTIAL, &[(24.0, 0.0), (24.0, 1200.0)]),
    ];
    let mut houses: Vec<P> = Vec::new();
    for n in 0..59 {
        let y = 20.0 + 20.0 * f64::from(n);
        houses.extend([(-12.0, y), (36.0, y), (-32.0, y)]);
    }
    let left = Case::new(&HALF, &ways, &houses, &[]).left();
    assert_eq!(
        [2, 3].iter().filter(|id| left.contains(id)).count(),
        1,
        "{left:?}"
    );
}

#[test]
fn a_church_gets_one_street() {
    // no house stands at the two ways to the church; it gets the shorter one
    let ways = [
        way(
            MAIN,
            PRIMARY,
            &[(-900.0, 0.0), (-100.0, 0.0), (0.0, 0.0), (900.0, 0.0)],
        ),
        way(2, RESIDENTIAL, &[(0.0, 0.0), (0.0, 80.0)]),
        way(
            3,
            RESIDENTIAL,
            &[(-100.0, 0.0), (-100.0, 70.0), (-30.0, 70.0)],
        ),
    ];
    let houses = rows((-160.0, 0.0), (160.0, 0.0), 20.0);
    let left = Case::new(&HALF, &ways, &houses, &[(-16.0, 84.0)]).left();
    assert_eq!(left, BTreeSet::from([MAIN, 2]));
    // without the church neither is worth anything
    let left = Case::new(&HALF, &ways, &houses, &[]).left();
    assert_eq!(left, BTreeSet::from([MAIN]));
}

#[test]
fn a_roundabout_stays_whole() {
    // the way to the church goes through a roundabout, and needs only one half of it
    let round = [
        (0.0, 60.0),
        (20.0, 80.0),
        (0.0, 100.0),
        (-20.0, 80.0),
        (0.0, 60.0),
    ];
    let ways = [
        way(MAIN, PRIMARY, &[(-900.0, 0.0), (0.0, 0.0), (900.0, 0.0)]),
        way(2, RESIDENTIAL, &[(0.0, 0.0), (0.0, 60.0)]),
        way(3, ROUND, &round),
        way(4, RESIDENTIAL, &[(20.0, 80.0), (220.0, 80.0)]),
    ];
    let houses = rows((20.0, 80.0), (220.0, 80.0), 20.0);
    let case = Case::new(&HALF, &ways, &houses, &[(210.0, 96.0)]);
    let (_, _, left) = case.chosen();
    assert_eq!(ways_of(&left), BTreeSet::from([MAIN, 2, 3, 4]));
    let of_ring = |graph: &RoadGraph| -> f64 {
        (graph.stretches.iter())
            .filter(|s| s.roundabout)
            .map(|s| polyline_length(&s.points))
            .sum()
    };
    assert!((of_ring(&left) - of_ring(&case.graph())).abs() < 1e-6);
}

#[test]
fn a_village_pays_for_the_whole_roundabout_its_street_goes_through() {
    // the only street of a village leaves a roundabout at its side: the way to the main road needs one half of the ring,
    // and the other half comes in with it, which is more street than the village has room for
    let round = [
        (0.0, 40.0),
        (40.0, 80.0),
        (0.0, 120.0),
        (-40.0, 80.0),
        (0.0, 40.0),
    ];
    let ways = [
        way(MAIN, PRIMARY, &[(-900.0, 0.0), (0.0, 0.0), (900.0, 0.0)]),
        way(2, RESIDENTIAL, &[(0.0, 0.0), (0.0, 40.0)]),
        way(3, ROUND, &round),
        way(4, RESIDENTIAL, &[(40.0, 80.0), (240.0, 80.0)]),
    ];
    let mut houses = rows((-120.0, 0.0), (120.0, 0.0), 20.0);
    houses.extend(rows((40.0, 80.0), (240.0, 80.0), 20.0));
    let (net, ..) = Case::new(&HALF, &ways, &houses, &[]).chosen();
    assert_eq!(
        net.places.len(),
        2,
        "one at the main road, one behind the ring"
    );
    for place in &net.places {
        let most = (GROWN_SHARE * place.real_m).max(place.marks_m) + 0.1;
        assert!(place.street_m <= most, "{place:?}");
    }
}

/// Places of different shapes: what each is called, its ways and its houses. All the roads of each are joined.
fn shapes() -> Vec<(&'static str, Vec<Way>, Vec<P>)> {
    let mut all = Vec::new();
    let (ways, houses) = town();
    all.push(("a grid over a main road", ways, houses));

    // the same grid without a main road: the road that leaves the town is tagged like a lane
    let (mut ways, houses) = town();
    for way in &mut ways {
        way.tags = if way.id == MAIN {
            UNCLASSIFIED
        } else {
            RESIDENTIAL
        };
    }
    all.push(("a grid without a main road", ways, houses));

    // the same, mapped with few of its houses
    let (ways, houses) = town();
    let houses = houses.into_iter().step_by(3).collect();
    all.push(("a grid with a third of its houses", ways, houses));

    // a village in two rows along its only road, with four lanes to the fields
    let cross: Vec<P> = (0..5).map(|n| (150.0 * f64::from(n), 0.0)).collect();
    let (first, last) = ((-700.0, 0.0), (1300.0, 0.0));
    let line: Vec<P> = (std::iter::once(first).chain(cross.clone()))
        .chain([last])
        .collect();
    let mut ways = vec![way(MAIN, UNCLASSIFIED, &line)];
    let mut houses = rows((-20.0, 0.0), (620.0, 0.0), 20.0);
    for (&at, id) in cross.iter().skip(1).zip(2..) {
        let end = (at.0, 120.0);
        ways.push(way(id, RESIDENTIAL, &[at, end]));
        houses.extend(rows((at.0, 30.0), end, 30.0));
    }
    all.push(("a row village", ways, houses));

    // eight streets that leave a square, every second one a road to somewhere else, and a ring behind the first rows
    let on = |turn: f64, far: f64| -> P {
        let angle = turn * std::f64::consts::FRAC_PI_4;
        ((far * angle.cos()).round(), (far * angle.sin()).round())
    };
    let round = |far: f64| -> Vec<P> { (0..=8).map(|n| on(f64::from(n % 8), far)).collect() };
    let mut ways = vec![
        way(100, RESIDENTIAL, &round(40.0)),
        way(101, RESIDENTIAL, &round(150.0)),
    ];
    let mut houses = Vec::new();
    for (n, id) in (0..8).map(f64::from).zip(MAIN..) {
        let (near, ring) = (on(n, 40.0), on(n, 150.0));
        let end = on(n, if id % 2 == 0 { 260.0 } else { 1200.0 });
        let tags = if id % 2 == 0 {
            RESIDENTIAL
        } else {
            UNCLASSIFIED
        };
        ways.push(way(id, tags, &[near, ring, end]));
        houses.extend(rows(near, on(n, 260.0), 22.0));
        houses.extend(rows(ring, on(n + 1.0, 150.0), 22.0).into_iter().step_by(2));
    }
    all.push(("a star around a square", ways, houses));
    all
}

#[test]
fn a_place_of_any_shape_keeps_a_joined_net_with_houses_at_every_scale() {
    for (name, ways, houses) in shapes() {
        for k in SCALES {
            let scale = Scale {
                horizontal: k,
                height: k,
            };
            let case = Case::new(&scale, &ways, &houses, &[]);
            let (net, _, left) = case.chosen();
            let one_part = |graph: &RoadGraph| parts(graph).iter().all(|&part| part == 0);
            assert!(one_part(&case.graph()), "{name}: the case is torn");
            assert!(one_part(&left), "{name} at {k}: a street is loose");
            let place = place(&net);
            // as much street as in reality, or all there is; half of it where two streets side by side leave no room
            // for the houses between them, or few houses are mapped; more only where the joining needs it
            let (least, most) = (
                0.5 * place.real_m.min(place.all_m),
                (1.25 * place.real_m).max(place.joined_m) + 0.1,
            );
            assert!(
                (least..=most).contains(&place.street_m),
                "{name} at {k}: {place:?}"
            );
            // as many houses stand at a street that stays as there is room for: a place at k to 1 has that share of its
            // streets, and a house has the size it has in reality
            let at = |site: &&Site| {
                (left.stretches.iter())
                    .flat_map(|s| s.points.windows(2))
                    .any(|pair| matches!(pair, &[a, b] if segment_distance(site.rect.centre, a, b) <= 20.0 * k))
            };
            let many = |sites: Vec<&Site>| sites.iter().map(|_| 1.0).sum::<f64>();
            let (served, all) = (
                many(case.sites.iter().filter(at).collect()),
                many(case.sites.iter().collect()),
            );
            assert!(
                served >= 0.6 * k * all,
                "{name} at {k}: {served} of {all} houses at a street"
            );
        }
    }
}

/// The streets and houses of a town of which some are missing: a street between two junctions of a grid stands for each
/// bit of `there`, and every third place beside one has a house.
fn torn(there: &[bool], built: &[bool]) -> (Vec<Way>, Vec<P>) {
    let mut ways = vec![way(
        MAIN,
        PRIMARY,
        &[
            (-900.0, 0.0),
            (0.0, 0.0),
            (60.0, 0.0),
            (120.0, 0.0),
            (180.0, 0.0),
            (240.0, 0.0),
            (1200.0, 0.0),
        ],
    )];
    let mut houses = rows((0.0, 0.0), (240.0, 0.0), 30.0);
    let mut edges: Vec<(P, P)> = Vec::new();
    for row in 0..5 {
        for column in 0..5 {
            let at = |c: i32, r: i32| (60.0 * f64::from(c), 60.0 * f64::from(r));
            if row > 0 && column < 4 {
                edges.push((at(column, row), at(column + 1, row)));
            }
            if row < 4 {
                edges.push((at(column, row), at(column, row + 1)));
            }
        }
    }
    for (((a, b), id), n) in edges.into_iter().zip(2..).zip(0..) {
        if there.get(n) != Some(&true) {
            continue;
        }
        ways.push(way(id, RESIDENTIAL, &[a, b]));
        if built.get(n) == Some(&true) {
            houses.extend(rows(a, b, 15.0));
        }
    }
    (ways, houses)
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(96))]

    /// Whatever streets a town has: a road that stays and led to the main road leads to it still, and so does every
    /// street the choice keeps.
    #[test]
    fn what_stays_still_leads_to_the_main_road(
        there in prop::collection::vec(prop::bool::weighted(0.7), 40),
        built in prop::collection::vec(prop::bool::weighted(0.6), 40),
    ) {
        let (ways, houses) = torn(&there, &built);
        let case = Case::new(&HALF, &ways, &houses, &[(190.0, 196.0)]);
        let (_, _, left) = case.chosen();
        let (before, after) = (joined_to_main(&case.graph()), joined_to_main(&left));
        for s in &left.stretches {
            prop_assert!(after.contains(&s.id) || !before.contains(&s.id), "{} is loose", s.id);
        }
    }

    /// The order of the ways and of the buildings says nothing.
    #[test]
    fn the_order_of_the_input_changes_nothing(
        there in prop::collection::vec(prop::bool::weighted(0.8), 40),
        built in prop::collection::vec(prop::bool::weighted(0.6), 40),
        turn in 0_usize..500,
    ) {
        let (mut ways, houses) = torn(&there, &built);
        let case = Case::new(&HALF, &ways, &houses, &[(190.0, 196.0)]);
        let many = ways.len();
        ways.rotate_left(turn % many);
        ways.reverse();
        let mut sites = case.sites.clone();
        let many = sites.len();
        sites.rotate_left(turn % many);
        let other = Case::of(&HALF, &ways, sites);
        let (one, two) = (case.chosen(), other.chosen());
        prop_assert_eq!(one.1, two.1);
        prop_assert_eq!(one.0.streets, two.0.streets);
    }
}
