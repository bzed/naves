// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! A town street made small is built with the 7 m pieces but gives way to a real tertiary road.

#![expect(
    clippy::expect_used,
    clippy::indexing_slicing,
    reason = "test helper code; failing loudly is the point"
)]

mod common;

use std::collections::BTreeSet;

use common::{lens, ring_road, road_of, road_with};
use naves_core::bridgekind::BridgeWater;
use naves_core::catalog::testing::synthetic_catalog;
use naves_core::catalog::{Family, RoadLook};
use naves_core::features::{Feature, FeatureKind, Oneway};
use naves_core::heightmap::Heightmap;
use naves_core::junctions::find_junctions;
use naves_core::netclean::bypass::drop_bypasses;
use naves_core::netclean::carriageway::carriageway_pairs;
use naves_core::netclean::island::collapse_islands;
use naves_core::netclean::square::square_joins;
use naves_core::profile::solve_clearing;
use naves_core::roadnet::{build_graph, chains, level_low_crossings, overlay_rank, rings};
use naves_core::roadplace::{PlacedKind, place_network};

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
fn a_tertiary_road_is_bent_square_onto_a_road_that_is_small_on_one_side_only() {
    let (s, c) = 30.0_f64.to_radians().sin_cos();
    // the side road leaves at 30 degrees to the road, towards the east or the west
    let joins = |west_small: bool, east_small: bool, towards: f64| {
        let g = build_graph(&[
            narrow(west_small, 1, &[1, 2], &[(-100.0, 0.0), (0.0, 0.0)]),
            narrow(east_small, 3, &[2, 3], &[(0.0, 0.0), (100.0, 0.0)]),
            narrow(
                false,
                2,
                &[2, 4],
                &[(0.0, 0.0), (towards * 100.0 * c, 100.0 * s)],
            ),
        ]);
        square_joins(&g, &|_| Some(10.0)).1.len()
    };
    // the road counts by its better arm, whichever of the two that is (a side road that leaves towards the small arm
    // would itself go on in the other one)
    assert_eq!(joins(true, false, 1.0), 1);
    assert_eq!(joins(false, true, -1.0), 1);
    assert_eq!(joins(true, true, 1.0), 0);
}

#[test]
fn a_road_that_is_small_only_beside_an_island_ranks_as_the_tertiary_road_it_is() {
    // two roads 5 m apart, joined twice by a track: the longer one keeps its line, the other's part goes
    let other_goes = |ends_small: bool| {
        let g = build_graph(&[
            narrow(ends_small, 1, &[1, 2], &[(-200.0, 0.0), (0.0, 0.0)]),
            narrow(true, 2, &[2, 3], &[(0.0, 0.0), (20.0, 0.0)]),
            narrow(ends_small, 3, &[3, 4], &[(20.0, 0.0), (220.0, 0.0)]),
            narrow(
                false,
                4,
                &[5, 6, 7, 8],
                &[(-60.0, 5.0), (0.0, 5.0), (20.0, 5.0), (80.0, 5.0)],
            ),
            road_of(Family::Grav, 5, &[2, 6], &[(0.0, 0.0), (0.0, 5.0)]),
            road_of(Family::Grav, 6, &[3, 7], &[(20.0, 0.0), (20.0, 5.0)]),
        ]);
        let (_, done, kept) = collapse_islands(&g, &Family::width_m);
        assert_eq!(done.len(), 1, "{done:?} {kept:?}");
        done[0].dropped.iter().any(|id| id.starts_with("4:"))
    };
    assert!(
        other_goes(false),
        "the tertiary road with a small part is longer"
    );
    assert!(!other_goes(true), "a small street gives way");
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
fn the_middle_line_of_two_twins_has_the_colour_of_most_of_them() {
    // the ways of the lens that are grey, and whether its middle line is
    for (grey, wanted) in [
        (vec![], RoadLook::Own),
        // the stretch that gives the line its id is the first part of the northern road, 50 m of 200 m
        (vec![2], RoadLook::Own),
        (vec![3, 4], RoadLook::Grey),
    ] {
        let mut features = vec![
            narrow(false, 1, &[1, 5], &[(0.0, 0.0), (-100.0, 0.0)]),
            narrow(false, 2, &[1, 10], &[(0.0, 0.0), (50.0, 1.5)]),
            narrow(false, 3, &[10, 2], &[(50.0, 1.5), (100.0, 0.0)]),
            narrow(
                false,
                4,
                &[2, 11, 1],
                &[(100.0, 0.0), (50.0, -1.5), (0.0, 0.0)],
            ),
            narrow(false, 5, &[2, 6], &[(100.0, 0.0), (200.0, 0.0)]),
        ];
        for f in &mut features {
            if let FeatureKind::Road { look, .. } = &mut f.kind
                && grey.contains(&f.way_id)
            {
                *look = RoadLook::Grey;
            }
        }
        let (out, done, _) = collapse_islands(&build_graph(&features), &Family::width_m);
        assert_eq!(done.len(), 1, "{done:?}");
        assert!(done[0].midline);
        let line = out.stretches.iter().find(|s| s.id.contains("island"));
        assert_eq!(line.map(|s| s.look), Some(wanted), "{grey:?}");
    }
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
            upper: &[],
        };
        let (_, levelled) = level_low_crossings(&g, &|_| 0.0, &water);
        assert_eq!(levelled.len(), 1, "{levelled:?}");
        levelled[0].line.is_some()
    };
    assert!(holds_its_height(false));
    assert!(!holds_its_height(true));
}

/// The ranks of a T of a through road and a side road, each small or a real tertiary road: of the junctions found,
/// and of the solved strip of the through road and of the side road.
fn ranks_at_a_t(through_small: bool, side_small: bool) -> (Vec<u8>, u8, u8) {
    let graph = build_graph(&[
        narrow(
            through_small,
            1,
            &[1, 2, 3],
            &[(50.0, 200.0), (200.0, 200.0), (350.0, 200.0)],
        ),
        narrow(side_small, 2, &[2, 4], &[(200.0, 200.0), (200.0, 350.0)]),
    ]);
    let net = place_network(&graph, &synthetic_catalog()).expect("placed");
    let flat = Heightmap {
        size: 128,
        cell_m: 3.125,
        h: vec![100.0; 128 * 128],
    };
    let junctions = find_junctions(&net, &graph, &flat);
    let (profiles, _) =
        solve_clearing(&net, &flat, &junctions, &[], &graph, &|_| None).expect("solved");
    let strip = |way: &str| {
        profiles
            .strips
            .iter()
            .find(|s| {
                s.slots.iter().any(|i| {
                    let road = &net.roads[*i];
                    road.kind != PlacedKind::Junction && road.slot.stretch.starts_with(way)
                })
            })
            .expect("a strip")
            .rank
    };
    (
        junctions.points.iter().map(|j| j.rank).collect(),
        strip("1:"),
        strip("2:"),
    )
}

#[test]
fn a_small_street_ranks_below_a_tertiary_road_at_their_junction_and_in_the_solve() {
    // the junction takes the highest rank at it; its strips keep their own
    assert_eq!(ranks_at_a_t(false, true), (vec![4], 4, 3));
    assert_eq!(ranks_at_a_t(true, false), (vec![4], 3, 4));
    // two small streets: their junction ranks below one of tertiary roads
    assert_eq!(ranks_at_a_t(true, true), (vec![3], 3, 3));
    assert_eq!(ranks_at_a_t(false, false), (vec![4], 4, 4));
}
