// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Finding the two one-way carriageways of one divided road.

mod common;

use common::{road_of, road_on_layer};
use naves_core::catalog::Family;
use naves_core::features::{Feature, Oneway};
use naves_core::netclean::carriageway::{CarriagewayPair, carriageway_pairs};
use naves_core::roadnet::build_graph;

fn width(family: Family) -> f64 {
    match family {
        Family::Asf1 => 12.0,
        _ => 8.0,
    }
}

/// One road of 200 m (or `len`) along x at `y = apart / 2` and a second at `y = -apart / 2`, each made of two ways
/// with a node at the middle where a short side road leaves (so that the node stays the end of a stretch). The
/// first is drawn from x = 0 to `len`; the second is drawn the other way round if `against`.
fn dual_with(
    apart: f64,
    len: f64,
    directions: (Oneway, Oneway),
    against: bool,
    family_b: Family,
    layer_b: i8,
) -> Vec<Feature> {
    let (h, f, mid) = (apart / 2.0, Family::Asf1, len / 2.0);
    let (nodes, pts): ([i64; 3], [(f64, f64); 3]) = if against {
        ([6, 5, 4], [(len, -h), (mid, -h), (0.0, -h)])
    } else {
        ([4, 5, 6], [(0.0, -h), (mid, -h), (len, -h)])
    };
    vec![
        road_on_layer(1, f, directions.0, 0, &[1, 2], &[(0.0, h), (mid, h)]),
        road_on_layer(2, f, directions.0, 0, &[2, 3], &[(mid, h), (len, h)]),
        road_on_layer(3, family_b, directions.1, layer_b, &nodes[..2], &pts[..2]),
        road_on_layer(4, family_b, directions.1, layer_b, &nodes[1..], &pts[1..]),
        road_of(Family::Asf3, 5, &[2, 7], &[(mid, h), (mid, h + 20.0)]),
        road_of(Family::Asf3, 6, &[5, 8], &[(mid, -h), (mid, -h - 20.0)]),
    ]
}

const FWD: (Oneway, Oneway) = (Oneway::Forward, Oneway::Forward);

fn dual(apart: f64) -> Vec<Feature> {
    dual_with(apart, 200.0, FWD, true, Family::Asf1, 0)
}

fn pairs(features: &[Feature]) -> Vec<CarriagewayPair> {
    carriageway_pairs(&build_graph(features), &width, 4.0)
}

#[test]
fn two_roads_against_each_other_are_a_pair() {
    let found = pairs(&dual(6.0));
    assert_eq!(found.len(), 1, "{found:?}");
    let p = &found[0];
    assert!((p.run_m - 200.0).abs() <= 2.0, "{p:?}");
    assert!((p.max_apart_m - 6.0).abs() <= 0.1, "{p:?}");
    assert!(p.disturbs);
    assert_eq!(p.a.len(), 2, "{p:?}");
    assert_eq!(p.b.len(), 2, "{p:?}");
}

#[test]
fn a_wide_median_does_not_disturb() {
    let found = pairs(&dual(18.0));
    assert_eq!(found.len(), 1, "{found:?}");
    assert!(!found[0].disturbs);
}

#[test]
fn too_far_apart_is_no_pair() {
    assert_eq!(pairs(&dual(30.0)), Vec::new());
}

#[test]
fn the_same_direction_is_no_pair() {
    let f = dual_with(6.0, 200.0, FWD, false, Family::Asf1, 0);
    assert_eq!(pairs(&f), Vec::new());
}

#[test]
fn roads_without_a_direction_are_no_pair() {
    let f = dual_with(6.0, 200.0, (Oneway::No, Oneway::No), true, Family::Asf1, 0);
    assert_eq!(pairs(&f), Vec::new());
}

#[test]
fn a_short_split_is_no_pair() {
    let f = dual_with(6.0, 20.0, FWD, true, Family::Asf1, 0);
    assert_eq!(pairs(&f), Vec::new());
}

#[test]
fn different_families_and_layers_are_no_pair() {
    let f = dual_with(6.0, 200.0, FWD, true, Family::Asf2, 0);
    assert_eq!(pairs(&f), Vec::new());
    let f = dual_with(6.0, 200.0, FWD, true, Family::Asf1, 1);
    assert_eq!(pairs(&f), Vec::new());
}
