// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The roads and railways are cut once for all their bridges, over rivers, dips and each other (water plan Task 7).

#![cfg(unix)]
#![expect(clippy::unwrap_used, reason = "test code fails loudly")]

mod common;

use std::collections::BTreeSet;

use common::{project_on, quiet, setup};
use naves_core::project::HeightSolve;
use naves_core::validate::Rule;
use naves_export::generate::{Generated, Stages, generate_with};

/// A way of the fixtures: its id, nodes and tags.
type Way = (i64, Vec<i64>, Vec<(&'static str, &'static str)>);

fn built(
    ground: impl Fn(f64, f64) -> f64,
    nodes: &[(i64, f64, f64)],
    ways: &[Way],
    solve: HeightSolve,
) -> Generated {
    let (_dir, env, proj) = setup();
    let mut p = project_on(&proj, ground, nodes, ways);
    p.roads.height_solve = solve;
    let stages = Stages {
        water: true,
        rail: true,
        ..Stages::NO_PLANTS
    };
    generate_with(&proj, &p, &env.tools(), stages, &quiet).unwrap()
}

fn assert_unique(built: &Generated) {
    let mut ids = BTreeSet::new();
    for object in &built.objects {
        if let Some(id) = &object.id {
            assert!(ids.insert(format!("{id:?}")), "two objects of {id:?}");
        }
    }
    let spans: BTreeSet<&str> = built.spans.iter().map(|s| s.id.as_str()).collect();
    assert_eq!(spans.len(), built.spans.len(), "{:?}", built.spans);
}

fn river() -> Way {
    (11, vec![3, 4], vec![("waterway", "river")])
}

const RIVER_NODES: [(i64, f64, f64); 2] = [(3, 700.0, 200.0), (4, 700.0, 800.0)];

#[test]
fn a_dip_and_a_river_of_one_road_get_a_bridge_each_at_its_own_height() {
    // a dip 16 m deep at x = 350 and, on ground 8 m higher, a river at x = 700
    let ground = |x: f64, _: f64| {
        let ramp = ((x - 520.0) / 100.0).clamp(0.0, 1.0) * 8.0;
        ramp - (20.0 * (1.0 - (x - 350.0).abs() / 20.0)).clamp(0.0, 16.0)
    };
    let mut nodes = vec![(1, 100.0, 500.0), (2, 900.0, 500.0)];
    nodes.extend(RIVER_NODES);
    let ways = [(10, vec![1, 2], vec![("highway", "tertiary")]), river()];
    let built = built(ground, &nodes, &ways, HeightSolve::Joints);
    assert_unique(&built);
    let dip = built.spans.iter().find(|s| s.at.0 < 500.0).unwrap();
    let over = built.spans.iter().find(|s| s.at.0 > 500.0).unwrap();
    // the bridge over the dip keeps what the dip round made of it: only the one over the river is fitted
    assert_eq!(built.bridges.len(), 1, "{:?}", built.bridges);
    assert!(dip.deck < 501.0, "{dip:?}");
    assert!(over.deck > 507.0, "{over:?}");
}

#[test]
fn a_bend_at_a_node_beside_the_river_leaves_no_gap_in_the_bridge() {
    let mut nodes = vec![(1, 300.0, 500.0), (2, 503.0, 500.0), (5, 700.0, 540.0)];
    nodes.extend([(3, 500.0, 200.0), (4, 500.0, 800.0)]);
    let ways = [
        (10, vec![1, 2], vec![("highway", "tertiary")]),
        (12, vec![2, 5], vec![("highway", "residential")]),
        river(),
    ];
    let built = built(|_, _| 0.0, &nodes, &ways, HeightSolve::Joints);
    assert_unique(&built);
    assert_eq!(built.spans.len(), 1, "{:?}", built.spans);
}

#[test]
fn a_bridge_over_a_railway_and_the_river_beside_it_is_one() {
    // the railway in a 5 m cut 13 m from the river
    let ground = |x: f64, _: f64| -(5.0 - ((x - 687.0).abs() - 4.0).max(0.0) * 1.5).clamp(0.0, 5.0);
    let mut nodes = vec![
        (1, 300.0, 500.0),
        (2, 900.0, 500.0),
        (5, 687.0, 200.0),
        (6, 687.0, 800.0),
    ];
    nodes.extend(RIVER_NODES);
    let ways = [
        (10, vec![1, 2], vec![("highway", "tertiary")]),
        (12, vec![5, 6], vec![("railway", "rail")]),
        river(),
    ];
    for solve in [HeightSolve::Joints, HeightSolve::Grid] {
        let built = built(ground, &nodes, &ways, solve);
        assert_unique(&built);
        assert_eq!(built.spans.len(), 1, "{solve:?}: {:?}", built.spans);
        let span = built.spans.first().unwrap();
        let half = span.length / 2.0;
        assert!(
            span.at.0 - half < 685.0 && span.at.0 + half > 707.0,
            "{solve:?}: {span:?}"
        );
        assert!(
            built
                .violations
                .iter()
                .all(|v| v.rule != Rule::RailLevelCrossingStep),
            "{solve:?}"
        );
    }
}

#[test]
fn a_railway_bridge_over_a_road_stays_and_one_that_ends_in_the_river_is_told() {
    // a road in a 6 m cut under the track, the river beside it, and the track ending just past the river
    let ground = |x: f64, _: f64| -(6.0 - ((x - 678.0).abs() - 5.0).max(0.0) * 1.5).clamp(0.0, 6.0);
    let mut nodes = vec![
        (1, 300.0, 500.0),
        (2, 714.0, 500.0),
        (5, 678.0, 300.0),
        (6, 678.0, 700.0),
    ];
    nodes.extend(RIVER_NODES);
    let ways = [
        (10, vec![1, 2], vec![("railway", "rail")]),
        (12, vec![5, 6], vec![("highway", "tertiary")]),
        river(),
    ];
    let built = built(ground, &nodes, &ways, HeightSolve::Joints);
    let over_road = built.objects.iter().any(|o| {
        o.model.to_lowercase().contains("bridge") && (o.x - 678.0).hypot(o.y - 495.0) < 20.0
    });
    assert!(over_road, "the bridge over the road is gone");
    assert!(
        built
            .violations
            .iter()
            .any(|v| v.rule == Rule::RailBridgeNotBuilt),
        "{:?}",
        built.violations
    );
}

#[test]
fn a_level_crossing_beside_a_river_stays_level_with_its_block_and_barriers() {
    // both lines run over a hump 6 m high whose top is 18 m from the river: the road's piece beside the river is
    // short, and the ground the lines keep around the crossing is still the one of the whole road
    let ground = |x: f64, y: f64| (6.0 * (1.0 - (x - 682.0).hypot(y - 500.0) / 14.0)).max(0.0);
    let mut nodes = vec![
        (1, 300.0, 500.0),
        (2, 900.0, 500.0),
        (5, 682.0, 300.0),
        (6, 682.0, 700.0),
    ];
    nodes.extend(RIVER_NODES);
    let ways = [
        (10, vec![1, 2], vec![("highway", "tertiary")]),
        (12, vec![5, 6], vec![("railway", "rail")]),
        river(),
    ];
    let built = built(ground, &nodes, &ways, HeightSolve::Joints);
    let count = |model: &str| built.objects.iter().filter(|o| o.model == model).count();
    assert_eq!(count(naves_core::rail::CROSSING_BLOCK_10), 1);
    assert_eq!(count(naves_core::rail::CROSSING_BARRIER), 2);
}

#[test]
fn a_bridge_of_two_ways_over_a_river_covers_the_crossing_of_either() {
    // the river runs under the second of the two bridge ways
    let mut nodes = vec![
        (1, 300.0, 500.0),
        (9, 670.0, 500.0),
        (10, 694.0, 500.0),
        (11, 724.0, 500.0),
        (2, 900.0, 500.0),
    ];
    nodes.extend(RIVER_NODES);
    let road = vec![("highway", "tertiary")];
    let bridge = vec![("highway", "tertiary"), ("bridge", "yes")];
    let ways = [
        (10, vec![1, 9], road.clone()),
        (12, vec![9, 10], bridge.clone()),
        (13, vec![10, 11], bridge),
        (14, vec![11, 2], road),
        river(),
    ];
    let (_dir, env, proj) = setup();
    let p = project_on(&proj, |_, _| 0.0, &nodes, &ways);
    let lines = std::cell::RefCell::new(Vec::new());
    let stages = Stages {
        water: true,
        rail: true,
        ..Stages::NO_PLANTS
    };
    generate_with(&proj, &p, &env.tools(), stages, &|line| {
        lines.borrow_mut().push(line.to_string());
    })
    .unwrap();
    // nothing is taken from the river: no culvert under the bridge
    let lines = lines.into_inner();
    let report = lines
        .iter()
        .find(|l| l.starts_with("Water crossings:"))
        .unwrap();
    assert!(report.contains(" 0 spans"), "{report}");
}

#[test]
fn a_bridge_over_a_road_beyond_a_river_bridge_is_marked_placed_over_it() {
    // the lower road is cut for its own bridge over the river at y = 700; the piece under the upper bridge is one of
    // those the cut made
    let mut nodes = vec![
        (1, 300.0, 500.0),
        (9, 370.0, 500.0),
        (10, 430.0, 500.0),
        (2, 700.0, 500.0),
        (5, 400.0, 900.0),
        (6, 400.0, 200.0),
    ];
    nodes.extend([(3, 200.0, 700.0), (4, 600.0, 700.0)]);
    let ways = [
        (10, vec![1, 9], vec![("highway", "tertiary")]),
        (
            12,
            vec![9, 10],
            vec![("highway", "tertiary"), ("bridge", "yes"), ("layer", "1")],
        ),
        (13, vec![10, 2], vec![("highway", "tertiary")]),
        (14, vec![5, 6], vec![("highway", "residential")]),
        (11, vec![3, 4], vec![("waterway", "river")]),
    ];
    // the lower road runs in a cut under the upper one
    let ground = |x: f64, y: f64| {
        let along = ((150.0 - (y - 500.0).abs()) / 100.0).clamp(0.0, 1.0);
        -along * (14.0 - ((x - 400.0).abs() - 5.0).max(0.0) * 1.5).clamp(0.0, 14.0)
    };
    let built = built(ground, &nodes, &ways, HeightSolve::Joints);
    let upper = built.bridges.iter().find(|b| !b.added).unwrap();
    assert_eq!(upper.below.len(), 1, "{upper:?}");
    assert!(upper.below[0].placed, "{:?}", upper.below);
}

#[test]
fn the_bridges_are_listed_by_their_stretch_and_the_added_ones_are_marked() {
    let mut nodes = vec![
        (1, 300.0, 500.0),
        (2, 900.0, 500.0),
        (5, 300.0, 700.0),
        (6, 690.0, 700.0),
        (7, 710.0, 700.0),
        (8, 900.0, 700.0),
    ];
    nodes.extend(RIVER_NODES);
    let road = vec![("highway", "tertiary")];
    let ways = [
        (10, vec![1, 2], road.clone()),
        (20, vec![5, 6], road.clone()),
        (
            21,
            vec![6, 7],
            vec![("highway", "tertiary"), ("bridge", "yes")],
        ),
        (22, vec![7, 8], road),
        river(),
    ];
    let built = built(|_, _| 0.0, &nodes, &ways, HeightSolve::Joints);
    let listed: Vec<(&str, bool)> = built
        .bridges
        .iter()
        .map(|b| (b.stretch.as_str(), b.added))
        .collect();
    assert_eq!(listed.len(), 2, "{listed:?}");
    assert!(listed[0].0 < listed[1].0, "{listed:?}");
    assert!(listed[0].1 && !listed[1].1, "{listed:?}");
}

#[test]
fn a_bridge_over_a_railway_stays_where_the_river_beside_it_gets_a_causeway() {
    // the road ends 8 m past the river, so no bridge fits there; the bridge over the railway in its cut beside the
    // river is laid all the same
    let ground = |x: f64, _: f64| -(6.0 - ((x - 689.0).abs() - 4.0).max(0.0) * 1.5).clamp(0.0, 6.0);
    let mut nodes = vec![
        (1, 300.0, 500.0),
        (2, 708.0, 500.0),
        (5, 689.0, 300.0),
        (6, 689.0, 700.0),
    ];
    nodes.extend(RIVER_NODES);
    let ways = [
        (10, vec![1, 2], vec![("highway", "tertiary")]),
        (12, vec![5, 6], vec![("railway", "rail")]),
        river(),
    ];
    let built = built(ground, &nodes, &ways, HeightSolve::Joints);
    assert!(
        built
            .violations
            .iter()
            .any(|v| v.rule == Rule::RoadOverWater),
        "{:?}",
        built.violations
    );
    assert!(
        built.spans.iter().any(|s| (s.at.0 - 689.0).abs() < 10.0),
        "no bridge over the railway: {:?}",
        built.spans
    );
}

#[test]
fn a_bridge_over_the_river_joined_of_two_ways_is_no_causeway_for_the_second() {
    // three ways meet on the bed, before the middle of the river: the bridge over it is one, its pieces on the
    // first way, and the river is crossed on the third
    let mut nodes = vec![
        (1, 300.0, 500.0),
        (9, 696.0, 500.0),
        (8, 698.5, 500.0),
        (2, 900.0, 500.0),
    ];
    nodes.extend(RIVER_NODES);
    let ways = [
        (10, vec![1, 9], vec![("highway", "tertiary")]),
        (12, vec![9, 8], vec![("highway", "residential")]),
        (13, vec![8, 2], vec![("highway", "unclassified")]),
        river(),
    ];
    let built = built(|_, _| 0.0, &nodes, &ways, HeightSolve::Joints);
    assert_eq!(built.bridges.len(), 1, "{:?}", built.bridges);
    assert!(
        built
            .violations
            .iter()
            .all(|v| v.rule != Rule::RoadOverWater),
        "{:?}",
        built.violations
    );
}

#[test]
fn the_grid_solve_keeps_the_deck_of_a_dirt_track_half_a_metre_over_the_water() {
    // a dirt track's bridge is so shallow that only the water's row of the grid solve holds its deck up
    let mut nodes = vec![(1, 300.0, 500.0), (2, 900.0, 500.0)];
    nodes.extend(RIVER_NODES);
    let ways = [(10, vec![1, 2], vec![("highway", "track")]), river()];
    let built = built(|_, _| 0.0, &nodes, &ways, HeightSolve::Grid);
    for finding in built
        .violations
        .iter()
        .filter(|v| v.rule == Rule::WaterClearance)
    {
        let stands: f64 = finding
            .message
            .split_once(" stands ")
            .and_then(|(_, rest)| rest.split_once(" m"))
            .map(|(number, _)| number.parse().unwrap())
            .unwrap();
        assert!(stands >= 0.45, "{}", finding.message);
    }
}

/// A side road ends on a road a little before the river: less road than the shortest piece is left between the
/// junction and the added bridge. The bridge starts at the junction, and no gap stays.
#[test]
fn an_added_bridge_beside_a_junction_leaves_no_gap() {
    let mut nodes = vec![
        (1, 678.0, 500.0),
        (2, 900.0, 500.0),
        (5, 678.0, 300.0),
        (6, 678.0, 700.0),
    ];
    nodes.extend(RIVER_NODES);
    let ways = [
        (12, vec![5, 1, 6], vec![("highway", "secondary")]),
        river(),
        (10, vec![1, 2], vec![("highway", "tertiary")]),
    ];
    let built = built(|_, _| 0.0, &nodes, &ways, HeightSolve::Joints);
    assert!(built.bridges.iter().any(|f| f.added), "{:?}", built.bridges);
    let gaps: Vec<_> = built
        .violations
        .iter()
        .filter(|v| v.rule == Rule::RoadGap)
        .collect();
    assert!(gaps.is_empty(), "{gaps:?}");
}
