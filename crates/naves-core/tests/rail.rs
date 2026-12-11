// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Railways in the road graph: stretches between switches, the cut at the map's edge, the clean-up that leaves them
//! alone, and the crossings of roads and rails.

use std::collections::BTreeMap;

use naves_core::catalog::{Family, LineKind};
use naves_core::features::{Feature, FeatureKind, Oneway, Source, rail_features};
use naves_core::heightmap::MapGeo;
use naves_core::netclean::clean;
use naves_core::osm::OsmWay;
use naves_core::project::Project;
use naves_core::roadnet::{
    NO_NODE, RailNode, RailPointKind, RoadGraph, build_graph, join_rails, rail_points, split_rails,
};

fn rail_kind(set: Family, tracks: u8, trackbed_only: bool) -> FeatureKind {
    FeatureKind::Rail {
        set,
        trackbed_only,
        bridge: false,
        tunnel: false,
        service: None,
        layer: 0,
        tracks,
    }
}

fn line(way: i64, kind: FeatureKind, nodes: &[i64], points: &[(f64, f64)]) -> Feature {
    Feature {
        id: format!("osm/way/{way}/0"),
        way_id: way,
        source: Source::Osm,
        kind,
        points: points.to_vec(),
        nodes: nodes.to_vec(),
    }
}

fn rail(way: i64, nodes: &[i64], points: &[(f64, f64)]) -> Feature {
    line(way, rail_kind(Family::Rail, 1, false), nodes, points)
}

fn road_of(way: i64, family: Family, nodes: &[i64], points: &[(f64, f64)]) -> Feature {
    line(
        way,
        FeatureKind::Road {
            family,
            drivable: true,
            bridge: false,
            tunnel: false,
            roundabout: false,
            layer: 0,
            use_sidepath: false,
            oneway: Oneway::No,
            paving: None,
            held: false,
            plan: false,
            earthwork: true,
            link: false,
        },
        nodes,
        points,
    )
}

fn road(way: i64, nodes: &[i64], points: &[(f64, f64)]) -> Feature {
    road_of(way, Family::Asf3, nodes, points)
}

fn ids(graph: &RoadGraph) -> Vec<&str> {
    graph.stretches.iter().map(|s| s.id.as_str()).collect()
}

fn of_kind(graph: &RoadGraph, kinds: (LineKind, LineKind)) -> Vec<&naves_core::roadnet::Crossing> {
    graph
        .crossings
        .iter()
        .filter(|c| c.kinds == kinds)
        .collect()
}

#[test]
fn rail_ways_join_into_stretches_between_switches() {
    // ways 10 and 11 are one line through node 2; at node 3 a branch (ways 12, 13) leaves: a switch
    let graph = build_graph(&[
        rail(10, &[1, 2], &[(0.0, 0.0), (100.0, 0.0)]),
        rail(11, &[2, 3], &[(100.0, 0.0), (200.0, 0.0)]),
        rail(12, &[3, 4], &[(200.0, 0.0), (300.0, 0.0)]),
        rail(13, &[3, 5], &[(200.0, 0.0), (300.0, 50.0)]),
    ]);
    assert_eq!(ids(&graph), ["10:1-3", "12:3-4", "13:3-5"], "{graph:?}");
    assert!(
        graph
            .stretches
            .iter()
            .all(|s| s.family == Family::Rail && s.family.line_kind() == LineKind::Rail)
    );
    assert_eq!(graph.stretches[0].points.len(), 3);
    let switches = of_kind(&graph, (LineKind::Rail, LineKind::Rail));
    assert_eq!(switches.len(), 1, "{switches:?}");
    assert_eq!((switches[0].node, switches[0].stretches.len()), (3, 3));
    assert_eq!(of_kind(&graph, (LineKind::Road, LineKind::Rail)).len(), 0);
}

#[test]
fn a_road_at_a_rail_node_is_no_junction_and_splits_nothing() {
    // the road ends at node 2, an inner node of the rail, and a second road runs through node 2 as well
    let graph = build_graph(&[
        rail(10, &[1, 2], &[(0.0, 0.0), (100.0, 0.0)]),
        rail(11, &[2, 3], &[(100.0, 0.0), (200.0, 0.0)]),
        road(20, &[7, 2], &[(100.0, -80.0), (100.0, 0.0)]),
        road(21, &[2, 8], &[(100.0, 0.0), (100.0, 80.0)]),
    ]);
    let rails: Vec<_> = graph
        .stretches
        .iter()
        .filter(|s| s.family == Family::Rail)
        .collect();
    assert_eq!(
        rails.len(),
        1,
        "the rail is not split by the road: {graph:?}"
    );
    // the two roads meet at node 2 as two ends of a plain through road, the rail is no third arm
    let junction = of_kind(&graph, (LineKind::Road, LineKind::Road));
    assert!(
        junction.iter().all(|c| c.stretches.len() <= 2),
        "{junction:?}"
    );
    let crossings = of_kind(&graph, (LineKind::Road, LineKind::Rail));
    assert_ne!(crossings.len(), 0);
    assert!(
        crossings
            .iter()
            .all(|c| c.node == 2 && c.point == (100.0, 0.0))
    );
}

#[test]
fn a_rail_cut_by_the_map_edge_is_two_stretches() {
    const MAP: f64 = 2000.0;
    let frame = MapGeo::new(&Project::new("Rails", 47.601, 12.985, MAP)).unwrap();
    let way = OsmWay {
        id: 5,
        tags: BTreeMap::from([("railway".to_string(), "rail".to_string())]),
        nodes: vec![1, 2, 3, 4],
        points: [
            (500.0, 500.0),
            (500.0, 2500.0),
            (1500.0, 2500.0),
            (1500.0, 500.0),
        ]
        .iter()
        .map(|&(x, y)| frame.to_geo(x, y).unwrap())
        .collect(),
    };
    let features = rail_features(&[way], &frame, MAP);
    let graph = build_graph(&features);
    assert_eq!(graph.stretches.len(), 2, "{graph:?}");
    for stretch in &graph.stretches {
        assert_eq!(stretch.family, Family::Rail);
        assert!(
            stretch
                .points
                .iter()
                .all(|&(x, y)| (0.0..=MAP).contains(&x) && (0.0..=MAP).contains(&y)),
            "{stretch:?}"
        );
        // one end is the cut at the edge: a node of its own, with a negative id
        assert!(stretch.start < 0 || stretch.end < 0, "{stretch:?}");
    }
    assert_ne!(graph.stretches[0].id, graph.stretches[1].id);
}

#[test]
fn a_trackbed_and_an_active_line_are_not_one_stretch() {
    let graph = build_graph(&[
        rail(10, &[1, 2], &[(0.0, 0.0), (100.0, 0.0)]),
        line(
            11,
            rail_kind(Family::Rail, 1, true),
            &[2, 3],
            &[(100.0, 0.0), (200.0, 0.0)],
        ),
    ]);
    assert_eq!(graph.stretches.len(), 2, "{graph:?}");
}

#[test]
fn the_clean_up_leaves_rails_alone() {
    // a long road with a gravel road 8 m beside it (a sidepath, dropped), and a rail 20 m on the other side
    let features = |with_rail: bool| {
        let mut f = vec![
            road(1, &[1, 2], &[(0.0, 0.0), (600.0, 0.0)]),
            road_of(2, Family::Grav, &[3, 4], &[(0.0, 8.0), (600.0, 8.0)]),
        ];
        if with_rail {
            f.push(rail(3, &[5, 6], &[(0.0, -20.0), (600.0, -20.0)]));
        }
        f
    };
    let widths = |f: Family| f.width_m();
    let (without, _) = clean(&build_graph(&features(false)), &widths, 10.0);
    let (with, _) = clean(&build_graph(&features(true)), &widths, 10.0);
    let (roads, rails) = split_rails(&with);
    // the rail stays as it was, and the roads come out as they do without it
    assert_eq!(rails.stretches.len(), 1);
    assert_eq!(
        rails.stretches[0].points,
        vec![(0.0, -20.0), (600.0, -20.0)]
    );
    assert_eq!(roads.stretches, without.stretches);
    assert_eq!(roads.crossings, without.crossings);
    // and a rail beside a road does not make the road beside it a sidepath: the rail alone keeps nothing away
    let only_rail_and_gravel = vec![
        road_of(2, Family::Grav, &[3, 4], &[(0.0, 8.0), (600.0, 8.0)]),
        rail(3, &[5, 6], &[(0.0, 0.0), (600.0, 0.0)]),
    ];
    let (out, _) = clean(&build_graph(&only_rail_and_gravel), &widths, 10.0);
    assert_eq!(out.stretches.len(), 2, "{out:?}");
}

#[test]
fn a_road_rail_crossing_is_found_with_and_without_a_shared_node() {
    // road 20 crosses the rail at the shared node 2; road 30 crosses it at a point of its own
    let graph = build_graph(&[
        rail(10, &[1, 2, 3], &[(0.0, 0.0), (100.0, 0.0), (200.0, 0.0)]),
        road(
            20,
            &[7, 2, 8],
            &[(100.0, -80.0), (100.0, 0.0), (100.0, 80.0)],
        ),
        road(30, &[9, 10], &[(150.0, -50.0), (150.0, 50.0)]),
    ]);
    let found = of_kind(&graph, (LineKind::Road, LineKind::Rail));
    assert_eq!(found.len(), 2, "{found:?}");
    let shared = found.iter().find(|c| c.point == (100.0, 0.0)).unwrap();
    assert_eq!(shared.node, 2);
    let computed = found
        .iter()
        .find(|c| (c.point.0 - 150.0).abs() < 1e-9 && c.point.1.abs() < 1e-9)
        .unwrap();
    assert_eq!(computed.node, NO_NODE);
    for c in &found {
        let [road_at, rail_at] = c.stretches[..] else {
            panic!("a road and a rail: {c:?}")
        };
        assert_eq!(graph.stretches[road_at].family.line_kind(), LineKind::Road);
        assert_eq!(graph.stretches[rail_at].family.line_kind(), LineKind::Rail);
    }
}

#[test]
fn rails_can_be_put_aside_and_back() {
    let graph = build_graph(&[
        rail(10, &[1, 2], &[(0.0, 0.0), (200.0, 0.0)]),
        road(30, &[9, 10], &[(100.0, -50.0), (100.0, 50.0)]),
    ]);
    let (roads, rails) = split_rails(&graph);
    assert_eq!(roads.stretches.len(), 1);
    assert_eq!(roads.crossings.len(), 0);
    assert_eq!(join_rails(&roads, &rails), graph);
}

#[test]
fn rail_points_are_found_on_their_stretch_by_position() {
    let graph = build_graph(&[
        rail(10, &[1, 2, 3], &[(0.0, 0.0), (100.0, 0.0), (200.0, 0.0)]),
        road(30, &[9, 10], &[(150.0, -50.0), (150.0, 50.0)]),
    ]);
    let node = |id: i64, point: (f64, f64), tag: &str| RailNode {
        id,
        point,
        tags: BTreeMap::from([
            ("railway".to_string(), tag.to_string()),
            ("railway:signal:position".to_string(), "left".to_string()),
        ]),
    };
    let points = rail_points(
        &graph,
        &[
            node(44, (150.0, 0.2), "level_crossing"),
            node(43, (100.0, 0.0), "signal"),
            node(45, (150.0, 30.0), "signal"),
            node(46, (50.0, 0.0), "tram_stop"),
        ],
    );
    let found: Vec<_> = points.iter().map(|p| (p.node, p.kind)).collect();
    assert_eq!(
        found,
        [
            (43, RailPointKind::Signal),
            (44, RailPointKind::LevelCrossing)
        ]
    );
    let rail_at = graph
        .stretches
        .iter()
        .position(|s| s.family == Family::Rail)
        .unwrap();
    assert!(points.iter().all(|p| p.stretch == rail_at));
    assert!((points[0].along_m - 100.0).abs() < 1e-9);
    assert!((points[1].along_m - 150.0).abs() < 1e-9);
    assert_eq!(points[1].tags["railway:signal:position"], "left");
}

#[test]
fn a_shared_inner_node_survives_the_round_trip() {
    let graph = build_graph(&[
        rail(10, &[1, 2, 3], &[(0.0, 0.0), (100.0, 0.0), (200.0, 0.0)]),
        road(
            20,
            &[7, 2, 8],
            &[(100.0, -80.0), (100.0, 0.0), (100.0, 80.0)],
        ),
        road(30, &[9, 10], &[(150.0, -50.0), (150.0, 50.0)]),
    ]);
    let nodes = |g: &RoadGraph| -> Vec<i64> {
        of_kind(g, (LineKind::Road, LineKind::Rail))
            .iter()
            .map(|c| c.node)
            .collect()
    };
    assert_eq!(nodes(&graph), [2, NO_NODE]);
    let (roads, rails) = split_rails(&graph);
    let back = join_rails(&roads, &rails);
    assert_eq!(back, graph);
    assert_eq!(nodes(&back), [2, NO_NODE]);
    // a road that moved away from the shared vertex has no node there any more
    let mut moved = roads.clone();
    for s in &mut moved.stretches {
        for p in &mut s.points {
            p.0 += 0.5;
        }
    }
    assert!(
        nodes(&join_rails(&moved, &rails))
            .iter()
            .all(|&n| n == NO_NODE)
    );
}

#[test]
fn a_switch_node_is_found_by_its_id_on_the_lowest_stretch() {
    let graph = build_graph(&[
        rail(10, &[1, 3], &[(0.0, 0.0), (200.0, 0.0)]),
        rail(12, &[3, 4], &[(200.0, 0.0), (300.0, 0.0)]),
        rail(13, &[3, 5], &[(200.0, 0.0), (300.0, 50.0)]),
    ]);
    let switch = RailNode {
        id: 3,
        point: (200.2, 0.0),
        tags: BTreeMap::from([("railway".to_string(), "switch".to_string())]),
    };
    let points = rail_points(&graph, &[switch]);
    assert_eq!(points.len(), 1);
    assert_eq!(points[0].stretch, 0);
    assert_eq!(points[0].kind, RailPointKind::Switch);
    assert!((points[0].along_m - 200.0).abs() < 1e-9);
    assert_eq!(points[0].point, (200.0, 0.0));
}
