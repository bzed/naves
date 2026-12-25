// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! A town street made small is built with the 7 m pieces but gives way to a real tertiary road.

mod common;

use std::collections::BTreeSet;

use common::{lens, ring_road, road_of, road_with};
use naves_core::bridgekind::BridgeWater;
use naves_core::catalog::Family;
use naves_core::features::{Feature, FeatureKind, Oneway};
use naves_core::netclean::bypass::drop_bypasses;
use naves_core::netclean::carriageway::carriageway_pairs;
use naves_core::netclean::island::collapse_islands;
use naves_core::netclean::square::square_joins;
use naves_core::roadnet::{build_graph, chains, level_low_crossings, overlay_rank, rings};

/// The feature as a town street made small (see `small_streets`).
fn small(mut feature: Feature) -> Feature {
    if let FeatureKind::Road { small_street, .. } = &mut feature.kind {
        *small_street = true;
    }
    feature
}

/// A 7 m road of `way`, small if `is_small`.
fn narrow(is_small: bool, way: i64, nodes: &[i64], points: &[(f64, f64)]) -> Feature {
    let road = road_of(Family::Asf3, way, nodes, points);
    if is_small { small(road) } else { road }
}

#[test]
fn a_real_tertiary_road_lies_over_a_longer_small_street() {
    let g = build_graph(&[
        narrow(true, 1, &[1, 2], &[(0.0, 0.0), (200.0, 0.0)]),
        narrow(false, 2, &[3, 4], &[(50.0, -20.0), (50.0, 20.0)]),
    ]);
    let found = chains(&g);
    assert_eq!(found.len(), 2);
    let real = found
        .iter()
        .find(|c| g.stretches[c.links[0].stretch].id.starts_with("2:"))
        .map(|c| (c, found.iter().find(|o| *o != c)));
    let Some((real, Some(street))) = real else {
        panic!("two chains: {found:?}");
    };
    assert_eq!(overlay_rank(real, street, &g), std::cmp::Ordering::Less);
}

#[test]
fn a_ring_of_small_and_real_tertiary_parts_is_no_ring() {
    let ring = |second_small: bool| {
        let half = |way, nodes: &[i64], y: f64, from: f64| {
            ring_road(
                Family::Asf3,
                way,
                nodes,
                &[(-from, 0.0), (0.0, y), (from, 0.0)],
            )
        };
        let first = small(half(1, &[1, 3, 2], 20.0, 20.0));
        let second = half(2, &[2, 4, 1], -20.0, -20.0);
        let second = if second_small { small(second) } else { second };
        rings(&build_graph(&[first, second])).len()
    };
    assert_eq!(ring(true), 1);
    assert_eq!(ring(false), 0);
}

#[test]
fn a_small_street_is_bent_square_onto_a_tertiary_road_and_not_the_other_way_round() {
    let (s, c) = 30.0_f64.to_radians().sin_cos();
    let joins = |through_small: bool| {
        let g = build_graph(&[
            narrow(
                through_small,
                1,
                &[1, 2, 3],
                &[(-100.0, 0.0), (0.0, 0.0), (100.0, 0.0)],
            ),
            narrow(
                !through_small,
                2,
                &[2, 4],
                &[(0.0, 0.0), (100.0 * c, 100.0 * s)],
            ),
        ]);
        square_joins(&g, &|_| Some(10.0)).1.len()
    };
    assert_eq!(joins(false), 1);
    assert_eq!(joins(true), 0);
}

#[test]
fn a_small_street_is_no_twin_of_a_tertiary_road_at_an_island() {
    let mut features = lens();
    features[1] = road_with(
        2,
        Family::Asf3,
        Oneway::Forward,
        false,
        false,
        &[1, 10, 2],
        &[(0.0, 0.0), (50.0, 1.5), (100.0, 0.0)],
    );
    features[2] = small(road_with(
        3,
        Family::Asf3,
        Oneway::Forward,
        false,
        false,
        &[2, 11, 1],
        &[(100.0, 0.0), (50.0, -1.5), (0.0, 0.0)],
    ));
    let g = build_graph(&features);
    let (out, done, _) = collapse_islands(&g, &Family::width_m);
    assert_eq!(done.len(), 1, "{done:?}");
    assert!(!done[0].midline);
    assert!(out.stretches.iter().all(|s| !s.id.starts_with("3:")));
}

#[test]
fn a_tertiary_loop_is_not_dropped_for_a_way_along_a_small_street() {
    let kept = |loop_small: bool| {
        let g = build_graph(&[
            narrow(
                true,
                1,
                &[1, 2, 3, 4],
                &[(-50.0, 0.0), (0.0, 0.0), (30.0, 0.0), (80.0, 0.0)],
            ),
            narrow(
                loop_small,
                2,
                &[2, 5, 6, 3],
                &[(0.0, 0.0), (0.0, 20.0), (30.0, 20.0), (30.0, 0.0)],
            ),
        ]);
        let (_, dropped, kept) = drop_bypasses(&g, &BTreeSet::new());
        (dropped.len(), kept.first().map(|k| k.reason))
    };
    assert_eq!(kept(true), (1, None));
    assert_eq!(kept(false), (0, Some("higher_road")));
}

#[test]
fn a_small_street_and_a_tertiary_road_are_no_dual_carriageway() {
    let pairs = |second_small: bool| {
        let one_way = |way, nodes: &[i64], points: &[(f64, f64)]| {
            road_with(
                way,
                Family::Asf3,
                Oneway::Forward,
                false,
                false,
                nodes,
                points,
            )
        };
        let first = one_way(1, &[1, 2], &[(0.0, 3.0), (200.0, 3.0)]);
        let second = one_way(2, &[3, 4], &[(200.0, -3.0), (0.0, -3.0)]);
        let second = if second_small { small(second) } else { second };
        carriageway_pairs(&build_graph(&[first, second]), &|_| 8.0, 4.0).len()
    };
    assert_eq!(pairs(false), 1);
    assert_eq!(pairs(true), 0);
}

#[test]
fn a_small_street_bridge_gives_way_to_a_tertiary_road_in_a_level_crossing() {
    let holds_its_height = |bridge_small: bool| {
        let mut bridge = road_with(
            2,
            Family::Asf3,
            Oneway::No,
            true,
            false,
            &[2, 3],
            &[(0.0, -40.0), (0.0, 40.0)],
        );
        if bridge_small {
            bridge = small(bridge);
        }
        let g = build_graph(&[
            narrow(bridge_small, 1, &[1, 2], &[(0.0, -100.0), (0.0, -40.0)]),
            bridge,
            narrow(bridge_small, 3, &[3, 4], &[(0.0, 40.0), (0.0, 100.0)]),
            narrow(false, 10, &[20, 21], &[(-50.0, 0.0), (50.0, 0.0)]),
        ]);
        let water = BridgeWater {
            lines: &[],
            in_water: &|_| false,
        };
        let (_, levelled) = level_low_crossings(&g, &|_| 0.0, &water);
        assert_eq!(levelled.len(), 1, "{levelled:?}");
        levelled[0].line.is_some()
    };
    assert!(holds_its_height(false));
    assert!(!holds_its_height(true));
}
