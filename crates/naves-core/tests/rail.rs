// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Railways in the road graph: stretches between switches, the cut at the map's edge, the clean-up that leaves them
//! alone, and the crossings of roads and rails.

#![expect(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::cast_precision_loss,
    reason = "test helper code; failing loudly is the point"
)]

use std::collections::BTreeMap;

use naves_core::catalog::{Family, LineKind};
use naves_core::features::{Feature, FeatureKind, Oneway, Source, rail_features};
use naves_core::heightmap::MapGeo;
use naves_core::netclean::clean;
use naves_core::osm::OsmWay;
use naves_core::project::Project;
use naves_core::roadnet::{
    NO_NODE, RailNode, RailPointKind, Rails, RoadGraph, Stretch, build_graph, join_rails,
    rail_points, split_rails,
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
            service: false,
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
            unclassified: false,
            small_street: false,
            look: naves_core::catalog::RoadLook::Own,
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

/// `graph` of a road that ends on the rail at the node 2 that the two ways share, that same road moved `by` metres east, the
/// roads as they were drawn, and the rails split off it: the shared node is where the two lines cross, within 12 m.
fn shared_node_of_a_road_moved_by(by: f64) -> (Vec<Stretch>, Vec<Stretch>, Rails) {
    let graph = build_graph(&[
        rail(10, &[1, 2, 3], &[(0.0, 0.0), (100.0, 0.0), (200.0, 0.0)]),
        road(20, &[7, 2], &[(100.0, -80.0), (100.0, 0.0)]),
    ]);
    let (mut roads, rails) = split_rails(&graph);
    assert_eq!(rails.shared, [((100.0, 0.0), 2)]);
    let drawn = roads.stretches.clone();
    for point in &mut roads.stretches[0].points {
        point.0 += by;
    }
    (roads.stretches, drawn, rails)
}

#[test]
fn a_shared_node_is_found_where_the_moved_lines_cross() {
    // the corridor step moves the road aside, so the node has to be found again where the moved road crosses the rail
    // (spec 5.4, plan Task 13), searched within 12 m of where it stood along both lines. Only the node's own road and its
    // own rail are searched: 3 m east is still that pair
    let (roads, drawn, mut rails) = shared_node_of_a_road_moved_by(3.0);
    assert_eq!(rails.reanchor_shared(&roads, &drawn), 0);
    assert_eq!(rails.shared, [((103.0, 0.0), 2)]);
}

#[test]
fn a_shared_node_keeps_its_place_where_its_two_lines_no_longer_cross() {
    // 20 m east the road no longer meets the rail within the reach the step looks in: the node keeps the place it stood at
    // (and the step says how many did), it is not carried to a crossing of another line
    let (roads, drawn, mut rails) = shared_node_of_a_road_moved_by(20.0);
    assert_eq!(rails.reanchor_shared(&roads, &drawn), 1);
    assert_eq!(rails.shared, [((100.0, 0.0), 2)]);
}

#[test]
fn the_shared_nodes_that_keep_their_place_are_counted_once() {
    // two nodes of the same railway, each with a road that ends on it, and both roads moved 20 m east: neither crossing is found
    // again within the reach the step looks in, and both are counted (the step says so once, with the count)
    let graph = build_graph(&[
        rail(10, &[1, 2, 3], &[(0.0, 0.0), (100.0, 0.0), (200.0, 0.0)]),
        road(20, &[7, 1], &[(0.0, -80.0), (0.0, 0.0)]),
        road(21, &[8, 3], &[(200.0, -80.0), (200.0, 0.0)]),
    ]);
    let (mut roads, mut rails) = split_rails(&graph);
    assert_eq!(rails.shared, [((0.0, 0.0), 1), ((200.0, 0.0), 3)]);
    let drawn = roads.stretches.clone();
    for stretch in &mut roads.stretches {
        for point in &mut stretch.points {
            point.0 += 20.0;
        }
    }
    assert_eq!(rails.reanchor_shared(&roads.stretches, &drawn), 2);
    assert_eq!(rails.shared, [((0.0, 0.0), 1), ((200.0, 0.0), 3)]);
}

#[test]
fn a_shared_node_is_not_carried_to_the_crossing_of_a_parallel_line() {
    // a second road crosses the rail 2 m from where the node stood, and the node's own road is moved 9 m east: the node goes
    // to where its own road crosses the rail, not to the nearer crossing of the other road
    let graph = build_graph(&[
        rail(10, &[1, 2, 3], &[(0.0, 0.0), (100.0, 0.0), (200.0, 0.0)]),
        road(20, &[7, 2], &[(100.0, -80.0), (100.0, 0.0)]),
        // 1 m east of the node, reaching the rail at (102, 0): a crossing of its own
        road_of(21, Family::Asf3, &[8, 9], &[(102.0, -60.0), (102.0, 0.0)]),
    ]);
    let (mut roads, mut rails) = split_rails(&graph);
    assert_eq!(rails.shared, [((100.0, 0.0), 2)]);
    let drawn = roads.stretches.clone();
    let own = roads
        .stretches
        .iter_mut()
        .find(|stretch| stretch.id.starts_with("20:"))
        .expect("the node's own road");
    for point in &mut own.points {
        point.0 += 9.0;
    }
    assert_eq!(rails.reanchor_shared(&roads.stretches, &drawn), 0);
    assert_eq!(rails.shared, [((109.0, 0.0), 2)]);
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
fn a_rail_point_on_a_moved_line_is_found_by_the_line_of_openstreetmap() {
    // a line moved 3 m away from a road (or widened in a curve) no longer passes through its inner nodes: a station or a signal
    // on it is found on the line of OpenStreetMap and put at the nearest place of the moved line
    let mut graph = build_graph(&[rail(
        10,
        &[1, 2, 3],
        &[(0.0, 0.0), (100.0, 0.0), (200.0, 0.0)],
    )]);
    let rail_at = graph
        .stretches
        .iter()
        .position(|s| s.family == Family::Rail)
        .unwrap();
    let osm = graph.stretches[rail_at].points.clone();
    let id = graph.stretches[rail_at].id.clone();
    graph.stretches[rail_at].points = vec![(0.0, 0.0), (50.0, 3.0), (150.0, 3.0), (200.0, 0.0)];
    let station = RailNode {
        id: 44,
        point: (100.0, 0.0),
        tags: BTreeMap::from([("railway".to_string(), "station".to_string())]),
    };
    assert_eq!(
        rail_points(&graph, std::slice::from_ref(&station)),
        Vec::new()
    );
    let points =
        naves_core::railgraph::rail_points_moved(&graph, &[station], &BTreeMap::from([(id, osm)]));
    assert_eq!(points.len(), 1, "{points:?}");
    let total = 2.0 * 50.0_f64.hypot(3.0) + 100.0;
    assert!((points[0].along_m - total / 2.0).abs() < 1e-6, "{points:?}");
    assert!((points[0].point.0 - 100.0).abs() < 1e-6 && (points[0].point.1 - 3.0).abs() < 1e-6);
}

/// The lines of OpenStreetMap of moved stretches, by id.
type OsmLines = BTreeMap<String, Vec<(f64, f64)>>;

/// A rail stretch from (0, 0) to (200, 0) with a signal at (100, 0), its line moved sideways by `by` metres in the middle.
fn signal_on_a_line_moved_by(by: f64) -> (RoadGraph, RailNode, OsmLines) {
    let mut graph = build_graph(&[rail(
        10,
        &[1, 2, 3],
        &[(0.0, 0.0), (100.0, 0.0), (200.0, 0.0)],
    )]);
    let rail_at = graph
        .stretches
        .iter()
        .position(|s| s.family == Family::Rail)
        .unwrap();
    let osm = graph.stretches[rail_at].points.clone();
    let id = graph.stretches[rail_at].id.clone();
    graph.stretches[rail_at].points = vec![(0.0, 0.0), (50.0, by), (150.0, by), (200.0, 0.0)];
    let signal = RailNode {
        id: 44,
        point: (100.0, 0.0),
        tags: BTreeMap::from([("railway".to_string(), "signal".to_string())]),
    };
    (graph, signal, BTreeMap::from([(id, osm)]))
}

#[test]
fn a_signal_on_a_line_moved_7_m_is_found() {
    // a move away from a road reaches MAX_PUSH_M (8 m), a widened curve moves its line further: the point is still found
    let (graph, signal, osm) = signal_on_a_line_moved_by(7.0);
    let points = naves_core::railgraph::rail_points_moved(&graph, &[signal], &osm);
    assert_eq!(points.len(), 1, "{points:?}");
    assert!((points[0].point.1 - 7.0).abs() < 1e-6, "{points:?}");
}

#[test]
fn a_signal_on_a_line_moved_beyond_the_reach_is_told() {
    // a point whose moved line lies further than any move from its line of OpenStreetMap is not put on it: it is told, not lost
    // silently
    let (graph, signal, osm) = signal_on_a_line_moved_by(30.0);
    let (points, lost) =
        naves_core::railgraph::rail_points_moved_with_lost(&graph, &[signal], &osm);
    assert_eq!(points, Vec::new());
    assert_eq!(lost.len(), 1, "{lost:?}");
    assert_eq!(lost[0].node, 44);
    assert_eq!(lost[0].point, (100.0, 0.0));
    assert!((lost[0].moved_m - 30.0).abs() < 1e-6, "{lost:?}");
    let (graph, signal, osm) = signal_on_a_line_moved_by(7.0);
    let (points, lost) =
        naves_core::railgraph::rail_points_moved_with_lost(&graph, &[signal], &osm);
    assert_eq!((points.len(), lost.len()), (1, 0));
}

#[test]
fn a_rail_point_on_a_part_of_a_moved_line_is_found_on_that_part() {
    // a moved stretch that was cut in two later (a bridge span): both parts keep the line of OpenStreetMap of the whole; the
    // signal lies on the second part
    let mut graph = build_graph(&[
        rail(10, &[1, 2, 3], &[(0.0, 0.0), (100.0, 0.0), (200.0, 0.0)]),
        rail(11, &[3, 4], &[(200.0, 0.0), (300.0, 0.0)]),
        rail(12, &[3, 5], &[(200.0, 0.0), (200.0, 100.0)]),
    ]);
    let whole = vec![(0.0, 0.0), (300.0, 0.0)];
    let mut osm = BTreeMap::new();
    for s in graph
        .stretches
        .iter_mut()
        .filter(|s| s.family == Family::Rail)
    {
        let (from, to) = (s.points[0].0, s.points[s.points.len() - 1].0);
        s.points = vec![(from, 2.0), (to, 2.0)];
        osm.insert(s.id.clone(), whole.clone());
    }
    let signal = RailNode {
        id: 44,
        point: (250.0, 0.0),
        tags: BTreeMap::from([("railway".to_string(), "signal".to_string())]),
    };
    let points = naves_core::railgraph::rail_points_moved(&graph, &[signal], &osm);
    assert_eq!(points.len(), 1, "{points:?}");
    assert!(
        (points[0].point.0 - 250.0).abs() < 1e-6 && (points[0].point.1 - 2.0).abs() < 1e-6,
        "{points:?}"
    );
    let part = &graph.stretches[points[0].stretch].points;
    assert!(part.iter().all(|p| p.0 > 199.0), "{part:?}");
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

// ---------------------------------------------------------------------------------------------------------------
// Task 5: the catalog-driven fit
// ---------------------------------------------------------------------------------------------------------------

mod crossing_classes {
    use super::*;
    use naves_core::heightmap::Heightmap;
    use naves_core::junctions::{Junction, JunctionKind};
    use naves_core::rail::RailCrossing;

    fn classify(graph: &RoadGraph, base: &Heightmap, nodes: &[RailNode]) -> Vec<RailCrossing> {
        naves_core::rail::classify_crossings(graph, base, nodes, &[])
    }

    fn piece(at: (f64, f64)) -> Junction {
        Junction {
            at,
            kind: JunctionKind::Piece,
            ground: 100.0,
            height: 100.0,
            rank: 1,
            patch_m: 12.0,
            stretches: std::collections::BTreeSet::new(),
            lower: std::collections::BTreeSet::new(),
            gradient: (0.0, 0.0),
            tilt_axis: None,
            tilt_cap: 0.0,
            fixed: false,
        }
    }

    fn flat() -> Heightmap {
        Heightmap {
            size: 120,
            cell_m: 10.0,
            h: vec![100.0; 120 * 120],
        }
    }

    /// A valley floor along y = 600 with sides rising 0.5 m per metre.
    fn valley_along_x() -> Heightmap {
        terrain(|_, y| 100.0 + 0.5 * (y - 600.0).abs())
    }

    /// A valley floor along x = 600.
    fn valley_along_y() -> Heightmap {
        terrain(|x, _| 100.0 + 0.5 * (x - 600.0).abs())
    }

    fn terrain(f: impl Fn(f64, f64) -> f64) -> Heightmap {
        let mut h = Vec::new();
        for row in 0..120 {
            for col in 0..120 {
                h.push(f(f64::from(col) * 10.0, f64::from(row) * 10.0) as f32);
            }
        }
        Heightmap {
            size: 120,
            cell_m: 10.0,
            h,
        }
    }

    fn node(id: i64, point: (f64, f64), railway: &str) -> RailNode {
        RailNode {
            id,
            point,
            tags: BTreeMap::from([("railway".to_string(), railway.to_string())]),
        }
    }

    fn bridge_road(way: i64, nodes: &[i64], points: &[(f64, f64)], layer: i8) -> Feature {
        let mut f = road(way, nodes, points);
        if let FeatureKind::Road {
            bridge, layer: l, ..
        } = &mut f.kind
        {
            *bridge = true;
            *l = layer;
        }
        f
    }

    /// A rail along y = 600 and a road of `family` across it at x = 600.
    fn cross(family: Family) -> RoadGraph {
        build_graph(&[
            rail(10, &[1, 3], &[(100.0, 600.0), (1100.0, 600.0)]),
            road_of(20, family, &[7, 8], &[(600.0, 100.0), (600.0, 1100.0)]),
        ])
    }

    #[test]
    fn an_untagged_close_crossing_is_level() {
        let found = classify(&cross(Family::Asf3), &flat(), &[]);
        assert_eq!(found.len(), 1, "{found:?}");
        let RailCrossing::Level { at, .. } = found[0] else {
            panic!("level: {found:?}")
        };
        assert!((at.0 - 600.0).abs() < 1e-9 && (at.1 - 600.0).abs() < 1e-9);
        // a hump of one metre is within 1.5 m
        let low = terrain(|_, y| 100.0 + 0.02 * (y - 600.0).abs());
        assert!(matches!(
            classify(&cross(Family::Asf3), &low, &[])[0],
            RailCrossing::Level { .. }
        ));
    }

    #[test]
    fn an_untagged_high_crossing_becomes_a_bridge() {
        // the road crosses a valley the rail follows: the road is on the higher ground and passes over
        let found = classify(&cross(Family::Asf3), &valley_along_x(), &[]);
        assert!(
            matches!(found[..], [RailCrossing::RoadOver { bridge: false, .. }]),
            "{found:?}"
        );
        // the rail crosses a valley the road follows: the rail is on the higher ground
        let found = classify(&cross(Family::Asf3), &valley_along_y(), &[]);
        assert!(
            matches!(found[..], [RailCrossing::RailOver { bridge: false, .. }]),
            "{found:?}"
        );
    }

    #[test]
    fn a_tagged_crossing_is_level_even_where_the_ground_differs() {
        // the shared node 5 is tagged: OpenStreetMap says it is a level crossing
        let graph = build_graph(&[
            rail(
                10,
                &[1, 5, 3],
                &[(100.0, 600.0), (600.0, 600.0), (1100.0, 600.0)],
            ),
            road(
                20,
                &[7, 5, 8],
                &[(600.0, 100.0), (600.0, 600.0), (600.0, 1100.0)],
            ),
        ]);
        let tagged = [node(5, (600.0, 600.0), "level_crossing")];
        let found = classify(&graph, &valley_along_x(), &tagged);
        assert!(
            matches!(found[..], [RailCrossing::Level { .. }]),
            "{found:?}"
        );
        // without the tag the same spot is a bridge
        let found = classify(&graph, &valley_along_x(), &[]);
        assert!(
            matches!(found[..], [RailCrossing::RoadOver { .. }]),
            "{found:?}"
        );
        // a node with another railway tag is no crossing
        let other = [node(5, (600.0, 600.0), "signal")];
        let found = classify(&graph, &valley_along_x(), &other);
        assert!(
            matches!(found[..], [RailCrossing::RoadOver { .. }]),
            "{found:?}"
        );
    }

    #[test]
    fn a_moved_road_keeps_the_tag_of_a_railway_point_of_the_rail() {
        // the road does not share the node (a road stage moved it): the tagged point 3 m along the rail counts
        let graph = cross(Family::Asf3);
        let tagged = [node(99, (603.0, 600.0), "level_crossing")];
        let found = classify(&graph, &valley_along_x(), &tagged);
        assert!(
            matches!(found[..], [RailCrossing::Level { .. }]),
            "{found:?}"
        );
        // 8 m away it is another crossing's tag
        let far = [node(99, (608.0, 600.0), "level_crossing")];
        let found = classify(&graph, &valley_along_x(), &far);
        assert!(
            matches!(found[..], [RailCrossing::RoadOver { .. }]),
            "{found:?}"
        );
    }

    #[test]
    fn a_level_crossing_tag_on_a_road_bridge_is_grade_separated() {
        let graph = build_graph(&[
            rail(
                10,
                &[1, 5, 3],
                &[(100.0, 600.0), (600.0, 600.0), (1100.0, 600.0)],
            ),
            bridge_road(
                20,
                &[7, 5, 8],
                &[(600.0, 100.0), (600.0, 600.0), (600.0, 1100.0)],
                1,
            ),
        ]);
        let tagged = [node(5, (600.0, 600.0), "level_crossing")];
        let found = classify(&graph, &flat(), &tagged);
        assert!(
            found
                .iter()
                .all(|c| !matches!(c, RailCrossing::Level { .. })),
            "{found:?}"
        );
        assert!(
            matches!(found[..], [RailCrossing::RoadOver { bridge: true, .. }]),
            "{found:?}"
        );
        // and a road bridge with no tag is the same
        let found = classify(&graph, &flat(), &[]);
        assert!(
            matches!(found[..], [RailCrossing::RoadOver { bridge: true, .. }]),
            "{found:?}"
        );
    }

    #[test]
    fn a_junction_next_to_a_crossing_is_no_bridge_and_a_piece_over_it_is_no_block() {
        // a side street joins the road 6 m beyond the crossing: three stretches meet in the graph
        let graph = build_graph(&[
            rail(10, &[1, 3], &[(100.0, 600.0), (1100.0, 600.0)]),
            road(
                20,
                &[7, 5, 8],
                &[(600.0, 100.0), (600.0, 606.0), (600.0, 1100.0)],
            ),
            road(21, &[5, 9], &[(600.0, 606.0), (700.0, 606.0)]),
        ]);
        // on flat ground: level, no junction piece placed, so a block is laid
        let found = classify(&graph, &flat(), &[]);
        assert!(
            matches!(
                found[..],
                [RailCrossing::Level {
                    junction: false,
                    ..
                }]
            ),
            "{found:?}"
        );
        // on the valley floor, where the ground would make the road a bridge, a placed piece over the crossing keeps it
        // level, tied and covered by the piece
        let with_piece = [piece((600.0, 606.0))];
        let found =
            naves_core::rail::classify_crossings(&graph, &valley_along_x(), &[], &with_piece);
        assert!(
            matches!(found[..], [RailCrossing::Level { junction: true, .. }]),
            "{found:?}"
        );
        // a piece of another road (a parallel street) does not keep this road's crossing level
        let mut parallel = piece((600.0, 606.0));
        parallel.stretches.insert("999:1-2".to_string());
        let found =
            naves_core::rail::classify_crossings(&graph, &valley_along_x(), &[], &[parallel]);
        assert!(
            matches!(found[..], [RailCrossing::RoadOver { .. }]),
            "{found:?}"
        );
        // a piece that names the road's stretch does
        let mut own = piece((600.0, 606.0));
        own.stretches.insert(
            graph
                .stretches
                .iter()
                .find(|s| s.id.starts_with("20:"))
                .unwrap()
                .id
                .clone(),
        );
        let found = naves_core::rail::classify_crossings(&graph, &valley_along_x(), &[], &[own]);
        assert!(
            matches!(found[..], [RailCrossing::Level { junction: true, .. }]),
            "{found:?}"
        );
        // a piece too far away does not
        let far = [piece((600.0, 640.0))];
        let found = naves_core::rail::classify_crossings(&graph, &valley_along_x(), &[], &far);
        assert!(
            matches!(found[..], [RailCrossing::RoadOver { .. }]),
            "{found:?}"
        );
        // a bridge there passes over whatever piece lies near
        let bridge = build_graph(&[
            rail(10, &[1, 3], &[(100.0, 600.0), (1100.0, 600.0)]),
            bridge_road(20, &[7, 8], &[(600.0, 100.0), (600.0, 1100.0)], 1),
        ]);
        let found = naves_core::rail::classify_crossings(&bridge, &flat(), &[], &with_piece);
        assert!(
            matches!(found[..], [RailCrossing::RoadOver { bridge: true, .. }]),
            "{found:?}"
        );
    }

    #[test]
    fn barriers_only_on_tertiary_and_above() {
        // the class comes from the OpenStreetMap tag: unclassified is held as tertiary but has none
        for (highway, barrier) in [
            ("motorway", true),
            ("trunk", true),
            ("primary", true),
            ("secondary", true),
            ("tertiary", true),
            ("unclassified", false),
            ("residential", false),
            ("service", false),
            ("track", false),
        ] {
            let tags = BTreeMap::from([("highway".to_string(), highway.to_string())]);
            let kind = naves_core::features::classify(&tags).unwrap();
            let graph = build_graph(&[
                rail(10, &[1, 3], &[(100.0, 600.0), (1100.0, 600.0)]),
                line(20, kind, &[7, 8], &[(600.0, 100.0), (600.0, 1100.0)]),
            ]);
            let found = classify(&graph, &flat(), &[]);
            let [RailCrossing::Level { barrier: b, .. }] = found[..] else {
                panic!("{highway}: {found:?}")
            };
            assert_eq!(b, barrier, "{highway}");
        }
    }

    #[test]
    fn a_tunnel_has_no_crossing() {
        let mut f = road(20, &[7, 8], &[(600.0, 100.0), (600.0, 1100.0)]);
        if let FeatureKind::Road { tunnel, .. } = &mut f.kind {
            *tunnel = true;
        }
        let graph = build_graph(&[rail(10, &[1, 3], &[(100.0, 600.0), (1100.0, 600.0)]), f]);
        assert_eq!(classify(&graph, &flat(), &[]).len(), 0);
    }
}

mod fit {
    use std::fmt::Write as _;

    use naves_core::catalog::Family;
    use naves_core::catalog::testing::synthetic_catalog;
    use naves_core::roadfit::{EndGoal, Pose, fit_line};

    fn at(x: f64, y: f64, heading: f64) -> Pose {
        Pose { x, y, heading }
    }

    /// A circle of `radius` metres, turning right from the origin, over `degrees`.
    fn circle(radius: f64, degrees: u32) -> Vec<(f64, f64)> {
        (0..=degrees)
            .map(|d| {
                let a = f64::from(d).to_radians();
                (radius - radius * a.cos(), radius * a.sin())
            })
            .collect()
    }

    /// One case of the golden: a name, the family, the line, the start and the pose the end has to meet.
    type Case = (&'static str, Family, Vec<(f64, f64)>, Pose, Option<Pose>);

    /// The road network of the golden: straights of several lengths, curves, an S curve, ends that meet a pose
    /// (junction ends) and free ends, on two families.
    #[expect(clippy::too_many_lines, reason = "one list of cases")]
    fn golden_text() -> String {
        let catalog = synthetic_catalog();
        let smooth = |t: f64| t * t * (3.0 - 2.0 * t);
        let s_curve: Vec<(f64, f64)> = (0..=150)
            .map(|y| (60.0 * smooth(f64::from(y) / 150.0), f64::from(y)))
            .collect();
        let wiggle = vec![
            (0.0, 0.0),
            (30.0, 100.0),
            (80.0, 160.0),
            (150.0, 180.0),
            (230.0, 150.0),
            (260.0, 60.0),
        ];
        let cases: Vec<Case> = vec![
            (
                "straight 100 free",
                Family::Asf3,
                vec![(0.0, 0.0), (0.0, 100.0)],
                at(0.0, 0.0, 0.0),
                None,
            ),
            (
                "straight 137.4 fixed",
                Family::Asf3,
                vec![(0.0, 0.0), (0.0, 137.4)],
                at(0.0, 0.0, 0.0),
                Some(at(0.0, 137.4, 0.0)),
            ),
            (
                "straight 8.1 fixed",
                Family::Grav,
                vec![(0.0, 0.0), (0.0, 8.1)],
                at(0.0, 0.0, 0.0),
                Some(at(0.0, 8.1, 0.0)),
            ),
            (
                "circle 100 m 90 deg free",
                Family::Asf3,
                circle(100.0, 90),
                at(0.0, 0.0, 0.0),
                None,
            ),
            (
                "circle 60 m 120 deg free",
                Family::Grav,
                circle(60.0, 120),
                at(0.0, 0.0, 0.0),
                None,
            ),
            (
                "s curve fixed",
                Family::Asf3,
                s_curve,
                at(0.0, 0.0, 0.0),
                Some(at(60.0, 150.0, 0.0)),
            ),
            (
                "wiggle free",
                Family::Asf3,
                wiggle.clone(),
                at(0.0, 0.0, 0.3),
                None,
            ),
            (
                "wiggle junction end",
                Family::Grav,
                wiggle,
                at(0.0, 0.0, 0.3),
                Some(at(260.0, 60.0, 2.9)),
            ),
        ];
        let mut out = String::new();
        for (name, family, path, start, goal) in cases {
            let goal = goal.map_or(EndGoal::Free, EndGoal::Fixed);
            let fit = fit_line(&path, start, goal, catalog.pieces(family)).unwrap();
            writeln!(
                out,
                "{name}: {} pieces, gap {:.5}, heading {:.5}, median {:.5}, max {:.5}",
                fit.pieces.len(),
                fit.gap_m,
                fit.heading_error_deg,
                fit.median_deviation_m,
                fit.max_deviation_m
            )
            .unwrap();
            for p in &fit.pieces {
                writeln!(
                    out,
                    "  {} origin {:.5} {:.5} {:.5} end {:.5} {:.5} {:.5}",
                    p.model,
                    p.origin.x,
                    p.origin.y,
                    p.origin.heading,
                    p.end.x,
                    p.end.y,
                    p.end.heading
                )
                .unwrap();
            }
        }
        out
    }

    const GOLDEN: &str = include_str!("data/road_fits.golden");

    /// The roads are fitted exactly as before the rail rules existed: the golden was made from the code before the
    /// change (`NAVES_BLESS_GOLDEN=<path>` rewrites it).
    #[test]
    fn road_fits_are_unchanged() {
        let text = golden_text();
        if let Ok(path) = std::env::var("NAVES_BLESS_GOLDEN") {
            std::fs::write(path, &text).unwrap();
            return;
        }
        assert_eq!(text, GOLDEN);
    }
}

mod rail_fit {
    use naves_core::catalog::testing::synthetic_catalog;
    use naves_core::catalog::{Family, PieceCatalog};
    use naves_core::roadfit::{
        EndGoal, FitPiece, FitRules, Pose, StretchFit, fit_line_with, rail_pieces,
    };
    use naves_core::roadplace::place_rail_stretch;

    fn at(x: f64, y: f64, heading: f64) -> Pose {
        Pose { x, y, heading }
    }

    fn fit(catalog: &PieceCatalog, family: Family, path: &[(f64, f64)], start: Pose) -> StretchFit {
        let rules = FitRules::for_family(catalog, family);
        let pieces = rail_pieces(catalog, family);
        let last = *path.last().unwrap();
        fit_line_with(path, start, EndGoal::Point(last), &pieces, &rules).unwrap()
    }

    fn is_straight(p: &FitPiece) -> bool {
        (p.end.heading - p.start.heading).abs() < 1e-9
            && (p.end.x - p.start.x).hypot(p.end.y - p.start.y) > 0.5
            && p.model.contains("rail_tracke_") | p.model.contains("rail_tracksmall_")
            && !p.model.contains("l25")
            && !p.model.contains("r25")
            && !p.model.contains("30")
            && !p.model.contains("deg")
    }

    fn length(p: &FitPiece) -> f64 {
        (p.end.x - p.start.x).hypot(p.end.y - p.start.y)
    }

    /// The straights of the catalog at the lengths the game's models have (39.687, 24.99998, 7.988, 3.988 and 1.988 m), which do not
    /// add up to round lengths.
    fn real_lengths(catalog: &PieceCatalog) -> (Vec<naves_core::catalog::RoadPiece>, FitRules) {
        let lengths = [
            (40.0, 39.686_594_41),
            (25.0, 24.999_980_93),
            (8.0, 7.988_285_485),
            (4.0, 3.988_308_854),
            (2.0, 1.988_348_022),
        ];
        let mut pieces = rail_pieces(catalog, Family::Rail);
        for p in &mut pieces {
            let chord = (p.end.z - p.start.z).abs();
            if let Some((_, real)) = lengths.iter().find(|(l, _)| (chord - l).abs() < 1e-6) {
                p.end.z = p.start.z + real * (p.end.z - p.start.z).signum();
            }
        }
        let mut rules = FitRules::for_family(catalog, Family::Rail);
        rules.straights = lengths.iter().map(|(_, r)| *r).collect();
        (pieces, rules)
    }

    #[test]
    fn a_run_in_the_middle_of_a_line_uses_the_fewest_pieces_within_the_slack() {
        let catalog = synthetic_catalog();
        let (pieces, mut rules) = real_lengths(&catalog);
        rules.slack_m = naves_core::roadfit::RAIL_SLACK_M;
        for (run, most) in [(200.0, 6), (500.0, 15), (1000.0, 27)] {
            let path = [(0.0, 0.0), (0.0, run)];
            let f = fit_line_with(
                &path,
                at(0.0, 0.0, 0.0),
                EndGoal::Point((0.0, run)),
                &pieces,
                &rules,
            )
            .unwrap();
            assert!(f.pieces.len() <= most, "{run} m: {} pieces", f.pieces.len());
            assert!(
                f.gap_m <= naves_core::roadfit::RAIL_SLACK_M + 1e-6,
                "{run} m: gap {}",
                f.gap_m
            );
        }
        // the end of a line closes exactly, as before
        rules.slack_m = 0.0;
        let f = fit_line_with(
            &[(0.0, 0.0), (0.0, 200.0)],
            at(0.0, 0.0, 0.0),
            EndGoal::Point((0.0, 200.0)),
            &pieces,
            &rules,
        )
        .unwrap();
        assert!(f.gap_m <= 0.02, "{}", f.gap_m);
    }

    #[test]
    fn the_rules_of_the_families() {
        let catalog = synthetic_catalog();
        let road = FitRules::for_family(&catalog, Family::Asf3);
        assert_eq!(road.straights, [25.0, 12.5, 6.25]);
        assert!((road.max_overlap_m - 6.25).abs() < 1e-12);
        assert!((road.end_closure_m - naves_core::roadfit::GAP_CLOSED_M).abs() < 1e-12);
        assert!((road.lateral_tolerance_m - naves_core::roadfit::GAP_TOLERATED_M).abs() < 1e-12);
        let rail = FitRules::for_family(&catalog, Family::Rail);
        assert_eq!(rail.straights, [40.0, 25.0, 8.0, 4.0, 2.0]);
        assert!((rail.max_overlap_m).abs() < 1e-12);
        assert!((rail.lateral_tolerance_m - 1.0).abs() < 1e-12);
        assert!((rail.end_closure_m - 0.02).abs() < 1e-12);
        let small = FitRules::for_family(&catalog, Family::RailSmall);
        assert_eq!(small.straights, [20.0, 10.0, 3.0]);
    }

    #[test]
    fn a_100_m_rail_straight_closes_without_overlap() {
        let catalog = synthetic_catalog();
        for length in [100.0, 140.0, 37.0, 250.0] {
            let path = [(0.0, 0.0), (0.0, length)];
            let fit = fit(&catalog, Family::Rail, &path, at(0.0, 0.0, 0.0));
            assert_ne!(fit.pieces.len(), 0);
            // end to end: no piece overlaps another and none leaves a gap
            let mut prev = at(0.0, 0.0, 0.0);
            for p in &fit.pieces {
                assert!(
                    (p.start.x - prev.x).hypot(p.start.y - prev.y) < 1e-6,
                    "{length}: {p:?}"
                );
                prev = p.end;
            }
            let sum: f64 = fit.pieces.iter().map(length_of).sum();
            assert!((sum - length).abs() <= 0.02, "{length}: {sum}");
            assert!(fit.gap_m <= 0.02, "{length}: gap {}", fit.gap_m);
            assert!(fit.pieces.iter().all(is_straight));
        }
    }

    fn length_of(p: &FitPiece) -> f64 {
        length(p)
    }

    #[test]
    fn rail_straights_stay_within_the_lattice_of_the_synthetic_set_on_any_length() {
        let catalog = synthetic_catalog();
        let mut worst: f64 = 0.0;
        // the synthetic set (2, 4, 8, 25, 40 m) adds up to whole metres, odd ones from 25 m: the nearest sum is within
        // half a metre; the game's 39.69 m piece makes the sums finer
        let mut l = 30.0;
        while l < 400.0 {
            let path = [(0.0, 0.0), (0.0, l)];
            let fit = fit(&catalog, Family::Rail, &path, at(0.0, 0.0, 0.0));
            worst = worst.max(fit.gap_m);
            l += 3.7;
        }
        assert!(worst <= 0.5 + 1e-9, "worst closure {worst}");
    }

    fn radius(p: &FitPiece) -> f64 {
        let chord = length(p);
        let turn = (p.end.heading - p.start.heading).abs();
        chord / (2.0 * (turn / 2.0).sin())
    }

    #[test]
    fn an_off_lattice_length_is_kept_with_its_miss() {
        let catalog = synthetic_catalog();
        // the synthetic straights add up to whole metres: 100.3 m cannot close within 0.02 m
        let path = [(0.0, 0.0), (0.0, 100.3)];
        let placed = place_rail_stretch(&catalog, Family::Rail, false, &path).unwrap();
        assert!(!placed.closed);
        assert!(
            placed.gap_m > 0.02 && placed.gap_m <= 0.5,
            "{}",
            placed.gap_m
        );
        assert_ne!(placed.pieces.len(), 0);
        // and a length it reaches is closed
        let closed =
            place_rail_stretch(&catalog, Family::Rail, false, &[(0.0, 0.0), (0.0, 100.0)]).unwrap();
        assert!(closed.closed);
    }

    #[test]
    fn rail_curves_use_the_catalog_radii() {
        let catalog = synthetic_catalog();
        // 90 degrees to the right at 143.2 m, the radius of the 10 degree curve (25 m long)
        let r = 143.2;
        let path: Vec<(f64, f64)> = (0..=90)
            .map(|d| {
                let a = f64::from(d).to_radians();
                (r - r * a.cos(), r * a.sin())
            })
            .collect();
        let fit = fit(&catalog, Family::Rail, &path, at(0.0, 0.0, 0.0));
        let arcs: Vec<&FitPiece> = fit.pieces.iter().filter(|p| !is_straight(p)).collect();
        assert!(arcs.len() >= 6, "{} arcs", arcs.len());
        let radii = [114.6, 143.2, 286.3];
        for arc in &arcs {
            let have = radius(arc);
            assert!(
                radii.iter().any(|want| (have - want).abs() < 1.0),
                "an arc of radius {have}: {arc:?}"
            );
        }
        // each arc is a piece of the catalog by name, never a mirrored one
        assert!(arcs.iter().all(|a| a.model.contains("tracke_")));
        assert!(fit.max_deviation_m <= 1.0, "{}", fit.max_deviation_m);
        // the end lands on the circle's end point: only the sums of the straights between the arcs can miss
        assert!(fit.gap_m <= 0.5, "{}", fit.gap_m);
    }

    #[test]
    fn a_narrow_gauge_line_gets_the_small_set() {
        let catalog = synthetic_catalog();
        let path = [(0.0, 0.0), (0.0, 60.0)];
        let placed = place_rail_stretch(&catalog, Family::RailSmall, false, &path).unwrap();
        assert_eq!(placed.set, Family::RailSmall);
        assert!(placed.pieces.iter().all(|p| p.model.contains("tracksmall")));
        let standard = place_rail_stretch(&catalog, Family::Rail, false, &path).unwrap();
        assert_eq!(standard.set, Family::Rail);
    }

    /// A circle of `radius` metres turning right from the origin over `degrees`.
    fn circle(radius: f64, degrees: u32) -> Vec<(f64, f64)> {
        (0..=degrees)
            .map(|d| {
                let a = f64::from(d).to_radians();
                (radius - radius * a.cos(), radius * a.sin())
            })
            .collect()
    }

    #[test]
    fn a_narrow_gauge_line_the_small_set_cannot_fit_falls_back_to_the_normal_set() {
        // a catalog without the small set's models: nothing of it to fit with
        let mut models = naves_core::catalog::testing::synthetic_models();
        models.retain(|path, _| !path.contains("tracksmall"));
        let catalog = PieceCatalog::from_models(&models).unwrap();
        let path = circle(143.2, 90);
        let placed = place_rail_stretch(&catalog, Family::RailSmall, false, &path).unwrap();
        assert_eq!(placed.set, Family::Rail);
    }

    #[test]
    fn a_standard_spur_uses_the_small_set_only_when_the_normal_one_fails() {
        let catalog = synthetic_catalog();
        // 80 m radius: tighter than the standard set's 114.6 m, the radius of the small set's 7 degree piece
        let tight = circle(80.0, 60);
        let plain = place_rail_stretch(&catalog, Family::Rail, false, &tight);
        assert!(
            plain.is_err(),
            "a main line has no small set to fall back to"
        );
        let spur = place_rail_stretch(&catalog, Family::Rail, true, &tight).unwrap();
        assert_eq!(spur.set, Family::RailSmall);
        // a gentle curve stays on the normal set even for a spur
        let gentle = circle(300.0, 30);
        let spur = place_rail_stretch(&catalog, Family::Rail, true, &gentle).unwrap();
        assert_eq!(spur.set, Family::Rail);
    }

    #[test]
    fn a_curve_too_tight_for_every_set_is_reported_not_fatal() {
        let catalog = synthetic_catalog();
        // a 10 m radius half circle: the tightest piece of any set is 19 m
        let path = circle(10.0, 180);
        let left_out = place_rail_stretch(&catalog, Family::RailSmall, false, &path).unwrap_err();
        assert!(left_out.reason.contains("small set"), "{}", left_out.reason);
        assert!(
            left_out.reason.contains("standard set"),
            "{}",
            left_out.reason
        );
        assert_eq!(left_out.at, (0.0, 0.0));
        // the standard line and a line without points are no panic either
        assert!(place_rail_stretch(&catalog, Family::Rail, true, &path).is_err());
        assert!(place_rail_stretch(&catalog, Family::Rail, false, &[]).is_err());
        assert!(
            place_rail_stretch(&catalog, Family::Rail, false, &[(1.0, 1.0), (1.0, 1.0)]).is_err()
        );
    }

    #[test]
    fn straights_that_are_too_short_or_not_numbers_are_ignored() {
        let catalog = synthetic_catalog();
        // a family whose catalog holds no usable straight leaves the stretch out
        let mut pieces = rail_pieces(&catalog, Family::Rail);
        pieces.retain(|p| p.kind != naves_core::catalog::PieceKind::Straight);
        let rules = FitRules::for_family(&catalog, Family::Rail);
        let result = fit_line_with(
            &[(0.0, 0.0), (0.0, 50.0)],
            at(0.0, 0.0, 0.0),
            EndGoal::Free,
            &pieces,
            &rules,
        );
        assert!(result.is_err());
        // a straight of 0.2 m, one that is not a number and the real ones: only the real ones are used
        let mut all = rail_pieces(&catalog, Family::Rail);
        let mut tiny = all
            .iter()
            .find(|p| p.kind == naves_core::catalog::PieceKind::Straight)
            .unwrap()
            .clone();
        tiny.model = "tiny".to_string();
        tiny.end.z = tiny.start.z + 0.2;
        let mut broken = tiny.clone();
        broken.model = "broken".to_string();
        broken.end.z = f64::NAN;
        all.push(tiny);
        all.push(broken);
        let fit = fit_line_with(
            &[(0.0, 0.0), (0.0, 50.0)],
            at(0.0, 0.0, 0.0),
            EndGoal::Point((0.0, 50.0)),
            &all,
            &rules,
        )
        .unwrap();
        assert!(
            fit.pieces
                .iter()
                .all(|p| p.model != "tiny" && p.model != "broken")
        );
    }

    #[test]
    fn the_same_rail_line_gives_the_same_pieces() {
        let catalog = synthetic_catalog();
        let path = circle(200.0, 60);
        let a = place_rail_stretch(&catalog, Family::Rail, false, &path);
        let b = place_rail_stretch(&catalog, Family::Rail, false, &path);
        assert_eq!(a, b);
    }

    #[test]
    fn the_rail_rounds_fit_each_line_once() {
        use naves_core::features::{Feature, FeatureKind, Source};
        use naves_core::railwiden::place_widened_rails;
        use naves_core::roadnet::build_graph;
        use std::collections::BTreeSet;

        let catalog = synthetic_catalog();
        let path = circle(150.0, 60);
        let nodes: Vec<i64> = (0..path.len())
            .map(|i| i64::try_from(i + 1).unwrap())
            .collect();
        let feature = Feature {
            id: "osm/way/10/0".to_string(),
            way_id: 10,
            source: Source::Osm,
            kind: FeatureKind::Rail {
                set: Family::Rail,
                trackbed_only: false,
                bridge: false,
                tunnel: false,
                service: None,
                layer: 0,
                tracks: 1,
            },
            points: path,
            nodes,
        };
        let stretches = build_graph(&[feature]).stretches;
        let strict = BTreeSet::new();
        let first = place_widened_rails(
            &catalog,
            &stretches,
            &|_| false,
            &|_| false,
            &|_| false,
            &strict,
            &[],
        );
        let (asked_1, made_1, _) = catalog.fits().counts();
        assert!(made_1 > 0);
        let second = place_widened_rails(
            &catalog,
            &stretches,
            &|_| false,
            &|_| false,
            &|_| false,
            &strict,
            &[],
        );
        let (asked_2, made_2, _) = catalog.fits().counts();
        assert_eq!(first, second);
        assert_eq!(asked_2, asked_1 * 2);
        assert_eq!(made_2, made_1);
    }
}

mod lines {
    use naves_core::catalog::Family;
    use naves_core::catalog::testing::synthetic_catalog;
    use naves_core::features::{Feature, FeatureKind, Source};
    use naves_core::roadnet::{Stretch, build_graph};
    use naves_core::roadplace::{RailLine, place_rail_lines};

    /// A way along `points`, whose two ends are the nodes `ends` and whose inner points have nodes of their own.
    fn way(id: i64, bridge: bool, ends: &[i64; 2], points: &[(f64, f64)]) -> Feature {
        let last = points.len() - 1;
        let [first, finish] = *ends;
        let nodes: Vec<i64> = (0..=last)
            .map(|i| match i {
                0 => first,
                n if n == last => finish,
                n => 1000 * id + i64::try_from(n).unwrap(),
            })
            .collect();
        Feature {
            id: format!("osm/way/{id}/0"),
            way_id: id,
            source: Source::Osm,
            kind: FeatureKind::Rail {
                set: Family::Rail,
                trackbed_only: false,
                bridge,
                tunnel: false,
                service: None,
                layer: 0,
                tracks: 1,
            },
            points: points.to_vec(),
            nodes,
        }
    }

    /// A line that turns gently to the right, in three ways: the middle one is a bridge.
    fn bent(nodes: [i64; 4]) -> Vec<Feature> {
        let r = 400.0_f64;
        let at = |m: f64| {
            let a = m / r;
            (r - r * a.cos(), r * a.sin())
        };
        let seg = |from: f64, to: f64| -> Vec<(f64, f64)> {
            (0..=10)
                .map(|i| at(from + (to - from) * f64::from(i) / 10.0))
                .collect()
        };
        vec![
            way(10, false, &[nodes[0], nodes[1]], &seg(0.0, 187.0)),
            way(11, true, &[nodes[1], nodes[2]], &seg(187.0, 301.0)),
            way(12, false, &[nodes[2], nodes[3]], &seg(301.0, 523.0)),
        ]
    }

    fn lines_of(stretches: &[Stretch]) -> Vec<RailLine> {
        let catalog = synthetic_catalog();
        place_rail_lines(&catalog, stretches, &|_| false, &|_| false)
    }

    /// The distance of `p` from the polyline `line`, in metres.
    fn distance(line: &[(f64, f64)], p: (f64, f64)) -> f64 {
        line.windows(2)
            .map(|w| {
                let (a, b) = (w[0], w[1]);
                let (dx, dy) = (b.0 - a.0, b.1 - a.1);
                let t =
                    (((p.0 - a.0) * dx + (p.1 - a.1) * dy) / (dx * dx + dy * dy)).clamp(0.0, 1.0);
                (a.0 + t * dx - p.0).hypot(a.1 + t * dy - p.1)
            })
            .fold(f64::INFINITY, f64::min)
    }

    fn assert_joined(lines: &[RailLine]) {
        assert_eq!(lines.len(), 3, "{lines:?}");
        for pair in lines.windows(2) {
            let [first, second] = pair else {
                unreachable!()
            };
            let a = first.outcome.as_ref().unwrap();
            let b = second.outcome.as_ref().unwrap();
            let end = a.pieces.last().unwrap().end;
            let start = b.pieces.first().unwrap().start;
            assert!(
                (end.x - start.x).hypot(end.y - start.y) < 1e-9,
                "gap between {} and {}",
                first.stretch,
                second.stretch
            );
            assert!((end.heading - start.heading).abs() < 1e-9, "kink");
        }
    }

    #[test]
    fn a_line_split_by_a_bridge_joins_pose_to_pose() {
        let graph = build_graph(&bent([1, 2, 3, 4]));
        assert_eq!(graph.stretches.len(), 3, "{graph:?}");
        assert_joined(&lines_of(&graph.stretches));
    }

    /// A line that runs 300 m north, crosses a short bridge of 4 m, and runs on for `after_m` metres on a line that lies 0.5 m to
    /// the side of the bridge's end and turns 3.5 degrees away from it, in three ways (10, 11 bridge, 12). The bridge models are
    /// longer than the line they stand on: the track after them starts at the pose the bridge ends in, 10 m along its line.
    fn short_bridge(after_m: f64) -> Vec<Feature> {
        let straight = |from: f64, to: f64| -> Vec<(f64, f64)> {
            (0..=10)
                .map(|i| (0.0, from + (to - from) * f64::from(i) / 10.0))
                .collect()
        };
        let turn = 3.5_f64.to_radians();
        let after: Vec<(f64, f64)> = (0..=10)
            .map(|i| {
                let m = after_m * f64::from(i) / 10.0;
                (0.5 + turn.sin() * m, 304.0 + turn.cos() * m)
            })
            .collect();
        vec![
            way(10, false, &[1, 2], &straight(0.0, 300.0)),
            way(11, true, &[2, 3], &straight(300.0, 304.0)),
            way(12, false, &[3, 4], &after),
        ]
    }

    #[test]
    fn the_track_after_a_bridge_that_overshoots_its_line_continues_from_the_bridges_end() {
        // the bridge models are longer than the 4 m of line: the bridge ends some metres into the next stretch, which starts at
        // that pose (R9), 0.5 m off its line and 3.5 degrees from its heading. The offset along the line is no deviation (the
        // stretch is fitted from the pose's foot on the line) and the offset across it is not held against the stretch: it may
        // stray from the line by the tolerance and by what the pose lies off it at the pose, falling to the tolerance along the
        // stretch (R34), so there is no broken join (without the allowance, 60 m of line after the bridge is one)
        let graph = build_graph(&short_bridge(60.0));
        let lines = lines_of(&graph.stretches);
        let bridge = lines[1].outcome.as_ref().unwrap();
        let line_end = build_graph(&short_bridge(60.0)).stretches[1]
            .points
            .last()
            .copied()
            .unwrap();
        let over = (bridge.end.x - line_end.0).hypot(bridge.end.y - line_end.1);
        assert!(over > 2.0, "the bridge overshoots by {over} m only");
        assert!(lines.iter().all(|l| l.outcome.is_ok()), "{lines:?}");
        assert!(lines.iter().all(|l| l.broken_join.is_none()), "{lines:?}");
        let start = lines[2]
            .outcome
            .as_ref()
            .unwrap()
            .pieces
            .first()
            .unwrap()
            .start;
        assert!((start.y - bridge.end.y).abs() < 1e-9 && (start.x - bridge.end.x).abs() < 1e-9);
    }

    #[test]
    fn a_stretch_after_an_off_line_pose_keeps_the_rules_tolerance_beyond_the_lead() {
        // the bridge ends about 1.1 m off the line after it, which turns 2 degrees again 350 m on: the pose's offset is allowed
        // at the pose only and decays to the rules' 1 m by the end of the lead (R34), so beyond the lead the track keeps 1 m to
        // its line or the stretch is told; it never strays more over the whole stretch
        let straight = |from: f64, to: f64| -> Vec<(f64, f64)> {
            (0..=10)
                .map(|i| (0.0, from + (to - from) * f64::from(i) / 10.0))
                .collect()
        };
        let turn = 3.5_f64.to_radians();
        let mut after: Vec<(f64, f64)> = (0..=20)
            .map(|i| {
                let m = 350.0 * f64::from(i) / 20.0;
                (0.5 + turn.sin() * m, 304.0 + turn.cos() * m)
            })
            .collect();
        let corner = *after.last().unwrap();
        let turned = turn + 2.0_f64.to_radians();
        after.extend((1..=10).map(|i| {
            let m = 15.0 * f64::from(i);
            (corner.0 + turned.sin() * m, corner.1 + turned.cos() * m)
        }));
        let features = vec![
            way(10, false, &[1, 2], &straight(0.0, 300.0)),
            way(11, true, &[2, 3], &straight(300.0, 304.0)),
            way(12, false, &[3, 4], &after),
        ];
        let graph = build_graph(&features);
        let lines = lines_of(&graph.stretches);
        let line = &graph.stretches[2].points;
        let Ok(placed) = &lines[2].outcome else {
            return;
        };
        for piece in &placed.pieces {
            for q in [piece.start, piece.end] {
                if naves_core::rail::along_line(line, (q.x, q.y)) > 255.0 {
                    let d = distance(line, (q.x, q.y));
                    assert!(
                        d <= 1.0 + 1e-6,
                        "{d} m off the line at ({}, {}) beyond the lead",
                        q.x,
                        q.y
                    );
                }
            }
        }
    }

    #[test]
    fn a_stretch_that_restarts_after_a_bridge_lays_no_track_under_the_bridge() {
        // a bridge line of 9.4 m whose models overshoot it by 5 m, and a line after it 0.5 m aside that leaves 10 degrees off the
        // bridge's heading: the track cannot continue the bridge's end and starts again, at the foot of the bridge's end on its
        // line with the line's heading, never at the line's first point under the deck
        let straight = |from: f64, to: f64| -> Vec<(f64, f64)> {
            (0..=10)
                .map(|i| (0.0, from + (to - from) * f64::from(i) / 10.0))
                .collect()
        };
        let turn = 10.0_f64.to_radians();
        let after: Vec<(f64, f64)> = (0..=10)
            .map(|i| {
                let m = 12.0 * f64::from(i);
                (0.5 + turn.sin() * m, 309.4 + turn.cos() * m)
            })
            .collect();
        let features = vec![
            way(10, false, &[1, 2], &straight(0.0, 300.0)),
            way(11, true, &[2, 3], &straight(300.0, 309.4)),
            way(12, false, &[3, 4], &after),
        ];
        let lines = lines_of(&build_graph(&features).stretches);
        let bridge = lines[1].outcome.as_ref().unwrap();
        assert!(bridge.end.y > 313.0, "the bridge ends at {:?}", bridge.end);
        let (at, gap) = lines[2].broken_join.expect("the join is broken");
        // the gap is the bridge end's distance across the line, nothing along it
        let across = distance(&after, (bridge.end.x, bridge.end.y));
        assert!(
            (gap - across).abs() < 0.05,
            "the track starts again {gap} m from the bridge's end at {at:?}, which lies {across} m off the line"
        );
        let placed = lines[2].outcome.as_ref().unwrap();
        // no piece lies on the line behind the foot of the bridge's end (5 m of the line lie under the bridge's models)
        let foot = naves_core::rail::along_line(&after, (bridge.end.x, bridge.end.y));
        assert!(foot > 4.0, "{foot}");
        for piece in &placed.pieces {
            for q in [piece.start, piece.end] {
                let along = naves_core::rail::along_line(&after, (q.x, q.y));
                assert!(
                    along >= foot - 1e-6,
                    "a piece at ({}, {}), {along} m along the line, under the bridge that ends {foot} m along it",
                    q.x,
                    q.y
                );
            }
        }
    }

    #[test]
    fn a_bridge_that_overshoots_the_whole_next_stretch_is_told_and_does_not_panic() {
        let graph = build_graph(&short_bridge(1.5));
        let lines = lines_of(&graph.stretches);
        assert_eq!(lines.len(), 3);
        // the stretch behind the bridge is either placed from the bridge's end or told (a broken join or left out), never silent
        let last = &lines[2];
        assert!(
            last.outcome.is_err()
                || last.broken_join.is_some()
                || last.outcome.as_ref().is_ok_and(|p| p.gap_m < 1.0),
            "{last:?}"
        );
    }

    #[test]
    fn stretches_whose_nodes_run_against_the_line_are_reversed_and_still_join() {
        // the middle way's lower node id is at its far end, so that stretch's own direction runs against the line
        let graph = build_graph(&bent([1, 3, 2, 4]));
        let lines = lines_of(&graph.stretches);
        assert_joined(&lines);
        assert!(lines.iter().any(|l| l.reversed), "{lines:?}");
    }

    #[test]
    fn a_switch_node_ends_a_line_and_a_left_out_stretch_breaks_it() {
        // a branch leaves at node 2: three stretches meet there, so nothing is chained across it
        let mut features = bent([1, 2, 3, 4]);
        features.push(way(13, false, &[2, 9], &[(42.9, 180.3), (80.0, 260.0)]));
        let graph = build_graph(&features);
        let catalog = synthetic_catalog();
        let lines = place_rail_lines(&catalog, &graph.stretches, &|_| false, &|_| false);
        // the three stretches at the switch (10, 11 and 13) start on their own, at their own first point; 12 continues 11
        for line in &lines {
            let stretch = graph
                .stretches
                .iter()
                .find(|s| s.id == line.stretch)
                .unwrap();
            if stretch.id.starts_with("12:") {
                continue;
            }
            assert!(!line.reversed, "{}", line.stretch);
            let first = line.outcome.as_ref().unwrap().pieces.first().unwrap().start;
            let own = stretch.points.first().unwrap();
            assert!(
                (first.x - own.0).hypot(first.y - own.1) < 1e-6,
                "{}",
                line.stretch
            );
        }
        // a skipped stretch (a tunnel) is not placed and nothing is joined across it
        let graph = build_graph(&bent([1, 2, 3, 4]));
        let middle = graph
            .stretches
            .iter()
            .find(|s| s.bridge)
            .unwrap()
            .id
            .clone();
        let lines = place_rail_lines(&catalog, &graph.stretches, &|_| false, &|s| s.id == middle);
        assert_eq!(lines.len(), 2);
        assert!(lines.iter().all(|l| l.stretch != middle));
        for line in &lines {
            let stretch = graph
                .stretches
                .iter()
                .find(|s| s.id == line.stretch)
                .unwrap();
            let first = line.outcome.as_ref().unwrap().pieces.first().unwrap().start;
            let own = stretch.points.first().unwrap();
            assert!(
                (first.x - own.0).hypot(first.y - own.1) < 1e-6,
                "{}",
                line.stretch
            );
        }
    }

    #[test]
    fn only_the_last_stretch_of_a_line_ends_it() {
        let graph = build_graph(&bent([1, 2, 3, 4]));
        let lines = lines_of(&graph.stretches);
        let flags: Vec<bool> = lines.iter().map(|l| l.ends_line).collect();
        assert_eq!(flags, [false, false, true]);
    }

    #[test]
    fn a_stretch_that_cannot_continue_the_track_starts_again_and_the_broken_join_is_told() {
        // a corner of 90 degrees at node 2, which no piece turns: the second stretch cannot follow from the end of the
        // first, but it fits from its own first point
        let features = vec![
            way(10, false, &[1, 2], &[(0.0, 0.0), (0.0, 100.0)]),
            way(11, true, &[2, 3], &[(0.0, 100.0), (100.0, 100.0)]),
        ];
        let graph = build_graph(&features);
        let lines = lines_of(&graph.stretches);
        assert_eq!(lines.len(), 2, "{lines:?}");
        assert!(lines.iter().all(|l| l.outcome.is_ok()), "{lines:?}");
        let second = lines.last().unwrap();
        let (at, gap) = second.broken_join.expect("a broken join");
        assert!((at.0 - 0.0).abs() < 1e-9 && (at.1 - 100.0).abs() < 1e-9);
        assert!(gap < 1.0, "{gap}");
        assert!(lines.first().unwrap().broken_join.is_none());
    }

    /// The two ways of the 90 degree corner, placed; the second stretch starts again from its own first point.
    fn corner_lines() -> Vec<RailLine> {
        let features = vec![
            way(10, false, &[1, 2], &[(0.0, 0.0), (0.0, 100.0)]),
            way(11, true, &[2, 3], &[(0.0, 100.0), (100.0, 100.0)]),
        ];
        lines_of(&build_graph(&features).stretches)
    }

    /// `lines` with the heading of the first piece of the second stretch turned `degrees` more: a broken join that turns
    /// by that much (a corner of 90 degrees is a corner of the data, see the next test).
    fn bent_by(mut lines: Vec<RailLine>, degrees: f64) -> Vec<RailLine> {
        let first = lines[1]
            .outcome
            .as_mut()
            .unwrap()
            .pieces
            .first_mut()
            .unwrap();
        let before = first.start.heading;
        first.start.heading = before + (degrees - 90.0).to_radians();
        lines
    }

    #[test]
    fn a_broken_join_is_a_kink_by_its_heading_and_a_gap_only_above_the_closure() {
        use naves_core::validate::{Rule, rail_join_violations};
        // a broken join that turns 8 degrees
        let lines = bent_by(corner_lines(), 8.0);
        let found = rail_join_violations(&lines, &|_| 0.02);
        let kinks: Vec<_> = found.iter().filter(|v| v.rule == Rule::RailKink).collect();
        assert_eq!(kinks.len(), 1, "{found:?}");
        assert!((kinks[0].at.0 - 0.0).abs() < 1e-6 && (kinks[0].at.1 - 100.0).abs() < 1e-6);
        // the message says the heading change and names the stretch
        assert!(kinks[0].message.contains("8.0"), "{}", kinks[0].message);
        assert!(kinks[0].message.contains("11:"), "{}", kinks[0].message);
        // the distance of the join is below the closure here: no rail_gap
        let (_, gap) = lines[1].broken_join.unwrap();
        assert!(gap <= 0.02, "{gap}");
        assert!(found.iter().all(|v| v.rule != Rule::RailGap), "{found:?}");
        // a closure tighter than the distance makes a gap too, with the distance in the words
        let tight = rail_join_violations(&lines, &|_| -1.0);
        assert!(
            tight
                .iter()
                .any(|v| v.rule == Rule::RailGap && v.message.contains("11:"))
        );
    }

    #[test]
    fn a_corner_of_the_data_that_no_piece_turns_is_one_finding_not_a_gap_and_a_kink() {
        use naves_core::validate::{Rule, rail_join_violations};
        // 90 degrees at node 2: the stretch after it cannot continue, however it is led in
        let lines = corner_lines();
        assert!(lines[1].broken_join.is_some(), "{lines:?}");
        let found = rail_join_violations(&lines, &|_| 0.02);
        assert_eq!(found.len(), 1, "{found:?}");
        assert_eq!(found[0].rule, Rule::RailGap);
        assert!((found[0].at.0 - 0.0).abs() < 1e-6 && (found[0].at.1 - 100.0).abs() < 1e-6);
        assert!(found[0].message.contains("11:"), "{}", found[0].message);
        assert!(
            found[0].message.contains("90 degrees"),
            "{}",
            found[0].message
        );
        assert!(!found[0].message.contains("kink"), "{}", found[0].message);
    }

    #[test]
    fn the_closure_of_a_join_is_the_one_of_the_set_the_stretch_was_placed_with() {
        use naves_core::validate::{Rule, rail_join_violations};
        let mut features = vec![
            way(10, false, &[1, 2], &[(0.0, 0.0), (0.0, 100.0)]),
            way(11, true, &[2, 3], &[(0.0, 100.0), (100.0, 100.0)]),
        ];
        for f in &mut features {
            if let FeatureKind::Rail { set, .. } = &mut f.kind {
                *set = Family::RailSmall;
            }
        }
        let lines = bent_by(lines_of(&build_graph(&features).stretches), 8.0);
        assert_eq!(lines[1].outcome.as_ref().unwrap().set, Family::RailSmall);
        // the small set's closure is asked for, not the standard one's
        let asked = std::cell::RefCell::new(Vec::new());
        let _ = rail_join_violations(&lines, &|f| {
            asked.borrow_mut().push(f);
            0.02
        });
        assert_eq!(*asked.borrow(), [Family::RailSmall]);
        // and it decides: a closure of -1 for the small set makes a gap, one of 1 for it does not
        let strict =
            rail_join_violations(&lines, &|f| if f == Family::RailSmall { -1.0 } else { 1.0 });
        assert!(strict.iter().any(|v| v.rule == Rule::RailGap));
        let lax =
            rail_join_violations(&lines, &|f| if f == Family::RailSmall { 1.0 } else { -1.0 });
        assert!(lax.iter().all(|v| v.rule != Rule::RailGap));
    }

    #[test]
    fn a_line_joined_pose_to_pose_and_a_switch_are_no_kink() {
        use naves_core::validate::rail_join_violations;
        let graph = build_graph(&bent([1, 2, 3, 4]));
        assert_eq!(
            rail_join_violations(&lines_of(&graph.stretches), &|_| 0.02).len(),
            0
        );
        // three stretches meet at node 2 (a switch without turnouts): each starts on its own, no join, no kink
        let mut features = bent([1, 2, 3, 4]);
        features.push(way(13, false, &[2, 9], &[(42.9, 180.3), (80.0, 260.0)]));
        let graph = build_graph(&features);
        assert_eq!(
            rail_join_violations(&lines_of(&graph.stretches), &|_| 0.02).len(),
            0
        );
    }

    #[test]
    fn a_miss_before_a_stretch_that_is_left_out_ends_the_line() {
        // way 10 (100.3 m, not a sum of the straights) is followed by a 10 m half circle that no piece can follow
        let circle: Vec<(f64, f64)> = (0..=30)
            .map(|i| {
                let t = std::f64::consts::PI * f64::from(i) / 30.0;
                (10.0 - 10.0 * t.cos(), 100.3 + 10.0 * t.sin())
            })
            .collect();
        let features = vec![
            way(10, false, &[1, 2], &[(0.0, 0.0), (0.0, 100.3)]),
            way(11, true, &[2, 3], &circle),
        ];
        let lines = lines_of(&build_graph(&features).stretches);
        assert_eq!(lines.len(), 2, "{lines:?}");
        assert!(lines[1].outcome.is_err(), "{:?}", lines[1]);
        let first = lines[0].outcome.as_ref().unwrap();
        assert!(!first.closed, "{first:?}");
        // the stretch before a left-out one is the last of its line, so its miss is reported
        assert!(lines[0].ends_line);
    }

    #[test]
    fn each_run_of_tunnel_stretches_is_one_omitted_finding() {
        use naves_core::validate::{Rule, rail_tunnel_violations};
        let tunnel = |id: i64, ends: [i64; 2], layer: i8, points: &[(f64, f64)]| {
            let mut f = way(id, false, &ends, points);
            if let FeatureKind::Rail {
                tunnel, layer: l, ..
            } = &mut f.kind
            {
                *tunnel = true;
                *l = layer;
            }
            f
        };
        // a line of five ways: two tunnel ways on other layers that meet (two stretches, one run), a way of track, one
        // more tunnel way (a second run)
        let features = vec![
            way(10, false, &[1, 2], &[(0.0, 0.0), (0.0, 100.0)]),
            tunnel(11, [2, 3], -1, &[(0.0, 100.0), (0.0, 200.0)]),
            tunnel(12, [3, 4], -2, &[(0.0, 200.0), (0.0, 300.0)]),
            way(13, false, &[4, 5], &[(0.0, 300.0), (0.0, 400.0)]),
            tunnel(14, [5, 6], -1, &[(0.0, 400.0), (0.0, 500.0)]),
        ];
        let graph = build_graph(&features);
        let found = rail_tunnel_violations(&graph.stretches);
        assert!(found.iter().all(|v| v.rule == Rule::RailTunnelOmitted));
        assert_eq!(found.len(), 2, "{found:?}");
        // the first run names both stretches and lies at the start of the first
        assert!(
            found[0].message.contains("11:") && found[0].message.contains("12:"),
            "{}",
            found[0].message
        );
        assert!((found[0].at.1 - 100.0).abs() < 1e-9);
        assert!(found[1].message.contains("14:"), "{}", found[1].message);
        assert_eq!(Rule::RailTunnelOmitted.id(), "rail_tunnel_omitted");
        assert!(Rule::RailTunnelOmitted.is_build_only());
    }

    #[test]
    fn a_line_is_one_chain_of_road_pieces_and_a_broken_join_starts_another() {
        use naves_core::catalog::Family;
        use naves_core::roadplace::{PlacedKind, rail_chains};
        let graph = build_graph(&bent([1, 2, 3, 4]));
        let lines = lines_of(&graph.stretches);
        let chains = rail_chains(&lines);
        assert_eq!(chains.len(), 1, "one unbroken track is one chain");
        let pieces: usize = lines
            .iter()
            .map(|l| l.outcome.as_ref().unwrap().pieces.len())
            .sum();
        assert_eq!(chains[0].len(), pieces);
        let first = &chains[0][0];
        assert_eq!(first.kind, PlacedKind::Piece);
        assert_eq!(first.family, Family::Rail);
        assert!(!first.drivable);
        assert!((first.width - naves_core::rail::RAIL_BED_SINGLE_M).abs() < 1e-12);
        // the slot is the object's: the stretch and the index in it
        assert_eq!(first.slot.stretch, lines[0].stretch);
        assert_eq!(first.slot.index, 0);
        let slots: Vec<(&str, u32)> = chains[0]
            .iter()
            .map(|p| (p.slot.stretch.as_str(), p.slot.index))
            .collect();
        let mut sorted = slots.clone();
        sorted.dedup();
        assert_eq!(sorted.len(), slots.len(), "every slot once");
        // a corner no piece turns breaks the track: two chains
        let features = vec![
            way(10, false, &[1, 2], &[(0.0, 0.0), (0.0, 100.0)]),
            way(11, true, &[2, 3], &[(0.0, 100.0), (100.0, 100.0)]),
        ];
        let corner = lines_of(&build_graph(&features).stretches);
        assert_eq!(rail_chains(&corner).len(), 2);
    }

    #[test]
    fn the_level_of_a_piece_is_the_profile_at_its_origin() {
        use naves_core::heightmap::Heightmap;
        use naves_core::junctions::Junctions;
        use naves_core::profile::solve_clearing;
        use naves_core::roadnet::RoadGraph;
        use naves_core::roadplace::{PlacedNetwork, rail_chains, rail_levels};
        // a straight of 200 m over ground that rises 20 m along it: the profile climbs at its own limit
        let size = 60_u32;
        let hm = Heightmap {
            size,
            cell_m: 10.0,
            h: (0..size * size).map(|i| (i / size) as f32 * 0.5).collect(),
        };
        let features = vec![way(10, false, &[1, 2], &[(100.0, 100.0), (100.0, 300.0)])];
        let lines = lines_of(&build_graph(&features).stretches);
        let chains = rail_chains(&lines);
        let mut net = PlacedNetwork::default();
        for chain in &chains {
            let first = net.roads.len();
            net.chains.push((first..first + chain.len()).collect());
            net.roads.extend(chain.iter().cloned());
        }
        let (profiles, _) = solve_clearing(
            &net,
            &hm,
            &Junctions::default(),
            &[],
            &RoadGraph::default(),
            &|_| None,
        )
        .unwrap();
        let flat: Vec<_> = chains.iter().flatten().cloned().collect();
        let levels = rail_levels(&flat, &profiles.strips);
        assert_eq!(levels.len(), flat.len());
        assert!(levels.iter().all(Option::is_some));
        let strip = &profiles.strips[0];
        for (k, level) in levels.iter().enumerate() {
            let level = level.unwrap();
            let (a, b) = (strip.joints[k], strip.joints[k + 1]);
            // the height is on the segment of the piece (between its two joints), at the piece's origin
            let (low, high) = (a.2.min(b.2), a.2.max(b.2));
            assert!(
                level.height >= low - 1e-9 && level.height <= high + 1e-9,
                "{level:?} {a:?} {b:?}"
            );
            // the grade is the segment's rise over its run
            assert!((level.grade - (b.2 - a.2) / (b.0 - a.0).hypot(b.1 - a.1)).abs() < 1e-9);
            assert!(level.grade.abs() <= 0.04 + 1e-6);
        }
    }
}

/// The rail limits of the joint height solve (spec 5.2 "Profile", 5.3): a line over a hill keeps its grade and the
/// change of grade between pieces, rails and roads are one solve, and `[rail] max_grade` is a project setting.
mod solve {
    use naves_core::catalog::Family;
    use naves_core::heightmap::Heightmap;
    use naves_core::junctions::Junctions;
    use naves_core::profile::{
        GradeExcessKind, LevelTie, Profiles, level_ties, solve_clearing, solve_clearing_tied,
        solve_clearing_with, split_rail_strips,
    };
    use naves_core::project::{Project, ProjectError};
    use naves_core::rail::{RAIL_CLEARANCE_M, RAIL_GRADE_CHANGE, RAIL_MAX_GRADE, RailCrossing};
    use naves_core::roadfit::Pose;
    use naves_core::roadnet::RoadGraph;
    use naves_core::roadplace::{PlacedKind, PlacedNetwork, PlacedRoad, Slot};

    /// A terrain of `size` vertices `cell` metres apart with the height `f(x, y)`.
    fn terrain(size: u32, cell: f32, f: impl Fn(f64, f64) -> f64) -> Heightmap {
        let mut h = Vec::new();
        for row in 0..size {
            for col in 0..size {
                h.push(f(
                    f64::from(col) * f64::from(cell),
                    f64::from(row) * f64::from(cell),
                ) as f32);
            }
        }
        Heightmap {
            size,
            cell_m: cell,
            h,
        }
    }

    /// A piece of the stretch `stretch` from `a` to `b`.
    fn piece(
        stretch: &str,
        index: u32,
        family: Family,
        a: (f64, f64),
        b: (f64, f64),
    ) -> PlacedRoad {
        let heading = (b.0 - a.0).atan2(b.1 - a.1);
        let pose = |p: (f64, f64)| Pose {
            x: p.0,
            y: p.1,
            heading,
        };
        PlacedRoad {
            slot: Slot {
                stretch: stretch.to_string(),
                index,
            },
            kind: PlacedKind::Piece,
            family,
            drivable: family != Family::Rail,
            model: "m".to_string(),
            origin: pose(a),
            start: pose(a),
            end: pose(b),
            width: if family == Family::Rail { 6.0 } else { 7.0 },
            scale: 1.0,
            abreast: 1,
        }
    }

    /// A line of pieces of `length` metres (the last may be shorter) along `a` to `b`.
    fn line(
        stretch: &str,
        family: Family,
        a: (f64, f64),
        b: (f64, f64),
        length: f64,
    ) -> Vec<PlacedRoad> {
        let total = (b.0 - a.0).hypot(b.1 - a.1);
        let n = (total / length - 1e-9).ceil() as u32;
        (0..n)
            .map(|i| {
                let p = |t: f64| (a.0 + t * (b.0 - a.0), a.1 + t * (b.1 - a.1));
                piece(
                    stretch,
                    i,
                    family,
                    p(f64::from(i) / f64::from(n)),
                    p(f64::from(i + 1) / f64::from(n)),
                )
            })
            .collect()
    }

    fn network(chains: Vec<Vec<PlacedRoad>>) -> PlacedNetwork {
        let mut net = PlacedNetwork::default();
        for chain in chains {
            let base = net.roads.len();
            net.chains.push((base..base + chain.len()).collect());
            net.roads.extend(chain);
        }
        net
    }

    fn solve(net: &PlacedNetwork, hm: &Heightmap) -> Profiles {
        solve_clearing(
            net,
            hm,
            &Junctions::default(),
            &[],
            &RoadGraph::default(),
            &|_| None,
        )
        .unwrap()
        .0
    }

    /// The grades of the segments of a strip.
    fn grades(strip: &naves_core::profile::RoadStrip) -> Vec<f64> {
        strip
            .joints
            .windows(2)
            .filter(|w| (w[1].0 - w[0].0).hypot(w[1].1 - w[0].1) > 1e-9)
            .map(|w| (w[1].2 - w[0].2) / (w[1].0 - w[0].0).hypot(w[1].1 - w[0].1))
            .collect()
    }

    /// A 60 m hill, 2 km line over it, at 1:1 scale: 2.2 km of terrain with 10 m cells.
    fn hill() -> Heightmap {
        terrain(221, 10.0, |x, _| {
            60.0 * (-((x - 1100.0) / 250.0).powi(2) / 2.0).exp()
        })
    }

    /// 2 km of track over the hill, 25 m pieces.
    fn over_the_hill() -> Vec<PlacedRoad> {
        line(
            "rail/1",
            Family::Rail,
            (100.0, 500.0),
            (2100.0, 500.0),
            25.0,
        )
    }

    #[test]
    fn a_rail_over_a_hill_keeps_its_grade() {
        let hm = hill();
        let net = network(vec![over_the_hill()]);
        let p = solve(&net, &hm);
        assert_eq!(p.strips.len(), 1);
        let grades = grades(&p.strips[0]);
        assert_eq!(grades.len(), 80);
        let steepest = grades.iter().fold(0.0_f64, |m, g| m.max(g.abs()));
        assert!(
            steepest <= RAIL_MAX_GRADE + 1e-6,
            "steepest grade {steepest}"
        );
        // the hill is steeper than that, so the limit is what the profile takes where the ground is steep
        assert!(
            steepest > 0.03,
            "the profile does not use the limit: {steepest}"
        );
        assert!(p.excesses.is_empty(), "{:?}", p.excesses);
    }

    #[test]
    fn grade_changes_are_gentle() {
        let hm = hill();
        let net = network(vec![over_the_hill()]);
        let p = solve(&net, &hm);
        let grades = grades(&p.strips[0]);
        let biggest = grades
            .windows(2)
            .fold(0.0_f64, |m, w| m.max((w[1] - w[0]).abs()));
        assert!(
            biggest <= RAIL_GRADE_CHANGE + 1e-6,
            "biggest change {biggest}"
        );
        assert!(
            biggest > 0.002,
            "the profile does not use the limit: {biggest}"
        );
        assert_eq!(p.excesses.len(), 0);
    }

    #[test]
    fn a_road_over_the_same_hill_is_steeper_than_a_rail_may_be() {
        let hm = hill();
        let net = network(vec![line(
            "road/1",
            Family::Asf3,
            (100.0, 500.0),
            (2100.0, 500.0),
            25.0,
        )]);
        let p = solve(&net, &hm);
        let steepest = grades(&p.strips[0])
            .iter()
            .fold(0.0_f64, |m, g| m.max(g.abs()));
        assert!(
            steepest > RAIL_MAX_GRADE,
            "the road is held to the rail limits: {steepest}"
        );
    }

    #[test]
    fn the_project_setting_is_the_limit() {
        let hm = hill();
        let mut net = network(vec![over_the_hill()]);
        net.rail_max_grade = Some(0.02);
        let p = solve(&net, &hm);
        let steepest = grades(&p.strips[0])
            .iter()
            .fold(0.0_f64, |m, g| m.max(g.abs()));
        assert!(steepest <= 0.02 + 1e-6, "steepest grade {steepest}");
        assert!(steepest > 0.015, "{steepest}");
    }

    #[test]
    fn rails_and_roads_are_one_solve_and_split_apart_after_it() {
        let hm = hill();
        let road = line(
            "road/1",
            Family::Asf3,
            (100.0, 300.0),
            (2100.0, 300.0),
            25.0,
        );
        let rail = line(
            "rail/1",
            Family::Rail,
            (100.0, 700.0),
            (2100.0, 700.0),
            25.0,
        );
        let roads = road.len();
        let net = network(vec![road, rail]);
        let joint = solve(&net, &hm);
        assert_eq!(joint.strips.len(), 2);
        let (roads_only, rails) = split_rail_strips(joint.clone(), roads);
        assert_eq!(roads_only.strips.len(), 1);
        assert_eq!(rails.len(), 1);
        // the rail strip's slots index the rails alone
        assert_eq!(rails[0].slots.first(), Some(&0));
        assert_eq!(rails[0].joints, joint.strips[1].joints);
        // the road solves as it would alone
        let alone = solve(
            &network(vec![line(
                "road/1",
                Family::Asf3,
                (100.0, 300.0),
                (2100.0, 300.0),
                25.0,
            )]),
            &hm,
        );
        for (a, b) in alone.strips[0]
            .joints
            .iter()
            .zip(&roads_only.strips[0].joints)
        {
            assert!((a.2 - b.2).abs() < 1e-3, "{a:?} {b:?}");
        }
    }

    /// The heights are free in a rail's chain, so a profile that cannot keep the limit is rare (a line has to be held
    /// at both ends by something else); the finding is therefore tested with a solver that gives a bad answer.
    #[test]
    fn a_profile_over_the_limits_is_reported_with_the_rail_kinds() {
        let hm = terrain(60, 10.0, |_, _| 0.0);
        let net = network(vec![line(
            "rail/1",
            Family::Rail,
            (100.0, 100.0),
            (300.0, 100.0),
            20.0,
        )]);
        // every other unknown 3 m higher: 3 m over 20 m is 15 % and the grade changes by 30 %
        let zigzag = |p: &naves_core::qp::Problem| {
            Ok((0..p.unknowns)
                .map(|k| if k % 2 == 0 { 0.0 } else { 3.0 })
                .collect())
        };
        let (p, _) = solve_clearing_with(
            &net,
            &hm,
            &Junctions::default(),
            &[],
            &RoadGraph::default(),
            &|_| None,
            &zigzag,
        )
        .unwrap();
        let grade = p
            .excesses
            .iter()
            .find(|e| e.kind == GradeExcessKind::RailGrade);
        let Some(grade) = grade else {
            panic!("no rail_grade finding: {:?}", p.excesses)
        };
        assert!(
            grade.grade.abs() > RAIL_MAX_GRADE && (grade.limit - RAIL_MAX_GRADE).abs() < 1e-12,
            "{grade:?}"
        );
        let change = p
            .excesses
            .iter()
            .find(|e| e.kind == GradeExcessKind::RailGradeChange);
        let Some(change) = change else {
            panic!("no rail_grade_change finding: {:?}", p.excesses)
        };
        assert!(
            (change.limit - RAIL_GRADE_CHANGE).abs() < 1e-12 && change.grade > RAIL_GRADE_CHANGE,
            "{change:?}"
        );
        // the roads' kinds are not used for rails
        assert!(p.excesses.iter().all(|e| !matches!(
            e.kind,
            GradeExcessKind::Grade | GradeExcessKind::VerticalBend | GradeExcessKind::GradeBreak
        )));
    }

    #[test]
    fn rail_chains_hold_no_junction_and_meet_only_rails() {
        // a road chain through the same place as a rail's end does not lift or hold the rail: a rail ending on a road
        // keeps its own profile (the interaction is spec 5.3, not here)
        let hm = hill();
        let road = line(
            "road/1",
            Family::Asf3,
            (1100.0, 100.0),
            (1100.0, 900.0),
            25.0,
        );
        let rail = line(
            "rail/1",
            Family::Rail,
            (100.0, 500.0),
            (1100.0, 500.0),
            25.0,
        );
        let both = solve(&network(vec![road, rail.clone()]), &hm);
        let alone = solve(&network(vec![rail]), &hm);
        for (a, b) in alone.strips[0].joints.iter().zip(&both.strips[1].joints) {
            // the two problems differ in size, so the solver stops a little apart
            assert!((a.2 - b.2).abs() < 1e-3, "{a:?} {b:?}");
        }
    }

    /// The height of the strip of the line whose first piece is of stretch `id`, at the place nearest `at`.
    fn height_at(
        profiles: &Profiles,
        net: &PlacedNetwork,
        id: &str,
        at: (f64, f64),
        bridge: bool,
    ) -> f64 {
        height_within(profiles, net, id, at, bridge, 1.0)
    }

    /// As `height_at`, for a point up to `reach` m off the strip (the branch end of a turnout is that far off its through route).
    fn height_within(
        profiles: &Profiles,
        net: &PlacedNetwork,
        id: &str,
        at: (f64, f64),
        bridge: bool,
        reach: f64,
    ) -> f64 {
        let mut best = (f64::INFINITY, 0.0);
        for strip in &profiles.strips {
            for (k, pair) in strip.joints.windows(2).enumerate() {
                let Some(piece) = strip.slots.get(k).and_then(|slot| net.roads.get(*slot)) else {
                    continue;
                };
                if piece.slot.stretch != id || (piece.kind == PlacedKind::Bridge) != bridge {
                    continue;
                }
                let (a, b) = (pair[0], pair[1]);
                let run2 = (b.0 - a.0).powi(2) + (b.1 - a.1).powi(2);
                let t = if run2 > 0.0 {
                    (((at.0 - a.0) * (b.0 - a.0) + (at.1 - a.1) * (b.1 - a.1)) / run2)
                        .clamp(0.0, 1.0)
                } else {
                    0.0
                };
                let foot = (a.0 + t * (b.0 - a.0), a.1 + t * (b.1 - a.1));
                let gap = (foot.0 - at.0).hypot(foot.1 - at.1);
                if gap < best.0 {
                    best = (gap, a.2 + t * (b.2 - a.2));
                }
            }
        }
        assert!(best.0 < reach, "no strip of {id} at {at:?}");
        best.1
    }

    fn solve_tied(
        net: &PlacedNetwork,
        hm: &Heightmap,
        graph: &RoadGraph,
        ties: &[LevelTie],
        thickness: &dyn Fn(&naves_core::roadnet::BridgeOverRoad) -> Option<f64>,
    ) -> Profiles {
        solve_clearing_tied(
            net,
            hm,
            &Junctions::default(),
            &[],
            graph,
            thickness,
            ties,
            &[],
        )
        .unwrap()
        .0
    }

    /// A road across the hill at x = 1100 and a rail along it at y = 700, which cannot follow the ground there.
    fn road_across_the_rail() -> (PlacedNetwork, RoadGraph) {
        let graph = super::build_graph(&[
            super::rail(10, &[1, 2], &[(100.0, 700.0), (2100.0, 700.0)]),
            super::road(20, &[7, 8], &[(1100.0, 100.0), (1100.0, 1300.0)]),
        ]);
        let road = line(
            "20:7-8",
            Family::Asf3,
            (1100.0, 100.0),
            (1100.0, 1300.0),
            25.0,
        );
        let rail = line(
            "10:1-2",
            Family::Rail,
            (100.0, 700.0),
            (2100.0, 700.0),
            25.0,
        );
        (network(vec![road, rail]), graph)
    }

    #[test]
    fn the_branch_of_a_turnout_is_held_at_the_height_of_the_turnout() {
        use naves_core::catalog::testing::synthetic_catalog;
        use naves_core::profile::turnout_ties;
        use naves_core::roadnet::build_graph;
        use naves_core::roadplace::{place_rail_lines, rail_chains};
        // a switch at (1000, 500): the line comes from the south, goes on north, a branch leaves to the east; the ground rises
        // steeply towards the east, so that the two lines would stand at their own heights where they meet
        let features = [
            super::rail(10, &[1, 2], &[(1000.0, 400.0), (1000.0, 500.0)]),
            super::rail(11, &[2, 3], &[(1000.0, 500.0), (1000.0, 700.0)]),
            super::rail(
                12,
                &[2, 4],
                &[(1000.0, 500.0), (1021.1, 650.0), (1042.2, 800.0)],
            ),
        ];
        let lines = place_rail_lines(
            &synthetic_catalog(),
            &build_graph(&features).stretches,
            &|_| false,
            &|_| false,
        );
        // the branch comes before its carrier in the list of chains, so the solve's own meeting rule (a chain end takes the
        // height of an earlier road it lies on) does not hold it: only the tie does
        let mut chains = rail_chains(&lines);
        chains.reverse();
        let net = network(chains);
        let ties = turnout_ties(&lines);
        // the branch starts at the end of the turnout of the stretch before the switch, and only it
        assert_eq!(ties.len(), 1, "{ties:?}");
        assert_eq!(ties[0].road, "10:1-2");
        assert_eq!(ties[0].rail, "12:2-4");
        let at = ties[0].at;
        let hm = terrain(221, 10.0, |x, _| 5.0 * x);
        let gap = |p: &Profiles| {
            (height_within(p, &net, "10:1-2", at, false, 5.0)
                - height_at(p, &net, "12:2-4", at, false))
            .abs()
        };
        let graph = RoadGraph::default();
        let loose = solve_tied(&net, &hm, &graph, &[], &|_| None);
        let held = solve_tied(&net, &hm, &graph, &ties, &|_| None);
        assert!(gap(&loose) > 0.1, "untied {}", gap(&loose));
        assert!(gap(&held) < 0.1, "held {}", gap(&held));
        for strip in &held.strips {
            for g in grades(strip) {
                assert!(g.abs() <= RAIL_MAX_GRADE + 1e-6, "rail grade {g}");
            }
        }
    }

    #[test]
    fn a_level_crossing_inside_a_junction_piece_holds_the_road_at_the_rail_heads() {
        // a junction piece covers the crossing: no block, the road's surface meets the rail heads (R58), not the rail's profile
        // (0.445 m below them: a ridge) nor a block's top
        let hm = hill();
        let (net, graph) = road_across_the_rail();
        let mut crossings = naves_core::rail::classify_crossings(&graph, &hm, &[], &[]);
        let plain = level_ties(&graph, &crossings);
        assert!((plain[0].rise - naves_core::rail::crossing_rise_m(false)).abs() < 1e-9);
        for c in &mut crossings {
            if let RailCrossing::Level { junction, .. } = c {
                *junction = true;
            }
        }
        let links = level_ties(&graph, &crossings);
        assert_eq!(links.len(), 1);
        let heads = naves_core::rail::rail_head_above_profile_m(false);
        assert!((links[0].rise - heads).abs() < 1e-9, "{links:?}");
        assert!((heads - naves_core::rail::RAIL_HEAD_ABOVE_PROFILE_M).abs() < 1e-12);
        // solved on flat ground: the road stands at the rail heads within 2 cm
        let flat = terrain(221, 10.0, |_, _| 100.0);
        let at = crossings[0].at();
        let held = solve_tied(&net, &flat, &graph, &links, &|_| None);
        let step = height_at(&held, &net, "20:7-8", at, false)
            - height_at(&held, &net, "10:1-2", at, false)
            - heads;
        assert!(step.abs() < 0.02, "road {step:.3} m off the rail heads");
    }

    #[test]
    fn a_tagged_level_crossing_puts_road_and_rail_at_one_height() {
        let hm = hill();
        let (net, graph) = road_across_the_rail();
        let crossings = naves_core::rail::classify_crossings(&graph, &hm, &[], &[]);
        assert!(
            matches!(crossings[..], [RailCrossing::Level { .. }]),
            "{crossings:?}"
        );
        let at = crossings[0].at();
        let links = level_ties(&graph, &crossings);
        assert_eq!(links.len(), 1);
        // the rail cannot climb the hill, the road follows the ground: apart without the tie
        let loose = solve_tied(&net, &hm, &graph, &[], &|_| None);
        // the road is held at the top of the crossing block, above the rail's profile
        let rise = naves_core::rail::crossing_rise_m(false);
        let gap = |p: &Profiles| {
            (height_at(p, &net, "20:7-8", at, false)
                - height_at(p, &net, "10:1-2", at, false)
                - rise)
                .abs()
        };
        assert!(gap(&loose) > 3.0, "untied {}", gap(&loose));
        // with the tie one height, the rail keeps its grade, the road its own limits
        let held = solve_tied(&net, &hm, &graph, &links, &|_| None);
        assert!(gap(&held) < 0.1, "held {}", gap(&held));
        for g in grades(&held.strips[1]) {
            assert!(g.abs() <= RAIL_MAX_GRADE + 1e-6, "rail grade {g}");
        }
        for g in grades(&held.strips[0]) {
            assert!(
                g.abs() <= naves_core::limits::grade_ceiling(Family::Asf3) + 1e-6,
                "road grade {g}"
            );
        }
    }

    #[test]
    fn a_tagged_crossing_is_tied_where_the_ground_would_make_it_a_bridge() {
        // a hill along x and a ground that rises 30 % either side of y = 700: the road across the rail climbs to both sides
        let hm = terrain(221, 10.0, |x, y| {
            60.0 * (-((x - 1100.0) / 250.0).powi(2) / 2.0).exp() + 0.3 * (y - 700.0).abs()
        });
        let graph = super::build_graph(&[
            super::rail(
                10,
                &[1, 5, 2],
                &[(100.0, 700.0), (1100.0, 700.0), (2100.0, 700.0)],
            ),
            super::road(
                20,
                &[7, 5, 8],
                &[(1100.0, 100.0), (1100.0, 700.0), (1100.0, 1300.0)],
            ),
        ]);
        let road = line(
            "20:7-8",
            Family::Asf3,
            (1100.0, 100.0),
            (1100.0, 1300.0),
            25.0,
        );
        let rail = line(
            "10:1-2",
            Family::Rail,
            (100.0, 700.0),
            (2100.0, 700.0),
            25.0,
        );
        let net = network(vec![road, rail]);
        // untagged it is a bridge of the road
        let untagged = naves_core::rail::classify_crossings(&graph, &hm, &[], &[]);
        assert!(
            matches!(untagged[..], [RailCrossing::RoadOver { .. }]),
            "{untagged:?}"
        );
        // the node says it is a level crossing
        let node = naves_core::roadnet::RailNode {
            id: 5,
            point: (1100.0, 700.0),
            tags: std::collections::BTreeMap::from([(
                "railway".to_string(),
                "level_crossing".to_string(),
            )]),
        };
        let crossings = naves_core::rail::classify_crossings(&graph, &hm, &[node], &[]);
        assert!(
            matches!(crossings[..], [RailCrossing::Level { .. }]),
            "{crossings:?}"
        );
        let links = level_ties(&graph, &crossings);
        let held = solve_tied(&net, &hm, &graph, &links, &|_| None);
        let loose = solve_tied(&net, &hm, &graph, &[], &|_| None);
        let at = crossings[0].at();
        let rise = naves_core::rail::crossing_rise_m(false);
        let gap = (height_at(&held, &net, "20:7-8", at, false)
            - height_at(&held, &net, "10:1-2", at, false)
            - rise)
            .abs();
        // the road comes to the track's height; where its own grade limit and the ground it follows (30 % either side)
        // leave a few decimetres, that is the slack the build reports, and the track does not come to meet it
        assert!(gap < 0.5, "{gap}");
        // the shortfall is real and the track did not come to meet it: the joint solve keeps no list of level ties it
        // gave up, the build tells it through its later height check (`rail_level_crossing_step`)
        assert!(gap > 0.1, "the road falls short of the track by {gap}");
        let (with, without) = (
            height_at(&held, &net, "10:1-2", at, false),
            height_at(&loose, &net, "10:1-2", at, false),
        );
        assert!(
            (with - without).abs() < 0.01,
            "the track is at {with} with the crossing and {without} without it"
        );
    }

    #[test]
    fn a_road_bridge_over_a_rail_keeps_5_5_m() {
        let hm = terrain(120, 10.0, |_, _| 100.0);
        // a road north along x = 600 over a rail east along y = 600; the 25 m bridge is its own way
        let graph = super::build_graph(&[
            super::rail(10, &[1, 2], &[(100.0, 600.0), (1100.0, 600.0)]),
            super::road(30, &[3, 4], &[(600.0, 100.0), (600.0, 587.5)]),
            bridged(31, &[4, 5], &[(600.0, 587.5), (600.0, 612.5)]),
            super::road(32, &[5, 6], &[(600.0, 612.5), (600.0, 1100.0)]),
        ]);
        let mut road = line("30:3-4", Family::Asf3, (600.0, 100.0), (600.0, 587.5), 25.0);
        let mut deck = line("31:4-5", Family::Asf3, (600.0, 587.5), (600.0, 612.5), 25.0);
        for piece in &mut deck {
            piece.kind = PlacedKind::Bridge;
        }
        road.extend(deck);
        road.extend(line(
            "32:5-6",
            Family::Asf3,
            (600.0, 612.5),
            (600.0, 1100.0),
            25.0,
        ));
        let rail = line(
            "10:1-2",
            Family::Rail,
            (100.0, 600.0),
            (1100.0, 600.0),
            25.0,
        );
        let net = network(vec![road, rail]);
        let p = solve_tied(&net, &hm, &graph, &[], &|_| Some(1.5));
        assert_eq!(p.clearances.len(), 1, "{:?}", p.clearances);
        let c = p.clearances[0];
        assert!((c.wanted - RAIL_CLEARANCE_M).abs() < 1e-9, "{c:?}");
        assert!(c.reached >= RAIL_CLEARANCE_M - 0.06, "{c:?}");
        // the deck stands 5.5 m (and its thickness) over the track
        let deck = height_at(&p, &net, "31:4-5", (600.0, 600.0), true);
        let track = height_at(&p, &net, "10:1-2", (600.0, 600.0), false);
        assert!(
            deck - 1.5 - track >= RAIL_CLEARANCE_M - 0.06,
            "{}",
            deck - 1.5 - track
        );
    }

    #[test]
    fn a_road_bridge_over_a_rail_leaves_the_track_alone() {
        // a short road: its bridge's clearance used to move the track (by 2 cm here, by metres where the road is
        // stiffer); now the deck is the only one that rises
        let hm = terrain(120, 10.0, |_, _| 100.0);
        let graph = super::build_graph(&[
            super::rail(10, &[1, 2], &[(100.0, 600.0), (1100.0, 600.0)]),
            super::road(30, &[3, 4], &[(600.0, 540.0), (600.0, 587.5)]),
            bridged(31, &[4, 5], &[(600.0, 587.5), (600.0, 612.5)]),
            super::road(32, &[5, 6], &[(600.0, 612.5), (600.0, 660.0)]),
        ]);
        let mut road = line("30:3-4", Family::Asf3, (600.0, 540.0), (600.0, 587.5), 25.0);
        let mut deck = line("31:4-5", Family::Asf3, (600.0, 587.5), (600.0, 612.5), 25.0);
        for piece in &mut deck {
            piece.kind = PlacedKind::Bridge;
        }
        road.extend(deck);
        road.extend(line(
            "32:5-6",
            Family::Asf3,
            (600.0, 612.5),
            (600.0, 660.0),
            25.0,
        ));
        let rail = line(
            "10:1-2",
            Family::Rail,
            (100.0, 600.0),
            (1100.0, 600.0),
            25.0,
        );
        let both = network(vec![road, rail.clone()]);
        let p = solve_tied(&both, &hm, &graph, &[], &|_| Some(1.5));
        let alone = network(vec![rail]);
        let without = solve_tied(&alone, &hm, &RoadGraph::default(), &[], &|_| None);
        // the track is where it is without the road (strip 1 is the rail), to 1 cm
        let (with, out) = (&p.strips[1].joints, &without.strips[0].joints);
        assert_eq!(with.len(), out.len());
        for (a, b) in with.iter().zip(out) {
            assert!((a.2 - b.2).abs() <= 0.01, "{a:?} against {b:?}");
        }
        // and the road is the one that rises: the deck stands 5.5 m and its thickness over the track, or what it
        // lacks is reported as the clearance it reached
        let c = p.clearances[0];
        let deck = height_at(&p, &both, "31:4-5", (600.0, 600.0), true);
        let track = height_at(&p, &both, "10:1-2", (600.0, 600.0), false);
        assert!(deck - 1.5 - track >= RAIL_CLEARANCE_M - 0.06 || c.reached < RAIL_CLEARANCE_M);
        assert!(deck > track + 1.5, "the deck rose over the track");
    }

    #[test]
    fn a_rail_bridge_over_a_road_that_is_no_bridge_keeps_4_5_m() {
        let hm = terrain(120, 10.0, |_, _| 100.0);
        // a rail east along y = 600 whose middle way is a bridge (an untagged crossing cut into one) over a road north
        let mut deck_way = super::rail(11, &[3, 4], &[(578.0, 600.0), (622.0, 600.0)]);
        if let naves_core::features::FeatureKind::Rail { bridge, layer, .. } = &mut deck_way.kind {
            *bridge = true;
            *layer = 1;
        }
        let graph = super::build_graph(&[
            super::rail(10, &[1, 3], &[(100.0, 600.0), (578.0, 600.0)]),
            deck_way,
            super::rail(12, &[4, 2], &[(622.0, 600.0), (1100.0, 600.0)]),
            super::road(30, &[5, 6], &[(600.0, 100.0), (600.0, 1100.0)]),
        ]);
        let mut rail = line("10:1-3", Family::Rail, (100.0, 600.0), (578.0, 600.0), 22.0);
        let mut deck = line("11:3-4", Family::Rail, (578.0, 600.0), (622.0, 600.0), 22.0);
        for piece in &mut deck {
            piece.kind = PlacedKind::Bridge;
        }
        rail.extend(deck);
        rail.extend(line(
            "12:4-2",
            Family::Rail,
            (622.0, 600.0),
            (1100.0, 600.0),
            22.0,
        ));
        let road = line(
            "30:5-6",
            Family::Asf3,
            (600.0, 100.0),
            (600.0, 1100.0),
            25.0,
        );
        let net = network(vec![road, rail]);
        let catalog = naves_core::catalog::testing::synthetic_catalog();
        let thickness = |c: &naves_core::roadnet::BridgeOverRoad| {
            naves_core::bridgekind::crossing_thickness(&catalog, c)
        };
        let p = solve_tied(&net, &hm, &graph, &[], &thickness);
        assert_eq!(p.clearances.len(), 1, "{:?}", p.clearances);
        let c = p.clearances[0];
        assert!((c.wanted - 4.5).abs() < 1e-9, "{c:?}");
        assert!(c.rail, "{c:?}");
        assert!(c.reached >= 4.5 - 0.06, "{c:?}");
    }

    /// A road way that is a bridge.
    fn bridged(way: i64, nodes: &[i64], points: &[(f64, f64)]) -> naves_core::features::Feature {
        let mut f = super::road(way, nodes, points);
        if let naves_core::features::FeatureKind::Road { bridge, layer, .. } = &mut f.kind {
            *bridge = true;
            *layer = 1;
        }
        f
    }

    #[test]
    fn railways_are_built_unless_the_project_turns_them_off() {
        let mut p = Project::new("x", 46.0, 7.0, 2048.0);
        assert!(p.rail.build);
        // a file that says only the grade, as an older one, keeps building them
        p.rail.max_grade = 0.025;
        let text = toml::to_string(&p).unwrap();
        assert!(!text.contains("build"), "{text}");
        let back: Project = toml::from_str(&text).unwrap();
        assert!(back.rail.build);
        let off = p
            .with_value("rail.build", serde_json::json!(false))
            .unwrap();
        assert!(!off.rail.build);
        let text = toml::to_string(&off).unwrap();
        assert!(text.contains("build = false"), "{text}");
        assert!(!toml::from_str::<Project>(&text).unwrap().rail.build);
        // also from a project whose section is left out of the file
        let default = Project::new("x", 46.0, 7.0, 2048.0);
        assert!(
            !default
                .with_value("rail.build", serde_json::json!(false))
                .unwrap()
                .rail
                .build
        );
    }

    #[test]
    fn max_grade_setting_round_trips_and_is_validated() {
        let mut p = Project::new("Rail", 47.5, 12.9, 12800.0);
        assert!((p.rail.max_grade - 0.04).abs() < 1e-12);
        // the default is left out of the file
        assert!(!toml::to_string(&p).unwrap().contains("[rail]"));
        p.rail.max_grade = 0.025;
        let text = toml::to_string(&p).unwrap();
        assert!(
            text.contains("[rail]") && text.contains("max_grade"),
            "{text}"
        );
        let back = Project::parse(&text).unwrap();
        assert!((back.rail.max_grade - 0.025).abs() < 1e-12);
        for bad in [0.004, 0.11, 0.0, -0.01, f64::NAN, f64::INFINITY] {
            let mut q = p.clone();
            q.rail.max_grade = bad;
            match Project::parse(&toml::to_string(&q).unwrap_or_default()) {
                Err(ProjectError::Invalid(msg)) => assert!(msg.contains("rail.max_grade"), "{msg}"),
                Err(ProjectError::Parse(_)) => {}
                other => panic!("{bad} was accepted: {other:?}"),
            }
        }
        for good in [0.005, 0.10, 0.04] {
            let mut q = p.clone();
            q.rail.max_grade = good;
            assert!(
                Project::parse(&toml::to_string(&q).unwrap()).is_ok(),
                "{good}"
            );
        }
        // the MCP/CLI way of setting it
        assert!(
            p.with_value("rail.max_grade", serde_json::json!(0.03))
                .is_ok()
        );
        assert!(
            p.with_value("rail.max_grade", serde_json::json!(0.5))
                .is_err()
        );
    }
}

/// The bed of a railway in the terrain: level across, the rail's slopes, double track, rank, large earthwork.
mod earthwork {
    use naves_core::conform::{Conformed, conform, core_reach_m};
    use naves_core::heightmap::Heightmap;
    use naves_core::profile::{RAIL_RANK, RoadStrip};
    use naves_core::rail::{
        RAIL_BED_DOUBLE_M, RAIL_BED_SINGLE_M, RAIL_CUT_SLOPE, RAIL_EARTHWORK_REPORT_M,
        RAIL_FILL_SLOPE,
    };
    use naves_core::railbed::{bed_strips, claim_at, earthwork_volumes, large_earthwork};

    /// A terrain of `size` vertices `cell` metres apart with the height `f(x, y)`.
    fn terrain(size: u32, cell: f32, f: impl Fn(f64, f64) -> f64) -> Heightmap {
        let mut h = Vec::new();
        for row in 0..size {
            for col in 0..size {
                h.push(f(
                    f64::from(col) * f64::from(cell),
                    f64::from(row) * f64::from(cell),
                ) as f32);
            }
        }
        Heightmap {
            size,
            cell_m: cell,
            h,
        }
    }

    /// A strip along x = 300 from y = 40 to y = 560 at `height`, with a joint every 20 m, one slot a segment.
    fn strip(height: f64, half_width: f64, rank: u8) -> RoadStrip {
        let joints: Vec<(f64, f64, f64)> = (0..=26)
            .map(|i| (300.0, 40.0 + 20.0 * f64::from(i), height))
            .collect();
        RoadStrip {
            slots: (0..26).collect(),
            joints,
            bridge: Vec::new(),
            junction: Vec::new(),
            side_slope: Vec::new(),
            half_width,
            rank,
        }
    }

    fn height_at(out: &Conformed, x: f64, y: f64) -> f64 {
        f64::from(out.heightmap.sample(x, y).height)
    }

    #[test]
    fn the_bed_is_level_across_and_slopes_1_5_and_2() {
        // a hillside that rises 0.5 m for every metre to the east (a cut) and falls 1 m for every metre to the west
        // (a fill: the ground falls faster than the fill slope, so the slope is the rail's and not the ground's)
        let base = terrain(100, 6.25, |x, _| {
            100.0 + if x > 300.0 { 0.5 } else { 1.0 } * (x - 300.0)
        });
        let rail = strip(100.0, RAIL_BED_SINGLE_M / 2.0, RAIL_RANK);
        let out = conform(&base, std::slice::from_ref(&rail), &[]).unwrap();
        let reach = core_reach_m(RAIL_BED_SINGLE_M / 2.0, 6.25);
        // level across the bed and its ring, whatever the ground does
        for d in [-reach + 6.25, -3.0, 0.0, 3.0, reach - 6.25] {
            let h = height_at(&out, 300.0 + d, 300.0);
            assert!((h - 100.0).abs() < 0.05, "{d} m from the line: {h}");
        }
        // the cut rises 1 m for every 1.5 m (1:1.5), the fill falls 1 m for every 2 m (1:2)
        let rise = |a: f64, b: f64| {
            (height_at(&out, 300.0 + b, 300.0) - height_at(&out, 300.0 + a, 300.0)) / (b - a)
        };
        let cut = rise(reach + 6.0, reach + 14.0);
        assert!(
            (cut - RAIL_CUT_SLOPE).abs() < 0.08,
            "cut slope {cut}, wanted {RAIL_CUT_SLOPE}"
        );
        let fill = rise(-14.0, -8.0);
        assert!(
            (fill - RAIL_FILL_SLOPE).abs() < 0.08,
            "fill slope {fill}, wanted {RAIL_FILL_SLOPE}"
        );
        // and it is a fill: the shaped ground there is above the original
        for d in [-9.0, -12.0] {
            assert!(
                height_at(&out, 300.0 + d, 300.0)
                    > f64::from(base.sample(300.0 + d, 300.0).height) + 0.2,
                "{d}"
            );
        }
    }

    #[test]
    fn a_road_is_not_given_the_rail_slopes() {
        let base = terrain(100, 6.25, |x, _| 100.0 + 0.5 * (x - 300.0));
        let across = |rank: u8| {
            let strip = strip(100.0, 3.0, rank);
            let out = conform(&base, std::slice::from_ref(&strip), &[]).unwrap();
            (height_at(&out, 313.0, 300.0) - height_at(&out, 309.0, 300.0)) / 4.0
        };
        // a road on this hillside cuts at 1:1 at least, a rail at 1:1.5
        let (road, rail) = (across(3), across(RAIL_RANK));
        assert!(road > 0.9, "road cut slope {road}");
        assert!((rail - RAIL_CUT_SLOPE).abs() < 0.1, "rail cut slope {rail}");
    }

    #[test]
    fn double_track_bed_is_10_5_m() {
        let ids: Vec<String> = (0..26)
            .map(|i| {
                if (10..16).contains(&i) {
                    "double"
                } else {
                    "single"
                }
                .to_string()
            })
            .collect();
        let bed = |id: &str| match id {
            "double" => Some(RAIL_BED_DOUBLE_M),
            _ => Some(RAIL_BED_SINGLE_M),
        };
        let whole = strip(100.0, RAIL_BED_SINGLE_M / 2.0, RAIL_RANK);
        let runs = bed_strips(std::slice::from_ref(&whole), &ids, &bed);
        let halves: Vec<f64> = runs.iter().map(|s| s.half_width).collect();
        assert_eq!(
            halves,
            [
                RAIL_BED_SINGLE_M / 2.0,
                RAIL_BED_DOUBLE_M / 2.0,
                RAIL_BED_SINGLE_M / 2.0
            ]
        );
        // the runs join: each starts where the one before ends, with the same rank
        assert_eq!(runs[0].joints.last(), runs[1].joints.first());
        assert_eq!(runs[1].joints.last(), runs[2].joints.first());
        assert!(runs.iter().all(|s| s.rank == RAIL_RANK));
        // and the terrain holds the wider bed along the double track: 5 m from the line is bed, at the same height
        let base = terrain(100, 6.25, |x, _| 100.0 + 0.5 * (x - 300.0));
        let out = conform(&base, &runs, &[]).unwrap();
        for d in [-5.0, 5.0] {
            let h = height_at(&out, 300.0 + d, 40.0 + 20.0 * 13.0);
            assert!((h - 100.0).abs() < 0.05, "{d} m from the double track: {h}");
        }
        // a stretch that is not shaped (a bridge) is left out, and splits the strip
        let none = |id: &str| (id != "double").then_some(RAIL_BED_SINGLE_M);
        let split = bed_strips(std::slice::from_ref(&whole), &ids, &none);
        assert_eq!(split.len(), 2);
    }

    #[test]
    fn a_rail_wins_the_ground_over_a_road_of_any_rank() {
        // a rail at x = 300 and the best road at x = 310 want different heights on the ground between them; the vertex
        // at x = 305 is as far from the edge of one as of the other, so only the rank decides
        let base = terrain(100, 5.0, |_, _| 100.0);
        let rail = strip(104.0, RAIL_BED_SINGLE_M / 2.0, RAIL_RANK);
        let mut road = strip(100.0, RAIL_BED_SINGLE_M / 2.0, 6);
        for j in &mut road.joints {
            j.0 = 310.0;
        }
        let out = conform(&base, &[road, rail], &[]).unwrap();
        let h = height_at(&out, 305.0, 300.0);
        assert!((h - 104.0).abs() < 0.05, "the tie goes to the rail: {h}");
        // each keeps its own centre line
        assert!((height_at(&out, 300.0, 300.0) - 104.0).abs() < 0.05);
        assert!((height_at(&out, 310.0, 300.0) - 100.0).abs() < 0.05);
    }

    #[test]
    fn the_bed_of_an_abandoned_line_ranks_below_every_road_and_claims_nothing() {
        use naves_core::railbed::{PATH_RANK, bed_strips_with_paths};
        let ids = vec!["old".to_string(); 26];
        let solved = strip(104.0, 0.0, RAIL_RANK);
        let beds = bed_strips_with_paths(
            std::slice::from_ref(&solved),
            &ids,
            &|_| Some(RAIL_BED_SINGLE_M),
            &|id| id == "old",
        );
        assert_eq!(beds.len(), 1);
        assert_eq!(beds[0].rank, PATH_RANK);
        let active =
            bed_strips_with_paths(&[solved], &ids, &|_| Some(RAIL_BED_SINGLE_M), &|_| false);
        assert_eq!(active[0].rank, RAIL_RANK);
        // a path at x = 300 (104 m) and the lowest road (Mud, rank 1) at x = 310 (100 m): the tie goes to the road
        let base = terrain(100, 5.0, |_, _| 100.0);
        let mut road = strip(100.0, RAIL_BED_SINGLE_M / 2.0, 1);
        for j in &mut road.joints {
            j.0 = 310.0;
        }
        let out = conform(&base, &[road, beds[0].clone()], &[]).unwrap();
        let h = height_at(&out, 305.0, 300.0);
        assert!((h - 100.0).abs() < 0.05, "the tie goes to the road: {h}");
        assert!(claim_at(&beds, &base, (300.0, 300.0)).is_none());
        assert!(claim_at(&active, &base, (300.0, 300.0)).is_some());
    }

    #[test]
    fn side_by_side_rail_and_road_conflict_is_claimed() {
        let base = terrain(100, 6.25, |x, _| 100.0 + 0.5 * (x - 300.0));
        let rail = strip(100.0, RAIL_BED_SINGLE_M / 2.0, RAIL_RANK);
        let rails = [rail];
        // on the bed, on the cut's slope (the ground there is far above the bed) and on the fill's slope
        for x in [300.0, 315.0, 285.0] {
            let claim = claim_at(&rails, &base, (x, 300.0)).expect("claimed");
            assert_eq!(claim.strip, 0);
            assert!((claim.height - 100.0).abs() < 1e-9);
        }
        // far from the line, the slope has met the ground long before
        assert!(claim_at(&rails, &base, (500.0, 300.0)).is_none());
        assert!(claim_at(&rails, &base, (100.0, 300.0)).is_none());
        // beside it on level ground at the bed's height only the bed and its ring are claimed
        let flat = terrain(100, 6.25, |_, _| 100.0);
        assert!(claim_at(&rails, &flat, (305.0, 300.0)).is_some());
        assert!(claim_at(&rails, &flat, (330.0, 300.0)).is_none());
    }

    #[test]
    fn a_deep_cut_is_reported_large() {
        // a ridge 15 m high across the line at y = 300, and a bump of 8 m at y = 500
        let base = terrain(100, 6.25, |_, y| {
            100.0
                + 15.0 * (-((y - 300.0) / 20.0).powi(2)).exp()
                + 8.0 * (-((y - 500.0) / 20.0).powi(2)).exp()
        });
        let rail = strip(100.0, RAIL_BED_SINGLE_M / 2.0, RAIL_RANK);
        let mut ids: Vec<String> = vec!["a:1-2".to_string(); 26];
        let large = large_earthwork(std::slice::from_ref(&rail), &ids, &base);
        assert_eq!(large.len(), 1, "{large:?}");
        assert_eq!(large[0].stretch, "a:1-2");
        assert!(!large[0].fill);
        assert!(
            large[0].depth_m > RAIL_EARTHWORK_REPORT_M && large[0].depth_m < 15.5,
            "{}",
            large[0].depth_m
        );
        assert!((large[0].at.1 - 300.0).abs() < 25.0, "{:?}", large[0].at);
        // a run is cut at the stretch's end: two stretches over one ridge make two reports
        for id in &mut ids[..13] {
            *id = "b:3-4".to_string();
        }
        let two = large_earthwork(std::slice::from_ref(&rail), &ids, &base);
        assert_eq!(two.len(), 2, "{two:?}");
        // fill is told from cut
        let hollow = terrain(100, 6.25, |_, _| 85.0);
        let fill = large_earthwork(std::slice::from_ref(&rail), &ids, &hollow);
        assert!(
            fill.iter()
                .all(|l| l.fill && (l.depth_m - 15.0).abs() < 1e-3)
        );
        // 10 m exactly is not large
        let edge = terrain(100, 6.25, |_, _| 90.0);
        assert_eq!(
            large_earthwork(std::slice::from_ref(&rail), &ids, &edge).len(),
            0
        );
    }

    #[test]
    fn the_volumes_are_the_depth_over_the_bed_for_cut_and_fill() {
        // the line is 520 m long, the bed one bed wide: 10 m over ground at 90 m is a fill of 10 * bed * 520, and 10 m below
        // ground at 110 m a cut of the same
        let rail = strip(100.0, RAIL_BED_SINGLE_M / 2.0, RAIL_RANK);
        let low = terrain(100, 6.25, |_, _| 90.0);
        let (cut, fill) = earthwork_volumes(std::slice::from_ref(&rail), &low);
        assert!(cut.abs() < 1e-9, "{cut}");
        assert!(
            (fill - 10.0 * RAIL_BED_SINGLE_M * 520.0).abs() < 1e-6,
            "{fill}"
        );
        let high = terrain(100, 6.25, |_, _| 110.0);
        let (cut, fill) = earthwork_volumes(std::slice::from_ref(&rail), &high);
        assert!(
            (cut - 10.0 * RAIL_BED_SINGLE_M * 520.0).abs() < 1e-6,
            "{cut}"
        );
        assert!(fill.abs() < 1e-9, "{fill}");
        // nothing to move on the ground itself, and no strips no volume
        let level = terrain(100, 6.25, |_, _| 100.0);
        assert_eq!(
            earthwork_volumes(std::slice::from_ref(&rail), &level),
            (0.0, 0.0)
        );
        assert_eq!(earthwork_volumes(&[], &level), (0.0, 0.0));
    }
}

/// Rail bridges: a chain of the bridge models in place of track, ends outward, pose to pose with the track.
mod bridges {
    use naves_core::bridgekind::crossing_thickness;
    use naves_core::catalog::testing::synthetic_catalog;
    use naves_core::catalog::{Family, PieceCatalog};
    use naves_core::features::{Feature, FeatureKind, Source};
    use naves_core::rail::RAIL_BRIDGE_HANG_M;
    use naves_core::roadfit::Pose;
    use naves_core::roadnet::{
        BridgeOverRoad, BridgeSpan, Rails, Stretch, build_graph, over_crossings,
        rails_with_bridge_spans, split_rails,
    };
    use naves_core::roadplace::{
        PlacedKind, RailLine, place_rail_bridge, place_rail_lines, rail_chains,
    };

    const END: &str = "rail_bridge_15_end";

    fn rail_way(id: i64, bridge: bool, nodes: [i64; 2], points: &[(f64, f64)]) -> Feature {
        Feature {
            id: format!("osm/way/{id}/0"),
            way_id: id,
            source: Source::Osm,
            kind: FeatureKind::Rail {
                set: Family::Rail,
                trackbed_only: false,
                bridge,
                tunnel: false,
                service: None,
                layer: 0,
                tracks: 1,
            },
            points: points.to_vec(),
            nodes: nodes.to_vec(),
        }
    }

    /// A straight line north along x = 0: track 0 to 100 m, a bridge of `length` m, track for 100 m more.
    fn line_with_bridge(length: f64) -> Vec<Feature> {
        let b = 100.0 + length;
        vec![
            rail_way(1, false, [1, 2], &[(0.0, 0.0), (0.0, 100.0)]),
            rail_way(2, true, [2, 3], &[(0.0, 100.0), (0.0, b)]),
            rail_way(3, false, [3, 4], &[(0.0, b), (0.0, b + 100.0)]),
        ]
    }

    fn lines_of(catalog: &PieceCatalog, features: &[Feature]) -> Vec<RailLine> {
        let graph = build_graph(features);
        place_rail_lines(catalog, &graph.stretches, &|_| false, &|_| false)
    }

    /// The model point `p` (x across, z along) of a piece with origin `at`, in the world.
    fn world(at: Pose, p: (f64, f64)) -> (f64, f64) {
        let (s, c) = at.heading.sin_cos();
        (at.x + p.0 * c + p.1 * s, at.y - p.0 * s + p.1 * c)
    }

    #[test]
    fn a_rail_bridge_chains_40_and_15_with_ends() {
        let catalog = synthetic_catalog();
        let lines = lines_of(&catalog, &line_with_bridge(120.0));
        let bridge = lines
            .iter()
            .find(|l| l.stretch.starts_with("2:"))
            .unwrap()
            .outcome
            .as_ref()
            .unwrap();
        let choice = bridge
            .bridge
            .expect("a bridge stretch is a chain of bridges");
        // 120 m: an end at each side (2 x 14.40), two 40 m models (2 x 42.09) and one 15 m model (14.45) are 127.43 m: the
        // chain covers the line and reaches 7.43 m past its end (the nearest sum below it, 113.0 m, would be short)
        assert_eq!((choice.ends, choice.long, choice.short), (2, 2, 1));
        assert!((choice.chain_m - 127.43).abs() < 0.01, "{choice:?}");
        assert!(bridge.closed, "a chain that covers its line is closed");
        let models: Vec<&str> = bridge
            .pieces
            .iter()
            .map(|p| p.model.rsplit('\\').next().unwrap())
            .collect();
        assert_eq!(
            models,
            [
                format!("{END}.p3d"),
                "rail_bridge_40.p3d".to_string(),
                "rail_bridge_40.p3d".to_string(),
                "rail_bridge_15.p3d".to_string(),
                format!("{END}.p3d")
            ]
        );
        // end to end by each model's own points: no overlap, no gap, no kink
        for pair in bridge.pieces.windows(2) {
            let (a, b) = (&pair[0], &pair[1]);
            assert!((a.end.x - b.start.x).hypot(a.end.y - b.start.y) < 1e-9);
            assert!((a.end.heading - b.start.heading).abs() < 1e-9);
        }
        // the ends lie ramp outward: the first end enters at its first point (the lower z), the last the other way round
        let (first, last) = (&bridge.pieces[0], bridge.pieces.last().unwrap());
        assert!(first.origin.heading.abs() < 1e-9, "{:?}", first.origin);
        assert!(
            (last.origin.heading.abs() - std::f64::consts::PI).abs() < 1e-9,
            "{:?}",
            last.origin
        );
        // the model's first end point (the ramp) is at the bridge's start and, on the last end, at the bridge's finish
        let p0 = (0.009, -6.921);
        let at = world(first.origin, p0);
        assert!((at.0 - first.start.x).hypot(at.1 - first.start.y) < 1e-6);
        let at = world(last.origin, p0);
        assert!((at.0 - last.end.x).hypot(at.1 - last.end.y) < 1e-6);
        // the bridge starts where the track before it ends, and the track after it starts where the bridge ends
        let track_before = lines
            .iter()
            .find(|l| l.stretch.starts_with("1:"))
            .unwrap()
            .outcome
            .as_ref()
            .unwrap();
        let after = lines
            .iter()
            .find(|l| l.stretch.starts_with("3:"))
            .unwrap()
            .outcome
            .as_ref()
            .unwrap();
        let (before_end, after_start) = (
            track_before.pieces.last().unwrap().end,
            after.pieces.first().unwrap().start,
        );
        assert!(
            (before_end.x - first.start.x).hypot(before_end.y - first.start.y) < 1e-9,
            "{before_end:?} {first:?}"
        );
        assert!((last.end.x - after_start.x).hypot(last.end.y - after_start.y) < 1e-9);
        // for the height solve the bridge's pieces are decks, the track's are pieces
        let chains = rail_chains(&lines);
        assert_eq!(chains.len(), 1, "one unbroken track");
        let kinds: Vec<PlacedKind> = chains[0]
            .iter()
            .filter(|p| p.slot.stretch.starts_with("2:"))
            .map(|p| p.kind)
            .collect();
        assert_eq!(kinds, [PlacedKind::Bridge; 5]);
        assert!(
            chains[0]
                .iter()
                .filter(|p| !p.slot.stretch.starts_with("2:"))
                .all(|p| p.kind == PlacedKind::Piece)
        );
    }

    #[test]
    fn a_bridge_shorter_than_two_ends_uses_what_fits_and_covers_the_line() {
        let catalog = synthetic_catalog();
        let place = |length: f64| {
            place_rail_bridge(&catalog, Family::Rail, &[(0.0, 0.0), (0.0, length)], None)
                .unwrap()
                .unwrap()
        };
        // 10 m: two ends (28.8 m) would reach 18.8 m past it; one end covers it with 4.4 m to spare
        let placed = place(10.0);
        let choice = placed.bridge.unwrap();
        assert_eq!((choice.ends, placed.pieces.len()), (1, 1), "{choice:?}");
        assert!(placed.closed && choice.chain_m >= 10.0);
        assert!(
            choice.describe().contains("10.00 m"),
            "{}",
            choice.describe()
        );
        // 20 m: two ends cover it, 8.8 m over
        let placed = place(20.0);
        assert_eq!(placed.bridge.unwrap().ends, 2);
        assert!(placed.closed);
        // whatever the length, the chain covers the line and reaches past it by less than one short model
        for length in [1.0, 5.0, 14.0, 29.0, 36.0, 57.0, 100.0, 333.3] {
            let choice = place(length).bridge.unwrap();
            assert!(
                choice.chain_m >= length - 0.02 && choice.chain_m <= length + 14.45 + 1e-9,
                "{length}: {choice:?}"
            );
        }
    }

    #[test]
    fn a_chain_that_covers_is_one_that_closes_by_the_rails_own_closure() {
        let catalog = synthetic_catalog();
        let place = |length: f64| {
            place_rail_bridge(&catalog, Family::Rail, &[(0.0, 0.0), (0.0, length)], None)
                .unwrap()
                .unwrap()
        };
        // a line 5 cm longer than a chain that exists: that chain closes by the 10 cm of a road, not by the 2 cm of a rail,
        // so it does not count as covering and a longer one is taken
        let chain = place(60.0).bridge.unwrap().chain_m;
        let placed = place(chain + 0.05);
        let choice = placed.bridge.unwrap();
        assert!(
            choice.chain_m >= choice.wanted_m - 0.02,
            "{choice:?} is {} m short",
            choice.wanted_m - choice.chain_m
        );
        assert!(placed.closed);
        assert_eq!(placed.set, Family::Rail);
    }

    /// A line that bends right with radius `r` for `length` m, as a polyline of 5 m steps.
    fn arc(r: f64, length: f64) -> Vec<(f64, f64)> {
        (0..=(length / 5.0) as u32)
            .map(|i| {
                let a = f64::from(i) * 5.0 / r;
                (r - r * a.cos(), r * a.sin())
            })
            .collect()
    }

    #[test]
    fn a_curved_bridge_takes_the_short_models_when_the_long_one_strays() {
        let catalog = synthetic_catalog();
        // R = 150 m: the 42 m chord strays 1.5 m from the line, the 14 m one 0.17 m
        let path = arc(150.0, 100.0);
        let placed = place_rail_bridge(&catalog, Family::Rail, &path, None)
            .unwrap()
            .unwrap();
        let choice = placed.bridge.unwrap();
        assert_eq!(choice.long, 0, "{choice:?}");
        assert!(placed.max_deviation_m <= 1.0, "{}", placed.max_deviation_m);
        // R = 2000 m: the long model follows it
        let path = arc(2000.0, 120.0);
        let placed = place_rail_bridge(&catalog, Family::Rail, &path, None)
            .unwrap()
            .unwrap();
        assert!(placed.bridge.unwrap().long > 0);
    }

    #[test]
    fn a_curve_too_tight_for_the_bridge_models_is_not_built_and_no_track_is_laid() {
        let catalog = synthetic_catalog();
        let path = arc(20.0, 60.0);
        let left_out = place_rail_bridge(&catalog, Family::Rail, &path, None)
            .unwrap()
            .unwrap_err();
        assert!(left_out.bridge);
        assert!(
            left_out
                .reason
                .contains("curve too tight for the bridge models"),
            "{}",
            left_out.reason
        );
        // as a stretch of a line: nothing is placed on it (no track over the gap), the track on both sides is
        let mut features = line_with_bridge(60.0);
        let b = &mut features[1];
        b.points = arc(20.0, 60.0)
            .into_iter()
            .map(|(x, y)| (x, 100.0 + y))
            .collect();
        // the ends keep their nodes, the points between are nodes of their own
        let n = b.points.len();
        b.nodes = std::iter::once(2)
            .chain((500..).take(n - 2))
            .chain(std::iter::once(3))
            .collect();
        let graph = build_graph(&features);
        let lines = place_rail_lines(&catalog, &graph.stretches, &|_| false, &|_| false);
        let bridge = lines.iter().find(|l| l.stretch.starts_with("2:")).unwrap();
        assert!(
            bridge.outcome.as_ref().is_err_and(|e| e.bridge),
            "{bridge:?}"
        );
        assert!(
            rail_chains(&lines)
                .iter()
                .flatten()
                .all(|p| !p.slot.stretch.starts_with("2:"))
        );
    }

    #[test]
    fn the_narrow_gauge_set_and_a_line_of_no_length_get_no_bridge() {
        let catalog = synthetic_catalog();
        let path = [(0.0, 0.0), (0.0, 100.0)];
        assert!(place_rail_bridge(&catalog, Family::RailSmall, &path, None).is_none());
        assert!(
            place_rail_bridge(&catalog, Family::Rail, &[(0.0, 0.0), (0.0, 0.0)], None).is_none()
        );
        assert!(place_rail_bridge(&catalog, Family::Rail, &[], None).is_none());
    }

    #[test]
    fn a_bridge_starts_from_the_pose_it_is_given() {
        let catalog = synthetic_catalog();
        let path = [(0.0, 0.0), (0.0, 100.0)];
        let from = Pose {
            x: 0.3,
            y: 0.0,
            heading: 0.01,
        };
        let placed = place_rail_bridge(&catalog, Family::Rail, &path, Some(from))
            .unwrap()
            .unwrap();
        let first = &placed.pieces[0];
        assert!((first.start.x - 0.3).abs() < 1e-9 && (first.start.heading - 0.01).abs() < 1e-9);
    }

    #[test]
    fn a_rail_over_a_road_has_a_deck_thickness_and_a_road_over_a_rail_is_wide_enough() {
        let catalog = synthetic_catalog();
        // a rail bridge over a road: the crossing is found and has the bridge's thickness
        let road = super::road(9, &[5, 6], &[(-50.0, 50.0), (50.0, 50.0)]);
        let bridge = rail_way(8, true, [7, 8], &[(0.0, 0.0), (0.0, 100.0)]);
        let graph = build_graph(&[road, bridge]);
        let crossings = over_crossings(&graph);
        assert_eq!(crossings.len(), 1, "{crossings:?}");
        let c = &crossings[0];
        let (upper, lower) = (&graph.stretches[c.upper], &graph.stretches[c.lower]);
        assert_eq!(upper.family, Family::Rail);
        let t = crossing_thickness(
            &catalog,
            &BridgeOverRoad {
                upper,
                lower,
                crossing: c,
            },
        );
        assert_eq!(t, Some(RAIL_BRIDGE_HANG_M));
        // and the other way: a rail below a road bridge needs the room of its bed under the deck
        let rail = rail_way(7, false, [9, 10], &[(0.0, 0.0), (0.0, 100.0)]);
        let mut deck = super::road(6, &[11, 12], &[(-50.0, 50.0), (50.0, 50.0)]);
        if let FeatureKind::Road { bridge, layer, .. } = &mut deck.kind {
            *bridge = true;
            *layer = 1;
        }
        let graph = build_graph(&[rail, deck]);
        let c = &over_crossings(&graph)[0];
        assert_eq!(graph.stretches[c.lower].family, Family::Rail);
        assert!(
            crossing_thickness(
                &catalog,
                &BridgeOverRoad {
                    upper: &graph.stretches[c.upper],
                    lower: &graph.stretches[c.lower],
                    crossing: c,
                },
            )
            .is_some()
        );
    }

    #[test]
    fn the_deck_of_a_bridge_model_comes_from_its_catalog_piece() {
        let catalog = synthetic_catalog();
        let deck = |name: &str| {
            catalog
                .rail(Family::Rail)
                .iter()
                .find(|p| p.model.ends_with(&format!("{name}.p3d")))
                .map(naves_core::rail::bridge_deck_y)
        };
        assert_eq!(deck("rail_bridge_15"), Some(Some(6.55)));
        assert_eq!(deck("rail_bridge_15_end"), Some(Some(6.55)));
        assert_eq!(deck("rail_bridge_40"), Some(Some(4.015)));
        assert_eq!(deck("rail_tracke_25"), Some(None));
    }

    #[test]
    fn a_road_bridge_over_a_rail_is_fitted_so_that_the_track_passes_its_opening() {
        use naves_core::bridgekind::{
            BridgeWater, choose, fit_bridges_with_rails, fit_bridges_with_water,
        };
        let catalog = synthetic_catalog();
        // an Asf1 bridge of 20 m on x = 400..420 along y = 500; a railway crosses under it square at 17 m
        let mut bridge =
            super::road_of(2, Family::Asf1, &[2, 3], &[(400.0, 500.0), (420.0, 500.0)]);
        if let FeatureKind::Road {
            bridge: b, layer, ..
        } = &mut bridge.kind
        {
            *b = true;
            *layer = 1;
        }
        let roads = [
            super::road_of(1, Family::Asf1, &[1, 2], &[(100.0, 500.0), (400.0, 500.0)]),
            bridge,
            super::road_of(3, Family::Asf1, &[3, 4], &[(420.0, 500.0), (720.0, 500.0)]),
        ];
        let graph = split_rails(&build_graph(&roads)).0;
        let rails = split_rails(&build_graph(&[rail_way(
            9,
            false,
            [5, 6],
            &[(417.0, 200.0), (417.0, 800.0)],
        )]))
        .1;
        let water = BridgeWater {
            lines: &[],
            in_water: &|_| false,
            upper: &[],
        };
        let flat = |_: (f64, f64)| 0.0;
        let pick = |site: &naves_core::bridgekind::BridgeSite| choose(&catalog, site);
        let (_, with) = fit_bridges_with_rails(&graph, &pick, &flat, &water, &[], &rails);
        let (_, without) = fit_bridges_with_water(&graph, &pick, &flat, &water, &[]);
        // the rail below is a line below like a road: the part is slid until the track passes its opening
        assert_eq!(with[0].below.len(), 1, "{:?}", with[0]);
        assert_eq!(with[0].below[0].lower, rails.stretches[0].id);
        assert!(with[0].below[0].missing.abs() < 1e-9, "{:?}", with[0].below);
        assert_eq!(without[0].below.len(), 0);
        assert!(
            (with[0].part_start - without[0].part_start).abs() > 0.1
                || with[0].kind != without[0].kind,
            "the rail changed nothing: {:?} {:?}",
            with[0],
            without[0]
        );
        // no rails: the same result
        let (_, none) = fit_bridges_with_rails(
            &graph,
            &pick,
            &flat,
            &water,
            &[],
            &naves_core::roadnet::Rails::default(),
        );
        assert_eq!(none, without);
    }

    #[test]
    fn a_road_bridge_ends_clear_of_the_crossing_block_of_a_level_crossing_beyond_it() {
        // R62: an Asf1 bridge of 20 m on x = 400..420 along y = 500 (over a river at x = 405); a railway crosses the road
        // beyond it square at x = 422, 2 m past the bridge's end. The bridge gives its last metres back to the road, so
        // that its deck ends the block's half width and a road joint from the track, and no model grows towards it
        use naves_core::bridgekind::{
            BRIDGE_CLEAR_OF_TRACK_M, BridgeWater, Fallback, choose, fit_bridges_with_rails,
        };
        let catalog = synthetic_catalog();
        let mut bridge =
            super::road_of(2, Family::Asf1, &[2, 3], &[(400.0, 500.0), (420.0, 500.0)]);
        if let FeatureKind::Road {
            bridge: b, layer, ..
        } = &mut bridge.kind
        {
            *b = true;
            *layer = 1;
        }
        let roads = [
            super::road_of(1, Family::Asf1, &[1, 2], &[(100.0, 500.0), (400.0, 500.0)]),
            bridge,
            super::road_of(3, Family::Asf1, &[3, 4], &[(420.0, 500.0), (720.0, 500.0)]),
        ];
        let graph = split_rails(&build_graph(&roads)).0;
        let rails = split_rails(&build_graph(&[rail_way(
            9,
            false,
            [5, 6],
            &[(422.0, 200.0), (422.0, 800.0)],
        )]))
        .1;
        let water = BridgeWater {
            lines: &[],
            in_water: &|p: (f64, f64)| (p.0 - 405.0).abs() < 3.0,
            upper: &[],
        };
        let flat = |_: (f64, f64)| 0.0;
        let pick = |site: &naves_core::bridgekind::BridgeSite| choose(&catalog, site);
        let (fitted, fits) = fit_bridges_with_rails(&graph, &pick, &flat, &water, &[], &rails);
        let deck = fitted
            .stretches
            .iter()
            .find(|s| s.bridge)
            .expect("the bridge stays a bridge");
        let east = deck.points.iter().map(|p| p.0).fold(f64::MIN, f64::max);
        assert!(
            422.0 - east >= BRIDGE_CLEAR_OF_TRACK_M - 1e-6,
            "the deck ends at x = {east}: {deck:?}"
        );
        // and the road beyond it starts where the deck ends
        assert!(fitted.stretches.iter().any(|s| !s.bridge
            && s.points.iter().any(|p| (p.0 - east).abs() < 1e-6)
            && s.points.iter().any(|p| p.0 > 700.0)));
        assert!(
            fits[0]
                .fallback
                .iter()
                .any(|f| matches!(f, Fallback::ClearOfLevelCrossing { .. })),
            "{:?}",
            fits[0]
        );
    }

    #[test]
    fn a_rail_is_cut_into_track_and_bridge_with_nodes_of_its_own() {
        let rails: Rails = split_rails(&build_graph(&[rail_way(
            1,
            false,
            [1, 2],
            &[(0.0, 0.0), (0.0, 200.0)],
        )]))
        .1;
        let spans = [BridgeSpan {
            stretch: 0,
            from_m: 80.0,
            to_m: 120.0,
        }];
        let cut = rails_with_bridge_spans(&rails, &spans);
        let ids: Vec<&str> = cut.stretches.iter().map(|s| s.id.as_str()).collect();
        assert_eq!(ids.len(), 3, "{ids:?}");
        let bridge: Vec<&Stretch> = cut.stretches.iter().filter(|s| s.bridge).collect();
        assert_eq!(bridge.len(), 1);
        assert!(bridge[0].id.contains("/bridge"));
        assert!(
            (bridge[0]
                .points
                .windows(2)
                .map(|w| (w[1].0 - w[0].0).hypot(w[1].1 - w[0].1))
                .sum::<f64>()
                - 40.0)
                .abs()
                < 1e-6
        );
        // the new nodes are far above any road's
        assert!(
            cut.stretches
                .iter()
                .flat_map(|s| [s.start, s.end])
                .filter(|n| *n > 1000)
                .all(|n| n >= naves_core::roadnet::RAIL_CUT_NODE_BASE)
        );
        // the pieces form one line again, with the bridge in the middle
        let catalog = synthetic_catalog();
        let lines = place_rail_lines(&catalog, &cut.stretches, &|_| false, &|_| false);
        assert_eq!(rail_chains(&lines).len(), 1);
        assert!(
            lines
                .iter()
                .any(|l| l.outcome.as_ref().is_ok_and(|p| p.bridge.is_some())),
            "{lines:?}"
        );
    }
}

// ---- signals, buffer stops and platforms (Task 9) ----

mod points {
    use std::collections::BTreeMap;

    use naves_core::rail::{
        LINE_BREAK_MODEL, PLATFORM_SEGMENT_MODEL, PLATFORM_SEGMENT_PITCH_M, PLATFORM_START_MODEL,
        POINT_SLOT_BASE, PointObject, RAIL_BED_DOUBLE_M, RAIL_BED_SINGLE_M, RailLine, SIGNAL_MODEL,
        point_objects, point_objects_with,
    };
    use naves_core::railgraph::{RailPointAt, RailPointKind};

    fn north_line(bed_m: f64) -> RailLine {
        RailLine {
            id: "osm/way/1:1-2".to_string(),
            points: vec![(0.0, 0.0), (0.0, 1000.0)],
            bed_m,
            reversed: false,
            small: false,
            rail: true,
            bridge: false,
        }
    }

    fn point(node: i64, kind: RailPointKind, along: f64, tags: &[(&str, &str)]) -> RailPointAt {
        RailPointAt {
            node,
            kind,
            stretch: 0,
            along_m: along,
            point: (0.0, along),
            tags: tags
                .iter()
                .map(|(k, v)| ((*k).to_string(), (*v).to_string()))
                .collect::<BTreeMap<_, _>>(),
        }
    }

    fn flat() -> impl Fn(&str, (f64, f64)) -> Option<f64> {
        |_, _| Some(100.0)
    }

    fn of_model<'a>(objects: &'a [PointObject], model: &str) -> Vec<&'a PointObject> {
        objects.iter().filter(|o| o.object.model == model).collect()
    }

    fn signal_at(tags: &[(&str, &str)]) -> PointObject {
        let p = point(7, RailPointKind::Signal, 500.0, tags);
        let out = point_objects(&[north_line(RAIL_BED_SINGLE_M)], &[p], &[], &flat());
        assert_eq!(out.len(), 1, "{out:?}");
        out.into_iter().next().unwrap()
    }

    #[test]
    fn a_signal_stands_on_its_tagged_side() {
        let right = signal_at(&[("railway:signal:position", "right")]);
        let left = signal_at(&[("railway:signal:position", "left")]);
        assert_eq!(right.object.model, SIGNAL_MODEL);
        // the line runs north, so right is east; the model stands 1.5 m beyond the half bed
        let beside = RAIL_BED_SINGLE_M / 2.0 + 1.5;
        assert!((right.object.x - beside).abs() < 1e-9, "{right:?}");
        assert!((left.object.x + beside).abs() < 1e-9, "{left:?}");
        assert!((right.object.y - 500.0).abs() < 1e-9);
        // it faces along the track
        assert!(right.object.yaw.abs() < 1e-9);
        assert!((right.height - 100.0).abs() < 1e-9);
        assert_eq!(
            right.object.id.to_string(),
            format!("rail/osm/way/1:1-2/{POINT_SLOT_BASE}")
        );
    }

    #[test]
    fn an_unknown_signal_side_goes_right() {
        for tags in [
            vec![("railway:signal:position", "bridge")],
            vec![("railway:signal:position", "overhead")],
            vec![("railway:signal:position", "")],
            vec![],
        ] {
            let s = signal_at(&tags);
            assert!(s.object.x > 3.0, "{tags:?}: {s:?}");
        }
    }

    #[test]
    fn a_buffer_stop_ends_the_track() {
        let end = RailPointAt {
            along_m: 1000.0,
            point: (0.0, 1000.0),
            ..point(9, RailPointKind::BufferStop, 1000.0, &[])
        };
        let out = point_objects(&[north_line(RAIL_BED_SINGLE_M)], &[end], &[], &flat());
        assert_eq!(out.len(), 1);
        let o = &out[0].object;
        assert_eq!(o.model, LINE_BREAK_MODEL);
        // set back by half its 7.19 m toward the track, so that its far face is at the end
        assert!(
            o.x.abs() < 1e-9 && (o.y - (1000.0 - 3.595)).abs() < 1e-9,
            "{o:?}"
        );
        // its width lies across the track: the model's z runs along the line
        assert!(o.yaw.abs() < 1e-9);
        // a node that is no end gets one all the same
        let middle = point(10, RailPointKind::BufferStop, 400.0, &[]);
        let out = point_objects(&[north_line(RAIL_BED_SINGLE_M)], &[middle], &[], &flat());
        // a node nearer the start is set back towards the track, which lies the other way
        assert!((out[0].object.y - 403.595).abs() < 1e-9, "{:?}", out[0]);
    }

    #[test]
    fn a_buffer_stop_in_a_road_is_pulled_back_along_the_track_off_it() {
        // R64: the line ends at y = 1000 in a road across it at y = 995 (half width 3.5): the stop (7.19 m along the track from
        // the end) would stand on the road; it is pulled back along the track until its rails are off the road's surface
        let road = naves_core::railclear::Neighbour {
            line: vec![(-50.0, 995.0), (50.0, 995.0)],
            half_width: 3.5,
            ends: [true, true],
        };
        let mut points = vec![RailPointAt {
            along_m: 1000.0,
            point: (0.0, 1000.0),
            ..point(9, RailPointKind::BufferStop, 1000.0, &[])
        }];
        let lines = [north_line(RAIL_BED_SINGLE_M)];
        let pulled = naves_core::rail::buffer_stops_off_roads(
            &lines,
            &mut points,
            std::slice::from_ref(&road),
        );
        assert_eq!(pulled.len(), 1, "{pulled:?}");
        let clear = 995.0 - 3.5 - naves_core::rail::RAIL_ON_ROAD_REACH_M;
        assert!(points[0].along_m <= clear, "{points:?}");
        assert!(points[0].along_m > clear - 1.0, "{points:?}");
        assert!((points[0].point.1 - points[0].along_m).abs() < 1e-9);
        assert!(
            pulled[0]
                .by_m
                .is_some_and(|by| (by - (1000.0 - points[0].along_m)).abs() < 1e-9),
            "{pulled:?}"
        );
        let out = point_objects(&lines, &points, &[], &flat());
        assert!(out[0].object.y + 3.595 <= clear + 1e-9, "{:?}", out[0]);
        // a stop clear of every road stays where it is
        let mut far = vec![point(9, RailPointKind::BufferStop, 1000.0, &[])];
        far[0].point = (0.0, 1000.0);
        let road_far = naves_core::railclear::Neighbour {
            line: vec![(-50.0, 900.0), (50.0, 900.0)],
            ..road
        };
        assert_eq!(
            naves_core::rail::buffer_stops_off_roads(&lines, &mut far, &[road_far]),
            Vec::new()
        );
        assert!((far[0].along_m - 1000.0).abs() < 1e-9);
    }

    #[test]
    fn a_buffer_stop_stands_at_the_end_of_the_last_kept_piece() {
        // R65: the line ends at y = 1000; its last two pieces of 10 m (980 to 1000) are left out on a road, so the stop stands at
        // the end of the last kept piece (y = 980), its far face there; the pieces are given in any order
        let lines = [north_line(RAIL_BED_SINGLE_M)];
        let id = lines[0].id.clone();
        let piece = |from: f64, to: f64, out: bool| ((0.0, from), (0.0, to), out);
        let mut pieces = std::collections::BTreeMap::new();
        pieces.insert(
            id.clone(),
            vec![
                piece(990.0, 1000.0, true),
                piece(960.0, 970.0, false),
                piece(970.0, 980.0, false),
                piece(980.0, 990.0, true),
            ],
        );
        let stop = || RailPointAt {
            along_m: 1000.0,
            point: (0.0, 1000.0),
            ..point(9, RailPointKind::BufferStop, 1000.0, &[])
        };
        let mut points = vec![stop()];
        let moved = naves_core::rail::buffer_stops_at_kept_track(&lines, &mut points, &pieces);
        assert_eq!(moved.len(), 1, "{moved:?}");
        assert!((points[0].along_m - 980.0).abs() < 1e-9, "{points:?}");
        assert!((points[0].point.1 - 980.0).abs() < 1e-9, "{points:?}");
        assert!(
            moved[0].by_m.is_some_and(|by| (by - 20.0).abs() < 1e-9),
            "{moved:?}"
        );
        let out = point_objects(&lines, &points, &[], &flat());
        assert!(
            (out[0].object.y + 3.595 - 980.0).abs() < 1e-9,
            "{:?}",
            out[0]
        );
        // a line whose end piece is kept keeps its stop
        let mut kept = pieces.clone();
        kept.insert(
            id.clone(),
            vec![piece(990.0, 1000.0, false), piece(980.0, 990.0, true)],
        );
        let mut points = vec![stop()];
        assert_eq!(
            naves_core::rail::buffer_stops_at_kept_track(&lines, &mut points, &kept),
            Vec::new()
        );
        assert!((points[0].along_m - 1000.0).abs() < 1e-9);
        // a line with no kept piece loses its stop
        let mut none = pieces;
        none.insert(id, vec![piece(990.0, 1000.0, true)]);
        let mut points = vec![stop()];
        let moved = naves_core::rail::buffer_stops_at_kept_track(&lines, &mut points, &none);
        assert_eq!(moved.len(), 1);
        assert_eq!(moved[0].by_m, None);
        assert_eq!(points.len(), 0);
    }

    #[test]
    fn a_buffer_stop_at_the_start_is_set_back_along_the_track_and_a_narrow_line_gets_the_small_model()
     {
        let start = point(9, RailPointKind::BufferStop, 0.0, &[]);
        let out = point_objects(
            &[north_line(RAIL_BED_SINGLE_M)],
            std::slice::from_ref(&start),
            &[],
            &flat(),
        );
        assert!((out[0].object.y - 3.595).abs() < 1e-9, "{:?}", out[0]);
        let mut small = north_line(RAIL_BED_SINGLE_M);
        small.small = true;
        let out = point_objects(&[small], &[start], &[], &flat());
        assert_eq!(
            out[0].object.model,
            naves_core::rail::LINE_BREAK_SMALL_MODEL
        );
        assert!((out[0].object.y - 1.505).abs() < 1e-9);
    }

    #[test]
    fn a_stretch_that_runs_against_its_way_mirrors_the_sides() {
        let mut line = north_line(RAIL_BED_SINGLE_M);
        line.reversed = true;
        let at = |tags: &[(&str, &str)]| {
            let p = point(7, RailPointKind::Signal, 500.0, tags);
            point_objects(&[line.clone()], &[p], &[], &flat())[0].clone()
        };
        // right of the way is west of a line that runs north against it
        assert!(at(&[("railway:signal:position", "right")]).object.x < -3.0);
        assert!(at(&[("railway:signal:position", "left")]).object.x > 3.0);
        assert!(at(&[]).object.x < -3.0);
        let halt = point(5, RailPointKind::Halt, 500.0, &[]);
        let out = point_objects(&[line], &[halt], &[], &flat());
        assert!(out.iter().all(|o| o.object.x < 0.0), "{out:?}");
    }

    #[test]
    fn a_backward_signal_stands_on_the_side_of_the_opposite_direction_and_faces_back() {
        let tags = [
            ("railway:signal:position", "right"),
            ("railway:signal:direction", "backward"),
        ];
        let s = signal_at(&tags);
        assert!(s.object.x < -3.0, "{s:?}");
        assert!((s.object.yaw.abs() - std::f64::consts::PI).abs() < 1e-9);
        // forward and both are as without the tag
        for d in ["forward", "both", "junk"] {
            let s = signal_at(&[
                ("railway:signal:position", "right"),
                ("railway:signal:direction", d),
            ]);
            assert!(s.object.x > 3.0 && s.object.yaw.abs() < 1e-9, "{d}: {s:?}");
        }
    }

    #[test]
    fn a_platform_without_room_is_left_out_as_a_whole_and_told_once() {
        let halt = point(5, RailPointKind::Halt, 500.0, &[]);
        // a road along the east side (the halt's side) over the middle of the platform only
        let east_middle = |_: &str, centres: &[(f64, f64)]| {
            centres
                .iter()
                .any(|c| c.0 > 0.0 && (c.1 - 500.0).abs() < 8.0)
                .then_some(1.2)
        };
        // and the west side is as blocked: nothing is made, not the pieces beside the road either (no hole, no lost ramp)
        let both = |_: &str, centres: &[(f64, f64)]| {
            centres
                .iter()
                .any(|c| (c.1 - 500.0).abs() < 8.0)
                .then_some(1.2)
        };
        let out = point_objects_with(
            &[north_line(RAIL_BED_SINGLE_M)],
            std::slice::from_ref(&halt),
            &[],
            &flat(),
            &both,
        );
        assert_eq!(out.objects.len(), 0, "{:?}", out.objects);
        assert_eq!(out.dropped.len(), 1, "{:?}", out.dropped);
        assert!((out.dropped[0].shortfall_m - 1.2).abs() < 1e-9);
        // a halt with no way of its own tries the other side when its own has no room
        let out = point_objects_with(
            &[north_line(RAIL_BED_SINGLE_M)],
            &[halt],
            &[],
            &flat(),
            &east_middle,
        );
        assert_eq!(out.dropped.len(), 0);
        assert_ne!(out.objects.len(), 0);
        assert!(
            out.objects.iter().all(|o| o.object.x < 0.0),
            "{:?}",
            out.objects
        );
        assert!(out.objects.iter().all(|o| o.platform_piece));
    }

    #[test]
    fn a_station_decides_each_of_its_two_platforms_for_itself() {
        let station = point(5, RailPointKind::Station, 500.0, &[]);
        let east_blocked =
            |_: &str, centres: &[(f64, f64)]| centres.iter().any(|c| c.0 > 0.0).then_some(0.7);
        let out = point_objects_with(
            &[north_line(RAIL_BED_SINGLE_M)],
            &[station],
            &[],
            &flat(),
            &east_blocked,
        );
        // the west platform is made whole, the east one is told
        assert_ne!(out.objects.len(), 0);
        assert!(out.objects.iter().all(|o| o.object.x < 0.0));
        assert_eq!(out.dropped.len(), 1, "{:?}", out.dropped);
        assert_eq!(out.objects.iter().filter(|o| o.platform).count(), 1);
    }

    fn parallel_lines() -> Vec<RailLine> {
        let mut second = north_line(RAIL_BED_SINGLE_M);
        second.id = "second".to_string();
        second.points = vec![(20.0, 0.0), (20.0, 1000.0)];
        vec![north_line(RAIL_BED_SINGLE_M), second]
    }

    #[test]
    fn a_platform_way_is_laid_beside_its_nearest_stretch() {
        // the halt is on the first track, the way beside the second (4 m east of it)
        let halt = point(5, RailPointKind::Halt, 500.0, &[]);
        let way = vec![(24.0, 470.0), (24.0, 530.0)];
        let out = point_objects(&parallel_lines(), &[halt], &[way], &flat());
        assert_ne!(out.len(), 0);
        assert!(
            out.iter().all(|o| o.object.id.feature == "second"),
            "{out:?}"
        );
        assert!(
            out.iter().all(|o| (o.object.x - 23.885).abs() < 1e-6),
            "{out:?}"
        );
    }

    #[test]
    fn a_platform_way_alone_builds_a_platform() {
        let way = vec![(-5.0, 200.0), (-5.0, 260.0)];
        let out = point_objects(&[north_line(RAIL_BED_SINGLE_M)], &[], &[way], &flat());
        assert_ne!(out.len(), 0);
        assert!(out.iter().all(|o| o.object.x < 0.0));
        assert!(out.iter().all(|o| o.object.id.slot >= POINT_SLOT_BASE));
        // too far from any track: nothing
        let far = vec![(-100.0, 200.0), (-100.0, 260.0)];
        assert_eq!(
            point_objects(&[north_line(RAIL_BED_SINGLE_M)], &[], &[far], &flat()).len(),
            0
        );
    }

    #[test]
    fn a_way_around_the_track_is_no_platform() {
        // a ring that encloses the line: its lateral straddles the bed
        let ring = vec![
            (-8.0, 200.0),
            (8.0, 200.0),
            (8.0, 260.0),
            (-8.0, 260.0),
            (-8.0, 200.0),
        ];
        assert_eq!(
            point_objects(&[north_line(RAIL_BED_SINGLE_M)], &[], &[ring], &flat()).len(),
            0
        );
    }

    #[test]
    fn a_platform_near_the_end_of_a_stretch_keeps_its_60_m() {
        for (along, from) in [(10.0, 0.0), (995.0, 940.0)] {
            let halt = point(5, RailPointKind::Halt, along, &[]);
            let out = point_objects(&[north_line(RAIL_BED_SINGLE_M)], &[halt], &[], &flat());
            let refs: Vec<&PointObject> = out.iter().collect();
            let length = platform_extent(&refs);
            assert!(
                (length - 60.0).abs() <= PLATFORM_SEGMENT_PITCH_M,
                "{along}: {length}"
            );
            let lo = out.iter().map(|o| o.object.y).fold(f64::INFINITY, f64::min);
            assert!((lo - (from + 3.08)).abs() < 1e-6, "{along}: {lo}");
        }
    }

    #[test]
    fn a_station_without_platform_way_gets_two_60_m_platforms_at_scale() {
        use naves_core::heightmap::MapGeo;
        use naves_core::project::Project;
        // a map at 1:2: 1 km of the real line is 500 m of map
        let mut project = Project::new("Scaled", 47.5, 12.9, 4000.0);
        project.scale.horizontal = 0.5;
        let frame = MapGeo::new(&project).unwrap();
        let a = frame.to_map(47.50, 12.9).unwrap();
        let b = frame.to_map(47.509, 12.9).unwrap();
        let length = (b.0 - a.0).hypot(b.1 - a.1);
        assert!((length - 500.0).abs() < 25.0, "{length}");
        let line = RailLine {
            id: "s".to_string(),
            points: vec![a, b],
            bed_m: RAIL_BED_SINGLE_M,
            reversed: false,
            small: false,
            rail: true,
            bridge: false,
        };
        let mid = (f64::midpoint(a.0, b.0), f64::midpoint(a.1, b.1));
        let station = RailPointAt {
            stretch: 0,
            along_m: length / 2.0,
            point: mid,
            ..point(5, RailPointKind::Station, 0.0, &[])
        };
        let out = point_objects(&[line], &[station], &[], &flat());
        // the two sides, each 60 m of game size
        let extent = |east: bool| {
            let side: Vec<&PointObject> = out
                .iter()
                .filter(|o| (o.object.x > mid.0) == east)
                .collect();
            assert_ne!(side.len(), 0);
            platform_extent(&side)
        };
        for east in [true, false] {
            assert!(
                (extent(east) - 60.0).abs() <= PLATFORM_SEGMENT_PITCH_M,
                "{}",
                extent(east)
            );
        }
    }

    fn platform_extent(objects: &[&PointObject]) -> f64 {
        // from the first end to the last end along y: the starts are 6.16 m, the segments at their pitch
        let ys: Vec<f64> = objects.iter().map(|o| o.object.y).collect();
        let lo = ys.iter().copied().fold(f64::INFINITY, f64::min);
        let hi = ys.iter().copied().fold(f64::NEG_INFINITY, f64::max);
        hi - lo + naves_core::rail::PLATFORM_START_M
    }

    #[test]
    fn a_station_without_platform_way_gets_two_60_m_platforms() {
        // the line is 1 km long and the platforms are 60 m of game size each
        let station = point(5, RailPointKind::Station, 500.0, &[("name", "Bahnhof")]);
        let out = point_objects(&[north_line(RAIL_BED_SINGLE_M)], &[station], &[], &flat());
        let east: Vec<&PointObject> = out.iter().filter(|o| o.object.x > 0.0).collect();
        let west: Vec<&PointObject> = out.iter().filter(|o| o.object.x < 0.0).collect();
        for side in [&east, &west] {
            assert_ne!(side.len(), 0);
            let length = platform_extent(side);
            assert!(
                (length - 60.0).abs() <= PLATFORM_SEGMENT_PITCH_M,
                "platform {length} m"
            );
            assert_eq!(
                side.iter()
                    .filter(|o| o.object.model == PLATFORM_START_MODEL)
                    .count(),
                2
            );
        }
        // a single track: the platform's middle stands 2 + 1.885 m from the centre line
        assert!((east[0].object.x - 3.885).abs() < 1e-6, "{:?}", east[0]);
        assert_ne!(of_model(&out, PLATFORM_SEGMENT_MODEL).len(), 0);
        // the second Start is turned round
        let starts = of_model(&out, PLATFORM_START_MODEL);
        assert!(starts.iter().any(|o| o.object.yaw.abs() > 3.0));
    }

    #[test]
    fn each_platform_that_is_made_is_flagged_once() {
        let flagged = |out: &[PointObject]| out.iter().filter(|o| o.platform).count();
        let line = || [north_line(RAIL_BED_SINGLE_M)];
        let station = point(5, RailPointKind::Station, 500.0, &[]);
        let out = point_objects(&line(), &[station], &[], &flat());
        assert_eq!(flagged(&out), 2, "a station has two platforms");
        let halt = point(5, RailPointKind::Halt, 500.0, &[]);
        let out = point_objects(&line(), &[halt], &[], &flat());
        assert_eq!(flagged(&out), 1);
        let way = vec![(-5.0, 200.0), (-5.0, 260.0)];
        assert_eq!(flagged(&point_objects(&line(), &[], &[way], &flat())), 1);
        // a signal is no platform, and a platform too short to lay is not counted
        let signal = point(7, RailPointKind::Signal, 500.0, &[]);
        assert_eq!(flagged(&point_objects(&line(), &[signal], &[], &flat())), 0);
        let short = vec![(-5.0, 200.0), (-5.0, 208.0)];
        assert_eq!(flagged(&point_objects(&line(), &[], &[short], &flat())), 0);
    }

    #[test]
    fn no_platform_is_laid_beside_a_rail_bridge_but_a_signal_may_stand_on_it() {
        let mut line = north_line(RAIL_BED_SINGLE_M);
        line.bridge = true;
        let way = vec![(-5.0, 200.0), (-5.0, 260.0)];
        assert_eq!(
            point_objects(&[line.clone()], &[], &[way], &flat()).len(),
            0
        );
        let signal = point(7, RailPointKind::Signal, 500.0, &[]);
        assert_eq!(point_objects(&[line], &[signal], &[], &flat()).len(), 1);
    }

    #[test]
    fn a_buffer_stop_is_at_the_height_of_the_track_where_it_stands() {
        use naves_core::rail::LINE_BREAK_MODEL;
        // the track rises 0.1 m for each metre along y: the stop is set back from the node, and stands at its own height
        let stop = point(8, RailPointKind::BufferStop, 1000.0, &[]);
        let out = point_objects(
            &[north_line(RAIL_BED_SINGLE_M)],
            &[stop],
            &[],
            &|_: &str, at: (f64, f64)| Some(100.0 + 0.1 * at.1),
        );
        let o = of_model(&out, LINE_BREAK_MODEL);
        assert_eq!(o.len(), 1, "{out:?}");
        assert!(o[0].object.y < 1000.0 - 0.5, "{:?}", o[0].object);
        assert!(
            (o[0].height - (100.0 + 0.1 * o[0].object.y)).abs() < 1e-9,
            "{} at y = {}",
            o[0].height,
            o[0].object.y
        );
    }

    #[test]
    fn a_halt_gets_one_platform_on_the_right_and_a_stop_is_a_halt() {
        for kind in [RailPointKind::Halt, RailPointKind::Stop] {
            let p = point(5, kind, 500.0, &[]);
            let out = point_objects(&[north_line(RAIL_BED_SINGLE_M)], &[p], &[], &flat());
            assert_ne!(out.len(), 0);
            assert!(out.iter().all(|o| o.object.x > 0.0), "{kind:?}");
        }
    }

    #[test]
    fn a_platform_beside_a_double_track_stands_outside_its_bed() {
        let p = point(5, RailPointKind::Halt, 500.0, &[]);
        let out = point_objects(&[north_line(RAIL_BED_DOUBLE_M)], &[p], &[], &flat());
        assert!((out[0].object.x - (RAIL_BED_DOUBLE_M / 2.0 + 1.885)).abs() < 1e-6);
    }

    #[test]
    fn a_platform_way_sets_the_side_and_the_length() {
        // a way 100 m long on the west side, 6 m from the line
        let way = vec![(-6.0, 440.0), (-6.0, 540.0)];
        let p = point(5, RailPointKind::Halt, 500.0, &[]);
        let out = point_objects(&[north_line(RAIL_BED_SINGLE_M)], &[p], &[way], &flat());
        assert!(out.iter().all(|o| o.object.x < 0.0), "{out:?}");
        let length = platform_extent(&out.iter().collect::<Vec<_>>());
        assert!(
            (length - 100.0).abs() <= PLATFORM_SEGMENT_PITCH_M,
            "{length}"
        );
    }

    #[test]
    fn a_platform_follows_the_curve_of_the_track() {
        // a quarter circle of 100 m radius, anticlockwise from (100, 0) to (0, 100): the track turns left; right is outside
        let points: Vec<(f64, f64)> = (0..=90)
            .map(|d| {
                let a = f64::from(d).to_radians();
                (100.0 * a.cos(), 100.0 * a.sin())
            })
            .collect();
        let line = RailLine {
            id: "c".to_string(),
            points,
            bed_m: RAIL_BED_SINGLE_M,
            reversed: false,
            small: false,
            rail: true,
            bridge: false,
        };
        let total = std::f64::consts::FRAC_PI_2 * 100.0;
        let p = RailPointAt {
            stretch: 0,
            point: (0.0, 0.0),
            ..point(5, RailPointKind::Halt, total / 2.0, &[])
        };
        let out = point_objects(&[line], &[p], &[], &flat());
        assert!(out.len() > 5);
        // right of an anticlockwise path is away from the centre: radius 100 + 3.885, to within the chord's sagitta
        for o in &out {
            let r = o.object.x.hypot(o.object.y);
            assert!((r - 103.885).abs() < 0.2, "radius {r} at {o:?}");
        }
    }

    #[test]
    fn point_objects_are_stable() {
        let points = vec![
            point(1, RailPointKind::Station, 500.0, &[]),
            point(
                2,
                RailPointKind::Signal,
                300.0,
                &[("railway:signal:position", "left")],
            ),
            point(3, RailPointKind::BufferStop, 1000.0, &[]),
            point(4, RailPointKind::Signal, 300.0, &[]),
        ];
        let line = [north_line(RAIL_BED_SINGLE_M)];
        let first = point_objects(&line, &points, &[], &flat());
        let mut reversed = points.clone();
        reversed.reverse();
        assert_eq!(first, point_objects(&line, &reversed, &[], &flat()));
        // unique ids, all in the points' slot range, every point in its own block
        let mut ids: Vec<_> = first.iter().map(|o| o.object.id.clone()).collect();
        let n = ids.len();
        ids.sort();
        ids.dedup();
        assert_eq!(ids.len(), n);
        assert!(first.iter().all(|o| o.object.id.slot >= POINT_SLOT_BASE));
        // a point without a height gets no object
        let none = point_objects(&line, &points, &[], &|_, _| None);
        assert_eq!(none.len(), 0);
    }
}

/// Turnouts at the switches of a railway (spec 5.2, design call 6): a node where three stretches meet gets a
/// `Rail_TrackE_TurnOut` piece, and the three stretches start or end at its ports.
mod turnouts {
    use naves_core::catalog::testing::synthetic_catalog;
    use naves_core::catalog::{Family, RailPart};
    use naves_core::features::{Feature, FeatureKind, Source};
    use naves_core::roadfit::Pose;
    use naves_core::roadnet::build_graph;
    use naves_core::roadplace::{RailLine, place_rail_lines};

    fn way(id: i64, ends: [i64; 2], points: &[(f64, f64)]) -> Feature {
        let last = points.len() - 1;
        let nodes: Vec<i64> = (0..=last)
            .map(|i| match i {
                0 => ends[0],
                n if n == last => ends[1],
                n => 1000 * id + i64::try_from(n).unwrap(),
            })
            .collect();
        Feature {
            id: format!("osm/way/{id}/0"),
            way_id: id,
            source: Source::Osm,
            kind: FeatureKind::Rail {
                set: Family::Rail,
                trackbed_only: false,
                bridge: false,
                tunnel: false,
                service: None,
                layer: 0,
                tracks: 1,
            },
            points: points.to_vec(),
            nodes,
        }
    }

    /// A line north from (0, 0) through the switch node 2 at (0, 100) to (0, 300); a branch leaves node 2 at about 8
    /// degrees, to the east (`east`) or the west.
    fn switch(east: bool) -> Vec<Feature> {
        let sign = if east { 1.0 } else { -1.0 };
        vec![
            way(10, [1, 2], &[(0.0, 0.0), (0.0, 100.0)]),
            way(11, [2, 3], &[(0.0, 100.0), (0.0, 300.0)]),
            way(
                12,
                [2, 4],
                &[(0.0, 100.0), (sign * 21.1, 250.0), (sign * 42.2, 400.0)],
            ),
        ]
    }

    fn lines(features: &[Feature]) -> Vec<RailLine> {
        let catalog = synthetic_catalog();
        place_rail_lines(
            &catalog,
            &build_graph(features).stretches,
            &|_| false,
            &|_| false,
        )
    }

    fn line_of<'a>(lines: &'a [RailLine], prefix: &str) -> &'a RailLine {
        lines
            .iter()
            .find(|l| l.stretch.starts_with(prefix))
            .unwrap()
    }

    fn is_turnout(model: &str) -> bool {
        model.contains("turnout")
    }

    fn turnouts_of(lines: &[RailLine]) -> Vec<(String, usize, String)> {
        let mut out = Vec::new();
        for line in lines {
            for (slot, p) in line.outcome.as_ref().unwrap().pieces.iter().enumerate() {
                if is_turnout(&p.model) {
                    out.push((line.stretch.clone(), slot, p.model.clone()));
                }
            }
        }
        out
    }

    /// The pose of port `n` of the turnout `model` placed with `origin`, in the world.
    fn port(model: &str, origin: Pose, n: usize) -> Pose {
        let catalog = synthetic_catalog();
        let piece = catalog
            .rail(Family::Rail)
            .iter()
            .find(|p| p.model == model)
            .unwrap();
        let p = piece.ports[n];
        let (s, c) = origin.heading.sin_cos();
        Pose {
            x: origin.x + p.x * c + p.y * s,
            y: origin.y - p.x * s + p.y * c,
            heading: p.heading + origin.heading,
        }
    }

    #[test]
    fn a_switch_gets_a_turnout_on_the_diverging_side() {
        let catalog = synthetic_catalog();
        assert!(
            catalog
                .rail(Family::Rail)
                .iter()
                .any(|p| p.part == RailPart::TurnoutR)
        );
        // the branch leaves to the east: the right-hand turnout, one only, on the stretch that arrives at its toe
        let east = lines(&switch(true));
        let found = turnouts_of(&east);
        assert_eq!(found.len(), 1, "{east:?}");
        assert!(found[0].2.contains("turnoutr"), "{found:?}");
        assert!(found[0].0.starts_with("10:"), "{found:?}");
        // and to the west: the left-hand one
        let west = lines(&switch(false));
        let found = turnouts_of(&west);
        assert_eq!(found.len(), 1, "{west:?}");
        assert!(found[0].2.contains("turnoutl"), "{found:?}");
        // it is the last piece of the stretch before the switch, so that its id is rail/<stretch>/<slot>
        let first = line_of(&east, "10:").outcome.as_ref().unwrap();
        assert!(is_turnout(&first.pieces.last().unwrap().model));
        // the toe is on the line at the switch node
        let toe = &first.pieces.last().unwrap().start;
        assert!((toe.x - 0.0).hypot(toe.y - 100.0) < 0.03, "{toe:?}");
    }

    #[test]
    fn both_tracks_start_at_the_turnout_ports() {
        let lines = lines(&switch(true));
        let first = line_of(&lines, "10:").outcome.as_ref().unwrap();
        let turnout = first.pieces.last().unwrap();
        // the through stretch starts where the turnout's through route ends, with its heading
        let through = line_of(&lines, "11:").outcome.as_ref().unwrap();
        let start = through.pieces.first().unwrap().start;
        let end = port(&turnout.model, turnout.origin, 1);
        assert!(
            (start.x - end.x).hypot(start.y - end.y) < 1e-6,
            "{start:?} {end:?}"
        );
        assert!((start.heading - turnout.end.heading).abs() < 1e-9);
        assert!((start.x - turnout.end.x).hypot(start.y - turnout.end.y) < 1e-6);
        // the diverging stretch starts at the branch end, with its heading
        let branch = line_of(&lines, "12:");
        assert!(branch.branch, "{branch:?}");
        let diverging = branch
            .outcome
            .as_ref()
            .unwrap()
            .pieces
            .first()
            .unwrap()
            .start;
        let map3 = port(&turnout.model, turnout.origin, 2);
        assert!(
            (diverging.x - map3.x).hypot(diverging.y - map3.y) < 1e-6,
            "{diverging:?} {map3:?}"
        );
        assert!((diverging.heading - map3.heading).abs() < 1e-9);
        // the branch end is on the diverging side (east of the through line for switch(true)), ahead of the node
        assert!(map3.x > 1.0 && map3.y > 100.0, "{map3:?}");
        // M5: the stretch's end is the end of its last piece, the turnout
        assert_eq!(first.end, turnout.end);
        // no join is broken
        assert!(lines.iter().all(|l| l.broken_join.is_none()), "{lines:?}");
        // the toe stretch ends at the toe
        let toe = port(&turnout.model, turnout.origin, 0);
        assert!((toe.x - turnout.start.x).hypot(toe.y - turnout.start.y) < 1e-6);
    }

    /// A line north from (0, 0) to the switch node 2 at (0, 100), whose through stretch goes on `bend` degrees east of north
    /// (the data bends there, the turnout's through route does not) and a branch that leaves 10 degrees east of that.
    fn bent_switch(bend: f64) -> Vec<Feature> {
        let leg = |degrees: f64, length: f64| {
            let (s, c) = degrees.to_radians().sin_cos();
            (s * length, 100.0 + c * length)
        };
        let run = |degrees: f64| {
            let mut points = vec![(0.0, 100.0)];
            points.extend((1..=6).map(|k| leg(degrees, 50.0 * f64::from(k))));
            points
        };
        vec![
            way(10, [1, 2], &[(0.0, 0.0), (0.0, 100.0)]),
            way(11, [2, 3], &run(bend)),
            way(12, [2, 4], &run(bend + 8.0)),
        ]
    }

    #[test]
    fn a_stretch_that_goes_on_through_a_switch_may_end_half_a_metre_off_to_save_pieces() {
        use naves_core::catalog::testing::synthetic_catalog_real_straights;
        // the game's straights do not add up to round lengths: 200 m takes 8 pieces to 2 cm and 6 within 0.5 m
        let catalog = synthetic_catalog_real_straights();
        let place = |features: &[Feature]| {
            place_rail_lines(
                &catalog,
                &build_graph(features).stretches,
                &|_| false,
                &|_| false,
            )
        };
        let mut features = switch(true);
        features[0] = way(10, [1, 2], &[(0.0, -100.0), (0.0, 100.0)]);
        let through = place(&features);
        let before = line_of(&through, "10:").outcome.as_ref().unwrap();
        // the turnout is its last piece; the miss of the stretch itself is the slack
        let n = before.pieces.len() - 1;
        let alone = place(&features[..1]);
        let strict = line_of(&alone, "10:").outcome.as_ref().unwrap();
        assert!(strict.pieces.len() >= 8, "{}", strict.pieces.len());
        assert!(n <= 6, "{n} pieces in front of the switch");
        assert_eq!(turnouts_of(&through).len(), 1, "{through:?}");
    }

    #[test]
    fn the_stretch_before_a_plain_switch_ends_where_the_diverging_stretch_starts() {
        use naves_core::catalog::testing::synthetic_catalog_real_straights;
        // the through stretch after the switch is 20 m, the turnout 25 m: the switch stays plain. The arriving stretch (200 m,
        // which the game's straights add up to only within 0.5 m with fewer pieces) may not use the slack there: the diverging
        // stretch starts at its own node, so the end of the arriving track has to be that node (R28 slack only where the
        // joiners start from the actual end pose)
        let mut features = switch(true);
        features[0] = way(10, [1, 2], &[(0.0, -100.0), (0.0, 100.0)]);
        features[1] = way(11, [2, 3], &[(0.0, 100.0), (0.0, 120.0)]);
        let lines = place_rail_lines(
            &synthetic_catalog_real_straights(),
            &build_graph(&features).stretches,
            &|_| false,
            &|_| false,
        );
        assert_eq!(turnouts_of(&lines).len(), 0, "{lines:?}");
        let end = line_of(&lines, "10:").outcome.as_ref().unwrap().end;
        let start = line_of(&lines, "12:")
            .outcome
            .as_ref()
            .unwrap()
            .pieces
            .first()
            .unwrap()
            .start;
        let step = (end.x - start.x).hypot(end.y - start.y);
        assert!(
            step < 0.02,
            "the diverging stretch starts {step} m from the through end"
        );
    }

    #[test]
    fn a_closer_continuation_tolerance_holds_only_over_the_lead_in() {
        use naves_core::roadplace::{LeadIn, place_rail_tolerant};
        // a pose heading north at x = 0 and a line 1.8 m east of it: the track keeps the pose's heading and finds the line over a
        // lead of 100 m, where it may stray 2 m; beyond the lead it is kept within 1 m of the line of OpenStreetMap
        let line: Vec<(f64, f64)> = (0..=15).map(|k| (1.8, 20.0 * f64::from(k))).collect();
        let mut led = vec![
            (0.0, 0.0),
            (0.1, 25.0),
            (0.6, 50.0),
            (1.4, 75.0),
            (1.8, 100.0),
        ];
        led.extend(line.iter().filter(|p| p.1 > 101.0));
        let pose = Pose {
            x: 0.0,
            y: 0.0,
            heading: 0.0,
        };
        let placed = place_rail_tolerant(
            &synthetic_catalog(),
            Family::Rail,
            false,
            &led,
            Some(pose),
            (
                0.0,
                Some(LeadIn {
                    line: &line,
                    tolerance_m: 2.0,
                    lead_m: 100.0,
                    decays: false,
                }),
            ),
        )
        .unwrap();
        for piece in &placed.pieces {
            for p in [piece.start, piece.end] {
                if p.y > 110.0 {
                    assert!(
                        (p.x - 1.8).abs() <= 1.0 + 1e-6,
                        "{} m off at y = {}",
                        (p.x - 1.8).abs(),
                        p.y
                    );
                }
            }
        }
    }

    #[test]
    fn a_lead_in_that_cuts_the_chord_of_a_curving_line_is_refused() {
        use naves_core::roadplace::{LeadIn, place_rail_tolerant};
        // the line is a quarter circle of 400 m radius; a lead over its whole length is the straight chord from the pose to its end,
        // which is up to 60 m off the line: the track is judged against the line, not against the lead, and is refused
        let line: Vec<(f64, f64)> = (0..=20)
            .map(|k| {
                let a = f64::from(k) * std::f64::consts::FRAC_PI_2 / 20.0;
                (400.0 * (1.0 - a.cos()), 400.0 * a.sin())
            })
            .collect();
        let end = *line.last().unwrap();
        let chord = vec![(0.0, 0.0), end];
        let heading = end.0.atan2(end.1);
        let pose = Pose {
            x: 0.0,
            y: 0.0,
            heading,
        };
        let placed = place_rail_tolerant(
            &synthetic_catalog(),
            Family::Rail,
            false,
            &chord,
            Some(pose),
            (
                0.0,
                Some(LeadIn {
                    line: &line,
                    tolerance_m: 0.0,
                    lead_m: 1.0e6,
                    decays: false,
                }),
            ),
        );
        assert!(placed.is_err(), "{placed:?}");
    }

    #[test]
    fn a_stretch_that_ends_at_a_cut_of_the_map_edge_says_so() {
        // a node with a negative id is the cut of the data at the edge of the map: the track runs off the map there. The
        // stretch after the first one is entered at its end node, so its line runs the other way round and ends at the cut
        let mut features = switch(true);
        features[1] = way(11, [2, -5], &[(0.0, 100.0), (0.0, 300.0)]);
        let cut = lines(&features);
        let edge: Vec<_> = cut
            .iter()
            .map(|l| (l.stretch.clone(), l.reversed, l.map_edge_end))
            .collect();
        // the through stretch after the switch is entered at its end node: its line runs to the cut and ends there
        assert!(
            edge.iter().any(|e| e.0.starts_with("11:") && e.1 && e.2),
            "{edge:?}"
        );
        assert!(
            edge.iter().all(|e| e.0.starts_with("11:") || !e.2),
            "{edge:?}"
        );
        assert!(lines(&switch(true)).iter().all(|l| !l.map_edge_end));
    }

    #[test]
    fn a_leg_whose_line_bends_away_from_the_turnout_still_starts_at_its_port() {
        // 2 and 3 degrees (more is a leg that no piece set follows within the tolerance, R31; 4 degrees since the middle of
        // each arc is judged, not of its chord): the turnout's through route is straight, the data leaves the node bent; the stretches after the
        // turnout start at its ports and find their way back to the line, none starts again inside the turnout (9 degrees
        // is a case where the branch did not fit from the turnout's branch end, 11 where the through stretch did not)
        for bend in [2.0, 3.0] {
            leg_starts_at_its_port(bend);
        }
    }

    fn leg_starts_at_its_port(bend: f64) {
        let lines = lines(&bent_switch(bend));
        assert_eq!(turnouts_of(&lines).len(), 1, "{bend}: {lines:?}");
        assert!(lines.iter().all(|l| l.outcome.is_ok()), "{lines:?}");
        assert!(
            lines.iter().all(|l| l.broken_join.is_none()),
            "{:?}",
            lines
                .iter()
                .map(|l| (&l.stretch, l.broken_join))
                .collect::<Vec<_>>()
        );
        let found = naves_core::validate::rail_join_violations(&lines, &|_| 0.02);
        assert!(found.is_empty(), "{found:?}");
        // each leg starts exactly at its port, with its heading
        let first = line_of(&lines, "10:").outcome.as_ref().unwrap();
        let turnout = first.pieces.last().unwrap();
        for (prefix, n) in [("11:", 1), ("12:", 2)] {
            let start = line_of(&lines, prefix)
                .outcome
                .as_ref()
                .unwrap()
                .pieces
                .first()
                .unwrap()
                .start;
            let at = port(&turnout.model, turnout.origin, n);
            assert!(
                (start.x - at.x).hypot(start.y - at.y) < 1e-6
                    && (start.heading - at.heading).abs() < 1e-9,
                "{bend} {prefix}: {start:?} {at:?}"
            );
        }
    }

    #[test]
    fn a_switch_whose_leg_is_shorter_than_the_turnout_stays_plain_and_says_why() {
        use naves_core::validate::{Rule, rail_switch_violations};
        // the through stretch after the switch is 20 m, the turnout 25 m
        let mut features = switch(true);
        features[1] = way(11, [2, 3], &[(0.0, 100.0), (0.0, 120.0)]);
        let lines = lines(&features);
        assert_eq!(turnouts_of(&lines).len(), 0, "{lines:?}");
        assert!(lines.iter().all(|l| l.outcome.is_ok()), "{lines:?}");
        let found = rail_switch_violations(&lines);
        assert_eq!(found.len(), 1, "{found:?}");
        assert_eq!(found[0].rule, Rule::RailSwitchPlain);
        assert!(
            found[0].message.contains("shorter than the turnout"),
            "{}",
            found[0].message
        );
        assert!((found[0].at.0 - 0.0).abs() < 1e-6 && (found[0].at.1 - 100.0).abs() < 1e-6);
        // a switch that got its turnout says nothing
        assert_eq!(rail_switch_violations(&self::lines(&switch(true))).len(), 0);
    }

    #[test]
    fn a_passing_loop_gets_two_turnouts_and_plain_track() {
        // two switches (nodes 2 and 3) joined by the main track and a loop that runs 4.2 m beside it
        let features = vec![
            way(10, [1, 2], &[(0.0, 0.0), (0.0, 100.0)]),
            way(11, [2, 3], &[(0.0, 100.0), (0.0, 400.0)]),
            way(
                12,
                [2, 3],
                &[(0.0, 100.0), (4.2, 130.0), (4.2, 370.0), (0.0, 400.0)],
            ),
            way(13, [3, 4], &[(0.0, 400.0), (0.0, 500.0)]),
        ];
        let lines = lines(&features);
        let found = turnouts_of(&lines);
        assert_eq!(found.len(), 2, "{found:?} {lines:?}");
        // the loop has none of its own and is fitted with ordinary track from one turnout to the other
        let loop_line = line_of(&lines, "12:").outcome.as_ref().unwrap();
        assert!(!loop_line.pieces.iter().any(|p| is_turnout(&p.model)));
        assert_ne!(loop_line.pieces.len(), 0);
        assert!(lines.iter().all(|l| l.outcome.is_ok()), "{lines:?}");
        // the end of the loop is the branch end of the second turnout
        let end = loop_line.pieces.last().unwrap().end;
        let near_second = found.iter().any(|(stretch, slot, _)| {
            let piece = &line_of(&lines, &stretch[..3])
                .outcome
                .as_ref()
                .unwrap()
                .pieces[*slot];
            let map3 = port(&piece.model, piece.origin, 2);
            (map3.x - end.x).hypot(map3.y - end.y) < 0.5
        });
        assert!(near_second, "{end:?}");
        // M8: at node 3 the stretch 11 arrives at the heel and the stretch 13 starts at the toe port of the second turnout
        let (second, slot, model) = found.iter().find(|f| f.0.starts_with("11:")).unwrap();
        let piece = &line_of(&lines, &second[..3])
            .outcome
            .as_ref()
            .unwrap()
            .pieces[*slot];
        assert!(model.contains("turnoutl"), "{model}");
        let heel = port(&piece.model, piece.origin, 1);
        let arriving = line_of(&lines, "11:").outcome.as_ref().unwrap().pieces[*slot - 1].end;
        assert!(
            (heel.x - arriving.x).hypot(heel.y - arriving.y) < 1e-6,
            "{heel:?} {arriving:?}"
        );
        let toe = port(&piece.model, piece.origin, 0);
        let after = line_of(&lines, "13:").outcome.as_ref().unwrap().pieces[0].start;
        assert!(
            (toe.x - after.x).hypot(toe.y - after.y) < 1e-6,
            "{toe:?} {after:?}"
        );
        // I2: the loop arrives at the branch end of that turnout with a heading of its own: the kink is told, with the node
        let found = naves_core::validate::rail_join_violations(&lines, &|_| 0.02);
        let kink = found.iter().find(|v| {
            v.rule == naves_core::validate::Rule::RailKink && v.message.contains("node 3")
        });
        assert!(kink.is_some(), "{found:?}");
    }

    #[test]
    fn a_switch_without_a_fitting_turnout_still_joins_the_through_pair_pose_to_pose() {
        // the third stretch leaves 25 degrees off the through line, too far for a turnout: plain switch, but the through
        // line (east of north by 8 degrees from node 2) goes on from the end of the stretch before it, with its heading
        let features = vec![
            way(10, [1, 2], &[(0.0, 0.0), (0.0, 100.0)]),
            way(11, [2, 3], &[(0.0, 100.0), (21.1, 250.0), (42.2, 400.0)]),
            way(12, [2, 4], &[(0.0, 100.0), (-9.0, 130.0), (-18.0, 160.0)]),
        ];
        let lines = lines(&features);
        assert_eq!(turnouts_of(&lines).len(), 0, "{lines:?}");
        let before = line_of(&lines, "10:")
            .outcome
            .as_ref()
            .unwrap()
            .pieces
            .last()
            .unwrap()
            .end;
        let after = line_of(&lines, "11:").outcome.as_ref().unwrap().pieces[0].start;
        // either the line goes on pose to pose, or the broken join is told (the heading change is a kink)
        let joined = (before.x - after.x).hypot(before.y - after.y) < 1e-6
            && (before.heading - after.heading).abs() < 1e-9;
        let told = naves_core::validate::rail_join_violations(&lines, &|_| 0.02)
            .iter()
            .any(|v| v.rule == naves_core::validate::Rule::RailKink && v.message.contains("11:"));
        assert!(joined || told, "{before:?} {after:?}");
    }

    #[test]
    fn a_short_stretch_before_the_switch_still_gets_the_turnout() {
        // the stretch that arrives holds no part of the turnout: 20 m is enough for it
        let mut features = switch(true);
        features[0] = way(10, [1, 2], &[(0.0, 80.0), (0.0, 100.0)]);
        let found = turnouts_of(&lines(&features));
        assert_eq!(found.len(), 1, "{found:?}");
    }

    #[test]
    fn two_switches_that_wait_for_each_other_both_keep_their_turnouts() {
        // a crossed passing loop: stretch 11 is the main track at node 2 and the diverging one at node 3, 12 the other way round
        let features = vec![
            way(10, [1, 2], &[(0.0, 0.0), (0.0, 100.0)]),
            way(
                11,
                [2, 3],
                &[
                    (0.0, 100.0),
                    (0.0, 130.0),
                    (-4.2, 160.0),
                    (-4.2, 370.0),
                    (0.0, 400.0),
                ],
            ),
            way(
                12,
                [2, 3],
                &[
                    (0.0, 100.0),
                    (4.2, 130.0),
                    (4.2, 200.0),
                    (0.0, 230.0),
                    (0.0, 400.0),
                ],
            ),
            way(13, [3, 4], &[(0.0, 400.0), (0.0, 500.0)]),
        ];
        let lines = lines(&features);
        assert_eq!(turnouts_of(&lines).len(), 2, "{lines:?}");
        assert!(lines.iter().all(|l| l.outcome.is_ok()), "{lines:?}");
    }

    #[test]
    fn a_switch_whose_branch_does_not_fit_a_turnout_stays_plain_track() {
        // a branch that leaves at 45 degrees is far from the 8 degrees of the turnout: three stretches on their own
        let mut features = switch(true);
        features.pop();
        features.push(way(12, [2, 4], &[(0.0, 100.0), (100.0, 200.0)]));
        let placed = lines(&features);
        assert_eq!(turnouts_of(&placed).len(), 0, "{placed:?}");
        assert!(placed.iter().all(|l| l.outcome.is_ok() && !l.branch));
        // a node where four stretches meet is no switch either
        let mut features = switch(true);
        features.push(way(13, [2, 5], &[(0.0, 100.0), (-30.0, 160.0)]));
        assert_eq!(turnouts_of(&lines(&features)).len(), 0);
    }

    #[test]
    fn a_switch_next_to_a_bridge_stays_plain_track() {
        let mut features = switch(true);
        if let FeatureKind::Rail { bridge, .. } = &mut features[1].kind {
            *bridge = true;
        }
        assert_eq!(turnouts_of(&lines(&features)).len(), 0);
    }

    #[test]
    fn the_small_set_gets_the_small_turnout() {
        let mut features = switch(false);
        for f in &mut features {
            if let FeatureKind::Rail { set, .. } = &mut f.kind {
                *set = Family::RailSmall;
            }
        }
        let found = turnouts_of(&lines(&features));
        assert_eq!(found.len(), 1);
        assert!(found[0].2.contains("tracksmall_turnoutl"), "{found:?}");
    }

    #[test]
    fn turnouts_are_deterministic_and_the_stretch_ids_stay_unique() {
        let features = switch(true);
        assert_eq!(lines(&features), lines(&features));
        let lines = lines(&features);
        let mut ids: Vec<String> = lines.iter().map(|l| l.stretch.clone()).collect();
        ids.sort();
        ids.dedup();
        assert_eq!(ids.len(), lines.len());
    }
}

mod widening {
    use naves_core::catalog::Family;
    use naves_core::catalog::testing::synthetic_catalog;
    use naves_core::features::{Feature, FeatureKind, Source};
    use naves_core::railwiden::{
        RailWidenReport, WidenCache, min_rail_radius, place_widened_rails, place_widened_rails_with,
    };
    use naves_core::roadnet::{Stretch, build_graph};
    use naves_core::roadplace::{RailLine, place_rail_lines};

    /// A line along +y for `lead` metres, a right turn of `turn` degrees at radius `radius`, then `lead` metres on.
    fn bend(radius: f64, turn_deg: f64, lead: f64) -> Vec<(f64, f64)> {
        let turn = turn_deg.to_radians();
        let mut points = vec![(0.0, 0.0), (0.0, lead / 2.0), (0.0, lead)];
        // the arc around the centre (radius, lead)
        let steps = 30;
        for i in 1..=steps {
            let a = turn * f64::from(i) / f64::from(steps);
            points.push((radius - radius * a.cos(), lead + radius * a.sin()));
        }
        let (x, y) = *points.last().unwrap();
        let (dx, dy) = (turn.sin(), turn.cos());
        points.push((x + dx * lead / 2.0, y + dy * lead / 2.0));
        points.push((x + dx * lead, y + dy * lead));
        points
    }

    fn rail_way(id: i64, ends: [i64; 2], points: &[(f64, f64)]) -> Feature {
        rail_way_of(id, ends, points, 1)
    }

    fn rail_way_of(id: i64, ends: [i64; 2], points: &[(f64, f64)], tracks: u8) -> Feature {
        let last = points.len() - 1;
        let nodes: Vec<i64> = (0..=last)
            .map(|i| match i {
                0 => ends[0],
                n if n == last => ends[1],
                n => 1000 * id + i64::try_from(n).unwrap(),
            })
            .collect();
        Feature {
            id: format!("osm/way/{id}/0"),
            way_id: id,
            source: Source::Osm,
            kind: FeatureKind::Rail {
                set: Family::Rail,
                trackbed_only: false,
                bridge: false,
                tunnel: false,
                service: None,
                layer: 0,
                tracks,
            },
            points: points.to_vec(),
            nodes,
        }
    }

    fn stretches(points: &[(f64, f64)]) -> Vec<Stretch> {
        build_graph(&[rail_way(7, [1, 2], points)]).stretches
    }

    fn widen(stretches: &[Stretch], skip: bool) -> (Vec<Stretch>, Vec<RailLine>, RailWidenReport) {
        let catalog = synthetic_catalog();
        place_widened_rails(
            &catalog,
            stretches,
            &|_| false,
            &|_| skip,
            &|_| false,
            &std::collections::BTreeSet::new(),
            &[],
        )
    }

    fn radius(a: (f64, f64), b: (f64, f64), c: (f64, f64)) -> f64 {
        let cross = (b.0 - a.0) * (c.1 - a.1) - (b.1 - a.1) * (c.0 - a.0);
        let (ab, bc, ca) = (
            (b.0 - a.0).hypot(b.1 - a.1),
            (c.0 - b.0).hypot(c.1 - b.1),
            (a.0 - c.0).hypot(a.1 - c.1),
        );
        if cross.abs() < 1e-9 {
            f64::INFINITY
        } else {
            ab * bc * ca / (2.0 * cross.abs())
        }
    }

    #[test]
    fn a_widened_curve_is_not_cut_across_a_road_beside_the_rail() {
        use naves_core::roadnet::lines_cross_at;
        let before = stretches(&bend(60.0, 90.0, 300.0));
        let catalog = synthetic_catalog();
        let run = |roads: &[Vec<(f64, f64)>]| {
            place_widened_rails(
                &catalog,
                &before,
                &|_| false,
                &|_| false,
                &|_| false,
                &std::collections::BTreeSet::new(),
                roads,
            )
        };
        // a road ends 6 m beside the straight before the bend, short of the rail: the outward widened line (25 m out) runs over
        // it
        let road = vec![vec![(-6.0, 230.0), (-60.0, 230.0)]];
        assert_eq!(lines_cross_at(&road[0], &before[0].points).len(), 0);
        let (free, _, _) = run(&[]);
        assert_ne!(
            lines_cross_at(&road[0], &free[0].points).len(),
            0,
            "the widened line should cut across the road for this test"
        );
        let (kept, lines, _) = run(&road);
        assert_eq!(lines_cross_at(&road[0], &kept[0].points).len(), 0);
        assert_eq!(lines.len(), 1);
    }

    #[test]
    fn a_curve_whose_every_widening_crosses_a_road_is_still_widened() {
        use naves_core::roadnet::lines_cross_at;
        let before = stretches(&bend(60.0, 90.0, 300.0));
        let catalog = synthetic_catalog();
        // roads beside the rail on the outside, all the way out: no widened line gets round them, and the line of
        // OpenStreetMap alone cannot be fitted, so the track would be lost
        let roads: Vec<Vec<(f64, f64)>> = (0..12)
            .map(|k| {
                let y = 150.0 + 20.0 * f64::from(k);
                vec![(-2.0, y), (-300.0, y)]
            })
            .collect();
        assert_eq!(lines_cross_at(&roads[0], &before[0].points).len(), 0);
        let (kept, lines, _) = place_widened_rails(
            &catalog,
            &before,
            &|_| false,
            &|_| false,
            &|_| false,
            &std::collections::BTreeSet::new(),
            &roads,
        );
        assert_eq!(lines.len(), 1, "the curve is widened all the same");
        let crossed: usize = roads
            .iter()
            .map(|r| lines_cross_at(r, &kept[0].points).len())
            .sum();
        assert_ne!(
            crossed, 0,
            "the widened line crosses a road (the join reports it)"
        );
    }

    /// The fit of `stretches` with the widening cache `cache`, on the lines of `roads`: what a later fit of the same
    /// stretch has to be a hit of.
    fn fit_with(
        catalog: &naves_core::catalog::PieceCatalog,
        stretches: &[Stretch],
        roads: &[Vec<(f64, f64)>],
        cache: &mut WidenCache,
    ) -> (Vec<Stretch>, Vec<RailLine>, RailWidenReport) {
        place_widened_rails_with(
            catalog,
            stretches,
            &std::collections::BTreeMap::new(),
            &|_| false,
            &|_| false,
            &|_| false,
            &std::collections::BTreeSet::new(),
            roads,
            cache,
        )
    }

    #[test]
    fn a_second_fit_with_the_same_inputs_neither_widens_nor_changes_a_line() {
        // the corridor step fits the railway up to eleven times (plan Task 16, part B2): a stretch whose line, ends, set and
        // roads near it did not change is not widened again, and keeps the lines the first fit widened it to
        let catalog = synthetic_catalog();
        let before = stretches(&bend(60.0, 90.0, 300.0));
        // a road beside the straight before the bend, which a widened line runs over
        let roads = vec![vec![(-6.0, 230.0), (-60.0, 230.0)]];
        let mut cache = WidenCache::new();
        let first = fit_with(&catalog, &before, &roads, &mut cache);
        let (calls, hits) = cache.counts();
        assert!(calls > 0, "the fit asked for no widening at all");
        assert_eq!(hits, 0, "{hits} hits before any widening was kept");
        let second = fit_with(&catalog, &before, &roads, &mut cache);
        assert_eq!(
            cache.counts(),
            (2 * calls, calls),
            "a stretch whose inputs did not change was widened again"
        );
        assert_eq!(
            second, first,
            "the widening a hit answers with is not the one the first fit made"
        );
    }

    #[test]
    fn a_road_that_moved_is_widened_again() {
        // a road the step moved changes the lines a widened curve may take (spec 5.3): the stretch it lies beside is
        // widened again, since the line of every road near it is part of the key
        let catalog = synthetic_catalog();
        let before = stretches(&bend(60.0, 90.0, 300.0));
        let drawn = vec![vec![(-6.0, 230.0), (-60.0, 230.0)]];
        let mut cache = WidenCache::new();
        fit_with(&catalog, &before, &drawn, &mut cache);
        let (calls, hits) = cache.counts();
        assert_eq!(hits, 0);
        let moved = vec![vec![(-40.0, 230.0), (-60.0, 230.0)]];
        fit_with(&catalog, &before, &moved, &mut cache);
        assert_eq!(
            cache.counts(),
            (2 * calls, calls - 1),
            "the road the step moved is not part of the key"
        );
    }

    #[test]
    fn a_road_that_moved_does_not_widen_the_curves_again() {
        // the curves a stretch is widened to are a function of its line, its radius and the ends whose heading is held — the
        // roads are no part of that search (plan Task 16, part B4): a fit that only moved a road beside the track asks for the
        // widenings again, which the roads decide, but not for the curves, which they do not
        let catalog = synthetic_catalog();
        let before = stretches(&bend(60.0, 90.0, 300.0));
        let drawn = vec![vec![(-6.0, 230.0), (-60.0, 230.0)]];
        let moved = vec![vec![(-40.0, 230.0), (-60.0, 230.0)]];
        let mut cache = WidenCache::new();
        fit_with(&catalog, &before, &drawn, &mut cache);
        let (calls, hits) = cache.counts();
        let (curves, curve_hits) = cache.curve_counts();
        assert!(curves > 0, "the fit searched for no curves at all");
        assert_eq!((hits, curve_hits), (0, 0), "a hit before anything was kept");
        fit_with(&catalog, &before, &moved, &mut cache);
        assert_eq!(
            cache.counts(),
            (2 * calls, calls - 1),
            "the road that moved is no part of the widening"
        );
        assert_eq!(
            cache.curve_counts(),
            (2 * curves, curves),
            "a curve was widened again although the roads are no input of it"
        );
    }

    /// A fit of `stretches` with `alternatives` and the widening of `roads`, on the cache `cache`.
    fn fit_of(
        catalog: &naves_core::catalog::PieceCatalog,
        stretches: &[Stretch],
        alternatives: &std::collections::BTreeMap<String, Vec<(f64, f64)>>,
        roads: &[Vec<(f64, f64)>],
        skip: bool,
        cache: &mut WidenCache,
    ) -> (Vec<Stretch>, Vec<RailLine>, RailWidenReport) {
        place_widened_rails_with(
            catalog,
            stretches,
            alternatives,
            &|_| false,
            &|_| skip,
            &|_| false,
            &std::collections::BTreeSet::new(),
            roads,
            cache,
        )
    }

    /// A fit a test of the cache makes: the stretches, the lines of the roads beside them and whether they are never widened.
    type FitCase<'a> = (&'a [Stretch], &'a [Vec<(f64, f64)>], bool);

    #[test]
    fn one_cache_for_many_fits_answers_what_a_cold_fit_answers() {
        // what a fit of a build reads of the cache is what an earlier fit of it made: a stretch whose line moved, an
        // alternative line, a stretch that is never widened and a road that moved, each fitted once with one cache and once
        // with a fresh one — every line, every report the same (the review of part B2, M2)
        let catalog = synthetic_catalog();
        let before = stretches(&bend(60.0, 90.0, 300.0));
        let drawn = vec![vec![(-6.0, 230.0), (-60.0, 230.0)]];
        let moved = vec![vec![(-40.0, 230.0), (-60.0, 230.0)]];
        let mut shifted = before.clone();
        for stretch in &mut shifted {
            stretch.points = stretch
                .points
                .iter()
                .map(|&(x, y)| (x + 1.5, y - 0.5))
                .collect();
        }
        let alternatives: std::collections::BTreeMap<String, Vec<(f64, f64)>> = before
            .iter()
            .map(|s| {
                (
                    s.id.clone(),
                    s.points.iter().map(|&(x, y)| (x + 2.0, y)).collect(),
                )
            })
            .collect();
        let cases: Vec<FitCase> = vec![
            (&before, &drawn, false),
            (&before, &moved, false),
            (&shifted, &moved, false),
            (&shifted, &drawn, true),
            (&before, &drawn, false),
        ];
        let mut shared = WidenCache::new();
        for (stretches, roads, skip) in &cases {
            let warm = fit_of(
                &catalog,
                stretches,
                &alternatives,
                roads,
                *skip,
                &mut shared,
            );
            let cold = fit_of(
                &catalog,
                stretches,
                &alternatives,
                roads,
                *skip,
                &mut WidenCache::new(),
            );
            assert_eq!(warm, cold, "a hit answered with what a cold fit did not");
        }
    }

    #[test]
    fn a_line_that_is_not_widened_again_falls_back_to_the_widenings_of_its_alternative() {
        // a stretch fitted again on the line an earlier fit chose is not widened again, but where that line cannot be fitted
        // any more (the track before it ends elsewhere) the stretch is not lost: the widenings of its alternative, its line of
        // OpenStreetMap, are tried after it (task 16 B3d)
        let catalog = synthetic_catalog();
        let before = stretches(&bend(60.0, 90.0, 300.0));
        let none = std::collections::BTreeMap::new();
        let (alone, lines, _) = fit_of(&catalog, &before, &none, &[], true, &mut WidenCache::new());
        assert_eq!(
            alone, before,
            "a line that is not widened is fitted as it is"
        );
        assert!(
            lines[0].outcome.is_err(),
            "the tight line alone should not fit for this test"
        );
        let alternatives: std::collections::BTreeMap<String, Vec<(f64, f64)>> = before
            .iter()
            .map(|s| (s.id.clone(), s.points.clone()))
            .collect();
        let (kept, lines, report) = fit_of(
            &catalog,
            &before,
            &alternatives,
            &[],
            true,
            &mut WidenCache::new(),
        );
        assert!(lines[0].outcome.is_ok(), "{:?}", lines[0].outcome);
        assert_ne!(
            kept[0].points, before[0].points,
            "a widening of the alternative is laid"
        );
        assert_eq!(report.curves, 1, "{report:?}");
    }

    #[test]
    fn a_line_that_is_not_widened_again_is_fitted_first_where_it_fits() {
        // the line an earlier fit chose comes first: its alternative is only the fallback
        let catalog = synthetic_catalog();
        let drawn = stretches(&bend(60.0, 90.0, 300.0));
        let (chosen, _, _) = widen(&drawn, false);
        let alternatives: std::collections::BTreeMap<String, Vec<(f64, f64)>> = drawn
            .iter()
            .map(|s| (s.id.clone(), s.points.clone()))
            .collect();
        let (kept, lines, report) = fit_of(
            &catalog,
            &chosen,
            &alternatives,
            &[],
            true,
            &mut WidenCache::new(),
        );
        assert!(lines[0].outcome.is_ok(), "{:?}", lines[0].outcome);
        assert_eq!(kept, chosen);
        assert_eq!(report.curves, 0, "{report:?}");
    }

    #[test]
    fn the_minimum_radius_comes_from_the_arcs_of_the_set() {
        let catalog = synthetic_catalog();
        let r = min_rail_radius(&catalog, Family::Rail).unwrap();
        // the 20 m arc over 10 degrees: chord / (2 sin 5 deg)
        assert!((r - 114.5).abs() < 1.5, "{r}");
        let small = min_rail_radius(&catalog, Family::RailSmall).unwrap();
        assert!(small < 30.0, "{small}");
    }

    #[test]
    fn a_bend_of_60_m_is_widened_outward_and_then_fits() {
        let catalog = synthetic_catalog();
        let before = stretches(&bend(60.0, 90.0, 300.0));
        // the fit alone cannot follow the bend
        let plain = place_rail_lines(&catalog, &before, &|_| false, &|_| false);
        assert!(
            !plain.iter().all(|l| l
                .outcome
                .as_ref()
                .is_ok_and(|p| p.max_deviation_m <= 1.0 && p.gap_m <= 1.0)),
            "the bend should be too tight for the set"
        );
        let (after, lines, report) = widen(&before, false);
        assert_eq!(report.curves, 1, "{report:?}");
        assert_eq!(report.unreached, 0, "{report:?}");
        assert!(
            report.max_move_m > 1.0 && report.max_move_m < 60.0,
            "{report:?}"
        );
        // the end points and nodes did not move
        let (a, b) = (&before[0], &after[0]);
        assert_eq!(a.points.first(), b.points.first());
        assert_eq!(a.points.last(), b.points.last());
        assert_eq!((a.start, a.end), (b.start, b.end));
        let placed = lines[0].outcome.as_ref().unwrap();
        assert!(placed.max_deviation_m <= 1.0, "{}", placed.max_deviation_m);
        assert!(placed.gap_m <= 1.0, "{}", placed.gap_m);
        // outward: nothing nearer to the centre of the bend than the original line (60 m), beyond rounding
        let centre = (60.0, 300.0);
        let nearest = b
            .points
            .iter()
            .map(|p| (p.0 - centre.0).hypot(p.1 - centre.1))
            .fold(f64::INFINITY, f64::min);
        assert!(nearest >= 59.9, "{nearest}");
        // and at least 0.97 of the tightest arc (the rest is taken by the lateral tolerance); the ends are the OSM line
        let minimum = min_rail_radius(&catalog, Family::Rail).unwrap();
        let pts = &b.points;
        let tightest = (3..pts.len().saturating_sub(3))
            .map(|k| radius(pts[k - 3], pts[k], pts[k + 3]))
            .fold(f64::INFINITY, f64::min);
        assert!(tightest >= 0.97 * minimum, "{tightest} < 0.97 x {minimum}");
    }

    #[test]
    fn a_widened_line_is_not_widened_again() {
        let before = stretches(&bend(60.0, 90.0, 300.0));
        let (once, _, first) = widen(&before, false);
        assert_eq!(first.curves, 1);
        let (twice, _, second) = widen(&once, false);
        assert_eq!(second.curves, 0, "{second:?}");
        assert_eq!(once, twice);
    }

    #[test]
    fn a_gentle_curve_is_left_alone() {
        let before = stretches(&bend(400.0, 40.0, 200.0));
        let (after, _, report) = widen(&before, false);
        assert_eq!(report.curves, 0);
        assert!(report.max_move_m.abs() < 1e-12);
        assert_eq!(before, after);
    }

    #[test]
    fn a_bend_at_the_end_of_its_stretch_is_left_to_the_fallbacks() {
        let before = stretches(&bend(20.0, 180.0, 4.0));
        let (after, _, report) = widen(&before, false);
        assert_eq!(report.curves, 0, "{report:?}");
        assert_eq!(report.unreached, 1, "{report:?}");
        assert_eq!(before, after);
    }

    #[test]
    fn skipped_stretches_are_not_widened() {
        let before = stretches(&bend(60.0, 90.0, 300.0));
        let (after, _, report) = widen(&before, true);
        assert_eq!(report.curves, 0);
        assert_eq!(before, after);
    }

    #[test]
    fn a_widened_curve_next_to_a_join_keeps_the_heading_there() {
        // two ways joined at a node of degree two: a straight, then 80 m on a tight bend of the second way
        let catalog = synthetic_catalog();
        let first: Vec<(f64, f64)> = (0..=10).map(|i| (0.0, 30.0 * f64::from(i))).collect();
        let mut second = vec![(0.0, 300.0), (0.0, 340.0), (0.0, 380.0)];
        for i in 1..=30 {
            let a = std::f64::consts::FRAC_PI_2 * f64::from(i) / 30.0;
            second.push((60.0 - 60.0 * a.cos(), 380.0 + 60.0 * a.sin()));
        }
        second.push((210.0, 440.0));
        second.push((360.0, 440.0));
        let graph = build_graph(&[
            rail_way(10, [1, 2], &first),
            rail_way_of(11, [2, 3], &second, 2),
        ]);
        assert_eq!(graph.stretches.len(), 2);
        let (after, lines, report) = place_widened_rails(
            &catalog,
            &graph.stretches,
            &|_| false,
            &|_| false,
            &|_| false,
            &std::collections::BTreeSet::new(),
            &[],
        );
        assert_eq!(report.curves, 1, "{report:?}");
        // the heading at the join is the one of the straight before it
        let pts = &after[1].points;
        let heading = (pts[1].0 - pts[0].0).atan2(pts[1].1 - pts[0].1);
        assert!(heading.abs() < 0.5_f64.to_radians(), "{heading}");
        assert_eq!(lines.len(), 2);
        let (a, b) = (
            lines[0].outcome.as_ref().unwrap(),
            lines[1].outcome.as_ref().unwrap(),
        );
        let end = a.pieces.last().unwrap().end;
        let start = b.pieces.first().unwrap().start;
        assert!((end.x - start.x).hypot(end.y - start.y) < 1e-9);
        assert!((end.heading - start.heading).abs() < 1e-9);
        assert!(lines[1].broken_join.is_none(), "{:?}", lines[1].broken_join);
    }
}

mod moved_rail_lines {
    use super::*;
    use naves_core::roadnet::{BridgeSpan, false_rail_crossings, rails_with_bridge_spans};

    /// A rail along y = 0 and a road: with the rail moved to `moved` (and the OpenStreetMap line kept in `osm_lines`).
    fn graph_with_moved_rail(
        road_points: &[(f64, f64)],
        osm: &[(f64, f64)],
        moved: &[(f64, f64)],
    ) -> (RoadGraph, naves_core::roadnet::Rails) {
        let graph = build_graph(&[rail(10, &[1, 2], osm), road(20, &[7, 8], road_points)]);
        let (roads, mut rails) = split_rails(&graph);
        for s in &mut rails.stretches {
            rails.osm_lines.insert(s.id.clone(), s.points.clone());
            s.points = moved.to_vec();
        }
        (roads, rails)
    }

    const LINE: [(f64, f64); 2] = [(0.0, 0.0), (200.0, 0.0)];
    const SWING: [(f64, f64); 5] = [
        (0.0, 0.0),
        (60.0, 0.0),
        (100.0, -20.0),
        (140.0, 0.0),
        (200.0, 0.0),
    ];

    #[test]
    fn a_crossing_that_only_the_moved_line_makes_is_no_crossing() {
        // the road runs beside the rail, 10 m south of it; the widened rail swings out 20 m south and cuts across it
        let (roads, rails) = graph_with_moved_rail(&[(0.0, -10.0), (200.0, -10.0)], &LINE, &SWING);
        let joined = join_rails(&roads, &rails);
        assert_eq!(of_kind(&joined, (LineKind::Road, LineKind::Rail)).len(), 0);
        let false_ones = false_rail_crossings(&roads, &rails);
        assert_ne!(false_ones.len(), 0);
        assert!(false_ones.iter().all(|f| f.road == roads.stretches[0].id));
    }

    #[test]
    fn a_crossing_the_openstreetmap_lines_make_too_stays_a_crossing() {
        let (roads, rails) = graph_with_moved_rail(
            &[(100.0, -80.0), (100.0, 80.0)],
            &LINE,
            &[
                (0.0, 0.0),
                (60.0, 0.0),
                (100.0, -8.0),
                (140.0, 0.0),
                (200.0, 0.0),
            ],
        );
        let joined = join_rails(&roads, &rails);
        assert_eq!(of_kind(&joined, (LineKind::Road, LineKind::Rail)).len(), 1);
        assert_eq!(false_rail_crossings(&roads, &rails).len(), 0);
    }

    #[test]
    fn an_oblique_real_crossing_the_moved_line_makes_further_away_stays() {
        // the road crosses the OpenStreetMap line at 20 degrees; the widened line is 11 m south of it there and meets the
        // road 30 m further along: still one crossing for one, no 15 m reach decides
        let slant = (20.0_f64).to_radians();
        let road = [
            (100.0 - 80.0 * slant.cos(), 80.0 * slant.sin()),
            (100.0 + 80.0 * slant.cos(), -80.0 * slant.sin()),
        ];
        let (roads, rails) = graph_with_moved_rail(
            &road,
            &LINE,
            &[
                (0.0, 0.0),
                (60.0, 0.0),
                (100.0, -11.0),
                (140.0, 0.0),
                (200.0, 0.0),
            ],
        );
        let joined = join_rails(&roads, &rails);
        assert_eq!(of_kind(&joined, (LineKind::Road, LineKind::Rail)).len(), 1);
        assert_eq!(false_rail_crossings(&roads, &rails).len(), 0);
    }

    #[test]
    fn a_road_moved_across_the_track_makes_no_real_crossing() {
        // drawn, the road runs beside the rail, 10 m south of it; a step moved it over the rail's OpenStreetMap line (and
        // over the widened line): only the road as drawn says what crosses on the map
        let (mut roads, mut rails) =
            graph_with_moved_rail(&[(0.0, -10.0), (200.0, -10.0)], &LINE, &SWING);
        let road = &mut roads.stretches[0];
        rails
            .drawn_roads
            .insert(road.id.clone(), road.points.clone());
        road.points = vec![
            (0.0, -10.0),
            (60.0, -10.0),
            (100.0, 5.0),
            (140.0, -10.0),
            (200.0, -10.0),
        ];
        let joined = join_rails(&roads, &rails);
        assert_eq!(of_kind(&joined, (LineKind::Road, LineKind::Rail)).len(), 0);
        assert_ne!(false_rail_crossings(&roads, &rails).len(), 0);
    }

    #[test]
    fn a_false_crossing_on_a_part_cut_by_a_span_is_still_none() {
        // the widened rail swings across the road beside it at x = 100; a span cuts the rail at x = 20..40, so that the
        // swing lies on the part after it ("<id>/after0"), which must still know its OpenStreetMap line
        let (roads, rails) = graph_with_moved_rail(&[(0.0, -10.0), (200.0, -10.0)], &LINE, &SWING);
        let cut = rails_with_bridge_spans(
            &rails,
            &[BridgeSpan {
                stretch: 0,
                from_m: 20.0,
                to_m: 40.0,
            }],
        );
        assert!(cut.stretches.iter().any(|s| s.id.ends_with("/after0")));
        let joined = join_rails(&roads, &cut);
        assert_eq!(of_kind(&joined, (LineKind::Road, LineKind::Rail)).len(), 0);
        assert_ne!(false_rail_crossings(&roads, &cut).len(), 0);
    }
}

#[test]
fn a_bridge_keeps_the_rail_clearance_over_a_railway_but_a_road_clearance_over_an_abandoned_one() {
    use naves_core::profile::{BRIDGE_CLEARANCE_M, clearance_wanted, involves_rail};
    use naves_core::rail::RAIL_CLEARANCE_M;
    let graph = build_graph(&[
        rail(10, &[1, 2], &[(0.0, 0.0), (100.0, 0.0)]),
        road(20, &[7, 8], &[(50.0, -50.0), (50.0, 50.0)]),
    ]);
    let road = graph
        .stretches
        .iter()
        .find(|s| s.family == Family::Asf3)
        .unwrap()
        .clone();
    let mut line = graph
        .stretches
        .iter()
        .find(|s| s.family == Family::Rail)
        .unwrap()
        .clone();
    assert!((clearance_wanted(&road, &line) - RAIL_CLEARANCE_M).abs() < 1e-9);
    assert!(involves_rail(&road, &line));
    line.path = true;
    assert!((clearance_wanted(&road, &line) - BRIDGE_CLEARANCE_M).abs() < 1e-9);
    assert!(!involves_rail(&road, &line));
}

#[test]
fn the_models_of_the_trackside_objects_are_paths_into_the_rail_archives() {
    // binarize opens an object by the path of its model on its P: drive; a bare class name is "Cannot open object"
    use naves_core::rail::{
        CROSSING_BARRIER, CROSSING_BLOCK_10, CROSSING_BLOCK_25, CROSSING_BLOCK_SMALL,
        LINE_BREAK_MODEL, LINE_BREAK_SMALL_MODEL, PLATFORM_SEGMENT_MODEL, PLATFORM_START_MODEL,
        SIGNAL_MODEL,
    };
    for model in [
        CROSSING_BARRIER,
        CROSSING_BLOCK_10,
        CROSSING_BLOCK_25,
        CROSSING_BLOCK_SMALL,
        LINE_BREAK_MODEL,
        LINE_BREAK_SMALL_MODEL,
        PLATFORM_SEGMENT_MODEL,
        PLATFORM_START_MODEL,
        SIGNAL_MODEL,
    ] {
        assert!(
            model.starts_with("dz\\structures\\rail\\misc\\")
                || model.starts_with("dz\\structures_bliss\\rail\\misc\\"),
            "{model}"
        );
        assert!(
            std::path::Path::new(model)
                .extension()
                .is_some_and(|e| e == "p3d")
                && model == model.to_lowercase(),
            "{model}"
        );
    }
}

mod crossing_bed {
    use naves_core::profile::RoadStrip;
    use naves_core::railbed::{Raise, raise_at_crossings};

    fn strip() -> RoadStrip {
        RoadStrip {
            slots: vec![0, 1],
            joints: vec![(0.0, 0.0, 100.0), (50.0, 0.0, 100.0), (100.0, 0.0, 100.0)],
            bridge: vec![],
            junction: vec![],
            side_slope: vec![0.1, 0.2],
            half_width: 2.5,
            rank: 5,
        }
    }

    #[test]
    fn the_bed_is_raised_over_the_length_of_the_crossing_block_and_ramps_down_at_its_own_height() {
        // R50: four joints, the ramps start at the segment's own height `half_m + ramp_m` from the crossing and the raised joints
        // stand `half_m` from it; a ramp is never steeper than the fill slope
        let raised = raise_at_crossings(
            &[strip()],
            &[Raise {
                at: (70.0, 0.0),
                half_m: 6.0,
                rise: 0.558,
                ramp_m: 0.558 / naves_core::rail::RAIL_FILL_SLOPE,
            }],
            &|_, _| true,
        );
        let joints = &raised[0].joints;
        let heights: Vec<(f64, f64)> = joints
            .iter()
            .map(|j| {
                (
                    (j.0 * 1000.0).round() / 1000.0,
                    (j.2 * 1000.0).round() / 1000.0,
                )
            })
            .collect();
        assert_eq!(
            heights,
            [
                (0.0, 100.0),
                (50.0, 100.0),
                (62.884, 100.0),
                (64.0, 100.558),
                (76.0, 100.558),
                (77.116, 100.0),
                (100.0, 100.0)
            ]
        );
        // the segments follow the joints, each of the road it was part of
        assert_eq!(raised[0].slots, [0, 1, 1, 1, 1, 1]);
        assert_eq!(raised[0].side_slope, [0.1, 0.2, 0.2, 0.2, 0.2, 0.2]);
        for pair in joints.windows(2) {
            let grade = (pair[1].2 - pair[0].2).abs() / (pair[1].0 - pair[0].0);
            assert!(
                grade <= naves_core::rail::RAIL_FILL_SLOPE + 1e-9,
                "{pair:?}"
            );
        }
        // a crossing off the strip changes nothing, and neither does one on a segment the filter refuses
        let far = raise_at_crossings(
            &[strip()],
            &[Raise {
                at: (70.0, 30.0),
                half_m: 6.0,
                rise: 0.558,
                ramp_m: 1.2,
            }],
            &|_, _| true,
        );
        assert_eq!(far[0], strip());
        let refused = raise_at_crossings(
            &[strip()],
            &[Raise {
                at: (70.0, 0.0),
                half_m: 6.0,
                rise: 0.558,
                ramp_m: 1.2,
            }],
            &|_, slot| slot == 0,
        );
        assert_eq!(refused[0], strip());
    }

    #[test]
    fn a_raise_reaches_over_the_joints_of_the_strip_and_a_crossing_at_a_joint_is_found() {
        // a crossing 0.2 m from a joint, with a raise longer than the segments: every joint within `half_m` is raised, the ones on the
        // ramp in part, none beyond it
        let strip = RoadStrip {
            slots: vec![0, 1, 2, 3],
            joints: vec![
                (0.0, 0.0, 10.0),
                (10.0, 0.0, 10.0),
                (20.0, 0.0, 10.0),
                (30.0, 0.0, 10.0),
                (40.0, 0.0, 10.0),
            ],
            bridge: vec![],
            junction: vec![],
            side_slope: vec![],
            half_width: 3.0,
            rank: 3,
        };
        let raised = raise_at_crossings(
            &[strip],
            &[Raise {
                at: (20.2, 2.5),
                half_m: 4.0,
                rise: 0.4,
                ramp_m: 8.0,
            }],
            &|_, _| true,
        );
        let heights: Vec<(f64, f64)> = raised[0]
            .joints
            .iter()
            .map(|j| {
                (
                    (j.0 * 1000.0).round() / 1000.0,
                    (j.2 * 1000.0).round() / 1000.0,
                )
            })
            .collect();
        assert_eq!(
            heights,
            [
                (0.0, 10.0),
                (8.2, 10.0),
                (10.0, 10.09),
                (16.2, 10.4),
                (20.0, 10.4),
                (24.2, 10.4),
                (30.0, 10.11),
                (32.2, 10.0),
                (40.0, 10.0)
            ]
        );
        assert_eq!(raised[0].slots, [0, 0, 1, 1, 2, 2, 3, 3]);
    }
}

mod chord_levels {
    use naves_core::profile::RoadStrip;
    use naves_core::roadfit::Pose;
    use naves_core::roadplace::{PlacedKind, PlacedRoad, Slot, rail_levels};

    #[test]
    fn a_piece_takes_its_height_and_grade_from_its_own_two_ends_whatever_joints_lie_between() {
        // R50: a joint inserted inside a piece (a raise, a junction patch) does not pitch the piece: its grade is the chord from its
        // start to its end, its height at the origin the chord's there (the mean of the ends at the middle)
        let pose = |x: f64| Pose {
            x,
            y: 0.0,
            heading: std::f64::consts::FRAC_PI_2,
        };
        let piece = PlacedRoad {
            slot: Slot {
                stretch: "r".to_string(),
                index: 0,
            },
            kind: PlacedKind::Piece,
            family: naves_core::catalog::Family::Rail,
            drivable: false,
            model: "m".to_string(),
            origin: pose(12.5),
            start: pose(0.0),
            end: pose(25.0),
            width: 5.0,
            scale: 1.0,
            abreast: 1,
        };
        // a strip whose piece is split at 12.3 m and 12.7 m, the middle raised by half a metre
        let strip = RoadStrip {
            slots: vec![0, 0, 0],
            joints: vec![
                (0.0, 0.0, 100.0),
                (12.3, 0.0, 100.8),
                (12.7, 0.0, 100.8),
                (25.0, 0.0, 100.5),
            ],
            bridge: vec![],
            junction: vec![],
            side_slope: vec![],
            half_width: 2.5,
            rank: 5,
        };
        let levels = rail_levels(std::slice::from_ref(&piece), &[strip]);
        let level = levels[0].unwrap();
        assert!((level.grade - 0.02).abs() < 1e-9, "{level:?}");
        assert!((level.height - 100.25).abs() < 1e-9, "{level:?}");
    }
}

#[test]
fn rail_fits_are_unchanged_by_the_thread_count() {
    use naves_core::catalog::testing::synthetic_catalog;
    use naves_core::railwiden::place_widened_rails;
    use std::collections::BTreeSet;

    // A synthetic rail network with a switch, a branch, and a wide curve.
    let mut features = vec![
        rail(10, &[1, 2], &[(0.0, 0.0), (300.0, 0.0)]),
        rail(11, &[2, 3], &[(300.0, 0.0), (600.0, 0.0), (900.0, 120.0)]),
        rail(12, &[2, 4], &[(300.0, 0.0), (450.0, 21.1), (650.0, 140.0)]),
    ];
    let mut curve_pts = Vec::new();
    let mut curve_nodes = Vec::new();
    for step in 0..=30 {
        let a = f64::from(step) * 2.0_f64.to_radians();
        curve_pts.push((900.0 + 180.0 * a.sin(), 120.0 + 180.0 * (1.0 - a.cos())));
        curve_nodes.push(if step == 0 { 3 } else { 100 + i64::from(step) });
    }
    features.push(rail(13, &curve_nodes, &curve_pts));

    let stretches = build_graph(&features).stretches;
    let strict = BTreeSet::new();

    let run = |threads: usize| {
        let catalog = synthetic_catalog();
        rayon::ThreadPoolBuilder::new()
            .num_threads(threads)
            .build()
            .unwrap()
            .install(|| {
                place_widened_rails(
                    &catalog,
                    &stretches,
                    &|_| false,
                    &|_| false,
                    &|_| false,
                    &strict,
                    &[],
                )
            })
    };

    let one = run(1);
    let two = run(2);
    let three = run(3);
    assert_eq!(one, two);
    assert_eq!(one, three);
}

/// The class is read on the line of the uncut graph that the piece was cut from, also where that line was already a
/// piece there: of a bridge on an embankment (`/after`) or of an abandoned line cut at water (`/after0`).
#[test]
fn the_class_of_a_cut_piece_is_read_on_the_uncut_line_it_came_from() {
    use naves_core::heightmap::Heightmap;
    use naves_core::rail::{RailCrossing, classify_crossings, classify_crossings_of};
    let ground = Heightmap {
        size: 256,
        cell_m: 2.0,
        h: (0..256 * 256)
            .map(|i| if (i % 256) < 115 { 90.0 } else { 100.0 })
            .collect(),
    };
    let feat = |way: i64, tags: &[(&str, &str)], nodes: &[i64], points: &[(f64, f64)]| {
        naves_core::features::Feature {
            id: format!("osm/way/{way}/0"),
            way_id: way,
            source: naves_core::features::Source::Osm,
            kind: naves_core::features::classify(
                &tags
                    .iter()
                    .map(|(a, b)| ((*a).to_string(), (*b).to_string()))
                    .collect(),
            )
            .unwrap(),
            points: points.to_vec(),
            nodes: nodes.to_vec(),
        }
    };
    for suffix in ["after", "after0"] {
        let mut graph = naves_core::roadnet::build_graph(&[
            feat(
                1,
                &[("highway", "tertiary"), ("bridge", "yes")],
                &[1, 2],
                &[(100.0, 250.0), (220.0, 250.0)],
            ),
            feat(
                3,
                &[("highway", "tertiary")],
                &[2, 3],
                &[(220.0, 250.0), (400.0, 250.0)],
            ),
            feat(
                2,
                &[("railway", "rail")],
                &[5, 6],
                &[(320.0, 100.0), (320.0, 400.0)],
            ),
        ]);
        let bridge = graph.stretches.iter().position(|s| s.bridge).unwrap();
        let after = graph
            .stretches
            .iter()
            .position(|s| !s.bridge && s.id.starts_with('3'))
            .unwrap();
        let id = graph.stretches[bridge].id.clone();
        graph.stretches[after].id = format!("{id}/{suffix}");
        let plain = classify_crossings(&graph, &ground, &[], &[]);
        let of = classify_crossings_of(&graph, Some(&graph), &ground, &[], &[]);
        assert_eq!(plain, of, "{suffix}");
        assert!(
            matches!(of.as_slice(), [RailCrossing::Level { .. }]),
            "{suffix}: {of:?}"
        );
    }
}
