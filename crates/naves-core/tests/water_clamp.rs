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
    let mut lowered = 0;
    let mut previous = f64::INFINITY;
    for along in (0..=300).map(f64::from) {
        let q = at(&low, along);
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
        if q < at(knots, along) - 0.01 {
            lowered += 1;
        }
        // never under the level the reach ends at
        assert!(q >= knots.last().unwrap().1 - 1e-9);
    }
    assert!(lowered > 20, "only {lowered} m of the stream are lowered");
    // the dug stretch holds its water up to the sill at its downstream end, and the bed that is intact again past it
    // (the river ends at y = 250) carries the water the level solve gave
    for along in (160..=300).map(f64::from) {
        assert!(
            (at(&low, along) - at(knots, along)).abs() < 1e-6,
            "{along}: the intact bed carries {} instead of {}",
            at(&low, along),
            at(knots, along)
        );
    }
    let sill = at(&low, 160.0);
    for along in (0..=140).map(f64::from) {
        assert!(
            at(&low, along) >= sill - 1e-9,
            "{along}: the water is under the sill"
        );
    }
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
    let mut checked = 0;
    let mut on_intact_bed = 0;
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
        // the bed is intact again from y = 260: the water is on it, not sunk under it
        if along > 170.0 {
            let own = f64::from(ground.sample(300.0, object.y).height) + 0.3;
            assert!(
                (surface_at_centre - own).abs() < 0.5,
                "the piece at {along:.0} m stands {:.2} m from its own bed and water depth",
                surface_at_centre - own
            );
            on_intact_bed += 1;
        }
        checked += 1;
    }
    assert!(checked > 5);
    assert!(
        on_intact_bed > 3,
        "{on_intact_bed} pieces on the intact bed"
    );
}

/// A stream whose bed is dug 3 m deeper from 60 m to the end of a 200 m reach (a mouth that has been lowered), on ground that
/// falls at 2 %.
fn stream_dug_to_the_end(dug_from: f64, dug_to: f64) -> (Heightmap, FlowNetwork, Vec<(f64, f64)>) {
    let base = grid(1.0, 600.0, |x, y| {
        let ground = 500.0 - 0.02 * y;
        if (x - 300.0).abs() < 8.0 && (dug_from + 100.0..dug_to + 100.0).contains(&y) {
            ground - 3.0
        } else {
            ground
        }
    });
    let net = one_reach(
        "1#0",
        WaterClass::Stream,
        3.0,
        bent_line((300.0, 100.0), &[0.0], 200.0),
    );
    let depth = net.reaches[0].channel.depth_m - 0.3;
    // the level solve's surface: the intact ground's own line plus the water depth
    let knots = vec![(0.0, 498.0 + depth), (200.0, 494.0 + depth)];
    (base, net, knots)
}

#[test]
fn the_water_stands_at_the_bed_plus_the_waters_own_depth_where_the_bed_is_dug_to_the_end() {
    // pins the height of the clamp: ground on the centre line + depth_m - 0.3 (not depth_m)
    let (base, net, knots) = stream_dug_to_the_end(60.0, 210.0);
    let depth = net.reaches[0].channel.depth_m - 0.3;
    let low = lowered_surface(&base, &net.reaches[0], &knots, &[], 480.0);
    for along in [80.0, 100.0, 140.0, 180.0] {
        let want = f64::from(base.sample(300.0, 100.0 + along).height) + depth;
        // the dug stretch runs to the end of the reach: its sill is its own end
        assert!(
            (at(&low, along) - want).abs() < 0.05,
            "{along}: {} against the bed plus the water depth {want}",
            at(&low, along)
        );
    }
}

#[test]
fn a_pit_followed_by_an_intact_bed_keeps_the_water_on_the_intact_bed() {
    // 60 to 80 m dug 3 m, the rest intact: the water past the pit is the level solve's, the pit holds it up to its sill
    let (base, net, knots) = stream_dug_to_the_end(60.0, 80.0);
    let low = lowered_surface(&base, &net.reaches[0], &knots, &[], 494.0);
    for along in (80..=199).map(f64::from) {
        assert!(
            (at(&low, along) - at(&knots, along)).abs() < 1e-6,
            "{along}: {} against {}",
            at(&low, along),
            at(&knots, along)
        );
    }
    let sill = at(&knots, 80.0);
    for along in (60..80).map(f64::from) {
        assert!(
            (at(&low, along) - sill).abs() < 1e-6,
            "{along}: the pit does not hold its water up to the sill, {} against {sill}",
            at(&low, along)
        );
    }
    for along in (0..60).map(f64::from) {
        assert!((at(&low, along) - at(&knots, along)).abs() < 1e-6);
    }
}

#[test]
fn a_creek_on_a_dug_away_ridge_is_taken_down_with_its_ground() {
    // The creek's banks were read from a ridge at 800 m that the build has dug away: the final ground along it is 760 m.
    let ridge = grid(2.0, 600.0, |_, y| if y < 300.0 { 800.0 } else { 750.0 });
    let mut net = one_reach(
        "1#0",
        WaterClass::Creek,
        2.0,
        bent_line((300.0, 100.0), &[0.0], 200.0),
    );
    net.reaches[0].nodes = [1, 2];
    // it flows into a stream, which the dug-away ground takes down as well
    let mut stream = one_reach(
        "2#0",
        WaterClass::Stream,
        3.0,
        bent_line((300.0, 300.0), &[0.0], 100.0),
    )
    .reaches;
    stream[0].nodes = [2, 3];
    net.reaches.extend(stream);
    let levels = levels_of(&net, &ridge);
    assert!(
        !levels.reach_surface.contains_key("1#0"),
        "a creek has no surface"
    );
    let dug = grid(2.0, 600.0, |_, y| if y < 300.0 { 760.0 } else { 750.0 });
    let lowered = lowered_levels(&dug, &net, &levels);
    let knots = lowered
        .reach_surface
        .get("1#0")
        .expect("the dug-away creek gets a surface");
    let depth = net.reaches[0].channel.depth_m - 0.3;
    for &(along, height) in knots.iter().filter(|k| k.0 < 190.0) {
        assert!(
            height <= 760.0 + depth + 1e-6 && height > 759.0,
            "{height} at {along} is not the ground plus the water depth"
        );
    }
    // a creek on intact ground keeps no surface of its own
    assert!(
        !lowered_levels(&ridge, &net, &levels)
            .reach_surface
            .contains_key("1#0")
    );
    // and its wet stretch is laid on it
    let catalog = water_catalog();
    let planes = lake_planes(&dug, &net, &lowered, &catalog);
    let surfaces = surface_objects(&dug, &net, &levels, &planes, &catalog, 7, &BTreeMap::new());
    let mut laid = 0;
    for (id, level) in &surfaces.levels {
        if id.preset == "water" && id.feature == "1#0" {
            assert!(level.height < 765.0, "a piece stands at {}", level.height);
            laid += 1;
        }
    }
    assert!(laid > 0, "no piece of the creek is laid");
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
        // it starts further up: a bed runs out at its start
        bent_line((305.0, 200.0), &[0.0], 200.0),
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

/// A creek that ends 9 m over the start of the creek it flows into, which is not taken down itself.
#[test]
fn a_creek_ends_where_the_creek_it_flows_into_begins_also_where_that_one_is_not_taken_down() {
    let solved = grid(2.0, 600.0, |_, y| if y < 300.0 { 509.0 } else { 500.0 });
    let mut net = one_reach(
        "1#0",
        WaterClass::Creek,
        2.0,
        bent_line((300.0, 100.0), &[0.0], 200.0),
    );
    net.reaches[0].nodes = [1, 2];
    let mut below = one_reach(
        "2#0",
        WaterClass::Creek,
        2.0,
        bent_line((300.0, 300.0), &[0.0], 100.0),
    )
    .reaches;
    below[0].nodes = [2, 3];
    net.reaches.extend(below);
    let mut levels = levels_of(&net, &solved);
    // the solve lets the creek arrive 9 m over the next one
    levels
        .reach_bank_top
        .insert("1#0".into(), vec![(0.0, 509.0), (200.0, 509.0)]);
    levels
        .reach_bank_top
        .insert("2#0".into(), vec![(0.0, 500.0), (100.0, 500.0)]);
    let dug = grid(2.0, 600.0, |_, _| 500.0);
    let low = lowered_levels(&dug, &net, &levels);
    assert!(!low.reach_surface.contains_key("2#0"));
    let surface = low
        .reach_surface
        .get("1#0")
        .expect("the creek is not taken down to where the next one begins");
    // the next creek's water starts at its banks' top less the freeboard of 0.3 m
    let end = surface[surface.len() - 1].1;
    assert!((end - 499.7).abs() < 1e-6, "the creek ends at {end}");
}

/// A stream that goes on past a fork where a creek, dug 10 m down, branches off: the creek carries no water and does not
/// pull the stream's end down with it.
#[test]
fn a_dry_branch_at_a_fork_does_not_pull_the_wet_reachs_end_down() {
    let ground = grid(2.0, 600.0, |x, _| if x > 301.0 { 490.0 } else { 500.0 });
    let mut net = one_reach(
        "1#0",
        WaterClass::Stream,
        3.0,
        bent_line((300.0, 100.0), &[0.0], 150.0),
    );
    for (id, class, from, turn, nodes) in [
        ("1#1", WaterClass::Stream, (300.0, 250.0), 0.0, [2, 3]),
        ("3#0", WaterClass::Creek, (302.0, 250.0), 90.0, [2, 4]),
    ] {
        let mut more = one_reach(id, class, 3.0, bent_line(from, &[turn], 150.0)).reaches;
        more[0].nodes = nodes;
        net.reaches.extend(more);
    }
    let mut levels = levels_of(&net, &ground);
    for id in ["1#0", "1#1"] {
        levels
            .reach_surface
            .insert(id.into(), vec![(0.0, 500.4), (150.0, 500.4)]);
    }
    levels
        .reach_bank_top
        .insert("3#0".into(), vec![(0.0, 503.0), (150.0, 489.0)]);
    let low = lowered_levels(&ground, &net, &levels);
    assert!(
        at(&low.reach_surface["3#0"], 0.0) < 495.0,
        "the creek is not dug"
    );
    let surface = &low.reach_surface["1#0"];
    assert!(
        (at(surface, 150.0) - 500.4).abs() < 1e-6,
        "the stream ends at {}",
        at(surface, 150.0)
    );
}
