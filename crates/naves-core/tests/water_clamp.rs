// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The water surface limited by the finished ground (water plan Task 6, fix round 2): the surface the pieces follow is never
//! higher than the bed that is there plus the water depth, never rises downstream, and never falls under the level the reach
//! ends at; the level solve's own surface stays where nothing is dug away.

#![expect(
    clippy::indexing_slicing,
    reason = "test code: indices checked by the loops"
)]

mod waterfix;

use std::collections::BTreeMap;

use naves_core::corridor::WaterClass;
use naves_core::heightmap::Heightmap;
use naves_core::water::beds::carve;
use naves_core::water::levels::Levels;
use naves_core::water::network::FlowNetwork;
use naves_core::water::pieces::{
    LOWER_MIN_M, lake_planes, lowered_levels, lowered_surface, surface_objects,
};
use waterfix::{bent_line, grid, levels_of, one_reach, water_catalog};

/// The value of `knots` at `x`, held flat beyond their ends.
fn at(knots: &[(f64, f64)], x: f64) -> f64 {
    let first = knots[0];
    let last = knots[knots.len() - 1];
    if x <= first.0 {
        return first.1;
    }
    if x >= last.0 {
        return last.1;
    }
    for pair in knots.windows(2) {
        if x >= pair[0].0 && x <= pair[1].0 {
            let span = pair[1].0 - pair[0].0;
            return pair[0].1 + (pair[1].1 - pair[0].1) * (x - pair[0].0) / span.max(1e-12);
        }
    }
    last.1
}

/// Two channels side by side, 5 m apart, on ground that falls to the north: a stream (the upper one, 0.3 m of water) at
/// x = 300 and a river (1.7 m of water, a bed 12 m wide) at x = 305 for the first 150 m of it. The river's bed is dug 1.4 m
/// deeper than the stream's, and takes the stream's bed away where they overlap; the rest of the stream is undisturbed.
fn two_channels() -> (FlowNetwork, Heightmap, Levels, Heightmap) {
    let base = grid(1.0, 600.0, |_, y| 500.0 - 0.02 * y);
    let mut net = one_reach(
        "1#0",
        WaterClass::Stream,
        3.0,
        bent_line((300.0, 100.0), &[0.0], 300.0),
    );
    net.reaches.extend(
        one_reach(
            "2#0",
            WaterClass::River,
            12.0,
            bent_line((305.0, 100.0), &[0.0], 150.0),
        )
        .reaches,
    );
    let levels = levels_of(&net, &base);
    let catalog = water_catalog();
    let planes = lake_planes(&base, &net, &levels, &catalog);
    let (carved, _) = carve(&base, &net, &levels, &BTreeMap::new(), 3.0, &planes);
    (net, base, levels, carved.heightmap)
}

#[test]
fn a_deeper_channel_digging_a_higher_bed_away_takes_the_surface_down_with_it() {
    let (net, _, levels, ground) = two_channels();
    let reach = &net.reaches[0];
    let knots = &levels.reach_surface["1#0"];
    let low = lowered_surface(&ground, reach, knots, &[], knots[knots.len() - 1].1);
    let depth = reach.channel.depth_m - 0.3;
    let mut lowered = 0;
    let mut worst_over = f64::NEG_INFINITY;
    let mut previous = f64::INFINITY;
    for along in (0..=300).map(f64::from) {
        let q = at(&low, along);
        let p = (300.0, 100.0 + along);
        let own = f64::from(ground.sample(p.0, p.1).height) + depth;
        // never higher than what the level solve gave, never rising downstream
        assert!(
            q <= at(knots, along) + 1e-9,
            "{along}: {q} over the level solve's"
        );
        assert!(
            q <= previous + 1e-9,
            "{along}: the surface rises downstream"
        );
        previous = q;
        // not over the bed that is there plus the water depth, but for the 0.5 m that is left alone
        worst_over = worst_over.max(q - own);
        if q < at(knots, along) - 0.01 {
            lowered += 1;
        }
        // never under the level the reach ends at
        assert!(q >= knots.last().unwrap().1 - 1e-9);
    }
    assert!(lowered > 20, "only {lowered} m of the stream are lowered");
    assert!(
        worst_over <= LOWER_MIN_M + 0.05,
        "the surface stands {worst_over:.2} m over the bed and the water depth"
    );
}

#[test]
fn where_nothing_is_dug_away_the_surface_is_the_level_solves() {
    let base = grid(2.0, 600.0, |_, y| 500.0 - 0.02 * y);
    let net = one_reach(
        "1#0",
        WaterClass::Stream,
        3.0,
        bent_line((300.0, 100.0), &[0.0], 300.0),
    );
    let levels = levels_of(&net, &base);
    let catalog = water_catalog();
    let planes = lake_planes(&base, &net, &levels, &catalog);
    let (carved, _) = carve(&base, &net, &levels, &BTreeMap::new(), 3.0, &planes);
    let knots = &levels.reach_surface["1#0"];
    let low = lowered_surface(
        &carved.heightmap,
        &net.reaches[0],
        knots,
        &[],
        knots[knots.len() - 1].1,
    );
    assert_eq!(&low, knots);
    let lowered = lowered_levels(&carved.heightmap, &net, &levels);
    assert_eq!(lowered, levels);
}

#[test]
fn a_stretch_a_lake_holds_up_keeps_its_surface() {
    // The water stands over its own ground where a lake backs it up (or where it leaves one): no lowering there, so no step
    // at the lake's edge that was not there.
    let (net, _, levels, ground) = two_channels();
    let reach = &net.reaches[0];
    let knots = &levels.reach_surface["1#0"];
    let plain = lowered_surface(&ground, reach, knots, &[], knots[knots.len() - 1].1);
    let held = lowered_surface(
        &ground,
        reach,
        knots,
        &[(0.0, 170.0)],
        knots[knots.len() - 1].1,
    );
    assert!(
        (0..150).any(|a| at(&plain, f64::from(a)) < at(knots, f64::from(a)) - 0.5),
        "nothing is lowered without the held stretch"
    );
    for along in (0..=170).map(f64::from) {
        assert!(
            (at(&held, along) - at(knots, along)).abs() < 1e-9,
            "{along}: {} against {}",
            at(&held, along),
            at(knots, along)
        );
    }
}

#[test]
fn a_reach_never_falls_under_the_level_it_ends_at() {
    // A pit in the middle of the reach and the confluence level at its end: the surface of the reach is the end level at
    // the lowest, and the whole of it still goes down only.
    let base = grid(1.0, 600.0, |x, y| {
        if (200.0..230.0).contains(&y) && (x - 300.0).abs() < 6.0 {
            470.0
        } else {
            500.0 - 0.02 * y
        }
    });
    let net = one_reach(
        "1#0",
        WaterClass::Stream,
        3.0,
        bent_line((300.0, 100.0), &[0.0], 300.0),
    );
    let mut levels = levels_of(&net, &base);
    levels
        .reach_surface
        .insert("1#0".to_string(), vec![(0.0, 498.0), (300.0, 492.0)]);
    let low = lowered_surface(
        &base,
        &net.reaches[0],
        &levels.reach_surface["1#0"],
        &[],
        492.0,
    );
    for along in (0..=300).map(f64::from) {
        let q = at(&low, along);
        assert!(
            q >= 492.0 - 1e-9,
            "{along}: {q} is under the level the reach ends at"
        );
        assert!(q <= 498.0 + 1e-9);
    }
    assert!((at(&low, 300.0) - 492.0).abs() < 1e-9);
}

#[test]
fn the_pieces_follow_the_lowered_surface_and_never_stand_higher_than_planned() {
    // The pieces of the upper channel stand on the surface that is lowered to its dug-away bed: none shows water higher than
    // the level solve gave (the crossings are planned with that level), and where the bed was dug 1.4 m the water follows.
    let (net, _, levels, ground) = two_channels();
    let catalog = water_catalog();
    let planes = lake_planes(&ground, &net, &levels, &catalog);
    let surfaces = surface_objects(
        &ground,
        &net,
        &levels,
        &planes,
        &catalog,
        7,
        &BTreeMap::new(),
    );
    let knots = &levels.reach_surface["1#0"];
    let mut worst_over_bed = f64::NEG_INFINITY;
    let mut checked = 0;
    for object in surfaces
        .objects
        .iter()
        .filter(|o| o.id.feature == "1#0" && o.id.preset == "water")
    {
        let level = surfaces.levels[&object.id];
        let surface_at_centre = level.height + 0.09;
        let along = object.y - 100.0;
        // never higher than planned
        assert!(
            surface_at_centre <= at(knots, along) + 0.3,
            "the piece at {along:.0} m stands {:.2} m over the planned level",
            surface_at_centre - at(knots, along)
        );
        let own = f64::from(ground.sample(300.0, object.y).height) + 0.3;
        worst_over_bed = worst_over_bed.max(surface_at_centre - own);
        checked += 1;
    }
    assert!(checked > 5);
    assert!(
        worst_over_bed < 1.0,
        "a piece stands {worst_over_bed:.2} m over its own bed and water depth"
    );
}

/// A river (`1#0`) that flows into a stream (`1#1`) at y = 250, where another river digs the stream's bed away: the stream's
/// start is lowered, and the river must end where the stream begins, not leave a step.
#[test]
fn a_reach_ends_where_the_lowered_reach_it_flows_into_begins() {
    let base = grid(1.0, 600.0, |_, y| 500.0 - 0.02 * y);
    let mut net = one_reach(
        "1#0",
        WaterClass::River,
        12.0,
        bent_line((300.0, 100.0), &[0.0], 150.0),
    );
    let mut second = one_reach(
        "1#1",
        WaterClass::Stream,
        3.0,
        bent_line((300.0, 250.0), &[0.0], 150.0),
    )
    .reaches;
    second[0].nodes = [2, 3];
    net.reaches.extend(second);
    let mut third = one_reach(
        "2#0",
        WaterClass::River,
        12.0,
        bent_line((305.0, 250.0), &[0.0], 150.0),
    )
    .reaches;
    third[0].nodes = [10, 11];
    net.reaches.extend(third);
    let levels = levels_of(&net, &base);
    let catalog = water_catalog();
    let planes = lake_planes(&base, &net, &levels, &catalog);
    let (carved, _) = carve(&base, &net, &levels, &BTreeMap::new(), 3.0, &planes);
    let lowered = lowered_levels(&carved.heightmap, &net, &levels);
    let designed = levels.reach_surface["1#1"][0].1;
    let first = &lowered.reach_surface["1#0"];
    let stream = &lowered.reach_surface["1#1"];
    assert!(
        designed - stream[0].1 > LOWER_MIN_M,
        "the stream is not lowered at its start: {} against {designed}",
        stream[0].1
    );
    let end = first[first.len() - 1].1;
    assert!(
        (end - stream[0].1).abs() < 1e-6,
        "a step of {:.3} m where the reaches meet",
        end - stream[0].1
    );
}
