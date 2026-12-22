// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Bridges over water in the build (water plan Task 7): a river without an OpenStreetMap bridge gets one, a crossing
//! with no room is a causeway, and every bridge over water keeps 2 m over its surface.

#![cfg(unix)]
#![expect(clippy::unwrap_used, reason = "test code fails loudly")]

mod common;

use common::{Bridges, project_water_bridges, quiet, setup};
use naves_core::heightmap::MapGeo;
use naves_core::project::{HeightSolve, Project};
use naves_core::validate::{Rule, Violation};
use naves_core::water::WATER_CLEARANCE_M;
use naves_export::generate::{Generated, Stages, generate_with};

/// The ground of the fixture, and the surface of its river: the bank top is the ground and the water 0.3 m below it.
const SURFACE_M: f64 = 499.7;

fn water_stages(water: bool) -> Stages {
    Stages {
        water,
        rail: true,
        ..Stages::DEFAULT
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
            o.model.to_lowercase().contains("bridge")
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

#[test]
fn a_bridge_keeps_2_m_above_the_surface() {
    for solve in [HeightSolve::Joints, HeightSolve::Grid] {
        for what in [
            Bridges::default(),
            Bridges {
                osm: true,
                ..Bridges::default()
            },
        ] {
            let (built, _) = built(what, solve);
            assert!(
                found(&built, Rule::WaterClearance).is_empty(),
                "{solve:?} {what:?}: {:?}",
                found(&built, Rule::WaterClearance)
            );
        }
    }
    assert!((WATER_CLEARANCE_M - 2.0).abs() < 1e-12);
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
    assert_eq!(clearance.len(), 1, "{clearance:?}");
    assert!(
        (clearance[0].at.0 - place.0).hypot(clearance[0].at.1 - place.1) < 20.0,
        "{clearance:?}"
    );
}

#[test]
fn a_crossing_with_no_room_is_a_causeway() {
    let (built, p) = built(
        Bridges {
            side: true,
            ..Bridges::default()
        },
        HeightSolve::Joints,
    );
    let place = at(&p, 300.0, 500.0);
    let near = bridges_near(&built, place, 20.0);
    assert!(near.is_empty(), "{near:?}");
    let over = found(&built, Rule::RoadOverWater);
    assert_eq!(over.len(), 1, "{over:?}");
    assert!(over[0].message.contains("no room"), "{over:?}");
    assert!((over[0].at.0 - place.0).abs() < 1.0, "{over:?}");
    // the road goes over on ground that is not dug
    for dx in [-6.0, -3.0, 0.0, 3.0, 6.0] {
        let q = at(&p, 300.0 + dx, 500.0);
        let ground = f64::from(built.heightmap.sample(q.0, q.1).height);
        assert!(ground > SURFACE_M, "at dx {dx}: {ground:.2} m");
    }
    assert!(
        found(&built, Rule::RoadInWater).is_empty(),
        "{:?}",
        found(&built, Rule::RoadInWater)
    );
}
