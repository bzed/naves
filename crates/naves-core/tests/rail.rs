// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Railways in the road graph: stretches between switches, the cut at the map's edge, the clean-up that leaves them
//! alone, and the crossings of roads and rails.

#![expect(
    clippy::unwrap_used,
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

// ---------------------------------------------------------------------------------------------------------------
// Task 5: the catalog-driven fit
// ---------------------------------------------------------------------------------------------------------------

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
    fn rail_straights_close_within_the_closure_on_any_length() {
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
        let mut catalog = synthetic_catalog();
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
        catalog.warn(String::new());
    }

    #[test]
    fn the_same_rail_line_gives_the_same_pieces() {
        let catalog = synthetic_catalog();
        let path = circle(200.0, 60);
        let a = place_rail_stretch(&catalog, Family::Rail, false, &path);
        let b = place_rail_stretch(&catalog, Family::Rail, false, &path);
        assert_eq!(a, b);
    }
}
