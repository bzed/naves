// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The water stage in the build: with it off, nothing of the water of a map reaches the build.
//!
//! The fixture is the golden one (`project_water`), which carries every kind of water OpenStreetMap draws. It was
//! blessed before the water code existed (`test: the rail golden fixture carries every kind of water`), so every
//! wiring task of the water plan runs this test again and has to leave it as it is (pre-flight ruling F3).

#![cfg(unix)]
#![expect(
    clippy::assertions_on_constants,
    reason = "the switch the water stage is built behind is a constant, and checking it is the point"
)]

mod common;

use std::collections::BTreeSet;

use common::{
    MAP_M, assert_golden, build_digests, golden_text, project_water, quiet, setup, stages,
};
use naves_core::corridor::WaterClass;
use naves_core::features::{FeatureKind, WaterStep, water_features};
use naves_core::heightmap::MapGeo;
use naves_core::osm::{water_nodes_from, water_ways_from};
use naves_core::water::{WATER_ENABLED, WaterAreaKind, water_areas};
use naves_export::catalog_read::is_water_warning;
use naves_export::generate::{Stages, generate_with};

#[test]
fn the_default_follows_the_constant() {
    assert_eq!(Stages::DEFAULT.water, WATER_ENABLED);
    // the water stage is built behind its switch; the maintainer turns it on when it was checked in the game
    assert!(!WATER_ENABLED, "the water stage is off");
}

#[test]
fn with_water_off_the_build_is_unchanged() {
    let (_dir, env, proj) = setup();
    let p = project_water(&proj);
    let off = generate_with(&proj, &p, &env.tools(), stages(false), &quiet).unwrap();
    // no water-derived feature reaches the build
    assert!(
        off.features.iter().all(|f| !matches!(
            f.kind,
            FeatureKind::Waterway { .. } | FeatureKind::WaterPoint { .. }
        )),
        "{:?}",
        off.features
            .iter()
            .filter(|f| matches!(
                f.kind,
                FeatureKind::Waterway { .. } | FeatureKind::WaterPoint { .. }
            ))
            .collect::<Vec<_>>()
    );
    // and with the railway and the corridor step on, as the golden was blessed, every byte of the build is that golden
    let water_off = Stages {
        water: false,
        ..Stages::DEFAULT
    };
    let out = generate_with(&proj, &p, &env.tools(), water_off, &quiet).unwrap();
    assert_golden("rail_on_golden.txt", &golden_text(&out));
    // the objects, the findings and the warnings are not the whole build: the heightmap, the surface masks and every
    // file the build writes are the same bytes as well, as they were blessed on `399e8ed7` before any water code
    assert_golden(
        "water_off_digests.txt",
        &build_digests(&out, &proj, &env, water_off),
    );
    // the water archive is read and its models are in the catalog, but none of its warnings is the build's concern
    // while the stage is off: the build is the same with the archive taken out of the install
    std::fs::remove_file(env.server.join("addons").join("water.pbo")).unwrap();
    let without = generate_with(&proj, &p, &env.tools(), water_off, &quiet).unwrap();
    assert_eq!(golden_text(&without), golden_text(&out));
    assert!(
        without.warnings.iter().all(|w| !w.contains("water.pbo")),
        "{:?}",
        without.warnings
    );
    env.repack().unwrap();
    // with the stage on, for now, the same: nothing of the water stage is wired into the build yet
    let on = generate_with(
        &proj,
        &p,
        &env.tools(),
        Stages {
            water: true,
            ..water_off
        },
        &quiet,
    )
    .unwrap();
    assert_eq!(golden_text(&on), golden_text(&out));
}

#[test]
fn a_missing_water_archive_is_a_warning_while_the_stage_is_on() {
    let (_dir, env, proj) = setup();
    let p = project_water(&proj);
    std::fs::remove_file(env.server.join("addons").join("water.pbo")).unwrap();
    let on = generate_with(
        &proj,
        &p,
        &env.tools(),
        Stages {
            water: true,
            ..stages(true)
        },
        &quiet,
    )
    .unwrap();
    let warnings: Vec<&String> = on.warnings.iter().filter(|w| is_water_warning(w)).collect();
    assert_eq!(warnings.len(), 1, "{:?}", on.warnings);
    assert!(
        warnings[0].starts_with("addons/water.pbo"),
        "{}",
        warnings[0]
    );
    env.repack().unwrap();
}

#[test]
fn the_fixture_holds_every_kind_of_water() {
    let (_dir, _env, proj) = setup();
    let p = project_water(&proj);
    let (data, _manifest) = naves_core::osmcopy::load_copy(&proj).unwrap().unwrap();
    let frame = MapGeo::new(&p).unwrap();
    let window = frame.window(150.0).unwrap();
    let ways = water_ways_from(&data, window);
    let nodes = water_nodes_from(&data, window);
    let areas = water_areas(&data, &frame);
    let features = water_features(&ways, &nodes, &areas, &frame, MAP_M);
    // the classes of the water lines: a river, a stream and an intermittent stream (a creek)
    let classes: BTreeSet<WaterClass> = features
        .iter()
        .filter_map(|feature| match feature.kind {
            FeatureKind::Waterway { class, .. } => Some(class),
            _ => None,
        })
        .collect();
    assert!(
        classes.contains(&WaterClass::River)
            && classes.contains(&WaterClass::Stream)
            && classes.contains(&WaterClass::Creek),
        "{classes:?}"
    );
    // an intermittent stream is one of the creeks, and it says so
    assert!(
        features.iter().any(|feature| matches!(
            feature.kind,
            FeatureKind::Waterway {
                class: WaterClass::Creek,
                intermittent: true,
                ..
            }
        )),
        "{features:?}"
    );
    // a ditch is a water line of the stage's own, which the roads never see
    assert!(
        ways.iter().any(|way| way.id == 404),
        "the ditch (way 404) is not a water way"
    );
    // the steps: the waterfall with its height and the ford
    assert!(
        features.iter().any(|feature| matches!(
            feature.kind,
            FeatureKind::WaterPoint {
                kind: WaterStep::Waterfall,
                height_m: Some(height),
            } if (height - 4.0).abs() < 1e-9
        )),
        "{features:?}"
    );
    assert!(
        features.iter().any(|feature| matches!(
            feature.kind,
            FeatureKind::WaterPoint {
                kind: WaterStep::Ford,
                ..
            }
        )),
        "{features:?}"
    );
    // the areas: the lake, the area of the river and the wetland
    let kinds: BTreeSet<WaterAreaKind> = areas.iter().map(|area| area.kind).collect();
    assert!(
        kinds.contains(&WaterAreaKind::Lake)
            && kinds.contains(&WaterAreaKind::RiverArea)
            && kinds.contains(&WaterAreaKind::Wetland),
        "{kinds:?}"
    );
    // the area of the river holds a line of the fixture, so the rule that a waterway inside it carries the water of a
    // river is exercised here too: the ditch (way 404) runs 40 of its 50 m through it and comes out a river
    let river = areas
        .iter()
        .find(|area| area.kind == WaterAreaKind::RiverArea)
        .unwrap();
    assert!(
        features.iter().any(|feature| {
            matches!(feature.kind, FeatureKind::Waterway { .. })
                && feature.points.iter().any(|&p| river.contains(p))
        }),
        "{features:?}"
    );
    assert!(
        features.iter().any(|feature| match feature.kind {
            FeatureKind::Waterway { class, .. } => {
                class == WaterClass::River && feature.way_id == 404
            }
            _ => false,
        }),
        "the ditch inside the river area is not a river: {features:?}"
    );
    // and a tributary that ends inside the area stays the stream it is: one point in the area is no reason for a river
    // (review finding I2)
    assert!(
        features.iter().any(|feature| match feature.kind {
            FeatureKind::Waterway { class, .. } => {
                class == WaterClass::Stream && feature.way_id == 410
            }
            _ => false,
        }),
        "the tributary that ends in the river area is not a stream: {features:?}"
    );
}

#[test]
fn a_water_model_that_cannot_be_measured_is_no_warning_with_the_stage_off() {
    // A water model the catalog cannot measure (no bounding box, no size in its name) is a warning of the catalog, not
    // of the archive: it must be filtered as well while the water stage is off, or every build says something about a
    // water model it does not use (review finding I3).
    let (_dir, env, proj) = setup();
    let ponds = env.root.join("pbo-trees").join("water").join("Ponds");
    std::fs::write(
        ponds.join("pond_big_99_99.p3d"),
        naves_formats::odol::synthetic::model_bytes_with_lods(&[], &[], &[], &[]),
    )
    .unwrap();
    env.repack().unwrap();
    let p = project_water(&proj);
    let off = generate_with(
        &proj,
        &p,
        &env.tools(),
        Stages {
            water: false,
            ..Stages::DEFAULT
        },
        &quiet,
    )
    .unwrap();
    assert!(
        off.warnings.iter().all(|w| !is_water_warning(w)),
        "{:?}",
        off.warnings
    );
    // with the stage on the warning is the build's: the filter does not hide a water warning that belongs to a build
    let on = generate_with(
        &proj,
        &p,
        &env.tools(),
        Stages {
            water: true,
            ..Stages::DEFAULT
        },
        &quiet,
    )
    .unwrap();
    assert!(
        on.warnings
            .iter()
            .any(|w| is_water_warning(w) && w.contains("pond_big_99_99")),
        "{:?}",
        on.warnings
    );
}
