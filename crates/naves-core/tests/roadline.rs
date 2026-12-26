// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! How well the placed roads follow their lines.

#![expect(
    clippy::expect_used,
    clippy::indexing_slicing,
    reason = "test helper code; failing loudly is the point"
)]

mod common;

use common::road_of;
use naves_core::catalog::Family;
use naves_core::catalog::testing::synthetic_catalog;
use naves_core::features::{Feature, FeatureKind};
use naves_core::roadfit::Pose;
use naves_core::roadline::measure;
use naves_core::roadnet::{RoadGraph, build_graph};
use naves_core::roadplace::{PlacedKind, PlacedNetwork, place_network};

/// One road drawn as a way for each part of `line`, every second one a small street, so that each part stays a stretch
/// of its own. Way `n` runs from point `n` to the next; with `closed` the last one ends at the first point.
fn road_in_parts(line: &[(f64, f64)], closed: bool) -> RoadGraph {
    let count = if closed { line.len() } else { line.len() - 1 };
    let parts: Vec<Feature> = (0..count)
        .map(|i| {
            let next = (i + 1) % line.len();
            let id = |n: usize| i64::try_from(n + 1).expect("small");
            let ends = [line[i], line[next]];
            let mut part = road_of(Family::Asf3, id(i), &[id(i), id(next)], &ends);
            if let FeatureKind::Road { small_street, .. } = &mut part.kind {
                *small_street = i % 2 == 1;
            }
            part
        })
        .collect();
    let graph = build_graph(&parts);
    assert_eq!(graph.stretches.len(), count);
    graph
}

/// A network of one piece that belongs to way `way` and runs from `start` to `end` (east, north, heading in degrees).
fn one_piece(
    graph: &RoadGraph,
    way: i64,
    start: (f64, f64, f64),
    end: (f64, f64, f64),
) -> PlacedNetwork {
    let mut net = place_network(graph, &synthetic_catalog()).expect("placed");
    let pose = |(x, y, deg): (f64, f64, f64)| Pose {
        x,
        y,
        heading: deg.to_radians(),
    };
    let mut piece = net
        .roads
        .iter()
        .find(|r| r.kind == PlacedKind::Piece)
        .expect("a piece")
        .clone();
    let prefix = format!("{way}:");
    let stretch = graph.stretches.iter().find(|s| s.id.starts_with(&prefix));
    piece
        .slot
        .stretch
        .clone_from(&stretch.expect("the stretch").id);
    piece.start = pose(start);
    piece.end = pose(end);
    net.roads = vec![piece];
    net
}

#[test]
fn a_road_on_its_line_is_not_off_it_and_leaves_no_line_bare() {
    let line = [(100.0, 100.0), (300.0, 100.0), (400.0, 160.0)];
    // the second road goes on from the first: a piece may reach over the node between them
    let second = [(400.0, 160.0), (500.0, 230.0)];
    let graph = build_graph(&[
        road_of(Family::Asf3, 1, &[1, 2, 3], &line),
        road_of(Family::Asf3, 2, &[3, 4], &second),
    ]);
    let net = place_network(&graph, &synthetic_catalog()).expect("placed");
    let fit = measure(&net, &graph);
    assert!(fit.pieces.len() > 10, "{fit:?}");
    assert_eq!(fit.off_by(4.0), 0, "{fit:?}");
    assert!(fit.bare_m() < 1.0, "{fit:?}");
}

#[test]
fn a_road_that_leaves_its_line_is_measured_with_its_place() {
    let line = [(100.0, 100.0), (400.0, 100.0)];
    let graph = build_graph(&[road_of(Family::Asf3, 1, &[1, 2], &line)]);
    let mut net = place_network(&graph, &synthetic_catalog()).expect("placed");
    let before = net.roads.len();
    // the pieces from 200 to 300 m lie 6 m beside the line, one of them 9 m
    for road in &mut net.roads {
        let middle = f64::midpoint(road.start.x, road.end.x);
        if (200.0..300.0).contains(&middle) {
            let off = if (230.0..250.0).contains(&middle) {
                9.0
            } else {
                6.0
            };
            road.start.y += off;
            road.end.y += off;
        }
    }
    let fit = measure(&net, &graph);
    assert!(fit.pieces.len() < before, "the caps are not judged");
    assert!((3..=5).contains(&fit.off_by(4.0)), "{fit:?}");
    assert_eq!(fit.off_by(8.0), 1, "{fit:?}");
    assert!((85.0..115.0).contains(&fit.bare_m()), "{fit:?}");
    let [bare] = fit.bare.as_slice() else {
        panic!("one bare part: {fit:?}");
    };
    assert!((bare.at.0 - 250.0).abs() < 15.0 && (bare.at.1 - 100.0).abs() < 0.1);
    assert!(bare.stretch.starts_with("1:"));
}

#[test]
fn a_line_without_pieces_is_bare_and_a_tunnel_is_not_measured() {
    let line = [(100.0, 100.0), (400.0, 100.0)];
    let mut graph = build_graph(&[road_of(Family::Asf3, 1, &[1, 2], &line)]);
    let mut net = place_network(&graph, &synthetic_catalog()).expect("placed");
    net.roads.clear();
    assert!((measure(&net, &graph).bare_m() - 300.0).abs() < 1e-6);
    for stretch in &mut graph.stretches {
        stretch.tunnel = true;
    }
    assert_eq!(measure(&net, &graph).bare.len(), 0);
}

#[test]
fn a_piece_that_covers_several_short_stretches_is_on_their_line() {
    let line = [100.0, 200.0, 204.0, 208.0, 212.0, 300.0].map(|x| (x, 100.0));
    let graph = road_in_parts(&line, false);
    let off = |way, from, to| {
        let net = one_piece(&graph, way, (from, 100.0, 90.0), (to, 100.0, 90.0));
        measure(&net, &graph).pieces[0].off_m
    };
    assert!(off(1, 192.0, 216.0) < 1e-9, "onwards");
    assert!(off(5, 192.0, 216.0) < 1e-9, "back");
    // a stretch further along the road than the piece is long is not its line
    assert!((off(1, 202.5, 210.5) - 2.5).abs() < 1e-9);
}

#[test]
fn an_arc_is_measured_at_its_own_middle_also_where_a_closed_road_begins() {
    // a square with a side of 100 m; at each corner an arc of 10 m radius from one side to the next
    let corners = [
        (100.0, 100.0),
        (100.0, 200.0),
        (200.0, 200.0),
        (200.0, 100.0),
    ];
    let graph = road_in_parts(&corners, true);
    let arcs = [
        (1, (100.0, 190.0, 0.0), (110.0, 200.0, 90.0)),
        (2, (190.0, 200.0, 90.0), (200.0, 190.0, 180.0)),
        (3, (200.0, 110.0, 180.0), (190.0, 100.0, 270.0)),
        (4, (110.0, 100.0, 270.0), (100.0, 110.0, 0.0)),
    ];
    // halfway round, the arc is 10 (1 - cos 45 degrees) from both sides; the middle of its chord is 5 m from them
    let expected = 10.0 * (1.0 - std::f64::consts::FRAC_1_SQRT_2);
    for (way, start, end) in arcs {
        let fit = measure(&one_piece(&graph, way, start, end), &graph);
        let off = fit.pieces[0].off_m;
        assert!((off - expected).abs() < 1e-6, "way {way}: {off}");
    }
}

/// The points of the circle around (110, 100) with `radius`, from its west side 60 degrees to the north, one each degree.
fn sixty_degrees_at(radius: f64) -> Vec<(f64, f64)> {
    (0..=60)
        .map(|deg| {
            let (sin, cos) = f64::from(deg).to_radians().sin_cos();
            (110.0 - radius * cos, 100.0 + radius * sin)
        })
        .collect()
}

#[test]
fn a_line_is_covered_by_an_arc_and_not_by_its_chord() {
    // an arc of 60 degrees, 10 m radius and 7 m width, laid beside a line on a circle around the same middle
    let bare = |radius: f64| {
        let points = sixty_degrees_at(radius);
        let nodes: Vec<i64> = (1..=61).collect();
        let graph = build_graph(&[road_of(Family::Asf3, 1, &nodes, &points)]);
        let arc = sixty_degrees_at(10.0);
        let (start, end) = (arc[0], arc[60]);
        let mut net = one_piece(&graph, 1, (start.0, start.1, 0.0), (end.0, end.1, 60.0));
        net.roads[0].width = 7.0;
        measure(&net, &graph).bare_m()
    };
    assert!(bare(13.0) < 1e-9, "3 m outside: {}", bare(13.0));
    assert!(bare(7.0) < 1e-9, "3 m inside: {}", bare(7.0));
    let length = 5.5 * 60.0_f64.to_radians();
    assert!(
        (bare(5.5) - length).abs() < 0.01,
        "4.5 m inside, beyond the edge: {} of {length}",
        bare(5.5)
    );
}

#[test]
fn a_bare_part_is_placed_at_the_middle_of_its_length() {
    let line = [(100.0, 100.0), (201.0, 100.0)];
    let mut graph = build_graph(&[road_of(Family::Asf3, 1, &[1, 2], &line)]);
    let mut net = place_network(&graph, &synthetic_catalog()).expect("placed");
    net.roads.clear();
    // 100 m in one segment, then one hundred of 0.01 m
    let fine = (0..=100).map(|i| (200.0 + f64::from(i) * 0.01, 100.0));
    graph.stretches[0].points = [line[0]].into_iter().chain(fine).collect();
    let fit = measure(&net, &graph);
    let [bare] = fit.bare.as_slice() else {
        panic!("one bare part: {fit:?}");
    };
    assert!((bare.length_m - 101.0).abs() < 1e-6, "{bare:?}");
    assert!((bare.at.0 - 150.5).abs() <= 1.0, "{bare:?}");
}
