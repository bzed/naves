// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Water beside and under roads and railways in the build: it makes room beside what is built, an abandoned railway gives
//! way to a river, and a stream runs into the fill of a road through a pipe.

#![cfg(unix)]
#![expect(clippy::unwrap_used, reason = "a test fails loudly")]

mod common;

use std::path::Path;

use common::{project_water_along, project_water_along_slope, project_water_fill, quiet, setup};
use naves_core::culvert::PIPE_PRESET;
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
        ..Stages::NO_PLANTS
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

#[test]
fn a_stream_runs_into_the_fill_of_a_road_through_a_pipe() {
    let pipes = |on: &Generated| {
        on.objects
            .iter()
            .filter(|o| o.id.as_ref().is_some_and(|id| id.preset == PIPE_PRESET))
            .count()
    };
    let high = built(&|proj| project_water_fill(proj, 4.0), true);
    assert!(pipes(&high) >= 2, "{} pipes", pipes(&high));
    assert_eq!(high.objects.len(), high.heights.len());
    // and under a road on flat ground too: the stream comes down until a pipe has room
    let flat = built(&|proj| project_water_fill(proj, 0.0), true);
    assert!(pipes(&flat) >= 2, "{} pipes", pipes(&flat));
}

#[test]
fn a_road_below_a_dry_creek_is_not_raised_over_its_bank() {
    // the road lies to the west of the ditch, on the lower side of the hill
    let road = [("highway", "tertiary")];
    let raised = |water: &[(&'static str, &'static str)]| {
        let on = built(
            &|proj| project_water_along_slope(proj, water, &road, -12.0, 0.4),
            true,
        );
        (0..30)
            .map(|west| {
                let at = (500.0 - f64::from(west), 500.0);
                on.heightmap.sample(at.0, at.1).height - on.dem.sample(at.0, at.1).height
            })
            .fold(0.0, f32::max)
    };
    let (ditch, none) = (
        raised(&[("waterway", "ditch")]),
        raised(&[("barrier", "hedge")]),
    );
    assert!(
        ditch < none + 0.5,
        "raised by {ditch:.1} m, {none:.1} m without the ditch"
    );
}
