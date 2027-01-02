// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The water comes down under the roads that are built, as far as its limits (`naves_core::water::stands`).

mod waterfix;

use std::collections::BTreeMap;

use naves_core::corridor::{Pt, WaterClass};
use naves_core::heightmap::Heightmap;
use naves_core::profile::RoadStrip;
use naves_core::water::beds::carve;
use naves_core::water::levels::{Levels, water_levels, water_levels_under};
use naves_core::water::network::{FlowNetwork, NodeRef};
use naves_core::water::pieces::{LakePlanes, lake_planes, lake_planes_beside};
use naves_core::water::stands::{
    Built, Caps, LAKE_LOWER_FOR_ROADS_M, REACH_LOWER_MAX_M, ROAD_DRY_M, Stand, stands_of_strips,
};
use waterfix::{grid, lake_of, lakes_net, one_reach, rectangle, water_catalog};

const CELL_M: f64 = 4.0;
const LIMITS: (f64, f64) = (REACH_LOWER_MAX_M, LAKE_LOWER_FOR_ROADS_M);

/// A road of 6 m at the height `z` along `points`, its segment `bridge` a bridge.
fn road(points: &[Pt], z: f64, bridge: Option<usize>) -> RoadStrip {
    let segments = points.len().saturating_sub(1);
    RoadStrip {
        slots: vec![0; segments],
        joints: points.iter().map(|&(x, y)| (x, y, z)).collect(),
        bridge: (0..segments).map(|i| Some(i) == bridge).collect(),
        junction: Vec::new(),
        side_slope: Vec::new(),
        half_width: 3.0,
        rank: 5,
    }
}

/// The first levels of `net` on `base`, and the ones under `stands`.
fn solved(base: &Heightmap, net: &FlowNetwork, stands: &[Stand]) -> (Levels, Levels, Caps) {
    let (first, _) = water_levels(net, base);
    let planes = lake_planes(base, net, &first, &water_catalog());
    let caps = Caps::of(net, &first, &planes, stands, CELL_M, LIMITS);
    let (under, _) = water_levels_under(net, base, &caps);
    (first, under, caps)
}

/// A stream along y = 200 from x = 20 to x = 380.
fn stream(class: WaterClass) -> FlowNetwork {
    one_reach("w", class, 4.0, vec![(20.0, 200.0), (380.0, 200.0)])
}

/// The bank top of the stream at `x`.
fn top(levels: &Levels, x: f64) -> f64 {
    levels.bank_top("w", x - 20.0).unwrap_or(f64::NAN)
}

#[test]
fn a_stream_comes_down_under_a_road_in_a_cut_and_never_rises_again() {
    let base = grid(CELL_M, 400.0, |_, _| 100.0);
    let strip = road(&[(200.0, 100.0), (200.0, 300.0)], 99.0, None);
    let (first, under, _) = solved(
        &base,
        &stream(WaterClass::Stream),
        &stands_of_strips(&[strip]),
    );
    let surface = top(&under, 200.0) - 0.3;
    assert!((surface - (99.0 - ROAD_DRY_M)).abs() < 1e-6, "{surface}");
    // upstream of the road nothing changes
    assert!((top(&under, 180.0) - top(&first, 180.0)).abs() < 1e-9);
    let knots = &under.reach_bank_top["w"];
    assert!(
        knots.windows(2).all(|pair| pair[1].1 <= pair[0].1),
        "the water rises on its way"
    );
}

#[test]
fn a_road_covers_the_ground_beside_its_end_whatever_begins_there() {
    // one road ends where another goes on at a right angle: the ground beside the end of the first is under it
    let first = road(&[(0.0, 10.0), (0.0, 0.0)], 100.0, None);
    let second = road(&[(0.0, 0.0), (10.0, 0.0)], 100.0, None);
    for strips in [
        vec![first.clone()],
        vec![first.clone(), second.clone()],
        vec![second, first],
    ] {
        let built = Built::of(&stands_of_strips(&strips));
        assert_eq!(built.over((-2.0, 0.5)), Some(100.0), "{}", strips.len());
        assert_eq!(built.over((-2.0, -2.0)), None, "before its end");
    }
}

/// What the last digit of a place may move it by: the projection of a node differs by that from machine to machine.
const LAST_DIGIT_M: f64 = 1e-9;

#[test]
fn the_last_digit_of_a_place_does_not_choose_the_height_of_the_road() {
    // a road that climbs 1 in 10 along y, its places at 0.5, 1.5, ...: at 10 two of them are as near
    let mut strip = road(&[(0.0, 0.0), (0.0, 20.0)], 100.0, None);
    strip.joints[1].2 = 102.0;
    let stands = stands_of_strips(&[strip]);
    let edge = stands[0].half_m + 0.5;
    let built = Built::of(&stands);
    for off in [-LAST_DIGIT_M, 0.0, LAST_DIGIT_M] {
        let near = built.near((1.0, 10.0 + off), 5.0).unwrap();
        assert!((near - 100.95).abs() < 1e-6, "{off}: {near}, not the lower");
        // and the edge of what it covers, half a metre beside the place at 9.5
        let over = built.over((edge + off, 9.5)).unwrap_or(f64::NAN);
        assert!((over - 100.95).abs() < 1e-6, "{off}: {over} at the edge");
    }
    assert_eq!(built.over((edge + 0.05, 9.5)), None, "beside the road");
}

#[test]
fn the_last_digit_of_a_length_does_not_choose_where_the_places_of_a_road_lie() {
    // the pieces of a road are whole metres long
    let places =
        |end: f64| stands_of_strips(&[road(&[(0.0, 0.0), (0.0, 25.0 + end)], 100.0, None)]);
    let exact = places(0.0);
    for off in [-LAST_DIGIT_M, LAST_DIGIT_M] {
        let moved = places(off);
        assert_eq!(moved.len(), exact.len(), "{off}");
        for (a, b) in exact.iter().zip(&moved) {
            assert!((a.at.1 - b.at.1).abs() < 1e-6, "{off}: {a:?}, {b:?}");
        }
    }
}

#[test]
fn a_road_that_is_dry_beside_the_water_or_far_from_it_changes_no_level() {
    let base = grid(CELL_M, 400.0, |x, _| 100.0 - x * 0.02);
    let low = |y: f64| road(&[(20.0, y), (380.0, y)], 60.0, None);
    for (what, strip) in [
        ("dry", road(&[(200.0, 100.0), (200.0, 300.0)], 101.0, None)),
        ("far", low(240.0)),
        (
            "a bridge",
            road(
                &[
                    (200.0, 100.0),
                    (200.0, 150.0),
                    (200.0, 250.0),
                    (200.0, 300.0),
                ],
                60.0,
                Some(1),
            ),
        ),
    ] {
        let (first, under, caps) = solved(
            &base,
            &stream(WaterClass::Stream),
            &stands_of_strips(&[strip]),
        );
        assert!(caps.is_empty(), "{what}: {caps:?}");
        assert_eq!(first, under, "{what}");
    }
    // and a creek has no water that could lie on the road
    let (_, _, caps) = solved(
        &base,
        &stream(WaterClass::Creek),
        &stands_of_strips(&[low(200.0)]),
    );
    assert!(caps.is_empty(), "{caps:?}");
}

#[test]
fn a_reach_gives_way_no_further_than_its_limit_also_where_it_is_steep() {
    let base = grid(CELL_M, 400.0, |x, _| 400.0 - x * 0.8);
    let strip = road(&[(200.0, 100.0), (200.0, 300.0)], 50.0, None);
    let (first, under, _) = solved(
        &base,
        &stream(WaterClass::Stream),
        &stands_of_strips(&[strip]),
    );
    let lowered: Vec<f64> = first.reach_bank_top["w"]
        .iter()
        .zip(&under.reach_bank_top["w"])
        .map(|(a, b)| a.1 - b.1)
        .collect();
    let most = lowered.iter().copied().fold(0.0, f64::max);
    assert!((most - REACH_LOWER_MAX_M).abs() < 1e-6, "{most}");
}

/// A pond of 150 by 100 m on flat ground of 100 m, and what a road at the height `z` through its east end makes of it.
fn pond_beside(z: f64) -> (Heightmap, FlowNetwork, Levels, LakePlanes, f64) {
    let base = grid(CELL_M, 400.0, |_, _| 100.0);
    let net = lakes_net(vec![lake_of(
        "pond",
        rectangle((200.0, 200.0), 150.0, 100.0, 0.0),
    )]);
    let stands = stands_of_strips(&[road(&[(268.0, 20.0), (268.0, 380.0)], z, None)]);
    let (first, under, _) = solved(&base, &net, &stands);
    let planes = lake_planes_beside(&base, &net, &under, &water_catalog(), &stands);
    let level = |levels: &Levels| levels.lake_level.get("pond").copied().unwrap_or(f64::NAN);
    let lowered = level(&first) - level(&under);
    (base, net, under, planes, lowered)
}

#[test]
fn a_lake_comes_down_a_little_for_a_road() {
    let (_, _, under, planes, _) = pond_beside(99.5);
    assert!((under.lake_level["pond"] - (99.5 - ROAD_DRY_M)).abs() < 1e-6);
    // the water goes up to the ground of the road
    assert!(
        planes
            .planes
            .iter()
            .any(|plane| plane.holds((262.0, 200.0)))
    );
}

#[test]
fn a_lake_is_smaller_beside_a_road_that_lies_far_below_it() {
    let (base, net, under, planes, lowered) = pond_beside(97.0);
    assert!(lowered.abs() < 1e-9, "the lake keeps its level: {lowered}");
    assert_ne!(planes.undug["pond"].len(), 0);
    let mut y = 150.0;
    while y <= 250.0 {
        for x in [265.5, 268.0, 270.5] {
            assert!(
                !planes.planes.iter().any(|plane| plane.holds((x, y))),
                "water over the road at ({x}, {y})"
            );
        }
        y += 1.0;
    }
    // the rest of the lake has its water, and no bed is dug where it has none
    assert!(
        planes
            .planes
            .iter()
            .any(|plane| plane.holds((200.0, 200.0)))
    );
    let (carved, _) = carve(&base, &net, &under, &BTreeMap::new(), 3.0, &planes);
    let ground = |x: f64| carved.heightmap.sample_game(x, 200.0);
    assert!(ground(200.0) < 97.5, "{}", ground(200.0));
    assert!((ground(268.0) - 100.0).abs() < 1e-3, "{}", ground(268.0));
}

#[test]
fn a_lake_goes_no_lower_than_its_limit_for_a_road_across_the_stream_above_it() {
    // the road lies 3 m down across the stream 300 m above the pond, and none lies at the pond itself
    let base = grid(CELL_M, 800.0, |_, _| 100.0);
    let mut net = one_reach(
        "w",
        WaterClass::Stream,
        4.0,
        vec![(20.0, 200.0), (500.0, 200.0)],
    );
    net.reaches[0].downstream = Some(NodeRef::Lake("pond".to_string()));
    net.lakes = vec![lake_of("pond", rectangle((560.0, 200.0), 120.0, 80.0, 0.0))];
    let strip = road(&[(200.0, 100.0), (200.0, 300.0)], 97.0, None);
    let (first, under, caps) = solved(&base, &net, &stands_of_strips(&[strip]));
    assert!(caps.lakes.is_empty(), "no road at the pond: {caps:?}");
    let lowered = first.lake_level["pond"] - under.lake_level["pond"];
    assert!(
        lowered > 0.5 && lowered <= LAKE_LOWER_FOR_ROADS_M + 1e-9,
        "{lowered}"
    );
}

#[test]
fn a_reach_starts_as_low_as_a_road_at_its_first_knot_asks() {
    // the road lies 1.3 m down across the very start of the stream, whose water stands 0.6 m under the ground
    let base = grid(CELL_M, 400.0, |_, _| 100.0);
    let strip = road(&[(20.0, 100.0), (20.0, 300.0)], 98.7, None);
    let (first, under, _) = solved(
        &base,
        &stream(WaterClass::Stream),
        &stands_of_strips(&[strip]),
    );
    assert!(top(&first, 20.0) - 0.3 > 98.7 + 0.5);
    let surface = top(&under, 20.0) - 0.3;
    assert!((surface - (98.7 - ROAD_DRY_M)).abs() < 1e-6, "{surface}");
}
