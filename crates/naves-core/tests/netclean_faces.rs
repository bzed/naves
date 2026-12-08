// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The bounded faces of the road graph.

mod common;

use common::{road, road_with, square, triangle_t};
use naves_core::catalog::Family;
use naves_core::features::Oneway;
use naves_core::netclean::face::faces;
use naves_core::roadnet::build_graph;

#[test]
fn a_square_block_is_one_face() {
    let g = build_graph(&square());
    let f = faces(&g);
    assert_eq!(f.len(), 1);
    assert!((f[0].area_m2 - 900.0).abs() < 1e-6);
    assert!((f[0].perimeter_m - 120.0).abs() < 1e-6);
    assert_eq!(f[0].boundary.len(), 4);
    assert_eq!(f[0].spurs.len(), 0);
    let (mx, my) = f[0].middle(&g);
    assert!((mx - 15.0).abs() < 1e-6 && (my - 15.0).abs() < 1e-6);
}

#[test]
fn a_t_with_a_triangle_has_one_small_face() {
    let g = build_graph(&triangle_t());
    let f = faces(&g);
    assert_eq!(f.len(), 1);
    assert!((f[0].area_m2 - 60.0).abs() < 1e-6);
    assert_eq!(f[0].boundary.len(), 3);
}

#[test]
fn a_spur_inside_a_block_is_not_on_the_boundary() {
    let mut features = square();
    features.push(road(5, &[1, 9], &[(0.0, 0.0), (10.0, 10.0)]));
    let g = build_graph(&features);
    let f = faces(&g);
    assert_eq!(f.len(), 1);
    assert_eq!(f[0].spurs.len(), 1);
    assert_eq!(f[0].boundary.len(), 4);
    assert!((f[0].area_m2 - 900.0).abs() < 1e-6);
}

#[test]
fn a_bridge_across_a_block_does_not_split_it() {
    let features = vec![
        road(1, &[1, 2], &[(0.0, 0.0), (30.0, 0.0)]),
        road(2, &[2, 6, 3], &[(30.0, 0.0), (30.0, 15.0), (30.0, 30.0)]),
        road(3, &[3, 4], &[(30.0, 30.0), (0.0, 30.0)]),
        road(4, &[4, 5, 1], &[(0.0, 30.0), (0.0, 15.0), (0.0, 0.0)]),
        road_with(
            5,
            Family::Asf3,
            Oneway::No,
            true,
            false,
            &[5, 6],
            &[(0.0, 15.0), (30.0, 15.0)],
        ),
    ];
    let g = build_graph(&features);
    let f = faces(&g);
    assert_eq!(f.len(), 1);
    assert!((f[0].area_m2 - 900.0).abs() < 1e-6);
}

#[test]
fn the_order_of_the_features_does_not_change_the_faces() {
    let mut features = triangle_t();
    let a = faces(&build_graph(&features));
    features.reverse();
    let b = faces(&build_graph(&features));
    assert_eq!(a.len(), 1);
    assert_eq!(a, b);
}

#[test]
fn a_degenerate_stretch_makes_no_face() {
    let mut features = square();
    features.push(road(5, &[7, 7], &[(5.0, 5.0), (5.0, 5.0)]));
    let f = faces(&build_graph(&features));
    assert_eq!(f.len(), 1);

    let mut features = square();
    features[1] = road_with(
        2,
        Family::Asf3,
        Oneway::No,
        false,
        true,
        &[2, 3],
        &[(30.0, 0.0), (f64::NAN, 15.0), (30.0, 30.0)],
    );
    assert_eq!(faces(&build_graph(&features)).len(), 0);
}
