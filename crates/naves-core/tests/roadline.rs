// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! How well the placed roads follow their lines.

mod common;

use common::road_of;
use naves_core::catalog::Family;
use naves_core::catalog::testing::synthetic_catalog;
use naves_core::roadline::measure;
use naves_core::roadnet::build_graph;
use naves_core::roadplace::place_network;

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
