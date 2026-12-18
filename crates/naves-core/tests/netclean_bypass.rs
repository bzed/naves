// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! A short loop that leaves a road and comes back to it is not placed.

mod common;

use std::collections::BTreeSet;

use common::{bypass_loop, bypass_under_road, bypass_way1, road_of, road_with};
use naves_core::catalog::Family;
use naves_core::features::{Feature, Oneway};
use naves_core::netclean::bypass::{
    BYPASS_MAX_M, BYPASS_REACH_M, BYPASS_ROUNDS, BYPASS_TWIN_REACH_M, drop_bypasses,
};
use naves_core::netclean::components;
use naves_core::roadnet::{RoadGraph, build_graph};

fn near(a: f64, b: f64) -> bool {
    (a - b).abs() < 0.5
}

fn none() -> BTreeSet<i64> {
    BTreeSet::new()
}

fn untouched(features: &[Feature]) {
    let g = build_graph(features);
    let (out, dropped, kept) = drop_bypasses(&g, &none());
    assert!(dropped.is_empty(), "{dropped:?}");
    assert!(kept.is_empty(), "{kept:?}");
    assert_eq!(out, g);
}

fn way_of(g: &RoadGraph, way: &str) -> usize {
    g.stretches.iter().filter(|s| s.id.starts_with(way)).count()
}

#[test]
fn the_limits_are_the_designed_ones() {
    assert!((BYPASS_MAX_M - 80.0).abs() < 1e-9);
    assert!((BYPASS_REACH_M - 30.0).abs() < 1e-9);
    assert_eq!(BYPASS_ROUNDS, 3);
}

#[test]
fn a_loop_back_to_its_road_is_dropped() {
    let g = build_graph(&bypass_loop());
    let (out, dropped, kept) = drop_bypasses(&g, &none());
    assert!(kept.is_empty(), "{kept:?}");
    assert_eq!(dropped.len(), 1, "{dropped:?}");
    let d = &dropped[0];
    assert!(d.dropped.iter().all(|id| id.starts_with("2:")), "{d:?}");
    assert!(near(d.length_m, 70.0), "{}", d.length_m);
    assert!(near(d.way_m, 30.0), "{}", d.way_m);
    assert!(near(d.reach_m, 20.0), "{}", d.reach_m);
    assert!(d.road.starts_with("1:"), "{}", d.road);
    assert_eq!(way_of(&out, "2:"), 0);
    for s in g.stretches.iter().filter(|s| s.id.starts_with("1:")) {
        let after = out.stretches.iter().find(|o| o.id == s.id).expect("kept");
        assert_eq!(after.points, s.points);
    }
    assert_eq!(components(&out), 1);
}

#[test]
fn a_loop_under_its_road_goes_with_its_tunnel() {
    let g = build_graph(&bypass_under_road());
    let (out, dropped, kept) = drop_bypasses(&g, &none());
    assert!(kept.is_empty(), "{kept:?}");
    assert_eq!(dropped.len(), 1, "{dropped:?}");
    for way in ["2:", "3:", "4:"] {
        assert_eq!(way_of(&out, way), 0, "{way}");
    }
    let ways: Vec<_> = g
        .stretches
        .iter()
        .filter(|s| s.id.starts_with("1:"))
        .collect();
    let after: Vec<_> = out.stretches.iter().collect();
    assert_eq!(ways.len(), after.len());
    for s in ways {
        assert!(after.contains(&s));
    }
}

#[test]
fn the_shorter_way_is_no_bypass() {
    let mut f = bypass_loop();
    f[0] = road_of(
        Family::City,
        1,
        &[1, 2, 8, 3, 4],
        &[
            (-50.0, 0.0),
            (0.0, 0.0),
            (15.0, 60.0),
            (30.0, 0.0),
            (80.0, 0.0),
        ],
    );
    untouched(&f);
}

#[test]
fn a_long_loop_stays() {
    let mut f = bypass_loop();
    f[1] = road_of(
        Family::City,
        2,
        &[2, 5, 6, 3],
        &[(0.0, 0.0), (0.0, 28.0), (30.0, 28.0), (30.0, 0.0)],
    );
    untouched(&f);
}

#[test]
fn a_loop_far_from_its_road_stays() {
    let mut f = bypass_loop();
    f[1] = road_of(
        Family::City,
        2,
        &[2, 5, 3],
        &[(0.0, 0.0), (15.0, 35.0), (30.0, 0.0)],
    );
    untouched(&f);
}

#[test]
fn a_side_road_on_the_loop_keeps_it() {
    let mut f = bypass_loop();
    f.push(road_of(
        Family::City,
        3,
        &[5, 7],
        &[(0.0, 20.0), (0.0, 60.0)],
    ));
    untouched(&f);
}

#[test]
fn a_side_of_a_block_stays() {
    let c = Family::City;
    let f = vec![
        bypass_way1(),
        road_of(c, 2, &[2, 5, 7], &[(0.0, 0.0), (0.0, 20.0), (0.0, 60.0)]),
        road_of(c, 3, &[3, 6, 8], &[(30.0, 0.0), (30.0, 20.0), (30.0, 60.0)]),
        road_of(c, 4, &[5, 6], &[(0.0, 20.0), (30.0, 20.0)]),
    ];
    untouched(&f);
}

fn kept_reason(features: &[Feature], protected: &BTreeSet<i64>) -> &'static str {
    let g = build_graph(features);
    let (out, dropped, kept) = drop_bypasses(&g, protected);
    assert!(dropped.is_empty(), "{dropped:?}");
    assert_eq!(out, g);
    assert_eq!(kept.len(), 1, "{kept:?}");
    kept.first().map_or("", |k| k.reason)
}

#[test]
fn the_better_road_is_never_dropped() {
    let mut f = bypass_loop();
    f[1] = road_of(
        Family::Asf1,
        2,
        &[2, 5, 6, 3],
        &[(0.0, 0.0), (0.0, 20.0), (30.0, 20.0), (30.0, 0.0)],
    );
    assert_eq!(kept_reason(&f, &none()), "higher_road");
}

#[test]
fn a_bridge_keeps_the_loop() {
    let mut f = bypass_loop();
    f[1] = road_with(
        2,
        Family::City,
        Oneway::No,
        true,
        false,
        &[2, 5, 6, 3],
        &[(0.0, 0.0), (0.0, 20.0), (30.0, 20.0), (30.0, 0.0)],
    );
    assert_eq!(kept_reason(&f, &none()), "fixed_roads");
}

#[test]
fn a_held_road_keeps_the_loop() {
    let mut f = bypass_loop();
    f[1] = road_with(
        2,
        Family::City,
        Oneway::No,
        false,
        true,
        &[2, 5, 6, 3],
        &[(0.0, 0.0), (0.0, 20.0), (30.0, 20.0), (30.0, 0.0)],
    );
    assert_eq!(kept_reason(&f, &none()), "fixed_roads");
}

#[test]
fn a_lot_entry_keeps_the_loop() {
    // Node 5 is only a node of the graph where a stretch ends, so the loop is made of two ways of different families that meet there (equal neighbours are one stretch).
    let mut f = bypass_loop();
    f[1] = road_of(Family::City, 2, &[2, 5], &[(0.0, 0.0), (0.0, 20.0)]);
    f.push(road_of(
        Family::Asf3,
        3,
        &[5, 6, 3],
        &[(0.0, 20.0), (30.0, 20.0), (30.0, 0.0)],
    ));
    let protected: BTreeSet<i64> = [5].into();
    assert_eq!(kept_reason(&f, &protected), "lot_entry");
}

fn two_equal_ways() -> Vec<Feature> {
    let c = Family::City;
    vec![
        road_of(c, 1, &[1, 2], &[(-50.0, 0.0), (0.0, 0.0)]),
        road_of(c, 2, &[2, 5, 3], &[(0.0, 0.0), (15.0, 6.0), (30.0, 0.0)]),
        road_of(c, 3, &[2, 6, 3], &[(0.0, 0.0), (15.0, -6.0), (30.0, 0.0)]),
        road_of(c, 4, &[3, 4], &[(30.0, 0.0), (80.0, 0.0)]),
    ]
}

#[test]
fn of_two_equal_ways_one_goes() {
    let f = two_equal_ways();
    let g = build_graph(&f);
    let (out, dropped, _) = drop_bypasses(&g, &none());
    assert_eq!(dropped.len(), 1, "{dropped:?}");
    let gone = dropped[0].dropped.clone();
    assert_eq!(out.stretches.len(), g.stretches.len() - gone.len());
    let mut rev = f;
    rev.reverse();
    let g2 = build_graph(&rev);
    let (_, dropped2, _) = drop_bypasses(&g2, &none());
    assert_eq!(dropped2.len(), 1);
    assert_eq!(dropped2[0].dropped, gone);
}

#[test]
fn a_loop_on_one_node_is_left_alone() {
    let mut f = bypass_loop();
    f.push(road_of(
        Family::City,
        3,
        &[2, 7, 8, 2],
        &[(0.0, 0.0), (-10.0, 10.0), (-20.0, 0.0), (0.0, 0.0)],
    ));
    f.remove(1);
    let g = build_graph(&f);
    let (out, dropped, kept) = drop_bypasses(&g, &none());
    assert!(dropped.is_empty() && kept.is_empty());
    assert_eq!(out, g);
}

#[test]
fn a_dead_end_is_left_alone() {
    let mut f = bypass_loop();
    f[1] = road_of(
        Family::City,
        2,
        &[2, 5, 6],
        &[(0.0, 0.0), (0.0, 20.0), (30.0, 20.0)],
    );
    untouched(&f);
}

#[test]
fn a_second_run_changes_nothing() {
    let g = build_graph(&bypass_loop());
    let (once, dropped, _) = drop_bypasses(&g, &none());
    assert_eq!(dropped.len(), 1);
    let (twice, again, kept) = drop_bypasses(&once, &none());
    assert!(again.is_empty() && kept.is_empty());
    assert_eq!(twice, once);
}

#[test]
fn a_broken_line_is_left_alone() {
    let mut f = bypass_loop();
    f[1] = road_of(
        Family::City,
        2,
        &[2, 5, 6, 3],
        &[(0.0, 0.0), (f64::NAN, 20.0), (30.0, 20.0), (30.0, 0.0)],
    );
    let g = build_graph(&f);
    let (out, dropped, _) = drop_bypasses(&g, &none());
    assert!(dropped.is_empty(), "{dropped:?}");
    assert!(way_of(&out, "2:") > 0);
}

#[test]
fn a_lot_entry_at_an_end_does_not_keep_the_loop() {
    let g = build_graph(&bypass_loop());
    let protected: BTreeSet<i64> = [2].into();
    let (out, dropped, kept) = drop_bypasses(&g, &protected);
    assert!(kept.is_empty(), "{kept:?}");
    assert_eq!(dropped.len(), 1, "{dropped:?}");
    assert_eq!(way_of(&out, "2:"), 0);
}

#[test]
fn the_road_that_stays_may_go_on_into_the_loop() {
    // Way 1 ends at [3]; the loop leaves [3] heading along the road, so the through road holding [2]-[3] goes on
    // into the loop.
    let c = Family::City;
    let f = vec![
        road_of(c, 1, &[1, 2, 3], &[(-50.0, 0.0), (0.0, 0.0), (30.0, 0.0)]),
        road_of(
            c,
            2,
            &[3, 6, 5, 2],
            &[(30.0, 0.0), (40.0, 3.0), (15.0, 15.0), (0.0, 0.0)],
        ),
        road_of(c, 3, &[2, 7], &[(0.0, 0.0), (0.0, -40.0)]),
        road_of(c, 4, &[3, 8], &[(30.0, 0.0), (30.0, -40.0)]),
    ];
    let g = build_graph(&f);
    let (out, dropped, kept) = drop_bypasses(&g, &none());
    assert!(kept.is_empty(), "{kept:?}");
    assert_eq!(dropped.len(), 1, "{dropped:?}");
    assert_eq!(way_of(&out, "2:"), 0);
    assert!(near(dropped[0].way_m, 30.0), "{}", dropped[0].way_m);
}

#[test]
fn twin_ways_far_apart_stay() {
    // two ways of one length between the same two junctions, 24 m apart at the widest: a block's two sides, not a
    // loop and its road
    let c = Family::City;
    let f = vec![
        road_of(c, 1, &[1, 2], &[(-50.0, 0.0), (0.0, 0.0)]),
        road_of(c, 2, &[2, 5, 3], &[(0.0, 0.0), (15.0, 12.0), (30.0, 0.0)]),
        road_of(c, 3, &[2, 6, 3], &[(0.0, 0.0), (15.0, -12.0), (30.0, 0.0)]),
        road_of(c, 4, &[3, 4], &[(30.0, 0.0), (80.0, 0.0)]),
    ];
    let g = build_graph(&f);
    let (out, dropped, kept) = drop_bypasses(&g, &none());
    assert!(dropped.is_empty(), "{dropped:?}");
    assert_eq!(out, g);
    assert!(!kept.is_empty() && kept.len() <= 2, "{kept:?}");
    assert!(kept.iter().all(|k| k.reason == "twin_way"), "{kept:?}");
}

#[test]
fn the_twin_reach_limit_is_fifteen_metres() {
    assert!((BYPASS_TWIN_REACH_M - 15.0).abs() < 1e-9);
}
