// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The water stage in the build: with it off, nothing of the water of a map reaches the build.
//!
//! The fixture is the golden one (`project_water`), which carries every kind of water OpenStreetMap draws. It was
//! blessed before the water code existed (`test: the rail golden fixture carries every kind of water`), so every
//! wiring task of the water plan runs this test again and has to leave it as it is (pre-flight ruling F3).

#![cfg(unix)]
#![expect(clippy::unwrap_used, reason = "test code fails loudly")]

mod common;

use std::collections::BTreeSet;

use common::{
    InTheHollow, MAP_M, assert_golden, assert_report_golden, build_digests, golden_text,
    height_sums, project_water, project_water_end_to_end, project_water_no_roads, quiet, setup,
    stages, without_report,
};
use naves_core::corridor::WaterClass;
use naves_core::edits::{By, NewObjectEdit, ObjectAction, ObjectEdits};
use naves_core::features::{FeatureKind, WaterStep, water_features};
use naves_core::heightmap::MapGeo;
use naves_core::osm::{water_nodes_from, water_ways_from};
use naves_core::validate::Rule;
use naves_core::water::{WATER_ENABLED, WaterAreaKind, water_areas};
use naves_export::catalog_read::is_water_warning;
use naves_export::generate::{Stages, generate_with};

#[test]
fn the_default_follows_the_constant() {
    assert_eq!(Stages::DEFAULT.water, WATER_ENABLED);
    const { assert!(WATER_ENABLED, "the water stage is on") };
    // the tests of the other stages build without it
    const { assert!(!Stages::NO_PLANTS.water) };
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
        ..Stages::NO_PLANTS
    };
    let out = generate_with(&proj, &p, &env.tools(), water_off, &quiet).unwrap();
    assert_golden("rail_on_golden.txt", &golden_text(&out));
    // the objects, the findings and the warnings are not the whole build: the heightmap, the surface masks and every
    // file the build writes are the same bytes as well, as they were blessed on `399e8ed7` before any water code
    assert_golden(
        "water_off_digests.txt",
        &without_report(&build_digests(&out, &proj, &env, water_off)),
    );
    assert_report_golden("water_off_report.json", &proj);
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
    // with the stage on the build is another one: the beds of the water are dug into it (water plan Task 5, ruling 12).
    // Its own golden holds what it makes, and two builds of it are the same bytes: the stage is deterministic
    let water_on = Stages {
        water: true,
        ..water_off
    };
    let on = generate_with(&proj, &p, &env.tools(), water_on, &quiet).unwrap();
    // by value first: where the digests differ on another machine, this says what moved and by how much
    let by_value = golden_text(&on) + &height_sums(&on.heightmap);
    assert_golden("water_on_golden.txt", &by_value);
    assert_golden(
        "water_on_digests.txt",
        &without_report(&build_digests(&on, &proj, &env, water_on)),
    );
    assert_report_golden("water_on_report.json", &proj);
    let again = generate_with(&proj, &p, &env.tools(), water_on, &quiet).unwrap();
    assert_eq!(
        build_digests(&on, &proj, &env, water_on),
        build_digests(&again, &proj, &env, water_on),
        "two builds with the water stage on are the same bytes"
    );
}

#[test]
fn a_project_with_water_turned_off_is_built_as_with_the_water_stage_off() {
    let (_dir, env, proj) = setup();
    let mut p = project_water(&proj);
    p.water.build = false;
    p.save(&proj).unwrap();
    let on = Stages {
        water: true,
        ..Stages::NO_PLANTS
    };
    let note = |w: &String| w.contains("[water] build");
    let off = generate_with(&proj, &p, &env.tools(), on, &quiet).unwrap();
    assert!(off.water_report.is_none());
    assert_eq!(
        off.warnings.iter().filter(|w| note(w)).count(),
        1,
        "{:?}",
        off.warnings
    );
    let without = generate_with(&proj, &p, &env.tools(), Stages::NO_PLANTS, &quiet).unwrap();
    assert!(!without.warnings.iter().any(note));
    let but_the_note = |text: String| {
        text.lines()
            .filter(|line| !line.contains("[water] build"))
            .map(str::to_owned)
            .collect::<Vec<_>>()
    };
    assert_eq!(
        but_the_note(golden_text(&off)),
        but_the_note(golden_text(&without))
    );
    assert_eq!(off.heightmap, without.heightmap);
}

/// Whether a rule is one the water stage reports (the network, the levels and the beds).
fn is_water_rule(rule: Rule) -> bool {
    matches!(
        rule,
        Rule::WaterwayReversed
            | Rule::WaterwayTunnelOmitted
            | Rule::WaterwayLoopCut
            | Rule::WaterwayUphill
            | Rule::LakeTooShallow
            | Rule::WaterClearance
    )
}

#[test]
fn a_map_with_water_and_no_road_still_gets_its_beds() {
    // The water work does not wait for the road stage (review finding I8): a map of water without a road has no road
    // placement to hang the beds on, and the first round returned before the levels and the carve, so such a map got no
    // bed and no finding at all.
    let (_dir, env, proj) = setup();
    let p = project_water_no_roads(&proj);
    let off = generate_with(
        &proj,
        &p,
        &env.tools(),
        Stages {
            water: false,
            ..Stages::NO_PLANTS
        },
        &quiet,
    )
    .unwrap();
    assert!(
        off.features
            .iter()
            .all(|f| !matches!(f.kind, FeatureKind::Road { .. })),
        "the fixture has no road"
    );
    let on = generate_with(
        &proj,
        &p,
        &env.tools(),
        Stages {
            water: true,
            ..Stages::NO_PLANTS
        },
        &quiet,
    )
    .unwrap();
    let dug = off
        .heightmap
        .h
        .iter()
        .zip(&on.heightmap.h)
        .filter(|(before, after)| f64::from(**before) - f64::from(**after) > 0.05)
        .count();
    assert!(
        dug > 100,
        "the water dug {dug} vertices of a map with no road"
    );
    // the deepest of them is a channel's or a lake's bed, not a rounding
    let deepest = off
        .heightmap
        .h
        .iter()
        .zip(&on.heightmap.h)
        .map(|(before, after)| f64::from(*before) - f64::from(*after))
        .fold(0.0_f64, f64::max);
    assert!(
        deepest > 1.0,
        "the deepest the water dug here is {deepest:.2} m"
    );
    // the fixture's water has no finding of its own to make (its levels follow the terrain and its lake is deep
    // enough), so nothing of the stage is in the report here; what the stage does report is in the fixture with roads
    assert!(
        on.violations.iter().all(|v| !is_water_rule(v.rule)),
        "{:?}",
        on.violations
            .iter()
            .filter(|v| is_water_rule(v.rule))
            .collect::<Vec<_>>()
    );
}

#[test]
#[expect(
    clippy::too_many_lines,
    reason = "one walk over the fixture's terrain with the two builds, read top to bottom"
)]
fn the_water_stage_digs_the_beds_of_the_fixture() {
    // The stage's own work on the build (water plan Task 5): the ground of every reach's channel and of every lake's bed is
    // dug, and nothing else of the terrain moves for it. A vertex the stage lowered therefore lies near a waterway or in a
    // lake of the fixture, and the deepest of them is a channel's depth, not a noise of the terrain model.
    let (_dir, env, proj) = setup();
    let p = project_water(&proj);
    let off = generate_with(
        &proj,
        &p,
        &env.tools(),
        Stages {
            water: false,
            ..Stages::NO_PLANTS
        },
        &quiet,
    )
    .unwrap();
    let on = generate_with(
        &proj,
        &p,
        &env.tools(),
        Stages {
            water: true,
            ..Stages::NO_PLANTS
        },
        &quiet,
    )
    .unwrap();
    let (data, _manifest) = naves_core::osmcopy::load_copy(&proj).unwrap().unwrap();
    let frame = MapGeo::new(&p).unwrap();
    let window = frame.window(0.0).unwrap();
    let ways = water_ways_from(&data, window);
    let areas = water_areas(&data, &frame);
    // the lines of the fixture's water and the outlines of its areas, in map metres
    let mut lines: Vec<Vec<(f64, f64)>> = ways
        .iter()
        .filter_map(|way| {
            let points: Option<Vec<(f64, f64)>> = way
                .points
                .iter()
                .map(|&(lat, lon)| frame.to_map(lat, lon).ok())
                .collect();
            points.filter(|points| points.len() >= 2)
        })
        .collect();
    lines.extend(areas.iter().map(|area| area.outline.clone()));
    // how far a map vertex lies from the nearest water of the fixture, in metres
    let distance = |p: (f64, f64)| {
        lines
            .iter()
            .flat_map(|line| line.windows(2))
            .filter_map(|pair| match pair {
                &[a, b] => {
                    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
                    let len2 = dx * dx + dy * dy;
                    let t = if len2 > 0.0 {
                        (((p.0 - a.0) * dx + (p.1 - a.1) * dy) / len2).clamp(0.0, 1.0)
                    } else {
                        0.0
                    };
                    Some((p.0 - (a.0 + t * dx)).hypot(p.1 - (a.1 + t * dy)))
                }
                _ => None,
            })
            .fold(f64::INFINITY, f64::min)
    };
    let size = usize::try_from(off.heightmap.size).unwrap_or(0);
    let mut lowered = 0_usize;
    let mut deepest = 0.0_f64;
    let mut far = Vec::new();
    for index in 0..size.saturating_mul(size) {
        let (Some(&before), Some(&after)) = (off.heightmap.h.get(index), on.heightmap.h.get(index))
        else {
            continue;
        };
        let drop = f64::from(before) - f64::from(after);
        if drop <= 0.05 {
            continue;
        }
        lowered = lowered.saturating_add(1);
        deepest = deepest.max(drop);
        let col = u32::try_from(index % size).unwrap_or(0);
        let row = u32::try_from(index / size).unwrap_or(0);
        let at = (
            f64::from(col) * f64::from(on.heightmap.cell_m),
            f64::from(row) * f64::from(on.heightmap.cell_m),
        );
        // the bed of a reach runs as far as the cut of a channel does, and a lake's bed is inside its outline
        let near = areas.iter().any(|area| area.contains(at))
            || distance(at)
                <= naves_core::water::beds::MAX_CUT_REACH_M + 2.0 * f64::from(on.heightmap.cell_m);
        if !near {
            far.push((at, drop));
        }
    }
    assert!(
        lowered > 100,
        "the water dug {lowered} vertices: {:?}",
        &far[..far.len().min(5)]
    );
    assert!(
        far.is_empty(),
        "{} vertices the stage lowered lie nowhere near a waterway or a lake: {:?}",
        far.len(),
        &far[..far.len().min(5)]
    );
    assert!(
        deepest > 1.0,
        "the deepest the water dug is {deepest:.2} m, less than a channel's bed"
    );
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
            ..Stages::NO_PLANTS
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
            ..Stages::NO_PLANTS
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

/// The plan the build's placement makes for `p`, with `stages`, on the ground `base` the water stage starts from.
fn plan_of(
    proj: &std::path::Path,
    p: &naves_core::project::Project,
    env: &common::FakeEnv,
    base: &naves_core::heightmap::Heightmap,
    stages: Stages,
) -> naves_export::generate::RoadPlan {
    let frame = MapGeo::new(p).unwrap();
    let tools = env.tools();
    let data = naves_core::osmcopy::project_data(proj, p).unwrap();
    let read = naves_export::generate::read_as_built(
        proj,
        p,
        &frame,
        stages.rail,
        stages.water,
        data.as_deref(),
        &quiet,
    )
    .unwrap();
    let catalog = naves_export::catalog_read::road_catalog(&tools, &tools.cache_dir).unwrap();
    naves_export::generate::plan_roads_as_built(
        &read,
        p,
        &catalog,
        base,
        &[],
        &frame,
        stages,
        &[],
        &quiet,
    )
    .unwrap()
}

/// The beds of `plan` as the build digs them: beside the ground its roads and lots stand on.
#[expect(clippy::expect_used, reason = "a test helper")]
fn beds_beside(
    plan: &naves_export::generate::RoadPlan,
    base: &naves_core::heightmap::Heightmap,
    lake_depth_m: f64,
) -> naves_core::water::beds::Carved {
    let water = plan.water.as_ref().expect("the plan has the water");
    let lots = plan.placed.net.lots.as_ref().map_or_else(Vec::new, |lots| {
        naves_export::generate::area_patches(&lots.surfaces)
    });
    let kept = naves_core::conform::footprint(
        base,
        &plan.placed.profiles.strips,
        &lots,
        f64::from(base.cell_m),
    );
    naves_core::water::beds::carve_beside(
        base,
        &water.network,
        &water.levels,
        &std::collections::BTreeMap::new(),
        lake_depth_m,
        &water.planes,
        &kept,
    )
    .0
}

#[test]
fn every_crossing_of_a_road_and_a_reach_is_tied_to_its_bank_top() {
    // The height solve holds a road at the place it crosses a reach (water plan Task 5, ruling I2): the plan's ties carry
    // one per crossing, at the crossing's own place on the road and at the bank top there. Without them, most crossings
    // of the map are held by nothing but the terrain (review finding I2: 61 of 97 had no tie).
    let (_dir, env, proj) = setup();
    let p = project_water(&proj);
    let water_on = Stages {
        water: true,
        rail: false,
        ..Stages::NO_PLANTS
    };
    let off = generate_with(
        &proj,
        &p,
        &env.tools(),
        Stages {
            water: false,
            ..water_on
        },
        &quiet,
    )
    .unwrap();
    let plan = plan_of(&proj, &p, &env, &off.base, water_on);
    let water_plan = plan.water.as_ref().expect("the plan has the water");
    let water = naves_core::water::beds::Water::of(&water_plan.network, &water_plan.levels);
    let mut crossings = 0_usize;
    let mut forded = 0_usize;
    let mut untied = Vec::new();
    for stretch in plan
        .graph
        .stretches
        .iter()
        .filter(|stretch| !stretch.tunnel && !stretch.bridge)
    {
        for (at, bank_top) in water.crossings(&stretch.points) {
            crossings = crossings.saturating_add(1);
            // the road of a ford is tied to the bed of the ford instead, under the bank top (water plan Task 7)
            if let Some(ford) = water_plan.fords.iter().find(|ford| ford.holds(at)) {
                let floor = ford.floor(&water_plan.levels, at).expect("a floor");
                assert!(
                    plan.banks.iter().any(|tie| tie.water
                        && tie.below_m <= 0.0
                        && tie.above_m <= 0.0
                        && ford.wet(tie.at_a)
                        && matches!(tie.b, naves_core::corridor::TieEnd::Fixed(z)
                            if (z - floor).abs() < 0.5)),
                    "no tie to the floor of the ford at {at:?}"
                );
                forded += 1;
                continue;
            }
            let tied = plan.banks.iter().any(|tie| {
                tie.water
                    && (tie.at_a.0 - at.0).hypot(tie.at_a.1 - at.1) < 0.5
                    && (tie.at_b == at
                        || matches!(tie.b, naves_core::corridor::TieEnd::Fixed(z)
                            if (z - bank_top).abs() < 1e-6))
            });
            if !tied {
                untied.push((stretch.id.clone(), at, bank_top));
            }
        }
    }
    assert!(crossings > 0, "the fixture's road crosses no reach");
    assert!(forded > 0, "the fixture's ford was not taken for one");
    assert!(
        untied.is_empty(),
        "{crossings} crossings of a road and a reach, {} of them with no water tie: {:?}",
        untied.len(),
        &untied[..untied.len().min(5)]
    );
}

#[test]
fn a_road_that_ends_in_a_river_keeps_its_ground_and_is_never_told_as_by_hand() {
    // The river has no bridge over it, and the road ends in its bed. The road keeps the ground it runs on, so no water
    // lies on it, and what it does to the bed is not told as ground shaped by hand: none of the fixture's was (review
    // findings I1 and M1).
    let (_dir, env, proj) = setup();
    let p = common::project_water_crest_river_dead_end(&proj);
    let on = generate_with(
        &proj,
        &p,
        &env.tools(),
        Stages {
            water: true,
            rail: false,
            ..Stages::NO_PLANTS
        },
        &quiet,
    )
    .unwrap();
    let told: Vec<&naves_core::validate::Violation> = on
        .violations
        .iter()
        .filter(|v| v.rule == Rule::RoadInWater || v.message.contains("shaped by hand"))
        .collect();
    assert!(told.is_empty(), "{told:?}");
}

/// The place in the build's own metres of the fixture's `(x, y)` map metres, for [`common::project_water_dip`].
fn in_the_build(frame: &MapGeo, x: f64, y: f64) -> (f64, f64) {
    // the fixture draws its nodes in the map's own metres, which the frame turns into the build's
    frame.to_map(common::lat_of(y), common::lon_of(x)).unwrap()
}

#[test]
fn roads_near_water_stay_above_its_level() {
    // The water of a build holds the road where the road crosses a reach or runs inside a channel (water plan Task 5,
    // ruling I2): every joint of a road inside the channel of a reach is at or above that reach's bank top. On the crest
    // fixture the road's own grade and curvature limits cut the joint at the crossing below the crest the stream runs
    // along, and the tie is what lifts it back: 2.77 m under without the tie, 0.03 m above with it.
    let (_dir, env, proj) = setup();
    let p = common::project_water_crest(&proj);
    // the tie reaches the joint solve with the rail stage off, and with it on and no track placed to solve (N0)
    for rail in [false, true] {
        let water_on = Stages {
            water: true,
            rail,
            ..Stages::NO_PLANTS
        };
        let off = generate_with(
            &proj,
            &p,
            &env.tools(),
            Stages {
                water: false,
                ..water_on
            },
            &quiet,
        )
        .unwrap();
        let plan = plan_of(&proj, &p, &env, &off.base, water_on);
        let water_plan = plan.water.as_ref().expect("the plan has the water");
        let water = naves_core::water::beds::Water::of(&water_plan.network, &water_plan.levels);
        let tol = naves_core::water::beds::HELD_TOL_M;
        let (mut inside, mut under) = (0_usize, Vec::new());
        for strip in &plan.placed.profiles.strips {
            for (k, &(x, y, z)) in strip.joints.iter().enumerate() {
                let bridge = strip.bridge.get(k).copied().unwrap_or(false)
                    || k.checked_sub(1)
                        .and_then(|i| strip.bridge.get(i))
                        .copied()
                        .unwrap_or(false);
                if bridge {
                    continue;
                }
                let Some((bank_top, _)) = water.channel_at((x, y)) else {
                    continue;
                };
                inside = inside.saturating_add(1);
                if z < bank_top - tol {
                    under.push(((x, y), z, bank_top));
                }
            }
        }
        assert!(
            inside > 0,
            "no joint of the road lies inside a channel of the crest fixture's water, rail stage {rail}"
        );
        assert!(
            under.is_empty(),
            "{} joints of the road lie under the bank top of the water they are in, rail stage {rail}: {:?}",
            under.len(),
            &under[..under.len().min(5)]
        );
    }
}

#[test]
fn the_grid_solve_keeps_the_bed_under_the_road() {
    // The grid height solve is given the beds among the vertices that keep their height (water plan Task 5, ruling I4):
    // the bed of the stream the road crosses stays dug under the road, and is not raised to the road's surface. Without
    // the water's own level handed to the solve the bed is raised and the water of the stream would stand in a hollow of
    // the road's own making (review finding T1).
    // a river under a road with no bridge: its added bridge is not built yet, so the bed is dug under the road
    let (_dir, env, proj) = setup();
    let mut p = common::project_water_dip_river(&proj);
    p.roads.height_solve = naves_core::project::HeightSolve::Grid;
    let frame = MapGeo::new(&p).unwrap();
    let at = in_the_build(&frame, 800.0, 600.0);
    let water_on = Stages {
        water: true,
        rail: false,
        ..Stages::NO_PLANTS
    };
    let on = generate_with(&proj, &p, &env.tools(), water_on, &quiet).unwrap();
    let off = generate_with(
        &proj,
        &p,
        &env.tools(),
        Stages {
            water: false,
            ..water_on
        },
        &quiet,
    )
    .unwrap();
    let dug = f64::from(on.heightmap.sample(at.0, at.1).height);
    let plain = f64::from(off.heightmap.sample(at.0, at.1).height);
    // the river's bed is 2 m below its bank top, which on flat ground is the ground the road lies on
    let depth =
        naves_core::corridor::Channel::of(naves_core::corridor::WaterClass::River, None).depth_m;
    assert!(
        plain > dug + depth - 0.3,
        "the bed under the road is {dug:.2} m with the water on and {plain:.2} m without it: no bed is kept"
    );
}

#[test]
fn a_lake_s_dug_vertices_are_held_below_its_level() {
    // What the carve digs in a lake is the water's ground, as a channel's bed is (water plan Task 5, review finding N2):
    // a road beside the lake may not fill the bed and the shore back up; only the ground it runs on is its own.
    let (_dir, env, proj) = setup();
    let p = common::project_water_lake(&proj);
    let water_on = Stages {
        water: true,
        rail: false,
        ..Stages::NO_PLANTS
    };
    let on = generate_with(&proj, &p, &env.tools(), water_on, &quiet).unwrap();
    let off = generate_with(
        &proj,
        &p,
        &env.tools(),
        Stages {
            water: false,
            ..water_on
        },
        &quiet,
    )
    .unwrap();
    let plan = plan_of(&proj, &p, &env, &off.base, water_on);
    let water_plan = plan.water.as_ref().expect("the plan has the water");
    let carved = beds_beside(&plan, &off.base, p.water.lake_depth_m);
    let level = water_plan
        .levels
        .lake_level
        .values()
        .copied()
        .next()
        .expect("the lake has a level");
    let tol = naves_core::water::beds::HELD_TOL_M;
    // the vertices the water dug: the carved ground lies below the ground the map gives
    let dug: Vec<usize> = carved
        .heightmap
        .h
        .iter()
        .enumerate()
        .filter(|(vertex, z)| {
            off.base
                .h
                .get(*vertex)
                .is_some_and(|ground| f64::from(**z) < f64::from(*ground) - tol)
        })
        .map(|(vertex, _)| vertex)
        .collect();
    let raised: Vec<(usize, f64, f64)> = dug
        .iter()
        .filter_map(|vertex| {
            let &bed = carved.heightmap.h.get(*vertex)?;
            let &built = on.heightmap.h.get(*vertex)?;
            (f64::from(built) > f64::from(bed) + tol)
                .then(|| (*vertex, f64::from(bed), f64::from(built)))
        })
        .collect();
    assert!(
        dug.len() > 100,
        "the lake dug {} vertices, too few to tell: {:?}",
        dug.len(),
        level
    );
    assert!(
        raised.is_empty(),
        "{} of {} vertices the lake dug are filled back up by the roads: {:?}",
        raised.len(),
        dug.len(),
        &raised[..raised.len().min(5)]
    );
    // and no vertex of the lake ends above its level
    let above: Vec<(usize, f64)> = dug
        .iter()
        .filter_map(|vertex| {
            let &built = on.heightmap.h.get(*vertex)?;
            (f64::from(built) > level + tol).then(|| (*vertex, f64::from(built)))
        })
        .collect();
    assert!(
        above.is_empty(),
        "{} of {} vertices the lake dug end above its level {level:.2} m: {:?}",
        above.len(),
        dug.len(),
        &above[..above.len().min(5)]
    );
    // the road across the lake keeps its own ground, so no water lies on it
    let wet: Vec<_> = on
        .violations
        .iter()
        .filter(|v| v.rule == Rule::RoadInWater && v.message.contains("lies under"))
        .collect();
    assert!(wet.is_empty(), "{wet:?}");
}

#[test]
fn the_water_stage_s_findings_reach_the_report() {
    // What the water stage itself finds reaches the build's violations (water plan Task 5; review finding T1): the dip
    // fixture has a pond too small to swim in and a stream that arrives under the lake it flows into. Neither is there
    // with the stage off.
    let (_dir, env, proj) = setup();
    let p = common::project_water_dip(&proj);
    let water_on = Stages {
        water: true,
        rail: false,
        ..Stages::NO_PLANTS
    };
    let on = generate_with(&proj, &p, &env.tools(), water_on, &quiet).unwrap();
    let off = generate_with(
        &proj,
        &p,
        &env.tools(),
        Stages {
            water: false,
            ..water_on
        },
        &quiet,
    )
    .unwrap();
    let found: Vec<Rule> = on
        .violations
        .iter()
        .map(|v| v.rule)
        .filter(|&rule| is_water_rule(rule))
        .collect();
    assert!(
        found.contains(&Rule::LakeTooShallow),
        "the pond is too small to swim in and nothing says so: {found:?}"
    );
    assert!(
        found.contains(&Rule::WaterwayUphill),
        "the stream arrives under its lake and nothing says so: {found:?}"
    );
    assert!(
        off.violations.iter().all(|v| !is_water_rule(v.rule)),
        "the water stage is off: {:?}",
        off.violations
            .iter()
            .filter(|v| is_water_rule(v.rule))
            .collect::<Vec<_>>()
    );
}

/// How far from the track's line the ground is the track's bed and not the water's, in metres: the bed's half width and a
/// cell.
const TRACK_BED_HALF_M: f64 = 4.0;

#[test]
fn the_slope_between_a_track_and_its_road_keeps_the_bed_it_crosses() {
    // The ground between a railway's bed and the road beside it is shaped to one slope from the one to the other after
    // the grid solve, and that shape runs over ground the water has dug (water plan Task 5, ruling I4). The bed the
    // river leaves there is the water's and keeps its height: the flags the shape reads are the hand's ground and the
    // beds, not the hand's alone. On the rail-pair fixture the shape lifted 30 of the 72 vertices the water holds under
    // the slope back from the 498 m of the bed to the 500 m of the ground.
    let (_dir, env, proj) = setup();
    let mut p = common::project_water_rail_pair(&proj);
    p.roads.height_solve = naves_core::project::HeightSolve::Grid;
    let frame = MapGeo::new(&p).unwrap();
    let water_on = Stages {
        water: true,
        rail: true,
        ..Stages::NO_PLANTS
    };
    let on = generate_with(&proj, &p, &env.tools(), water_on, &quiet).unwrap();
    let off = generate_with(
        &proj,
        &p,
        &env.tools(),
        Stages {
            water: false,
            ..water_on
        },
        &quiet,
    )
    .unwrap();
    let plan = plan_of(&proj, &p, &env, &off.base, water_on);
    let water_plan = plan.water.as_ref().expect("the plan has the water");
    let (carved, _findings) = naves_core::water::beds::carve(
        &off.base,
        &water_plan.network,
        &water_plan.levels,
        &std::collections::BTreeMap::new(),
        p.water.lake_depth_m,
        &water_plan.planes,
    );
    let cell = f64::from(on.heightmap.cell_m);
    let size = usize::try_from(on.heightmap.size).unwrap();
    // the band the slope covers: the track at y = 300 of the fixture, the road 15 m south of it, and the river in
    // between
    let band: Vec<f64> = [296.0, 320.0]
        .iter()
        .map(|y| in_the_build(&frame, 500.0, *y).1)
        .collect();
    let (band_lo, band_hi) = (band[0].min(band[1]), band[0].max(band[1]));
    let (west, _) = in_the_build(&frame, 460.0, 500.0);
    let (east, _) = in_the_build(&frame, 540.0, 500.0);
    let tol = naves_core::water::beds::HELD_TOL_M;
    // the track's own bed is the track's, not the water's: its height is a constant (fix round 2, item 4c)
    let track_y = in_the_build(&frame, 500.0, 300.0).1;
    let mut in_band = 0_usize;
    let mut raised: Vec<(f64, f64, f64, f64)> = Vec::new();
    for (vertex, _) in carved.held.iter().enumerate().filter(|(_, held)| **held) {
        let col = u32::try_from(vertex % size).unwrap_or(0);
        let row = u32::try_from(vertex / size).unwrap_or(0);
        let (x, y) = (f64::from(col) * cell, f64::from(row) * cell);
        if !(west..=east).contains(&x)
            || !(band_lo..=band_hi).contains(&y)
            || (y - track_y).abs() <= TRACK_BED_HALF_M
        {
            continue;
        }
        in_band = in_band.saturating_add(1);
        let dug = carved
            .heightmap
            .h
            .get(vertex)
            .copied()
            .map_or(0.0, f64::from);
        let built = on.heightmap.h.get(vertex).copied().map_or(0.0, f64::from);
        if built > dug + tol {
            raised.push((x, y, dug, built));
        }
    }
    assert!(
        in_band > 20,
        "the water holds only {in_band} vertices under the slope between the track and the road: the test shows \
         nothing"
    );
    assert!(
        raised.is_empty(),
        "{} of the {in_band} vertices the water holds under the slope are filled back up by it: {:?}",
        raised.len(),
        &raised[..raised.len().min(5)]
    );
}

/// The vertices the carve lowered by more than half a metre whose ground in the build lies above the ground it dug,
/// with the original ground, the dug ground and the built ground of each.
fn filled_back(
    on: &naves_core::heightmap::Heightmap,
    base: &naves_core::heightmap::Heightmap,
    carved: &naves_core::water::beds::Carved,
) -> Vec<(usize, f64, f64, f64)> {
    base.h
        .iter()
        .zip(&carved.heightmap.h)
        .enumerate()
        .filter(|(_, (ground, dug))| f64::from(**ground) - f64::from(**dug) > 0.5)
        .filter_map(|(vertex, (ground, dug))| {
            let built = on.h.get(vertex).copied().unwrap_or(0.0);
            (f64::from(built) > f64::from(*dug) + 0.05).then(|| {
                (
                    vertex,
                    f64::from(*ground),
                    f64::from(*dug),
                    f64::from(built),
                )
            })
        })
        .collect()
}

#[test]
fn a_lake_s_dug_ground_is_in_the_final_ground_of_a_grid_build() {
    // The grid height solve reads the original ground, but a lake's bed and the shore the carve dug are the water's
    // ground and stand in the build's terrain as they were dug, not only where the water holds them (water plan Task 5,
    // ruling N1). The lake fixture's roads lie far enough from the lake that the corridor shapes none of it.
    let (_dir, env, proj) = setup();
    let mut p = common::project_water_lake(&proj);
    p.roads.height_solve = naves_core::project::HeightSolve::Grid;
    let water_on = Stages {
        water: true,
        rail: false,
        ..Stages::NO_PLANTS
    };
    let on = generate_with(&proj, &p, &env.tools(), water_on, &quiet).unwrap();
    let off = generate_with(
        &proj,
        &p,
        &env.tools(),
        Stages {
            water: false,
            ..water_on
        },
        &quiet,
    )
    .unwrap();
    let plan = plan_of(&proj, &p, &env, &off.base, water_on);
    let carved = beds_beside(&plan, &off.base, p.water.lake_depth_m);
    let dug = off
        .base
        .h
        .iter()
        .zip(&carved.heightmap.h)
        .filter(|(ground, dig)| f64::from(**ground) - f64::from(**dig) > 0.5)
        .count();
    assert!(
        dug > 1_000,
        "the lake dug only {dug} vertices: the test shows nothing"
    );
    let filled = filled_back(&on.heightmap, &off.base, &carved);
    assert!(
        filled.is_empty(),
        "{} of the {dug} vertices the lake dug are filled back up with the water on: {:?}",
        filled.len(),
        &filled[..filled.len().min(5)]
    );
}

#[test]
fn the_cutting_of_a_river_across_a_crest_is_in_the_final_ground_of_a_grid_build() {
    // A river wider than the crest it crosses comes down to the lower bank and is cut through the rise: the trench is
    // the water's ground but not one it holds, so a grid build that reads only the original ground outside what it holds
    // puts the crest back (water plan Task 5, ruling N1). The river cuts 2.17 m through the crest here, and before the
    // dug ground was taken outside the corridor 8 of the 2,417 vertices it dug stood at the original ground again, the
    // worst 1.09 m over its bed.
    let (_dir, env, proj) = setup();
    let mut p = common::project_water_crest_river(&proj);
    p.roads.height_solve = naves_core::project::HeightSolve::Grid;
    let water_on = Stages {
        water: true,
        rail: false,
        ..Stages::NO_PLANTS
    };
    let on = generate_with(&proj, &p, &env.tools(), water_on, &quiet).unwrap();
    let off = generate_with(
        &proj,
        &p,
        &env.tools(),
        Stages {
            water: false,
            ..water_on
        },
        &quiet,
    )
    .unwrap();
    let plan = plan_of(&proj, &p, &env, &off.base, water_on);
    let water_plan = plan.water.as_ref().expect("the plan has the water");
    let (carved, _findings) = naves_core::water::beds::carve(
        &off.base,
        &water_plan.network,
        &water_plan.levels,
        &std::collections::BTreeMap::new(),
        p.water.lake_depth_m,
        &water_plan.planes,
    );
    let deepest = off
        .base
        .h
        .iter()
        .zip(&carved.heightmap.h)
        .map(|(ground, dug)| f64::from(*ground) - f64::from(*dug))
        .fold(0.0, f64::max);
    assert!(
        deepest > 2.0,
        "the river cuts only {deepest:.2} m through the crest: the test shows nothing"
    );
    let filled = filled_back(&on.heightmap, &off.base, &carved);
    assert!(
        filled.is_empty(),
        "{} vertices of the trench are filled back up with the water on, the deepest cut in the ground is {deepest:.2} m:          {:?}",
        filled.len(),
        &filled[..filled.len().min(5)]
    );
}

#[test]
fn the_rail_heights_of_the_grid_solve_do_not_depend_on_the_water() {
    // A railway's height is a constant for the water and for the roads: the track never gives way (maintainer's rule).
    // The grid solve put its water row on every footprint vertex, rails included, and gave the railways' own solve the
    // vertices the water holds, so the ground under the track followed the river's bed (water plan Task 5, review
    // finding I4, fix round 2 item 4c). On the rail-pair fixture the track crosses a 12 m river with a road beside it.
    let (_dir, env, proj) = setup();
    let mut p = common::project_water_rail_pair(&proj);
    p.roads.height_solve = naves_core::project::HeightSolve::Grid;
    let frame = MapGeo::new(&p).unwrap();
    let water_on = Stages {
        water: true,
        rail: true,
        ..Stages::NO_PLANTS
    };
    let on = generate_with(&proj, &p, &env.tools(), water_on, &quiet).unwrap();
    let off = generate_with(
        &proj,
        &p,
        &env.tools(),
        Stages {
            water: false,
            ..water_on
        },
        &quiet,
    )
    .unwrap();
    let mut worst = (0.0_f64, 0.0_f64);
    let mut checked = 0_usize;
    let mut x = 300.0;
    while x <= 700.0 {
        let at = in_the_build(&frame, x, 300.0);
        let with = f64::from(on.heightmap.sample(at.0, at.1).height);
        let without = f64::from(off.heightmap.sample(at.0, at.1).height);
        let difference = (with - without).abs();
        if difference > worst.0 {
            worst = (difference, x);
        }
        checked += 1;
        x += 4.0;
        // the river at x = 500 goes under a rail bridge: the ground there is the bed with the water on
        if (x - 500.0_f64).abs() < 30.0 {
            x = 532.0;
        }
    }
    assert!(checked > 50);
    assert!(
        worst.0 <= 0.01,
        "the track's ground differs from the water-off build by {:.3} m at x = {} (water on and off, 1 cm allowed)",
        worst.0,
        worst.1
    );
}

#[test]
fn a_road_and_a_track_that_end_in_a_river_keep_their_ground_in_a_grid_build() {
    // The grid height solve reads the vertices the water holds, and those under a road or a track are not among them: the
    // ground there lies as high as without the water or at the bank top, not in the bed 2 m deep beside it.
    for (name, rail, at) in [
        ("river under a road", false, (500.0, 600.0)),
        // the last piece of the track ends 2.6 m before its line does, and the river may be led round that
        ("river under a track", true, (497.0, 300.0)),
    ] {
        // a project of its own each: the import is kept in the project's folder
        let (_dir, env, proj) = setup();
        // the water is held by weirs: the corridor step would otherwise move it off the line, and this is about the bed
        let mut p = if rail {
            common::project_water_rail_pair_dead_end_held(&proj)
        } else {
            common::project_water_crest_river_dead_end_held(&proj)
        };
        p.roads.height_solve = naves_core::project::HeightSolve::Grid;
        let place = in_the_build(&MapGeo::new(&p).unwrap(), at.0, at.1);
        let build = |water| {
            generate_with(
                &proj,
                &p,
                &env.tools(),
                Stages {
                    water,
                    rail,
                    ..Stages::NO_PLANTS
                },
                &quiet,
            )
            .unwrap()
        };
        let (on, off) = (build(true), build(false));
        let height =
            |map: &naves_core::heightmap::Heightmap| f64::from(map.sample(place.0, place.1).height);
        let (with, without) = (height(&on.heightmap), height(&off.heightmap));
        assert!(
            with > without - 0.3,
            "{name}: {with:.2} m with the water and {without:.2} m without"
        );
    }
}

#[test]
fn a_road_across_the_pit_of_a_lake_is_dry_in_both_height_solves() {
    // The road goes down into the hollow the lake lies in, metres under the lake's level. The lake does not dig the road's
    // own ground, comes down to it as far as a lake may, and has no water where that is not enough.
    for grid in [false, true] {
        let (_dir, env, proj) = setup();
        let mut p = common::project_water_lake_pit(&proj);
        if grid {
            p.roads.height_solve = naves_core::project::HeightSolve::Grid;
        }
        let on = generate_with(
            &proj,
            &p,
            &env.tools(),
            Stages {
                water: true,
                rail: false,
                ..Stages::NO_PLANTS
            },
            &quiet,
        )
        .unwrap();
        let wet: Vec<_> = on
            .violations
            .iter()
            .filter(|v| v.rule == Rule::RoadInWater && v.message.contains("lies under"))
            .collect();
        assert!(wet.is_empty(), "grid {grid}: {wet:?}");
    }
}

/// The build of `make` with the water stage on.
fn built_with_water(
    make: &dyn Fn(&std::path::Path) -> naves_core::project::Project,
) -> (naves_export::generate::Generated, MapGeo) {
    let (_dir, env, proj) = setup();
    let p = make(&proj);
    let stages = Stages {
        water: true,
        rail: true,
        ..Stages::NO_PLANTS
    };
    let on = generate_with(&proj, &p, &env.tools(), stages, &quiet).unwrap();
    (on, MapGeo::new(&p).unwrap())
}

/// The findings that a road, a track or a lot lies under water, as (rule, message).
fn told_as_wet(built: &naves_export::generate::Generated) -> Vec<(Rule, String)> {
    built
        .violations
        .iter()
        .filter(|v| {
            matches!(v.rule, Rule::RoadInWater | Rule::RailInWater)
                && v.message.contains("under the water of")
        })
        .map(|v| (v.rule, v.message.clone()))
        .collect()
}

#[test]
fn a_track_through_the_hollow_of_a_lake_is_dry() {
    // the lake is read against the tracks as against the roads: it comes down and is left out over the bed
    // on a map without a road and on one with a road, which are built one way each
    for road in [false, true] {
        let (on, _) = built_with_water(&|proj| common::project_water_lake_pit_rail(proj, road));
        assert_eq!(told_as_wet(&on), [], "with a road: {road}");
    }
}

#[test]
fn a_river_beside_a_lot_leaves_it_its_ground_and_comes_down_under_it() {
    let (on, frame) = built_with_water(&common::project_water_lot);
    assert_eq!(told_as_wet(&on), []);
    // the lot is as it was, up to its edge at the river
    for x in [507.0, 510.0, 520.0, 540.0] {
        let ground = ground_at(&on, &frame, x, 320.0);
        assert!((ground - 499.4).abs() < 0.05, "{ground:.2} m at x = {x}");
    }
}

#[test]
fn a_lot_that_the_water_covers_is_told() {
    // the lake may come down for the lots by a metre, and that is not enough. No piece lies on a vertex of a lot, but a lot
    // reaches up to a cell further than its vertices, over the edge of the straight sheets of a wide stream that has no room
    // to go aside
    let told = |beside, tags: &'static [(&'static str, &'static str)]| {
        let (on, _) = built_with_water(&|proj| common::project_water_backed_up(proj, beside, tags));
        told_as_wet(&on)
    };
    let wide = &[("waterway", "stream"), ("width", "10")];
    let wet = told(InTheHollow::BetweenLotsFrom(503.6), wide);
    assert_eq!(wet.len(), 2, "{wet:?}");
    assert!(wet[0].1.contains("The lot osm/way/610"), "{wet:?}");
    assert!(wet[1].1.contains("The lot osm/way/611"), "{wet:?}");
    // a river's sheets are narrowed on the side of the lot
    let river = &[("waterway", "river")];
    assert_eq!(told(InTheHollow::LotFrom(507.5), river), []);
    assert_eq!(told(InTheHollow::BetweenLotsFrom(503.6), river), []);
}

#[test]
fn water_that_would_stand_high_beside_a_road_is_left_out_and_told() {
    // a wide stream: a river goes aside from the end of the road, as far as it has to
    let wide = [("waterway", "stream"), ("width", "9")];
    let (on, _) = built_with_water(&|proj| {
        common::project_water_backed_up(proj, InTheHollow::RoadTo(506.0), &wide)
    });
    let told: Vec<&str> = on
        .violations
        .iter()
        .filter(|v| v.rule == Rule::WaterAboveRoad)
        .map(|v| v.message.as_str())
        .collect();
    assert_ne!(told.len(), 0);
    assert!(
        told.iter().all(|m| m.contains("is left out there")),
        "{told:?}"
    );
    assert_eq!(told_as_wet(&on), []);
}

/// The laid pieces of the rivers and streams of a build, as the middle, the direction, the half length and width on the map,
/// the height of the water in the middle and its rise along and to the right.
fn laid_water(on: &naves_export::generate::Generated) -> Vec<naves_core::water::wet::WaterSheet> {
    let tilts = on.pitches.iter().zip(&on.rolls);
    on.objects
        .iter()
        .zip(&on.heights)
        .zip(tilts)
        .filter_map(|((object, height), (pitch, roll))| {
            // the models are named after their class, their width and their length
            let name = object.model.strip_suffix(".p3d").unwrap_or(&object.model);
            let name = name.rsplit('\\').next()?;
            let (class, size) = name.split_once('_')?;
            let below = match class {
                "river" => 0.17,
                "stream" => 0.09,
                _ => return None,
            };
            let (width, length) = size.split_once('_')?;
            let (width, length): (f64, f64) = (width.parse().ok()?, length.parse().ok()?);
            let (sin, cos) = object.yaw.sin_cos();
            Some(naves_core::water::wet::WaterSheet {
                water: String::new(),
                centre: (object.x, object.y),
                along: (sin, cos),
                half_length_m: length * object.scale * pitch.cos() / 2.0,
                half_width_m: width * object.scale / 2.0,
                surface_m: f64::from(*height) + below * object.scale,
                slope: pitch.tan(),
                bank: -roll.tan() / pitch.cos(),
            })
        })
        .collect()
}

#[test]
fn no_water_stands_high_past_the_end_of_a_road_without_being_told() {
    // the end of the road moves by a metre at a time: wherever it is, and wherever the water has gone aside to, water more
    // than half a metre above the built end of the road and within a cell of it is left out or told
    let stream = [("waterway", "stream"), ("width", "9")];
    let river = [("waterway", "river")];
    let mut silent = Vec::new();
    let mut told_at = 0;
    for tags in [&stream[..], &river[..]] {
        for end in 502..=514 {
            let end = f64::from(end);
            let (on, frame) = built_with_water(&|proj| {
                common::project_water_backed_up(proj, InTheHollow::RoadTo(end), tags)
            });
            let drawn = in_the_build(&frame, 500.0, end);
            let near = |p: (f64, f64), by: f64| (p.0 - drawn.0).hypot(p.1 - drawn.1) <= by;
            let told = on
                .violations
                .iter()
                .any(|v| v.rule == Rule::WaterAboveRoad && near(v.at, 25.0));
            told_at += i32::from(told);
            // the end of the road's last piece: it comes from low y, as the map counts from the south
            let built = on
                .objects
                .iter()
                .zip(&on.footprints)
                .filter(|(object, _)| object.id.as_ref().is_some_and(|id| id.preset == "road"))
                .flat_map(|(_, outline)| outline)
                .filter(|&&p| near(p, 25.0))
                .map(|p| p.1)
                .fold(f64::NEG_INFINITY, f64::max);
            assert!(built.is_finite(), "no road near ({}, {})", drawn.0, drawn.1);
            let ground = |x: f64, y: f64| on.heightmap.sample_game(x, y);
            let road = ground(drawn.0, built);
            let sheets = laid_water(&on);
            assert!(!sheets.is_empty(), "no water was laid");
            let cell = f64::from(on.heightmap.cell_m);
            for across in -5..=5 {
                let x = drawn.0 + f64::from(across) * 0.5;
                let mut bank = f64::NEG_INFINITY;
                for out in 0..=8 {
                    let y = built + f64::from(out) / 8.0 * cell;
                    let water = sheets
                        .iter()
                        .filter_map(|sheet| sheet.surface_at((x, y)))
                        .fold(f64::NEG_INFINITY, f64::max);
                    let shows = water > ground(x, y) + 0.02 && water > bank;
                    if shows && water > road + 0.5 && !told {
                        silent.push((tags[0].1, end, water - road));
                    }
                    bank = bank.max(ground(x, y));
                }
            }
        }
    }
    silent.dedup_by_key(|place| (place.0, place.1.to_bits()));
    assert_eq!(silent, []);
    assert!(told_at > 0, "the scene has no such water any more");
}

#[test]
fn a_stream_left_out_beside_a_road_does_not_end_in_the_air_right_there() {
    // a wide stream: the pieces of a small one end where the ground is, whatever lies beside it
    let wide = [("waterway", "stream"), ("width", "9")];
    let (on, _) = built_with_water(&|proj| {
        common::project_water_backed_up(proj, InTheHollow::RoadTo(506.0), &wide)
    });
    let told: Vec<_> = on
        .violations
        .iter()
        .filter(|v| v.rule == Rule::WaterAboveRoad)
        .collect();
    assert_ne!(told.len(), 0);
    let at = told[0].at;
    let gap = on
        .objects
        .iter()
        .filter(|object| is_water_object(object) && object.model.contains("streams"))
        .map(|object| (object.x - at.0).hypot(object.y - at.1))
        .fold(f64::INFINITY, f64::min);
    // cut off right beside the road the next piece lies 11.4 m away, and its end more than a metre over the ground
    assert!(gap > 14.0, "{gap:.1} m");
}

#[test]
fn the_beds_the_water_holds_are_among_the_vertices_the_grid_solve_keeps_in_a_build() {
    // The grid solve is given the vertices the beds hold as well as the hand's (review finding T1, fix round 3). The
    // river across the crest of the ridge has its trench cut through the flat ground beside the rise: handed the hand's
    // flags only, the solve moves the ground of the trench and raises it by 1.9 m at (238, 206) and its neighbours
    // (500.15 m with the beds held, 502.00 m without); 493 vertices differ by more than 0.1 m.
    let (_dir, env, proj) = setup();
    // the river is held by weirs: the corridor step would otherwise move it away from the road
    let mut p = common::project_water_crest_river_dead_end_held(&proj);
    p.roads.height_solve = naves_core::project::HeightSolve::Grid;
    let on = generate_with(
        &proj,
        &p,
        &env.tools(),
        Stages {
            water: true,
            rail: false,
            ..Stages::NO_PLANTS
        },
        &quiet,
    )
    .unwrap();
    let size = usize::try_from(on.heightmap.size).unwrap();
    let at = |col: usize, row: usize| f64::from(*on.heightmap.h.get(row * size + col).unwrap());
    // the road ends beside them, and its own ground (from column 240 on) is not held
    for col in [237, 238, 239] {
        let height = at(col, 206);
        assert!(
            (499.9..=501.0).contains(&height),
            "the ground at ({col}, 206) is {height:.2} m: the beds the water holds were not held in the grid solve"
        );
    }
}

#[test]
fn a_road_under_the_bank_top_that_keeps_dry_is_no_road_in_water() {
    // The river across the crest is wider than the crest is flat, so the road, which has to climb 2 m to its bank top in a
    // few metres, lies 0.17 m under it at the crossing: above the water, which stands 0.3 m under the bank top.
    for rail in [false, true] {
        let (_dir, env, proj) = setup();
        let p = common::project_water_crest_river_short_end(&proj);
        let on = generate_with(
            &proj,
            &p,
            &env.tools(),
            Stages {
                water: true,
                rail,
                ..Stages::NO_PLANTS
            },
            &quiet,
        )
        .unwrap();
        let wet: Vec<&naves_core::validate::Violation> = on
            .violations
            .iter()
            .filter(|v| v.rule == Rule::RoadInWater)
            .collect();
        assert!(wet.is_empty(), "rail stage {rail}: {wet:?}");
    }
}

#[test]
fn a_road_that_cuts_the_bank_beside_it_and_keeps_dry_is_no_road_in_water() {
    // The crest of a bank beyond the channel's own top width is dug but not held, so a road may shape it. The road 9 m
    // downhill of the stream cuts it to its own ground, 2 m under the surface, in the grid solve; no water lies on the
    // road for it.
    for grid in [false, true] {
        let (_dir, env, proj) = setup();
        let mut p = common::project_water_hillside(&proj);
        if grid {
            p.roads.height_solve = naves_core::project::HeightSolve::Grid;
        }
        let on = generate_with(
            &proj,
            &p,
            &env.tools(),
            Stages {
                water: true,
                rail: false,
                ..Stages::NO_PLANTS
            },
            &quiet,
        )
        .unwrap();
        let wet: Vec<&naves_core::validate::Violation> = on
            .violations
            .iter()
            .filter(|v| v.rule == Rule::RoadInWater)
            .collect();
        assert!(wet.is_empty(), "grid {grid}: {wet:?}");
    }
}

/// Whether `object` is a piece the water stage made: its preset is one of the water's.
fn is_water_object(object: &naves_core::objects::PlacedObject) -> bool {
    object
        .id
        .as_ref()
        .is_some_and(|id| id.preset.starts_with("water"))
}

#[test]
#[expect(
    clippy::too_many_lines,
    reason = "one build, its three edits and the build after them, read top to bottom"
)]
fn an_edit_on_a_water_object_survives_a_rebuild() {
    // The water pieces are objects of the build with an identity of their own, made before the user's edits reach them
    // (water plan Task 6, ruling 10): an edit pinned to that identity — moved, deleted, replaced — is what the next build
    // applies, and the stage does not make its object back.
    let (_dir, env, proj) = setup();
    let p = project_water(&proj);
    let water_on = Stages {
        water: true,
        ..stages(true)
    };
    let before = generate_with(&proj, &p, &env.tools(), water_on, &quiet).unwrap();
    let frame = MapGeo::new(&p).unwrap();
    let find = |needle: &str| {
        before
            .objects
            .iter()
            .find(|object| is_water_object(object) && object.model.contains(needle))
            .cloned()
    };
    let piece = find("streams").expect("a piece of a reach");
    let bed = before
        .objects
        .iter()
        .rfind(|object| object.model.contains("_straight"))
        .cloned()
        .expect("a streambed");
    let stone = before
        .objects
        .iter()
        .rfind(|object| object.model.contains("stones"))
        .cloned()
        .expect("a stone");
    assert_ne!(bed.id, piece.id);
    let plane = find("lake_").expect("a lake plane");
    let made = before.objects.iter().filter(|o| is_water_object(o)).count();
    let mut edits = ObjectEdits::default();
    let (lat, lon) = frame.to_geo(piece.x, piece.y).unwrap();
    let at = frame.to_geo(piece.x + 20.0, piece.y + 20.0).unwrap();
    edits
        .set_object_edit(NewObjectEdit {
            object: piece.id.clone().expect("the piece has an id"),
            generated_model: piece.model.clone(),
            generated_at: (lat, lon),
            generated_yaw_deg: piece.yaw.to_degrees(),
            edit: ObjectAction::Moved { at, yaw_deg: 45.0 },
            by: By::User,
        })
        .unwrap();
    let (lat, lon) = frame.to_geo(bed.x, bed.y).unwrap();
    edits
        .set_object_edit(NewObjectEdit {
            object: bed.id.clone().expect("the streambed has an id"),
            generated_model: bed.model.clone(),
            generated_at: (lat, lon),
            generated_yaw_deg: bed.yaw.to_degrees(),
            edit: ObjectAction::Deleted,
            by: By::User,
        })
        .unwrap();
    // a stone moved off its bed, up the slope
    let (lat, lon) = frame.to_geo(stone.x, stone.y).unwrap();
    let stone_at = frame.to_geo(stone.x + 25.0, stone.y + 25.0).unwrap();
    edits
        .set_object_edit(NewObjectEdit {
            object: stone.id.clone().expect("the stone has an id"),
            generated_model: stone.model.clone(),
            generated_at: (lat, lon),
            generated_yaw_deg: stone.yaw.to_degrees(),
            edit: ObjectAction::Moved {
                at: stone_at,
                yaw_deg: 0.0,
            },
            by: By::User,
        })
        .unwrap();
    let (lat, lon) = frame.to_geo(plane.x, plane.y).unwrap();
    let other = r"dz\water\ponds\pond_small_20_20.p3d".to_string();
    edits
        .set_object_edit(NewObjectEdit {
            object: plane.id.clone().expect("the plane has an id"),
            generated_model: plane.model.clone(),
            generated_at: (lat, lon),
            generated_yaw_deg: plane.yaw.to_degrees(),
            edit: ObjectAction::Replaced {
                model: other.clone(),
            },
            by: By::User,
        })
        .unwrap();
    edits.save(&proj).unwrap();

    let after = generate_with(&proj, &p, &env.tools(), water_on, &quiet).unwrap();
    // the moved one is where the edit put it, turned as the edit says
    let moved = after
        .objects
        .iter()
        .find(|object| object.id.as_ref() == piece.id.as_ref())
        .expect("the moved piece is still there");
    let here = frame.to_map(at.0, at.1).unwrap();
    assert!(
        (moved.x - here.0).hypot(moved.y - here.1) < 0.5,
        "the moved piece stands at ({:.1}, {:.1}), not at the ({:.1}, {:.1}) the edit gave",
        moved.x,
        moved.y,
        here.0,
        here.1
    );
    assert!(
        (moved.yaw.to_degrees() - 45.0).abs() < 0.01,
        "the moved piece is turned {:.1} degrees",
        moved.yaw.to_degrees()
    );
    // the moved stone stands level on the ground of its new place, not as it lay in its bed
    let index = after
        .objects
        .iter()
        .position(|object| object.id.as_ref() == stone.id.as_ref())
        .expect("the moved stone is still there");
    let ground = after
        .heightmap
        .sample_game(after.objects[index].x, after.objects[index].y);
    assert!(
        (f64::from(after.heights[index]) - ground).abs() < 0.2,
        "the moved stone stands at {:.2} m, the ground at {ground:.2} m",
        after.heights[index]
    );
    assert!(after.pitches[index].abs() < 1e-9);
    // the deleted one is gone, and nothing of the stage makes it back
    assert!(
        after
            .objects
            .iter()
            .all(|object| object.id.as_ref() != bed.id.as_ref()),
        "the deleted streambed is back"
    );
    // the replaced one has the model the edit gave it
    let replaced = after
        .objects
        .iter()
        .find(|object| object.id.as_ref() == plane.id.as_ref())
        .expect("the replaced plane is still there");
    assert_eq!(replaced.model, other, "the plane kept its own model");
    // and the rest of the water is what it was: the stage made its pieces again
    let now = after.objects.iter().filter(|o| is_water_object(o)).count();
    assert_eq!(
        now,
        made - 1,
        "the build made {now} water objects after the edits, not the {made} before them less the deleted one"
    );
    assert_eq!(
        after.objects_report.edited, 4,
        "the build applied the edits of {} objects",
        after.objects_report.edited
    );
}

#[test]
fn a_map_with_no_road_gets_its_water_pieces_and_planes() {
    // The visible water does not wait for the corridor step (water plan Task 6, item 2): a map of a river and a lake with
    // no road and no railway to place gets its pieces and its planes, and with the stage off it gets none of them.
    let (_dir, env, proj) = setup();
    let p = common::project_water_lake_no_roads(&proj);
    let on = generate_with(
        &proj,
        &p,
        &env.tools(),
        Stages {
            water: true,
            rail: false,
            ..stages(false)
        },
        &quiet,
    )
    .unwrap();
    let off = generate_with(
        &proj,
        &p,
        &env.tools(),
        Stages {
            water: false,
            ..Stages::NO_PLANTS
        },
        &quiet,
    )
    .unwrap();
    let pieces = on
        .objects
        .iter()
        .filter(|object| is_water_object(object) && object.model.contains("streams"))
        .count();
    let planes = on
        .objects
        .iter()
        .filter(|object| is_water_object(object) && object.model.contains("lake_"))
        .count();
    assert!(
        pieces >= 2,
        "the river of a map with no road got {pieces} pieces"
    );
    assert!(
        planes >= 1,
        "the lake of a map with no road got {planes} planes"
    );
    assert!(
        off.objects
            .iter()
            .all(|object| !object.model.contains("ds\\water") && !object.model.contains("water\\")),
        "the water stage is off and the build has water objects: {:?}",
        off.objects
            .iter()
            .filter(|object| object.model.contains("water"))
            .collect::<Vec<_>>()
    );
    // and the ground under them is dug: the river's bed is below the ground the map gives
    let dug = off
        .heightmap
        .h
        .iter()
        .zip(&on.heightmap.h)
        .filter(|(before, after)| f64::from(**before) - f64::from(**after) > 0.05)
        .count();
    assert!(dug > 100, "the water dug {dug} vertices of the river's bed");
}

/// How a piece of the water stands, for comparing the build's own objects with a second measurement: id, model, place,
/// the yaw in degrees and the scale, to the millimetre and the thousandth.
fn laid(
    id: Option<&naves_core::objects::ObjectId>,
    model: &str,
    x: f64,
    y: f64,
    yaw: f64,
    scale: f64,
) -> String {
    format!(
        "{} {model} {x:.3} {y:.3} {:.3} {scale:.4}",
        id.map_or_else(String::new, ToString::to_string),
        yaw.to_degrees()
    )
}

#[test]
fn the_pieces_are_measured_on_the_final_ground() {
    // The width a piece takes is read off the ground the build ends with, after the roads and the railways have shaped it
    // (water plan Task 6, ruling 3): the build's own pieces are the ones that ground gives, and on a fixture where the
    // corridor reshapes the banks they are not the ones the ground the build started from gives.
    let mut differed: Vec<&str> = Vec::new();
    for (name, rail, make) in [
        (
            "rail pair",
            true,
            common::project_water_rail_pair as fn(&std::path::Path) -> naves_core::project::Project,
        ),
        ("hillside", false, common::project_water_hillside),
    ] {
        let (_dir, env, proj) = setup();
        let mut p = make(&proj);
        p.roads.height_solve = naves_core::project::HeightSolve::Grid;
        let water_on = Stages {
            water: true,
            rail,
            ..Stages::NO_PLANTS
        };
        let on = generate_with(&proj, &p, &env.tools(), water_on, &quiet).unwrap();
        let off = generate_with(
            &proj,
            &p,
            &env.tools(),
            Stages {
                water: false,
                ..water_on
            },
            &quiet,
        )
        .unwrap();
        let plan = plan_of(&proj, &p, &env, &off.base, water_on);
        let water_plan = plan.water.as_ref().expect("the plan has the water");
        let catalog =
            naves_export::catalog_read::road_catalog(&env.tools(), &env.tools().cache_dir).unwrap();
        let measured_on = |ground: &naves_core::heightmap::Heightmap| -> Vec<String> {
            let mut found: Vec<String> = naves_core::water::pieces::surface_objects(
                ground,
                &water_plan.network,
                &water_plan.levels,
                &water_plan.planes,
                &catalog,
                p.vegetation.seed,
                &std::collections::BTreeMap::new(),
            )
            .objects
            .iter()
            .map(|object| {
                laid(
                    Some(&object.id),
                    &object.model,
                    object.x,
                    object.y,
                    object.yaw,
                    object.scale,
                )
            })
            .collect();
            found.sort();
            found
        };
        let final_ground = measured_on(&on.heightmap);
        let start = measured_on(&off.base);
        let mut built: Vec<String> = on
            .objects
            .iter()
            .filter(|object| is_water_object(object))
            .map(|object| {
                laid(
                    object.id.as_ref(),
                    &object.model,
                    object.x,
                    object.y,
                    object.yaw,
                    object.scale,
                )
            })
            .collect();
        built.sort();
        assert!(!built.is_empty(), "{name}: the build has no water");
        assert_eq!(
            built, final_ground,
            "{name}: the build's pieces are not the ones the final ground gives"
        );
        if built != start {
            differed.push(name);
        }
    }
    assert!(
        !differed.is_empty(),
        "no fixture of the two shows the corridor reshaping a bank: the test would pass with the pieces measured on \
         the ground the build started from"
    );
}

#[test]
fn the_findings_of_the_visible_water_reach_the_build() {
    // The pieces stage's own findings — a trough that does not close within the crest of its channel (`water_leak`), and
    // water wider than the pieces may cover within its own banks (`river_wider_than_pieces`) — are the build's, not a
    // measurement it keeps to itself (water plan Task 6, ruling 13).
    let mut checked = 0_usize;
    for (name, make) in [
        (
            "golden",
            common::project_water as fn(&std::path::Path) -> naves_core::project::Project,
        ),
        ("crest river", common::project_water_crest_river),
        ("hillside", common::project_water_hillside),
        ("lake", common::project_water_lake),
    ] {
        let (_dir, env, proj) = setup();
        let mut p = make(&proj);
        p.roads.height_solve = naves_core::project::HeightSolve::Grid;
        let water_on = Stages {
            water: true,
            ..Stages::NO_PLANTS
        };
        let on = generate_with(&proj, &p, &env.tools(), water_on, &quiet).unwrap();
        let off = generate_with(
            &proj,
            &p,
            &env.tools(),
            Stages {
                water: false,
                ..water_on
            },
            &quiet,
        )
        .unwrap();
        let plan = plan_of(&proj, &p, &env, &off.base, water_on);
        let water_plan = plan.water.as_ref().unwrap();
        let catalog =
            naves_export::catalog_read::road_catalog(&env.tools(), &env.tools().cache_dir).unwrap();
        let surfaces = naves_core::water::pieces::surface_objects(
            &on.heightmap,
            &water_plan.network,
            &water_plan.levels,
            &water_plan.planes,
            &catalog,
            p.vegetation.seed,
            &std::collections::BTreeMap::new(),
        );
        let made: Vec<&naves_core::validate::Violation> = surfaces
            .findings
            .iter()
            .filter(|violation| {
                matches!(violation.rule, Rule::WaterLeak | Rule::RiverWiderThanPieces)
            })
            .collect();
        if made.is_empty() {
            continue;
        }
        checked = checked.saturating_add(1);
        for finding in made {
            assert!(
                on.violations.iter().any(|violation| {
                    // the build digs the thin land in a river after it has measured the pieces: how long a leak is may
                    // differ by that, and so where its middle and its highest place are by some metres
                    let place = |v: &naves_core::validate::Violation| {
                        v.message.split(" stands up to ").next().map(str::to_owned)
                    };
                    violation.rule == finding.rule
                        && (violation.at.0 - finding.at.0).hypot(violation.at.1 - finding.at.1)
                            < 30.0
                        && place(violation) == place(finding)
                }),
                "{name}: the water's finding is not in the build: {finding:?}"
            );
        }
    }
    assert!(
        checked > 0,
        "no fixture of the four makes a finding of the visible water"
    );
}

/// The height of a build's ground at a place drawn in the fixture's own metres.
fn ground_at(built: &naves_export::generate::Generated, frame: &MapGeo, x: f64, y: f64) -> f64 {
    let at = in_the_build(frame, x, y);
    f64::from(built.heightmap.sample(at.0, at.1).height)
}

/// The builds of [`common::project_water_crossings`] with the water on and off.
fn crossing_builds(
    roads: bool,
    solve: naves_core::project::HeightSolve,
) -> (
    naves_export::generate::Generated,
    naves_export::generate::Generated,
    MapGeo,
) {
    let (_dir, env, proj) = setup();
    let mut p = common::project_water_crossings(&proj, roads);
    p.roads.height_solve = solve;
    let water_on = Stages {
        water: true,
        rail: true,
        ..Stages::NO_PLANTS
    };
    let on = generate_with(&proj, &p, &env.tools(), water_on, &quiet).unwrap();
    let off = generate_with(
        &proj,
        &p,
        &env.tools(),
        Stages {
            water: false,
            ..water_on
        },
        &quiet,
    )
    .unwrap();
    (on, off, MapGeo::new(&p).unwrap())
}

#[test]
fn a_ford_raises_the_bed_to_wading_depth_and_the_road_stays_drivable() {
    for solve in [
        naves_core::project::HeightSolve::Joints,
        naves_core::project::HeightSolve::Grid,
    ] {
        wade(solve);
    }
}

fn wade(solve: naves_core::project::HeightSolve) {
    let (on, off, frame) = crossing_builds(true, solve);
    let bank = ground_at(&off, &frame, 300.0, 500.0);
    // under the road the river's bed stands FORD_DEPTH_M under the water, which is BANK_FREEBOARD_M under the bank
    let floor = bank - naves_core::water::FORD_DEPTH_M - naves_core::water::BANK_FREEBOARD_M;
    let ford = ground_at(&on, &frame, 300.0, 500.0);
    assert!(
        (ford - floor).abs() < 0.3,
        "the ford lies at {ford:.2} m, its floor at {floor:.2} m"
    );
    // away from the road the river keeps its depth
    let deep = ground_at(&on, &frame, 300.0, 440.0);
    assert!(
        deep < floor - 0.8,
        "the river is {deep:.2} m deep off the road"
    );
    // no wall on the way through: the road never climbs or falls more than 15 % over 8 m. The joint solve makes a long
    // ramp with no step at all; the grid solve keeps the ford's held vertices as they are and comes down to them over a
    // few metres
    let (window, limit) = match solve {
        naves_core::project::HeightSolve::Joints => (1, 0.3),
        naves_core::project::HeightSolve::Grid => (4, 1.2),
    };
    for step in 0..=40 {
        let at = |n: i32| ground_at(&on, &frame, 260.0 + f64::from(n) * 2.0, 500.0);
        let rise = at(step + window) - at(step);
        assert!(
            rise.abs() <= limit,
            "{solve:?}: {rise:.2} m over {} m at x = {}",
            window * 2,
            260 + step * 2
        );
    }
    let found: Vec<_> = on
        .violations
        .iter()
        .filter(|v| matches!(v.rule, Rule::RoadInWater | Rule::RoadNotDrivable))
        .collect();
    assert!(found.is_empty(), "{found:?}");
}

#[test]
fn a_road_and_a_track_over_a_stream_keep_their_ground() {
    for roads in [true, false] {
        let (on, off, frame) = crossing_builds(roads, naves_core::project::HeightSolve::default());
        // no stone on the lines or beside them: the road at y = 500 and the track at y = 800
        for stone in on.objects.iter().filter(|o| o.model.contains("stones")) {
            for y in if roads {
                vec![500.0, 800.0]
            } else {
                vec![800.0]
            } {
                let line = in_the_build(&frame, 700.0, y).1;
                assert!(
                    (stone.y - line).abs() > 5.0,
                    "a stone lies {:.1} m off the line at y = {y}",
                    (stone.y - line).abs()
                );
            }
        }
        let mut places = vec![(700.0, 800.0)];
        if roads {
            places.push((700.0, 500.0));
        }
        for (x, y) in places {
            // no bed under the line, and no wall where it ends
            for dx in [-6.0, -3.0, 0.0, 3.0, 6.0] {
                let (a, b) = (
                    ground_at(&on, &frame, x + dx, y),
                    ground_at(&off, &frame, x + dx, y),
                );
                assert!(
                    (a - b).abs() < 0.05,
                    "roads {roads}: the ground at ({}, {y}) is {a:.2} m, {b:.2} m without water",
                    x + dx
                );
            }
        }
        // the bed is dug beside them
        let (a, b) = (
            ground_at(&on, &frame, 700.0, 650.0),
            ground_at(&off, &frame, 700.0, 650.0),
        );
        assert!(
            a < b - 0.3,
            "roads {roads}: no bed beside the lines: {a} {b}"
        );
    }
}

#[test]
fn a_ford_road_that_cannot_come_down_to_its_bed_is_told() {
    let (_dir, env, proj) = setup();
    let p = common::project_water_fords_apart(&proj);
    let water_on = Stages {
        water: true,
        ..Stages::NO_PLANTS
    };
    let built = generate_with(&proj, &p, &env.tools(), water_on, &quiet).unwrap();
    assert!(
        built.violations.iter().any(|v| v
            .message
            .starts_with("the road cannot be brought to the bed of its ford")),
        "{:?}",
        built.violations
    );
}

#[test]
fn the_grid_solve_leaves_the_road_of_a_ford_under_the_water() {
    // the grid solve's rule that no ground of a road lies below the water does not hold in a ford
    let (_dir, env, proj) = setup();
    let mut p = common::project_water_fords_apart(&proj);
    p.roads.height_solve = naves_core::project::HeightSolve::Grid;
    let water_on = Stages {
        water: true,
        ..Stages::NO_PLANTS
    };
    let built = generate_with(&proj, &p, &env.tools(), water_on, &quiet).unwrap();
    // the river at x = 498 stands 0.3 m under the ground of 500 m, and the road goes through it
    let road = built.heightmap.sample(498.0, 500.0).height;
    assert!(road < 499.2, "{road}");
}

#[test]
fn the_wet_part_of_a_ford_is_no_finding_of_the_grid_solve() {
    // the road of a ford is in the water on purpose: what the grid solve says of the bank top there is dropped
    let (_dir, env, proj) = setup();
    let mut p = common::project_water_fords_apart(&proj);
    p.roads.height_solve = naves_core::project::HeightSolve::Grid;
    let water_on = Stages {
        water: true,
        ..Stages::NO_PLANTS
    };
    let built = generate_with(&proj, &p, &env.tools(), water_on, &quiet).unwrap();
    assert!(
        !built.violations.iter().any(|v| v
            .message
            .starts_with("The grid height solve could not hold the road")),
        "{:?}",
        built.violations
    );
}

/// The maths libraries of two machines give numbers that differ in their last bits (CI ran another `libm` than the
/// machine that blessed the goldens): the golden report is compared by value, and a last bit is no difference.
#[test]
fn a_report_that_differs_in_the_last_bit_is_the_same_report() {
    fn each_float(value: &mut serde_json::Value, change: &dyn Fn(f64) -> f64, met: &mut usize) {
        use serde_json::Value;
        match value {
            Value::Number(n) if n.is_f64() => {
                let v = change(n.as_f64().unwrap());
                *value = serde_json::json!(v);
                *met += 1;
            }
            Value::Array(items) => items.iter_mut().for_each(|v| each_float(v, change, met)),
            Value::Object(map) => map.values_mut().for_each(|v| each_float(v, change, met)),
            _ => {}
        }
    }
    let golden: serde_json::Value = serde_json::from_str(
        r#"{"a": 1, "grade": 0.0018139648, "at": [{"x": 517.578125, "name": "osm/way/1"}], "cut": 9420000.5}"#,
    )
    .unwrap();
    let mut other = golden.clone();
    let mut met = 0;
    each_float(&mut other, &f64::next_up, &mut met);
    assert_eq!(met, 3);
    assert_ne!(other, golden);
    assert_eq!(common::report_difference(&golden, &other), None);
    // what is more than noise, and everything that is not a fraction, is still told
    for changed in [
        r#"{"a": 1.0, "grade": 0.0018139648, "at": [{"x": 517.578125, "name": "osm/way/1"}], "cut": 9420000.5}"#,
        r#"{"a": 2, "grade": 0.0018139648, "at": [{"x": 517.578125, "name": "osm/way/1"}], "cut": 9420000.5}"#,
        r#"{"a": 1, "grade": 0.0019139648, "at": [{"x": 517.578125, "name": "osm/way/1"}], "cut": 9420000.5}"#,
        r#"{"a": 1, "grade": 0.0018139648, "at": [{"x": 517.578125, "name": "osm/way/2"}], "cut": 9420000.5}"#,
        r#"{"a": 1, "grade": 0.0018139648, "at": [], "cut": 9420000.5}"#,
        r#"{"a": 1, "grade": 0.0018139648, "at": [{"x": 517.578125, "name": "osm/way/1"}]}"#,
    ] {
        let changed: serde_json::Value = serde_json::from_str(changed).unwrap();
        assert!(
            common::report_difference(&golden, &changed).is_some(),
            "{changed}"
        );
    }
}

/// Water plan Task 8: the measures of a build with water, in `build/report.json` and in the log; a build without water
/// has none of them.
#[test]
fn the_report_holds_the_water_measures_only_with_the_stage_on() {
    let report_of = |project: fn(&std::path::Path) -> naves_core::project::Project, water| {
        let (_dir, env, proj) = setup();
        project(&proj);
        let log = std::cell::RefCell::new(Vec::<String>::new());
        let stages = Stages {
            water,
            ..Stages::NO_PLANTS
        };
        naves_export::build::build_with(&proj, &env.tools(), stages, &|line| {
            log.borrow_mut().push(line.to_string());
        })
        .unwrap();
        (common::read_report(&proj), log.into_inner())
    };
    let (off, log) = report_of(project_water, false);
    assert!(off.get("water").is_none(), "{off}");
    assert!(log.iter().all(|line| !line.starts_with("Water measures")));
    let (on, log) = report_of(project_water, true);
    let water = &on["water"];
    let km = |class: &str, what: &str| water[class][what].as_f64().unwrap();
    assert!(water["hidden"].is_array(), "{water}");
    for class in ["rivers", "streams", "creeks"] {
        for what in ["water_km", "streambed_km", "culvert_km", "hidden_km"] {
            assert!(km(class, what) >= 0.0, "{water}");
        }
    }
    assert!(km("rivers", "water_km") > 0.1, "{water}");
    assert!(water["lakes"].as_u64().unwrap() >= water["lakes_with_plane"].as_u64().unwrap());
    assert!(water["lakes_with_plane"].as_u64().unwrap() >= 1, "{water}");
    for kind in ["river", "stream", "creek", "lake"] {
        assert!(water["moved_m3"][kind]["cut_m3"].is_number(), "{water}");
        assert!(water["moved_m3"][kind]["fill_m3"].is_number(), "{water}");
    }
    let deepest = water["deepest_cuts"].as_array().unwrap();
    assert!(deepest.len() <= 10);
    assert!(water["deep_cut_vertices"].as_u64().unwrap() >= deepest.len() as u64);
    for cut in deepest {
        for key in ["x", "y", "depth_m", "water", "kind"] {
            assert!(!cut[key].is_null(), "{cut}");
        }
    }
    for line in ["road", "rail"] {
        for kind in [
            "bridge",
            "no_bridge",
            "added_bridge",
            "causeway",
            "culvert",
            "ford",
        ] {
            assert!(water["crossings"][line][kind].is_u64(), "{water}");
        }
    }
    assert!(
        log.iter().any(|line| line.starts_with("Water measures:")),
        "{log:?}"
    );
    // crossings that are known: a ford, culverts and a rail over a river and a stream
    let (crossed, _) = report_of(|proj| common::project_water_crossings(proj, true), true);
    let road = &crossed["water"]["crossings"]["road"];
    assert!(road["ford"].as_u64().unwrap() >= 1, "{road}");
    assert!(road["culvert"].as_u64().unwrap() >= 1, "{road}");
    // a river with no room for a bridge: the road goes over on a causeway, not on an added bridge
    let (short, _) = report_of(
        |proj| {
            common::project_water_bridges(
                proj,
                common::Bridges {
                    short: true,
                    ..common::Bridges::default()
                },
            )
        },
        true,
    );
    let road = &short["water"]["crossings"]["road"];
    assert_eq!(
        (road["causeway"].as_u64(), road["added_bridge"].as_u64()),
        (Some(1), Some(0)),
        "{road}"
    );
}

/// Water plan Task 8: a river through a ridge is told in the report and in the log as the deepest cut, with the vertices
/// it cuts deeper than 5 m and the one water they belong to.
#[test]
fn a_deep_cut_is_listed_in_the_report_and_the_log() {
    let (_dir, env, proj) = setup();
    common::project_water_deep_cut(&proj);
    let log = std::cell::RefCell::new(Vec::<String>::new());
    let stages = Stages {
        water: true,
        ..Stages::NO_PLANTS
    };
    naves_export::build::build_with(&proj, &env.tools(), stages, &|line| {
        log.borrow_mut().push(line.to_string());
    })
    .unwrap();
    let report = common::read_report(&proj);
    let water = &report["water"];
    let [deepest] = water["deepest_cuts"].as_array().unwrap().as_slice() else {
        panic!("one water cuts deep: {water}");
    };
    assert_eq!(
        (deepest["water"].as_str(), deepest["kind"].as_str()),
        (Some("730#0"), Some("river")),
        "{deepest}"
    );
    let depth = deepest["depth_m"].as_f64().unwrap();
    assert!(
        depth > common::DEEP_RIDGE_M / 2.0 && depth < common::DEEP_RIDGE_M + 3.0,
        "{deepest}"
    );
    assert_eq!(water["deep_cut_waters"].as_u64(), Some(1), "{water}");
    assert!(water["deep_cut_vertices"].as_u64().unwrap() > 10, "{water}");
    let log = log.into_inner();
    for start in [
        "Water measures: rivers ",
        "Water measures: m3 ",
        "Water measures: cut ",
        "Water measures: crossings road ",
    ] {
        assert!(log.iter().any(|line| line.starts_with(start)), "{log:?}");
    }
}

/// The text goldens hold figures to three decimals, and a value on a rounding edge rounds the other way with another
/// libm: one unit of the last decimal is no difference, everything else is.
#[test]
fn a_text_golden_allows_one_unit_of_a_figure_s_last_decimal() {
    let golden = "road/1:2-3/4 city_25.p3d 111.764 -0.001 500\nrule rises 2.17 m, 12 wanted\n";
    let same = "road/1:2-3/4 city_25.p3d 111.765 0.000 500\nrule rises 2.18 m, 12 wanted\n";
    assert_eq!(common::golden_difference(golden, same), None);
    for (from, to) in [
        ("111.764", "111.766"),
        ("-0.001", "0.001"),
        ("500", "501"),
        ("city_25", "city_26"),
        ("2.17", "2.19"),
        ("2.17", "2.170"),
        ("12 wanted", "12.0 wanted"),
        ("wanted", "needed"),
        ("wanted\n", "wanted\nmore\n"),
    ] {
        let changed = golden.replace(from, to);
        assert!(
            common::golden_difference(golden, &changed).is_some(),
            "{from} -> {to}"
        );
    }
}

#[test]
fn a_run_against_water_that_the_step_cannot_explain_is_a_finding_of_the_build() {
    let (_dir, env, proj) = setup();
    let p = project_water_end_to_end(&proj);
    let on = Stages {
        water: true,
        ..Stages::NO_PLANTS
    };
    let out = generate_with(&proj, &p, &env.tools(), on, &quiet).unwrap();
    let found: Vec<&str> = out
        .violations
        .iter()
        .filter(|v| v.rule == Rule::RoadWaterConflict)
        .map(|v| v.message.as_str())
        .collect();
    assert!(
        found.len() == 1 && found[0].contains("810:810-811") && found[0].contains("800#0"),
        "{found:?}"
    );
}

#[test]
fn a_road_beside_a_stream_never_stands_below_the_bank() {
    // A road 9 m downhill of a stream on a hillside, its ground more than half a metre under the bank top: it is no
    // crossing and it lies outside the channel, so only the tie of the pair holds it (corridor plan Task 19). The grid
    // solve gets the same ties and holds them only where a joint is near, with its ground weighing more than they do, so
    // it is not asked here.
    let (_dir, env, proj) = setup();
    let p = common::project_water_beside(&proj, 0.3, true);
    let water_on = Stages {
        water: true,
        rail: false,
        ..Stages::NO_PLANTS
    };
    let off = generate_with(
        &proj,
        &p,
        &env.tools(),
        Stages {
            water: false,
            ..water_on
        },
        &quiet,
    )
    .unwrap();
    let plan = plan_of(&proj, &p, &env, &off.base, water_on);
    let water_plan = plan.water.as_ref().expect("the plan has the water");
    let water = naves_core::water::beds::Water::of(&water_plan.network, &water_plan.levels);
    let on = generate_with(&proj, &p, &env.tools(), water_on, &quiet).unwrap();
    let frame = MapGeo::new(&p).unwrap();
    let mut under = Vec::new();
    let mut ground_under = 0_usize;
    for k in 0..=40 {
        let x = 300.0 + f64::from(k) * 10.0;
        let stream = in_the_build(&frame, x, 500.0);
        let bank_top = water.bank_top_at(stream).expect("a bank top on the stream");
        ground_under += usize::from(ground_at(&off, &frame, x, 509.0) < bank_top - 0.4);
        let road = ground_at(&on, &frame, x, 509.0);
        if road < bank_top - 0.15 {
            under.push((x, road, bank_top));
        }
    }
    assert!(
        ground_under > 30,
        "the fixture's road lies under the bank top without the water at {ground_under} places only"
    );
    assert!(
        under.is_empty(),
        "{} places of the road lie under the bank top: {:?}",
        under.len(),
        &under[..under.len().min(5)]
    );
}

#[test]
fn a_tie_to_water_never_moves_the_level() {
    // the ties of the road beside the stream bite (the road is raised to the bank top), and the stream's level is the
    // level of the same map without the road
    let water_on = Stages {
        water: true,
        rail: false,
        ..Stages::NO_PLANTS
    };
    let levels = |roads: bool| {
        let (_dir, env, proj) = setup();
        let p = common::project_water_beside(&proj, 0.3, roads);
        let off = generate_with(
            &proj,
            &p,
            &env.tools(),
            Stages {
                water: false,
                ..water_on
            },
            &quiet,
        )
        .unwrap();
        let plan = plan_of(&proj, &p, &env, &off.base, water_on);
        let tied = plan.banks.iter().filter(|tie| tie.soft).count();
        let water_plan = plan.water.expect("the plan has the water");
        let tops: Vec<Option<f64>> = water_plan
            .network
            .reaches
            .iter()
            .flat_map(|reach| (0..=20).map(|k| (reach.id.clone(), f64::from(k) * 30.0)))
            .map(|(id, along)| water_plan.levels.bank_top(&id, along))
            .collect();
        (tops, tied)
    };
    let (with_road, tied) = levels(true);
    let (without, none) = levels(false);
    assert!(tied > 20, "the road beside the stream has {tied} ties");
    assert_eq!(none, 0);
    // the corridor step may shift the line by a few centimetres on the hillside; a tie that moved the level would take it
    // to the road, half a metre and more
    assert_eq!(with_road.len(), without.len());
    for (with, without) in with_road.iter().zip(&without) {
        let moved = with.zip(*without).map(|(a, b)| (a - b).abs());
        assert!(moved.is_some_and(|m| m < 0.02), "{with:?} {without:?}");
    }
}

#[test]
fn a_bridge_beside_water_has_no_tie_and_its_approaches_are_not_pulled_down() {
    let (_dir, env, proj) = setup();
    let p = common::project_water_bridge_beside(&proj);
    let water_on = Stages {
        water: true,
        rail: false,
        ..Stages::NO_PLANTS
    };
    let off = generate_with(
        &proj,
        &p,
        &env.tools(),
        Stages {
            water: false,
            ..water_on
        },
        &quiet,
    )
    .unwrap();
    let plan = plan_of(&proj, &p, &env, &off.base, water_on);
    let soft: Vec<_> = plan.banks.iter().filter(|tie| tie.soft).collect();
    assert!(soft.iter().any(|tie| tie.a.starts_with("810:")), "{soft:?}");
    let decks: Vec<_> = plan.graph.stretches.iter().filter(|s| s.bridge).collect();
    assert_eq!(decks.len(), 1, "the fixture's bridge is kept");
    assert!(
        !soft.iter().any(|tie| decks.iter().any(|d| d.id == tie.a)),
        "a tie on a deck: {soft:?}"
    );
    // within 25 m of a deck the band is open above
    let ends: Vec<(f64, f64)> = decks
        .iter()
        .flat_map(|d| [d.points.first().copied(), d.points.last().copied()])
        .flatten()
        .collect();
    let approach: Vec<_> = soft
        .iter()
        .filter(|tie| {
            ends.iter()
                .any(|end| (tie.at_a.0 - end.0).hypot(tie.at_a.1 - end.1) < 20.0)
        })
        .collect();
    assert!(!approach.is_empty(), "{soft:?}");
    assert!(
        approach.iter().all(|tie| tie.above_m > 40.0),
        "{approach:?}"
    );
}

#[test]
fn a_road_has_no_tie_to_a_bank_top_inside_a_ford() {
    let (_dir, env, proj) = setup();
    let p = common::project_water_ford_slant(&proj);
    let water_on = Stages {
        water: true,
        rail: false,
        ..Stages::NO_PLANTS
    };
    let off = generate_with(
        &proj,
        &p,
        &env.tools(),
        Stages {
            water: false,
            ..water_on
        },
        &quiet,
    )
    .unwrap();
    let plan = plan_of(&proj, &p, &env, &off.base, water_on);
    let fords = &plan.water.as_ref().expect("the plan has the water").fords;
    assert_ne!(fords.len(), 0);
    let soft: Vec<_> = plan.banks.iter().filter(|tie| tie.soft).collect();
    let inside: Vec<_> = soft
        .iter()
        .filter(|tie| fords.iter().any(|ford| ford.holds(tie.at_a)))
        .collect();
    assert!(inside.is_empty(), "{inside:?}");
}

#[test]
fn a_moved_stream_cut_deep_is_told_by_the_build() {
    let (_dir, env, proj) = setup();
    let p = common::project_water_moved_cut(&proj);
    let on = generate_with(
        &proj,
        &p,
        &env.tools(),
        Stages {
            water: true,
            rail: false,
            ..Stages::NO_PLANTS
        },
        &quiet,
    )
    .unwrap();
    assert!(
        on.violations
            .iter()
            .any(|v| v.rule == Rule::CorridorEarthworkLarge
                && v.message.contains("m aside here to make room")),
        "{:?}",
        on.violations
            .iter()
            .filter(|v| v.rule == Rule::CorridorEarthworkLarge)
            .collect::<Vec<_>>()
    );
}
