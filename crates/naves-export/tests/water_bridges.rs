// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Bridges over water in the build (water plan Task 7): a river without an OpenStreetMap bridge gets one, a crossing
//! with no room is a causeway, and the height solves keep a bridge 0.5 m over the water, telling every deck under 2 m.

#![cfg(unix)]
#![expect(clippy::unwrap_used, reason = "test code fails loudly")]

mod common;

use common::{Bridges, project_water_bridges, quiet, setup};
use naves_core::edits::{By, NewShape, ShapeKind, Stage, TerrainEdits};
use naves_core::heightmap::MapGeo;
use naves_core::objects::PlacedObject;
use naves_core::project::{HeightSolve, Project};
use naves_core::validate::{Rule, Violation};
use naves_core::water::{WATER_CLEARANCE_M, WATER_CLEARANCE_ROW_M};
use naves_export::generate::{Generated, Stages, generate_with};

/// The ground of the fixture, and the surface of its river: the bank top is the ground and the water 0.3 m below it.
const SURFACE_M: f64 = 499.7;

fn water_stages(water: bool) -> Stages {
    Stages {
        water,
        rail: true,
        ..Stages::NO_PLANTS
    }
}

/// The build of the fixture with the water on and the place of a map point of the fixture in it.
fn built(what: Bridges, solve: HeightSolve) -> (Generated, Project) {
    let (_dir, env, proj) = setup();
    let mut p = project_water_bridges(&proj, what);
    p.roads.height_solve = solve;
    let built = generate_with(&proj, &p, &env.tools(), water_stages(true), &quiet).unwrap();
    (built, p)
}

fn at(p: &Project, x: f64, y: f64) -> (f64, f64) {
    let frame = MapGeo::new(p).unwrap();
    frame.to_map(common::lat_of(y), common::lon_of(x)).unwrap()
}

fn found(built: &Generated, rule: Rule) -> Vec<&Violation> {
    built.violations.iter().filter(|v| v.rule == rule).collect()
}

/// The bridge objects within `reach` metres of the map point `place`, with their heights.
fn bridges_near(built: &Generated, place: (f64, f64), reach: f64) -> Vec<(String, f64)> {
    built
        .objects
        .iter()
        .filter(|o| {
            (o.model.to_lowercase().contains("bridge") || o.model.to_lowercase().contains("panel_"))
                && (o.x - place.0).hypot(o.y - place.1) <= reach
        })
        .map(|o| (o.model.clone(), o.yaw))
        .collect()
}

#[test]
fn an_untagged_road_over_a_river_gets_a_bridge() {
    let (built, p) = built(Bridges::default(), HeightSolve::Joints);
    let place = at(&p, 300.0, 500.0);
    assert!(
        !bridges_near(&built, place, 15.0).is_empty(),
        "no bridge over the river"
    );
    // the bed is dug under the deck
    let bed = f64::from(built.heightmap.sample(place.0, place.1).height);
    assert!(
        bed < SURFACE_M - 1.0,
        "the river under the deck is {bed:.2} m"
    );
    for rule in [
        Rule::RoadNotDrivable,
        Rule::RoadOverWater,
        Rule::RoadInWater,
    ] {
        assert!(found(&built, rule).is_empty(), "{:?}", found(&built, rule));
    }
}

/// How high over the water the finding says the deck stands.
fn stands(finding: &Violation) -> f64 {
    let (_, after) = finding.message.split_once(" stands ").unwrap();
    after.split_once(" m ").unwrap().0.parse().unwrap()
}

#[test]
fn an_added_bridge_is_lifted_as_an_openstreetmap_one_and_told_under_2_m() {
    for solve in [HeightSolve::Joints, HeightSolve::Grid] {
        for osm in [false, true] {
            let (built, _) = built(
                Bridges {
                    osm,
                    ..Bridges::default()
                },
                solve,
            );
            // not lifted to 2 m at the cost of the roads beside it, but the deck under 2 m is told
            for finding in found(&built, Rule::WaterClearance) {
                assert!(stands(finding) >= 0.45, "{solve:?} {osm}: {finding:?}");
            }
        }
    }
    assert!((WATER_CLEARANCE_M - 2.0).abs() < 1e-12);
    assert!((WATER_CLEARANCE_ROW_M - 0.5).abs() < 1e-12);
    // the joint solve has no other reason to lift the bridges of the flat map
    for osm in [false, true] {
        let (built, p) = built(
            Bridges {
                osm,
                ..Bridges::default()
            },
            HeightSolve::Joints,
        );
        let place = at(&p, 300.0, if osm { 650.0 } else { 500.0 });
        let low: Vec<_> = found(&built, Rule::WaterClearance)
            .into_iter()
            .filter(|f| (f.at.0 - place.0).hypot(f.at.1 - place.1) < 30.0)
            .collect();
        assert_eq!(low.len(), 1, "{osm}: {low:?}");
        assert!(stands(low[0]) < 1.0, "{low:?}");
    }
}

#[test]
fn a_rail_over_a_river_gets_a_rail_bridge() {
    let (built, p) = built(
        Bridges {
            rail: true,
            ..Bridges::default()
        },
        HeightSolve::Joints,
    );
    let place = at(&p, 300.0, 800.0);
    assert!(
        !bridges_near(&built, place, 45.0).is_empty(),
        "no rail bridge over the river: {:?}",
        found(&built, Rule::RailBridgeNotBuilt)
    );
    let bed = f64::from(built.heightmap.sample(place.0, place.1).height);
    assert!(
        bed < SURFACE_M - 1.0,
        "the river under the track is {bed:.2} m"
    );
    // the track keeps its height, so the clearance is the finding
    let clearance = found(&built, Rule::WaterClearance);
    assert_eq!(
        clearance
            .iter()
            .filter(|f| (f.at.0 - place.0).hypot(f.at.1 - place.1) < 20.0)
            .count(),
        1,
        "{clearance:?}"
    );
}

#[test]
fn a_crossing_with_no_room_is_a_causeway() {
    let (built, p) = built(
        Bridges {
            short: true,
            ..Bridges::default()
        },
        HeightSolve::Joints,
    );
    let place = at(&p, 300.0, 500.0);
    let near = bridges_near(&built, place, 20.0);
    assert!(near.is_empty(), "{near:?}");
    let over = found(&built, Rule::RoadOverWater);
    assert_eq!(over.len(), 1, "{over:?}");
    assert!(over[0].message.contains("dead end"), "{over:?}");
    assert!((over[0].at.0 - place.0).abs() < 1.0, "{over:?}");
    // the road goes over on ground that is not dug
    for dx in [-6.0, -3.0, 0.0, 3.0] {
        let q = at(&p, 300.0 + dx, 500.0);
        let ground = f64::from(built.heightmap.sample(q.0, q.1).height);
        assert!(ground > SURFACE_M, "at dx {dx}: {ground:.2} m");
    }
    // which closes the river, and that is told
    let closed = found(&built, Rule::RiverClosed);
    let near = |v: &&&Violation| (v.at.0 - place.0).hypot(v.at.1 - place.1) < 10.0;
    assert_eq!(closed.iter().filter(near).count(), 1, "{closed:?}");
    assert!(
        found(&built, Rule::RoadInWater).is_empty(),
        "{:?}",
        found(&built, Rule::RoadInWater)
    );
}

#[test]
fn the_grid_solve_raises_an_added_bridge_for_the_water() {
    // a service road gets a shallow bridge, which nothing but the water lifts
    let (built, p) = built(
        Bridges {
            road: "service",
            ..Bridges::default()
        },
        HeightSolve::Grid,
    );
    assert!(
        !bridges_near(&built, at(&p, 300.0, 500.0), 15.0).is_empty(),
        "no bridge over the river"
    );
    for finding in found(&built, Rule::WaterClearance) {
        assert!(stands(finding) >= 0.45, "{finding:?}");
    }
}

#[test]
fn an_added_bridge_is_counted_as_one_and_not_as_openstreetmaps() {
    let (_dir, env, proj) = setup();
    let p = project_water_bridges(&proj, Bridges::default());
    let lines = std::cell::RefCell::new(Vec::new());
    generate_with(&proj, &p, &env.tools(), water_stages(true), &|line| {
        lines.borrow_mut().push(line.to_string());
    })
    .unwrap();
    let lines = lines.into_inner();
    assert!(
        lines
            .iter()
            .any(|l| l.starts_with("Water crossings: road 0 bridge, 1 added bridge,")),
        "{lines:?}"
    );
}

/// The first number before ` m` in the finding's message after `before`.
fn metres(finding: &Violation, before: &str) -> f64 {
    let (_, after) = finding.message.split_once(before).unwrap();
    after.split_once(" m").unwrap().0.parse().unwrap()
}

#[test]
fn an_added_bridge_in_a_shallow_cut_meets_the_road_at_both_ends() {
    // the river cuts 2 m through a crest: an arch would need the deck metres higher than the road can come, and two
    // concrete bridges end to end would end beyond the crest, high over the ground
    for solve in [HeightSolve::Grid, HeightSolve::Joints] {
        let (_dir, env, proj) = setup();
        let mut p = common::project_water_crest_river(&proj);
        p.roads.height_solve = solve;
        let built = generate_with(&proj, &p, &env.tools(), water_stages(true), &quiet).unwrap();
        assert!(
            found(&built, Rule::BridgeBuried).is_empty(),
            "{solve:?}: {:?}",
            found(&built, Rule::BridgeBuried)
        );
        // the last vertex under a deck is the water's and is not filled: less than a metre is left at an end
        for finding in found(&built, Rule::BridgeEndStep) {
            assert!(
                metres(finding, "terrain is ") < 0.5,
                "{solve:?}: {finding:?}"
            );
        }
        if solve == HeightSolve::Joints {
            for finding in found(&built, Rule::RoadMissesTerrain) {
                assert!(metres(finding, "terrain by ") < 1.0, "{finding:?}");
            }
        }
    }
}

/// Digs a pit 4 m deep and twice `half` wide at the map point (`x`, `y`) into the finished ground of the project.
fn pit(proj: &std::path::Path, x: f64, y: f64, half: f64) {
    shape(proj, (x, y), half, (ShapeKind::Pit, 4.0), Stage::Finish);
}

/// Shapes the ground of `stage` in the square around `at`, twice `half` wide, with a soft edge of 2 m.
fn shape(
    proj: &std::path::Path,
    (x, y): (f64, f64),
    half: f64,
    (kind, height): (ShapeKind, f64),
    stage: Stage,
) {
    let mut edits = TerrainEdits::default();
    edits
        .add_shape(NewShape {
            kind,
            ring: [(-half, -half), (half, -half), (half, half), (-half, half)]
                .iter()
                .map(|(dx, dy)| (common::lat_of(y + dy), common::lon_of(x + dx)))
                .collect(),
            line: Vec::new(),
            width_m: None,
            target: None,
            from: None,
            to: None,
            height_m: Some(height),
            blend_m: 2.0,
            stage,
            attached: None,
            by: By::User,
        })
        .unwrap();
    edits.save(proj).unwrap();
}

#[test]
fn a_driveway_bridge_in_a_road_is_built_and_one_to_a_yard_is_told() {
    let (_dir, env, proj) = setup();
    let p = common::project_water_driveway_bridge(&proj);
    let built = generate_with(&proj, &p, &env.tools(), water_stages(true), &quiet).unwrap();
    assert!(
        !bridges_near(&built, at(&p, 300.0, 500.0), 15.0).is_empty(),
        "no bridge over the river"
    );
    // the bridge to the yard is only painted, and told
    let painted = found(&built, Rule::BridgePainted);
    assert_eq!(painted.len(), 1, "{painted:?}");
    assert!(painted[0].message.contains("716"), "{painted:?}");
    let place = at(&p, 300.0, 700.0);
    assert!((painted[0].at.0 - place.0).hypot(painted[0].at.1 - place.1) < 1.0);
}

#[test]
fn a_road_across_a_river_at_an_angle_has_ground_up_to_the_deck() {
    let (_dir, env, proj) = setup();
    let p = common::project_water_slanting_bridge(&proj);
    let built = generate_with(&proj, &p, &env.tools(), water_stages(true), &quiet).unwrap();
    assert!(
        !bridges_near(&built, at(&p, 300.0, 500.0), 15.0).is_empty(),
        "no bridge is built"
    );
    assert_eq!(found(&built, Rule::BridgeEndHole), Vec::<&Violation>::new());
}

#[test]
fn a_hole_in_the_road_beside_a_deck_is_told() {
    let (_dir, env, proj) = setup();
    let p = project_water_bridges(&proj, Bridges::default());
    // the finished ground is dug away on both sides of the river, under the ends of the bridge
    pit(&proj, 300.0, 500.0, 40.0);
    let built = generate_with(&proj, &p, &env.tools(), water_stages(true), &quiet).unwrap();
    assert_ne!(
        found(&built, Rule::BridgeEndHole).len(),
        0,
        "{:?}",
        bridges_near(&built, at(&p, 300.0, 500.0), 15.0)
    );
}

#[test]
fn a_lake_whose_shore_is_dug_away_hangs_and_is_told() {
    let (_dir, env, proj) = setup();
    let p = common::project_water_lake(&proj);
    pit(&proj, 500.0, 430.0, 60.0);
    let built = generate_with(&proj, &p, &env.tools(), water_stages(true), &quiet).unwrap();
    assert!(
        found(&built, Rule::WaterLeak)
            .iter()
            .any(|v| v.message.contains("hangs over the ground along")),
        "{:?}",
        found(&built, Rule::WaterLeak)
    );
}

#[test]
fn a_lake_comes_down_to_the_low_end_of_its_shore() {
    let (_dir, env, proj) = setup();
    let p = common::project_water_lake_low_end(&proj);
    let built = generate_with(&proj, &p, &env.tools(), water_stages(true), &quiet).unwrap();
    let planes: Vec<f32> = built
        .objects
        .iter()
        .zip(&built.heights)
        .filter(|(object, _)| object.model.contains("lake_"))
        .map(|(_, height)| *height)
        .collect();
    assert_ne!(planes.len(), 0);
    // most of the shore lies at 500 m
    assert!(planes.iter().all(|height| *height < 499.6), "{planes:?}");
}

#[test]
fn a_bridge_on_an_aisle_in_a_car_park_is_no_road() {
    let (_dir, env, proj) = setup();
    let p = common::project_bridge_in_car_park(&proj);
    let built = generate_with(&proj, &p, &env.tools(), water_stages(false), &quiet).unwrap();
    let place = at(&p, 500.0, 465.0);
    let in_lot: Vec<&str> = built
        .objects
        .iter()
        .filter(|o| (o.x - place.0).abs() < 45.0 && (o.y - place.1).abs() < 20.0)
        .map(|o| o.model.as_str())
        .collect();
    assert_eq!(in_lot, Vec::<&str>::new());
    assert_eq!(found(&built, Rule::BridgePainted).len(), 1);
}

#[test]
fn a_mound_in_a_river_keeps_the_shape_the_user_gave_it() {
    let build = |mound: bool| {
        let (_dir, env, proj) = setup();
        let p = project_water_bridges(&proj, Bridges::default());
        if mound {
            shape(
                &proj,
                (300.0, 350.0),
                4.0,
                (ShapeKind::Mound, 3.0),
                Stage::Finish,
            );
        }
        let built = generate_with(&proj, &p, &env.tools(), water_stages(true), &quiet).unwrap();
        (built.heightmap, at(&p, 300.0, 350.0))
    };
    let ((plain, place), (mound, _)) = (build(false), build(true));
    let near = |k: u32, middle: f64| (f64::from(k) * f64::from(plain.cell_m) - middle).abs() < 3.5;
    let core: Vec<f32> = (0..plain.size)
        .flat_map(|row| (0..plain.size).map(move |col| (col, row)))
        .filter(|&(col, row)| near(col, place.0) && near(row, place.1))
        .map(|(col, row)| mound.at(col, row) - plain.at(col, row))
        .collect();
    assert!(core.len() >= 9, "{core:?}");
    assert!(core.iter().all(|up| (up - 3.0).abs() < 1e-3), "{core:?}");
}

#[test]
fn a_stream_does_not_climb_to_the_rim_of_a_pond_that_is_left_dry() {
    let (_dir, env, proj) = setup();
    let p = common::project_water_pond_stream(&proj);
    // the shore on the lower side is dug away
    pit(&proj, 500.0, 522.0, 8.0);
    let built = generate_with(&proj, &p, &env.tools(), water_stages(true), &quiet).unwrap();
    assert_eq!(found(&built, Rule::LakeLeftOut).len(), 1);
    assert!(built.objects.iter().all(|o| !o.model.contains("lake_")));
    let place = at(&p, 500.0, 500.0);
    let stream: Vec<(&PlacedObject, f64, f64)> = built
        .objects
        .iter()
        .zip(built.heights.iter().zip(&built.pitches))
        .filter(|(o, _)| o.model.contains("streambed_") && o.model.contains("straight"))
        .map(|(o, (height, pitch))| (o, f64::from(*height), *pitch))
        .collect();
    // it runs to the south, and no piece rises that way
    assert!(
        stream.iter().all(|(_, _, pitch)| *pitch < 1e-6),
        "{stream:?}"
    );
    // the last piece ends in the ground before the hollow: half the length of the water of the long and the short piece
    // away from its middle, which stands 0.34 m under the water
    let (last, height, pitch) = stream
        .iter()
        .min_by(|a, b| (a.0.y - place.1).total_cmp(&(b.0.y - place.1)))
        .unwrap();
    let half = last.scale
        * if last.model.contains("long") {
            10.0
        } else {
            4.0
        };
    let water = height + 0.34 + pitch.tan() * half;
    let ground = built.heightmap.sample_game(last.x, last.y - half);
    assert!(
        water < ground,
        "{water:.2} m over the ground at {ground:.2} m"
    );
}
