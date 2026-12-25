// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Water beside roads and railways in the build: it makes room beside what is built, and an abandoned railway gives way to
//! a river.

#![cfg(unix)]
#![expect(clippy::unwrap_used, reason = "a test fails loudly")]

mod common;

use std::path::Path;

use common::{project_water_along, quiet, setup};
use naves_core::project::Project;
use naves_core::validate::Rule;
use naves_export::generate::{Generated, Stages, generate_with};

/// The build of `make` with the water stage on.
fn built(make: &dyn Fn(&Path) -> Project, corridor: bool) -> Generated {
    let (_dir, env, proj) = setup();
    let p = make(&proj);
    let stages = Stages {
        water: true,
        rail: true,
        corridor,
        ..Stages::DEFAULT
    };
    generate_with(&proj, &p, &env.tools(), stages, &quiet).unwrap()
}

#[test]
fn a_stream_right_beside_a_road_keeps_its_water() {
    let stream = [("waterway", "stream")];
    let road = [("highway", "tertiary")];
    // without the corridor step, which gives this road its room before the pieces are laid
    let near = built(
        &|proj| project_water_along(proj, &stream, &road, 5.0),
        false,
    );
    let hidden = near.water_report.unwrap().streams.hidden_km * 1000.0;
    assert!(hidden < 20.0, "{hidden:.0} m without water");
    assert!(
        near.violations
            .iter()
            .all(|v| v.rule != Rule::RoadInWater && v.rule != Rule::WaterAboveRoad)
    );
}

#[test]
fn an_abandoned_railway_gives_way_to_a_river() {
    let river = [("waterway", "river")];
    let old = [("railway", "abandoned")];
    let on = built(&|proj| project_water_along(proj, &river, &old, 8.0), true);
    let told: Vec<_> = on
        .violations
        .iter()
        .filter(|v| v.rule == Rule::TrackbedGivesWay)
        .collect();
    assert_eq!(told.len(), 1, "{:?}", on.violations);
    assert!(told[0].message.contains("610"), "{told:?}");
    assert!(on.violations.iter().all(|v| v.rule != Rule::RailInWater));
    // far from the river it stays
    let far = built(&|proj| project_water_along(proj, &river, &old, 40.0), true);
    assert!(
        far.violations
            .iter()
            .all(|v| v.rule != Rule::TrackbedGivesWay)
    );
}
