// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The planes a lake is covered with and the ground they raise (water plan Task 6, fix round 1, part B): through the public
//! API, on lakes of every turn.

#![expect(
    clippy::cast_precision_loss,
    reason = "test code: grid indices of a few thousand, exact in an f64"
)]

mod waterfix;

use std::collections::BTreeMap;

use naves_core::corridor::{Pt, WaterClass};
use naves_core::heightmap::Heightmap;
use naves_core::validate::{Rule, Violation};
use naves_core::water::beds::{Carved, carve};
use naves_core::water::levels::Levels;
use naves_core::water::network::{FlowNetwork, Lake};
use naves_core::water::pieces::{
    LAKE_GROUND_ABOVE_M, LAKE_PLANE_MIN_SIDE_M, LAKE_PLANE_OVERLAP_M, LAKE_PLANE_SIDE_M,
    LAKE_PLANES_MAX, LAKE_RAISE_MAX_M, LakePlanes, Plane,
};
use waterfix::{
    circle, grid, l_shape, lake_of, lakes_net, levels_of, one_reach, rectangle, water_catalog,
};

/// The plan of the planes of `net`, as the build makes it.
fn plan_of(base: &Heightmap, net: &FlowNetwork, levels: &Levels) -> LakePlanes {
    naves_core::water::pieces::lake_planes(base, net, levels, &water_catalog())
}

/// The carve of `net` with `planes`.
fn carved_of(
    base: &Heightmap,
    net: &FlowNetwork,
    levels: &Levels,
    planes: &LakePlanes,
) -> (Carved, Vec<Violation>) {
    carve(base, net, levels, &BTreeMap::new(), 3.0, planes)
}

/// Whether some plane of the plan holds `p`.
fn covered(planes: &LakePlanes, p: Pt) -> bool {
    planes.planes.iter().any(|plane| plane.holds(p))
}

/// The points every `step` metres of the map that lie in the water of `lake`.
fn water_points(lake: &Lake, extent: f64, step: f64) -> Vec<Pt> {
    let mut found = Vec::new();
    let mut y = 0.0;
    while y <= extent {
        let mut x = 0.0;
        while x <= extent {
            if lake.in_water((x, y)) {
                found.push((x, y));
            }
            x += step;
        }
        y += step;
    }
    found
}

#[test]
fn a_long_lake_is_covered_at_every_turn() {
    // The frame of the planes: a lake of 300 by 60 m (and an L) at 0, 30, 45, 60 and 90 degrees is covered completely.
    // Sampled every metre of the outline, no point of the water lies outside every plane.
    let base = grid(4.0, 800.0, |_, _| 100.0);
    for degrees in [0.0, 30.0, 45.0, 60.0, 90.0] {
        for shape in 0..2 {
            let outline = if shape == 0 {
                rectangle((400.0, 400.0), 300.0, 60.0, degrees)
            } else {
                l_shape((350.0, 250.0), 300.0, 60.0, degrees)
            };
            let lake = lake_of("osm/way/9", outline);
            let net = lakes_net(vec![lake.clone()]);
            let levels = levels_of(&net, &base);
            let planes = plan_of(&base, &net, &levels);
            let wet = water_points(&lake, 800.0, 1.0);
            assert!(wet.len() > 3000, "the lake holds only {} points", wet.len());
            let missing: Vec<&Pt> = wet.iter().filter(|p| !covered(&planes, **p)).collect();
            assert!(
                missing.is_empty(),
                "shape {shape} at {degrees} degrees: {} of {} points of the water lie in no plane, e.g. {:?}",
                missing.len(),
                wet.len(),
                missing.first()
            );
        }
    }
}

#[test]
fn no_plane_lies_on_dry_ground() {
    // A plane that touches no water of the outline is dropped, also after a split, and none is smaller than 6.5 m.
    let base = grid(4.0, 800.0, |_, _| 100.0);
    for (degrees, shape) in [0.0, 30.0, 45.0, 60.0, 90.0]
        .into_iter()
        .flat_map(|d| [(d, 0), (d, 1)])
    {
        // the L has squares of its rectangle that lie wholly in the notch, which touch no water
        let outline = if shape == 0 {
            rectangle((400.0, 400.0), 300.0, 60.0, degrees)
        } else {
            l_shape((350.0, 250.0), 300.0, 60.0, degrees)
        };
        let lake = lake_of("osm/way/9", outline);
        let net = lakes_net(vec![lake.clone()]);
        let planes = plan_of(&base, &net, &levels_of(&net, &base));
        assert_ne!(planes.planes.len(), 0);
        for plane in &planes.planes {
            assert!(
                plane.side_m >= LAKE_PLANE_MIN_SIDE_M,
                "a plane of {} m",
                plane.side_m
            );
            let half = plane.side_m / 2.0;
            let steps = 40_u32;
            let mut wet = false;
            let (sin, cos) = plane.yaw.sin_cos();
            for i in 0..=steps {
                for j in 0..=steps {
                    let (u, v) = (
                        -half + plane.side_m * f64::from(i) / f64::from(steps),
                        -half + plane.side_m * f64::from(j) / f64::from(steps),
                    );
                    let p = (
                        plane.centre.0 + u * cos + v * sin,
                        plane.centre.1 - u * sin + v * cos,
                    );
                    wet |= lake.in_water(p);
                }
            }
            assert!(
                wet,
                "a plane at {:?} (side {}) at {degrees} degrees touches no water",
                plane.centre, plane.side_m
            );
        }
    }
}

/// A round lake of 60 m radius on ground that falls away 1:1 from its shore: a raise there would be a wall.
fn steep_shore(x: f64, y: f64) -> f64 {
    let d = (x - 400.0).hypot(y - 400.0) - 60.0;
    if d > 0.0 { 100.0 - d } else { 100.0 }
}

#[test]
fn no_vertex_is_raised_by_more_than_a_metre() {
    // Raise a vertex only where that takes at most 1 m; elsewhere the ground stays and the place is a leak. The plan and
    // the carve raise the same vertices by the same amounts.
    let base = grid(4.0, 800.0, steep_shore);
    let lake = lake_of("osm/way/9", circle((400.0, 400.0), 60.0, 96));
    let net = lakes_net(vec![lake]);
    let levels = levels_of(&net, &base);
    let level = levels.lake_level["osm/way/9"];
    let planes = plan_of(&base, &net, &levels);
    let (carved, found) = carved_of(&base, &net, &levels, &planes);
    for (&vertex, &target) in &planes.raised {
        let own = f64::from(base.h[vertex]);
        assert!(
            target - own <= LAKE_RAISE_MAX_M + 1e-6,
            "vertex {vertex} is planned {} m up",
            target - own
        );
        assert!((target - (level + LAKE_GROUND_ABOVE_M)).abs() < 1e-6);
    }
    let mut raised = 0;
    for (index, (&own, &now)) in base.h.iter().zip(&carved.heightmap.h).enumerate() {
        let rise = f64::from(now) - f64::from(own);
        if rise > 1e-6 && !planes.raised.contains_key(&index) {
            // a vertex the plan did not raise may be changed by the bank or the bed, but not built up past a metre
            assert!(rise <= 1.0 + 1e-3, "vertex {index} is built up {rise} m");
        }
        if planes.raised.contains_key(&index) {
            raised += 1;
            assert!(rise <= 1.0 + 1e-3, "vertex {index} is raised {rise} m");
        }
    }
    assert!(raised > 0, "nothing was raised on the shore at all");
    // what is left under the water on the steep shore is reported once, for the lake, with its worst place
    let leaks: Vec<&Violation> = found.iter().filter(|v| v.rule == Rule::WaterLeak).collect();
    assert_eq!(leaks.len(), 1, "{leaks:?}");
    assert!(
        leaks[0].message.contains("osm/way/9"),
        "{}",
        leaks[0].message
    );
}

#[test]
fn the_raise_of_the_plan_is_the_raise_of_the_carve() {
    // One computation, one result: every vertex the plan raises ends at the target in the carved ground, unless it lies in a
    // channel, and the carve raises nothing else of its own.
    let base = grid(2.0, 400.0, |x, _| 100.0 - 0.004 * (x - 200.0));
    let lake = lake_of("osm/way/9", rectangle((200.0, 200.0), 90.0, 50.0, 25.0));
    let net = lakes_net(vec![lake.clone()]);
    let levels = levels_of(&net, &base);
    let planes = plan_of(&base, &net, &levels);
    let (carved, _) = carved_of(&base, &net, &levels, &planes);
    assert_ne!(planes.raised.len(), 0);
    for (&vertex, &target) in &planes.raised {
        let got = f64::from(carved.heightmap.h[vertex]);
        let own = f64::from(base.h[vertex]);
        // no channel in this map: the carve ends exactly where the plan said, not merely above the old ground
        assert!(
            (got - target).abs() < 1e-3,
            "vertex {vertex}: ground {own}, planned {target}, carved {got}"
        );
    }
    // nothing outside the plan is built up within the planes
    let size = base.size as usize;
    for (index, (&own, &now)) in base.h.iter().zip(&carved.heightmap.h).enumerate() {
        if now > own + 1e-4 && !planes.raised.contains_key(&index) {
            let p = ((index % size) as f64 * 2.0, (index / size) as f64 * 2.0);
            assert!(
                !covered(&planes, p) || lake.in_water(p),
                "vertex {index} at {p:?} is built up by something other than the plan"
            );
        }
    }
}

#[test]
fn without_a_plane_model_nothing_is_raised() {
    // No plane model in the catalog: no plane and no raise either.
    let base = grid(2.0, 400.0, |x, _| 100.0 - 0.01 * (x - 200.0));
    let net = lakes_net(vec![lake_of(
        "osm/way/9",
        rectangle((200.0, 200.0), 90.0, 50.0, 0.0),
    )]);
    let levels = levels_of(&net, &base);
    let dry = waterfix::dry_catalog();
    let planes = naves_core::water::pieces::lake_planes(&base, &net, &levels, &dry);
    assert_eq!(planes.planes.len(), 0);
    assert_eq!(planes.raised.len(), 0);
    assert!(
        planes.warnings.iter().any(|w| w.contains("plane")),
        "{:?}",
        planes.warnings
    );
    let full = naves_core::water::pieces::lake_planes(&base, &net, &levels, &water_catalog());
    assert_ne!(full.planes.len(), 0);
}

#[test]
fn a_ring_of_300_km_radius_on_a_small_map_ends_quickly() {
    // The planes are made only where they meet the map: the number is bounded by the map's area, not by the lake's.
    let base = grid(8.0, 2048.0, |_, _| 100.0);
    let lake = lake_of("osm/way/9", circle((1024.0, 1024.0), 300_000.0, 500));
    let net = lakes_net(vec![lake]);
    let levels = levels_of(&net, &base);
    let planes = plan_of(&base, &net, &levels);
    let bound = (2048.0_f64 / 51.0 + 2.0).powi(2);
    assert!(
        (planes.planes.len() as f64) <= bound * 1.5,
        "{} planes on a map of 2048 m",
        planes.planes.len()
    );
    for plane in &planes.planes {
        let reach = plane.side_m * std::f64::consts::SQRT_2 / 2.0;
        assert!(
            plane.centre.0 > -reach
                && plane.centre.0 < 2048.0 + reach
                && plane.centre.1 > -reach
                && plane.centre.1 < 2048.0 + reach,
            "a plane at {:?} is off the map",
            plane.centre
        );
    }
    // all of the map is water
    for p in [
        (10.0, 10.0),
        (1000.0, 1000.0),
        (2040.0, 2040.0),
        (2040.0, 10.0),
    ] {
        assert!(covered(&planes, p), "{p:?} is water in no plane");
    }
}

#[test]
fn the_planes_of_a_map_are_capped_with_a_warning() {
    // A named cap on the total: where it is hit, the lake is covered as far as the cap allows and the plan says so.
    let base = grid(16.0, 16_384.0, |_, _| 100.0);
    let lake = lake_of(
        "osm/way/9",
        rectangle((8192.0, 8192.0), 30_000.0, 30_000.0, 17.0),
    );
    let net = lakes_net(vec![lake]);
    let levels = levels_of(&net, &base);
    let planes = plan_of(&base, &net, &levels);
    assert_eq!(planes.planes.len(), LAKE_PLANES_MAX);
    assert!(
        planes.warnings.iter().any(|w| w.contains("osm/way/9")),
        "{:?}",
        planes.warnings
    );
}

#[test]
fn a_leak_next_to_a_channel_is_reported_once_with_its_worst_place() {
    // A stream flows into a three-cornered lake over the corner of its planes on flat ground: its channel lies under the
    // lake's level inside the planes, outside the outline. That is water over dry ground and the lake is named once, at the worst place.
    let base = grid(2.0, 600.0, |_, _| 100.0);
    let lake = lake_of(
        "osm/way/9",
        vec![(260.0, 260.0), (340.0, 260.0), (260.0, 340.0)],
    );
    let mut net = one_reach(
        "8#0",
        WaterClass::Stream,
        6.0,
        vec![(380.0, 380.0), (290.0, 290.0)],
    );
    net.lakes.push(lake);
    let levels = levels_of(&net, &base);
    let planes = plan_of(&base, &net, &levels);
    let (_, found) = carved_of(&base, &net, &levels, &planes);
    let leaks: Vec<&Violation> = found
        .iter()
        .filter(|v| v.rule == Rule::WaterLeak && v.message.contains("osm/way/9"))
        .collect();
    assert_eq!(leaks.len(), 1, "{found:?}");
    assert!(leaks[0].message.contains("m2"), "{}", leaks[0].message);
    // the worst place lies in a plane and outside the water
    let at = leaks[0].at;
    assert!(covered(&planes, at), "{at:?} lies in no plane");
}

#[test]
fn a_lake_without_a_leak_makes_no_finding() {
    let base = grid(2.0, 600.0, |_, _| 100.0);
    let net = lakes_net(vec![lake_of(
        "osm/way/9",
        rectangle((300.0, 300.0), 100.0, 60.0, 30.0),
    )]);
    let levels = levels_of(&net, &base);
    let planes = plan_of(&base, &net, &levels);
    let (_, found) = carved_of(&base, &net, &levels, &planes);
    assert!(found.iter().all(|v| v.rule != Rule::WaterLeak), "{found:?}");
}

#[test]
fn the_planes_hold_what_the_plane_type_says() {
    // `Plane::holds` is the one test of a square; a plane turned by 30 degrees holds its own corner and not the point beyond.
    let plane = Plane {
        lake: "x".to_string(),
        centre: (100.0, 100.0),
        yaw: 30.0_f64.to_radians(),
        side_m: 20.0,
    };
    let (sin, cos) = 30.0_f64.to_radians().sin_cos();
    // the corner at (+10, +10) of the square's own frame
    let corner = (
        100.0 + 10.0 * cos + 10.0 * sin,
        100.0 - 10.0 * sin + 10.0 * cos,
    );
    assert!(plane.holds(corner));
    let beyond = (
        100.0 + 10.5 * cos + 10.5 * sin,
        100.0 - 10.5 * sin + 10.5 * cos,
    );
    assert!(!plane.holds(beyond));
}

#[test]
fn a_steep_shore_splits_squares_and_the_children_cover_all_the_water() {
    // Where raising a vertex would take more than a metre, a square is split into four; the children overlap, so no point
    // of the water between them is missed. A plane of the plan is smaller than the full 52 m, and all the water is covered.
    let base = grid(2.0, 800.0, steep_shore);
    let lake = lake_of("osm/way/9", circle((400.0, 400.0), 60.0, 96));
    let net = lakes_net(vec![lake.clone()]);
    let planes = plan_of(&base, &net, &levels_of(&net, &base));
    assert!(
        planes.planes.iter().any(|plane| plane.side_m < 40.0),
        "no square was split: sides {:?}",
        planes.planes.iter().map(|p| p.side_m).collect::<Vec<_>>()
    );
    // the children of a split square are half of it and the overlap of the plan, so that the water between them is not missed
    let child = LAKE_PLANE_SIDE_M / 2.0 + LAKE_PLANE_OVERLAP_M;
    assert!(
        planes
            .planes
            .iter()
            .any(|plane| (plane.side_m - child).abs() < 1e-9),
        "no child of {child} m: sides {:?}",
        planes.planes.iter().map(|p| p.side_m).collect::<Vec<_>>()
    );
    let wet = water_points(&lake, 800.0, 0.5);
    let missing: Vec<&Pt> = wet.iter().filter(|p| !covered(&planes, **p)).collect();
    assert!(
        missing.is_empty(),
        "{} of {} points of the water lie in no plane, e.g. {:?}",
        missing.len(),
        wet.len(),
        missing.first()
    );
}

#[test]
fn a_ring_of_3_000_000_000_km_is_cut_to_the_map_before_the_squares_are_counted() {
    // The grid of squares is clipped to the map, on both axes, before the loop: a ring of 3 * 10^12 m would take 10^11 squares
    // along an axis that is not clipped and the test would not end; clipped, it ends with the squares of the map only. The
    // check is the count, not a clock.
    let base = grid(8.0, 2048.0, |_, _| 100.0);
    let lake = lake_of("osm/way/9", circle((1024.0, 1024.0), 3.0e12, 500));
    let net = lakes_net(vec![lake]);
    let levels = levels_of(&net, &base);
    let planes = plan_of(&base, &net, &levels);
    assert_ne!(planes.planes.len(), 0);
    assert!(planes.planes.len() < 2_000, "{}", planes.planes.len());
}

/// What a reader of the lake's leak counts on the carved ground, worked out the plain way: the vertices inside a plane and
/// outside the water whose ground lies more than 0.3 m under the level, their number, and the deepest.
fn leak_by_hand(
    lake: &Lake,
    level: f64,
    planes: &LakePlanes,
    ground: &Heightmap,
) -> (usize, f64, Pt) {
    let cell = f64::from(ground.cell_m);
    let mut count = 0;
    let mut worst = (0.0_f64, (0.0, 0.0));
    for row in 0..ground.size {
        for col in 0..ground.size {
            let p = (f64::from(col) * cell, f64::from(row) * cell);
            if lake.in_water(p) || !planes.planes.iter().any(|plane| plane.holds(p)) {
                continue;
            }
            let depth = level - f64::from(ground.sample(p.0, p.1).height);
            if depth > 0.3 {
                count += 1;
                if depth > worst.0 {
                    worst = (depth, p);
                }
            }
        }
    }
    (count, worst.0, worst.1)
}

#[test]
fn the_leak_of_a_lake_is_counted_once_per_vertex_and_named_at_the_deepest_one() {
    // The finding says how many square metres lie under the water (each vertex once, 16 m2 or more) and where the worst
    // place is: worked out here the plain way on the carved ground, over ground that falls away from the lake at different
    // grades (the deeper the slope, the further the planes reach over ground that cannot be raised by a metre).
    let mut named = 0;
    let mut small = 0;
    for step in 0..40_u32 {
        let grade = 0.018 + 0.0004 * f64::from(step);
        let base = grid(1.0, 600.0, |x, y| {
            100.0 - grade * (x - 300.0).max(0.0) - 0.4 * grade * (y - 300.0).max(0.0)
        });
        let lake = lake_of("osm/way/9", rectangle((300.0, 300.0), 100.0, 60.0, 30.0));
        let net = lakes_net(vec![lake.clone()]);
        // a level the low side of the shore does not hold, as an inflow or a released loop can leave one
        let mut levels = levels_of(&net, &base);
        let level = 99.3;
        levels.lake_level.insert("osm/way/9".to_string(), level);
        let planes = plan_of(&base, &net, &levels);
        let (carved, found) = carved_of(&base, &net, &levels, &planes);
        let (count, depth, place) = leak_by_hand(&lake, level, &planes, &carved.heightmap);
        let leaks: Vec<&Violation> = found
            .iter()
            .filter(|v| v.rule == Rule::WaterLeak && v.message.contains("osm/way/9"))
            .collect();
        if count >= 16 {
            named += 1;
            assert_eq!(leaks.len(), 1, "grade {grade}: {count} m2: {found:?}");
            let message = &leaks[0].message;
            assert!(
                message.contains(&format!("over {count} m2")),
                "grade {grade}: {count} m2 by hand, the finding says: {message}"
            );
            assert!(
                message.contains(&format!("up to {depth:.2} m")),
                "grade {grade}: deepest {depth:.2} m by hand, the finding says: {message}"
            );
            let at = leaks[0].at;
            let got = level - f64::from(carved.heightmap.sample(at.0, at.1).height);
            assert!(
                (got - depth).abs() < 1e-3,
                "grade {grade}: the finding is at {at:?} ({got:.2} m deep), the worst is at {place:?} ({depth:.2} m)"
            );
        } else {
            if count > 0 {
                small += 1;
            }
            assert!(
                leaks.is_empty(),
                "grade {grade}: {count} m2 is under the 16 m2 limit: {leaks:?}"
            );
        }
    }
    assert!(
        named >= 10 && small >= 1,
        "named {named}, under the limit but not none {small}"
    );
}

#[test]
fn only_the_lakes_that_got_a_plane_are_counted_as_covered() {
    // An intermittent lake carries no water and gets no plane: the count of lakes with a plane leaves it out.
    let base = grid(4.0, 800.0, |_, _| 100.0);
    let wet = lake_of("osm/way/9", rectangle((200.0, 200.0), 100.0, 60.0, 0.0));
    let mut dry = lake_of("osm/way/10", rectangle((600.0, 600.0), 100.0, 60.0, 0.0));
    dry.intermittent = true;
    let net = lakes_net(vec![wet, dry]);
    let levels = levels_of(&net, &base);
    let catalog = water_catalog();
    let planes = plan_of(&base, &net, &levels);
    let (carved, _) = carved_of(&base, &net, &levels, &planes);
    let surfaces = naves_core::water::pieces::surface_objects(
        &carved.heightmap,
        &net,
        &levels,
        &planes,
        &catalog,
        7,
        &BTreeMap::new(),
    );
    assert_eq!(surfaces.counts.lakes_with_plane, 1);
}
