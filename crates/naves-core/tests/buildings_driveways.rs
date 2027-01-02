// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The driveways the buildings cut at their walls (design 6.7): a building stands up to 60 m from its place, so a
//! driveway the plan keeps can run through a house.

#![expect(clippy::unwrap_used, reason = "test code; failing loudly is the point")]

use naves_core::buildings::network::{Extent, RoadChanges, cut_at_walls, cut_driveways};
use naves_core::features::{Feature, FeatureKind, Source};
use naves_core::roadnet::polyline_length;
use naves_core::surround::{BuiltLine, LineKind};

/// A painted path from `points`: a driveway of a lot when `street`, a footpath otherwise.
fn path(id: &str, street: bool, points: &[(f64, f64)]) -> Feature {
    Feature {
        id: id.to_string(),
        way_id: 40,
        source: Source::Osm,
        kind: FeatureKind::Path {
            width_m: 3.0,
            street,
            trackbed: false,
            paving: None,
        },
        points: points.to_vec(),
        nodes: (1..=points.len())
            .map(|n| i64::try_from(n).unwrap())
            .collect(),
    }
}

/// The outline of a building, as its four corners.
fn square(x0: f64, y0: f64, x1: f64, y1: f64) -> Vec<(f64, f64)> {
    vec![(x0, y0), (x1, y0), (x1, y1), (x0, y1)]
}

/// A road from south to north at x: the road end of a driveway that starts there.
fn road(x: f64) -> Vec<BuiltLine> {
    vec![BuiltLine {
        id: "osm/way/11".to_string(),
        kind: LineKind::Road,
        original: vec![(x, -100.0), (x, 100.0)],
        built: vec![vec![(x, -100.0), (x, 100.0)]],
        half_width_m: 3.0,
        unpaved: false,
        main: false,
    }]
}

/// What is left of the only driveway after the cut: its points, its nodes and its length; and how many driveways the
/// cut says it cut.
type Left = (Vec<(f64, f64)>, Vec<i64>, f64);

fn cut(
    features: &mut Vec<Feature>,
    walls: &[Vec<(f64, f64)>],
    roads: &[BuiltLine],
) -> (Left, usize) {
    let outlines: Vec<&[(f64, f64)]> = walls.iter().map(Vec::as_slice).collect();
    let cuts = cut_at_walls(features, &outlines, roads);
    // a driveway that goes counts as one the walls took
    let cut = cuts.cut + cuts.gone;
    let Some(feature) = features.first() else {
        return ((Vec::new(), Vec::new(), 0.0), cut);
    };
    let length = polyline_length(&feature.points);
    ((feature.points.clone(), feature.nodes.clone(), length), cut)
}

#[test]
fn a_driveway_through_a_house_keeps_from_the_road_to_the_wall() {
    let mut features = vec![path("p", true, &[(0.0, 0.0), (100.0, 0.0)])];
    let house = square(40.0, -5.0, 60.0, 5.0);
    let ((points, nodes, length), cut) = cut(&mut features, &[house], &road(0.0));
    assert_eq!(cut, 1, "one driveway is cut");
    assert_eq!(points, vec![(0.0, 0.0), (40.0, 0.0)], "{points:?}");
    assert!((length - 40.0).abs() < 1e-9, "{length}");
    // the end of the feature keeps its own node, the wall gets one of its own
    assert_eq!(nodes.first(), Some(&1));
    assert!(
        nodes.last().is_some_and(|n| *n < -1_000_000),
        "the wall is no node of the way: {nodes:?}"
    );
}

#[test]
fn one_that_ends_inside_a_house_is_cut_at_its_wall() {
    // the last point of the driveway is inside the house
    let mut features = vec![path("p", true, &[(0.0, 0.0), (70.0, 0.0)])];
    let house = square(60.0, -5.0, 80.0, 5.0);
    let ((points, _, length), cut) = cut(&mut features, &[house], &road(0.0));
    assert_eq!(cut, 1, "one driveway is cut");
    assert_eq!(points, vec![(0.0, 0.0), (60.0, 0.0)], "{points:?}");
    assert!((length - 60.0).abs() < 1e-9, "{length}");
}

#[test]
fn one_whose_road_end_stands_in_a_house_goes() {
    let mut features = vec![path("p", true, &[(0.0, 0.0), (100.0, 0.0)])];
    let house = square(-5.0, -5.0, 5.0, 5.0);
    let ((points, _, length), cut) = cut(&mut features, &[house], &road(0.0));
    assert_eq!(cut, 1, "one driveway is cut");
    assert!(points.is_empty(), "{points:?}");
    assert!(length.abs() < 1e-9, "{length}");
}

#[test]
fn less_than_two_metres_at_the_road_goes_too() {
    let mut features = vec![path("p", true, &[(0.0, 0.0), (100.0, 0.0)])];
    // the wall stands 1.5 m from the road
    let house = square(1.5, -5.0, 20.0, 5.0);
    let ((points, _, _), cut) = cut(&mut features, &[house], &road(0.0));
    assert_eq!(cut, 1, "one driveway is cut");
    assert!(points.is_empty(), "{points:?}");
}

#[test]
fn of_two_houses_the_first_wall_counts() {
    let mut features = vec![path("p", true, &[(0.0, 0.0), (100.0, 0.0)])];
    let first = square(70.0, -5.0, 80.0, 5.0);
    let second = square(30.0, -5.0, 40.0, 5.0);
    let ((points, _, length), cut) = cut(&mut features, &[first, second], &road(0.0));
    assert_eq!(cut, 1, "one driveway is cut");
    assert_eq!(points, vec![(0.0, 0.0), (30.0, 0.0)], "{points:?}");
    assert!((length - 30.0).abs() < 1e-9, "{length}");
}

#[test]
fn a_bend_inside_the_house_is_cut_where_it_enters() {
    // a driveway that turns inside the house
    let mut features = vec![path("p", true, &[(0.0, 0.0), (50.0, 0.0), (50.0, 40.0)])];
    let house = square(40.0, -5.0, 60.0, 20.0);
    let ((points, _, length), cut) = cut(&mut features, &[house], &road(0.0));
    assert_eq!(cut, 1, "one driveway is cut");
    assert_eq!(points, vec![(0.0, 0.0), (40.0, 0.0)], "{points:?}");
    assert!((length - 40.0).abs() < 1e-9, "{length}");
}

#[test]
fn drawn_from_the_house_to_the_road_the_part_at_the_road_stays() {
    // the plan's driveway is drawn from the house towards the road: its road end is the last point
    let mut features = vec![path("p", true, &[(100.0, 0.0), (0.0, 0.0)])];
    let house = square(40.0, -5.0, 60.0, 5.0);
    let ((points, _, length), cut) = cut(&mut features, &[house], &road(0.0));
    assert_eq!(cut, 1, "one driveway is cut");
    assert_eq!(points, vec![(40.0, 0.0), (0.0, 0.0)], "{points:?}");
    assert!((length - 40.0).abs() < 1e-9, "{length}");
}

#[test]
fn one_that_touches_only_the_corner_stays_whole() {
    // the driveway passes the corner of the house and runs outside it
    let mut features = vec![path("p", true, &[(0.0, 0.0), (30.0, 30.0), (100.0, 100.0)])];
    let house = square(30.0, 0.0, 60.0, 30.0);
    let ((points, _, length), cut) = cut(&mut features, &[house], &road(0.0));
    assert_eq!(cut, 0, "a corner is no wall to cut at");
    assert_eq!(points.len(), 3, "{points:?}");
    assert!((length - (30.0_f64.hypot(30.0) + 70.0_f64.hypot(70.0))).abs() < 1e-9);
}

#[test]
fn a_footpath_through_a_house_stays() {
    let mut features = vec![path("f", false, &[(0.0, 0.0), (100.0, 0.0)])];
    let house = square(40.0, -5.0, 60.0, 5.0);
    let ((points, _, length), cut) = cut(&mut features, &[house], &road(0.0));
    assert_eq!(cut, 0, "a footpath is no driveway");
    assert_eq!(points.len(), 2, "{points:?}");
    assert!((length - 100.0).abs() < 1e-9, "{length}");
}

#[test]
fn without_a_road_near_the_first_end_is_the_road_end() {
    let mut features = vec![path("p", true, &[(0.0, 0.0), (100.0, 0.0)])];
    let house = square(40.0, -5.0, 60.0, 5.0);
    let ((points, _, length), cut) = cut(&mut features, &[house], &[]);
    assert_eq!(cut, 1, "one driveway is cut");
    assert_eq!(points, vec![(0.0, 0.0), (40.0, 0.0)], "{points:?}");
    assert!((length - 40.0).abs() < 1e-9, "{length}");
}

#[test]
fn without_a_building_nothing_changes() {
    let mut features = vec![path("p", true, &[(0.0, 0.0), (100.0, 0.0)])];
    let ((points, nodes, length), cut) = cut(&mut features, &[], &road(0.0));
    assert_eq!(cut, 0, "no building, nothing to cut");
    assert_eq!(points, vec![(0.0, 0.0), (100.0, 0.0)], "{points:?}");
    assert_eq!(nodes, vec![1, 2], "{nodes:?}");
    assert!((length - 100.0).abs() < 1e-9, "{length}");
}

#[test]
fn a_road_that_is_no_built_road_says_nothing_about_the_ends() {
    // a rail line beside the far end: only a built road counts
    let mut features = vec![path("p", true, &[(0.0, 0.0), (100.0, 0.0)])];
    let house = square(40.0, -5.0, 60.0, 5.0);
    let rail = vec![BuiltLine {
        id: "osm/way/60".to_string(),
        kind: LineKind::Rail,
        original: vec![(100.0, -100.0), (100.0, 100.0)],
        built: vec![vec![(100.0, -100.0), (100.0, 100.0)]],
        half_width_m: 3.0,
        unpaved: false,
        main: false,
    }];
    let ((points, _, length), cut) = cut(&mut features, &[house], &rail);
    assert_eq!(cut, 1, "one driveway is cut");
    assert_eq!(points, vec![(0.0, 0.0), (40.0, 0.0)], "{points:?}");
    assert!((length - 40.0).abs() < 1e-9, "{length}");
}

#[test]
fn the_two_cuts_of_one_driveway_hand_out_ends_of_their_own() {
    // the plan keeps it from 20 m on, so its new start is an end of its own, and a wall cuts it again at 60 m
    let mut features = vec![path("p", true, &[(0.0, 0.0), (100.0, 0.0)])];
    let mut changes = RoadChanges::default();
    changes.driveways.insert(
        "p".to_string(),
        Extent::Cut {
            from_m: 20.0,
            to_m: 100.0,
        },
    );
    cut_driveways(&mut features, &changes);
    let ((points, nodes, _), cut) = cut(&mut features, &[square(60.0, -5.0, 80.0, 5.0)], &[]);
    assert_eq!(cut, 1, "the wall cuts it again");
    assert_eq!(points, vec![(20.0, 0.0), (60.0, 0.0)], "{points:?}");
    let mut ids = nodes.clone();
    ids.sort_unstable();
    ids.dedup();
    assert_eq!(ids.len(), nodes.len(), "one id for both ends: {nodes:?}");
}
