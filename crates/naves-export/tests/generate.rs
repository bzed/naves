// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The rail stage in the build: with it off, the railways of the OpenStreetMap data change no output, with it on
//! their features reach the build.

#![cfg(unix)]
#![expect(clippy::unwrap_used, reason = "test code; failing loudly is the point")]

mod common;

use std::path::Path;

use common::{
    MAP_M, Ways, assert_golden, copy_dir, golden_text, project, project_full, project_village,
    project_water, project_with, quiet, setup, stages, tree,
};
use naves_core::buildings::network::{Extent, RoadChanges, RoadRule, StretchChange};
use naves_core::catalog::Family;
use naves_core::edits::{By, ElementId, WayAction, WayEdit, WayEdits};
use naves_core::features::{FeatureKind, SMALL_STREETS_ENABLED};
use naves_core::project::Project;
use naves_core::rail::RAIL_ENABLED;
use naves_export::build::build_with;
use naves_export::generate::{Stages, StreetPieces, generate_changed, generate_with};

#[test]
fn the_default_follows_the_constant() {
    assert_eq!(Stages::DEFAULT.rail, RAIL_ENABLED);
    // railways are built: the maintainer switched the stage on (spec 5.9, 2026-12-13)
    assert_eq!(format!("{RAIL_ENABLED}"), "true");
}

/// The families of the roads of way `way_id` in the features of a build.
fn families(out: &naves_export::generate::Generated, way_id: i64) -> Vec<Family> {
    out.features
        .iter()
        .filter(|f| f.way_id == way_id)
        .filter_map(|f| match f.kind {
            FeatureKind::Road { family, .. } => Some(family),
            _ => None,
        })
        .collect()
}

#[test]
fn small_streets_are_made_by_the_build_only_where_their_switch_is_on() {
    assert_eq!(Stages::DEFAULT.small_streets, SMALL_STREETS_ENABLED);
    let (_dir, env, proj) = setup();
    // way 41 is a residential street across the track and way 40 a tertiary road across it, way 10 a service road
    let p = project_full(
        &proj,
        Ways {
            rail: true,
            short: false,
            beside: false,
            road: true,
            crossing: true,
            bridges: false,
            grade: false,
            lake: false,
            tunnel: false,
            edge: None,
            deep: false,
            kinked: false,
            trackbed_crossed: false,
            hillside: None,
            station: None,
            tilt: None,
            corridor: false,
            water: false,
        },
    );
    let build = |small_streets: bool| {
        let stages = Stages {
            small_streets,
            ..stages(true)
        };
        generate_with(&proj, &p, &env.tools(), stages, &quiet).unwrap()
    };
    let (off, on) = (build(false), build(true));
    for street in [41, 10] {
        assert!(families(&off, street).iter().all(|&f| f == Family::City));
        assert_ne!(families(&on, street).len(), 0);
        assert!(families(&on, street).iter().all(|&f| f == Family::Asf3));
    }
    assert_eq!(families(&off, 40), families(&on, 40));
    assert!(off.stats.km_by_family.contains_key("city"));
    assert!(!on.stats.km_by_family.contains_key("city"));
    let length =
        |out: &naves_export::generate::Generated| -> f64 { out.stats.km_by_family.values().sum() };
    assert!((length(&off) - length(&on)).abs() < 0.05);
    // a street made small still has no barriers where it crosses the track
    let barriers = |out: &naves_export::generate::Generated| {
        out.objects
            .iter()
            .filter(|o| o.model.to_ascii_lowercase().contains("barrier"))
            .map(|o| (format!("{:.0}", o.x), format!("{:.0}", o.y)))
            .collect::<Vec<_>>()
    };
    assert_ne!(barriers(&off).len(), 0, "the tertiary road has barriers");
    assert_eq!(barriers(&off), barriers(&on));
    // and the junction pieces are told by their models: none of them is one of a wide street any more
    assert!(
        on.junctions
            .pieces
            .keys()
            .all(|name| !name.contains("city")),
        "{:?}",
        on.junctions
    );
}

/// A project of a railway with a tertiary road, a residential street and a service road over it.
fn streets_project(proj: &Path) -> Project {
    project_full(
        proj,
        Ways {
            rail: true,
            short: false,
            beside: false,
            road: true,
            crossing: true,
            bridges: false,
            grade: false,
            lake: false,
            tunnel: false,
            edge: None,
            deep: false,
            kinked: false,
            trackbed_crossed: false,
            hillside: None,
            station: None,
            tilt: None,
            corridor: false,
            water: false,
        },
    )
}

/// The stages of a build with the small streets, laid with the pieces the build takes by itself.
fn with_small_streets() -> Stages {
    Stages {
        small_streets: true,
        ..stages(true)
    }
}

/// The same with grey pieces inside villages and towns, variant A.
fn with_grey_streets() -> Stages {
    Stages {
        street_pieces: StreetPieces::Grey,
        ..with_small_streets()
    }
}

#[test]
fn the_small_streets_are_laid_with_the_brown_pieces_and_need_no_grey_ones() {
    assert_eq!(StreetPieces::default(), StreetPieces::Brown);
    assert_eq!(Stages::DEFAULT.street_pieces, StreetPieces::Brown);
    let (_dir, env, proj) = setup();
    let p = project_village(&proj);
    let build = || generate_with(&proj, &p, &env.tools(), with_small_streets(), &quiet).unwrap();
    let is_grey = |name: &str| name.starts_with("asf3sakhal_");
    let out = build();
    let names = piece_names(&out);
    assert!(names.iter().any(|n| n.starts_with("asf3_")), "{names:?}");
    assert!(!names.into_iter().any(is_grey));
    // the archive of the grey pieces is not unpacked for binarize, and the report tells the small streets and no colour
    build_with(&proj, &env.tools(), with_small_streets(), &quiet).unwrap();
    let log = std::fs::read_to_string(proj.join("build/logs/binarize.log")).unwrap();
    assert!(log.contains("sakhal models on P: no"), "{log}");
    let text = std::fs::read_to_string(proj.join("build/report.json")).unwrap();
    let report: serde_json::Value = serde_json::from_str(&text).unwrap();
    assert_eq!(
        report["roads"]["streets"],
        serde_json::json!({
            "changed": [
                { "road": "osm/way/701", "metres_by_rule": { "small_street": 200.3 } },
                { "road": "osm/way/702", "metres_by_rule": { "small_street": 200.4 } },
            ],
            "rules": { "small_street": { "roads": 2, "metres": 400.8 } },
        })
    );
    // without the archive the map is the same, and nobody misses the grey pieces
    std::fs::remove_file(env.server.join("sakhal/addons/structures_sakhal.pbo")).unwrap();
    let without = build();
    assert_eq!(out.objects, without.objects);
    assert!(!without.warnings.iter().any(|w| w.contains("grey")));
}

#[test]
fn the_map_a_plan_is_placed_on_has_the_roads_as_the_plan_leaves_them() {
    let (_dir, env, proj) = setup();
    let p = project_village(&proj);
    let stages = Stages {
        keep_surroundings: true,
        ..with_small_streets()
    };
    // whether the map as built has the far street: in the graph it was placed from, and in what a building keeps off
    let has_far = |out: &naves_export::generate::Generated| {
        let graph = out.road_graph.as_ref().unwrap();
        let line = out.surroundings.as_ref().unwrap().lines.iter();
        (
            graph.stretches.iter().any(|s| s.ways == [702]),
            line.filter(|l| l.id.starts_with("osm/way/702"))
                .any(|l| !l.built.is_empty()),
        )
    };
    let full = generate_with(&proj, &p, &env.tools(), stages, &quiet).unwrap();
    assert_eq!(has_far(&full), (true, true));
    let gone = StretchChange {
        extent: Some((RoadRule::StreetNet, Extent::Remove)),
        ..StretchChange::default()
    };
    let graph = full.road_graph.as_ref().unwrap();
    let changes = RoadChanges {
        stretches: (graph.stretches.iter())
            .filter(|s| s.ways == [702])
            .map(|s| (s.id.clone(), gone.clone()))
            .collect(),
        ..RoadChanges::default()
    };
    let planned = generate_changed(&proj, &p, &env.tools(), stages, &changes, &quiet).unwrap();
    assert_eq!(has_far(&planned), (false, false));
    assert!(planned.objects.len() < full.objects.len());
    // a plan that changes nothing leaves the map as it is
    let none = RoadChanges::default();
    let same = generate_changed(&proj, &p, &env.tools(), stages, &none, &quiet).unwrap();
    assert_eq!(same.objects, full.objects);
}

/// The names of the road pieces of a build.
fn piece_names(out: &naves_export::generate::Generated) -> Vec<&str> {
    out.objects
        .iter()
        .filter_map(|o| o.model.rsplit_once("\\parts\\"))
        .map(|(_, name)| name)
        .collect()
}

#[test]
fn a_build_lays_the_roads_of_a_village_with_the_grey_pieces_and_brings_their_archive() {
    let (_dir, env, proj) = setup();
    let p = project_village(&proj);
    let build = |street_pieces, threads| {
        let stages = Stages {
            street_pieces,
            threads: Some(threads),
            ..with_small_streets()
        };
        generate_with(&proj, &p, &env.tools(), stages, &quiet).unwrap()
    };
    let is_grey = |name: &str| name.starts_with("asf3sakhal_");
    let brown = build(StreetPieces::Brown, 2);
    assert!(!piece_names(&brown).into_iter().any(is_grey));
    let grey = build(StreetPieces::Grey, 1);
    // the village is grey from x = 358 to 662, and the road is brown on both sides of it, as is the far street
    let (mut inside, mut outside) = (0, 0);
    for o in &grey.objects {
        let name = o.model.rsplit('\\').next().unwrap();
        // the fixture counts y from north to south, and is turned a little against the map
        let through = (o.y - 500.0).abs() < 20.0;
        let far = o.y < 200.0 || through && !(345.0..675.0).contains(&o.x);
        let near = o.y > 520.0 || through && (371.0..649.0).contains(&o.x);
        if name.starts_with("asf3") && (far || near) {
            assert_eq!(is_grey(name), near, "{name} at {}, {}", o.x, o.y);
            inside += usize::from(near);
            outside += usize::from(far);
        }
    }
    assert!(inside > 20 && outside > 20, "{inside} and {outside}");
    let about_grey = grey.warnings.iter().filter(|w| w.contains("grey"));
    assert_eq!(about_grey.count(), 0, "{:?}", grey.warnings);
    // the same with more threads
    let again = build(StreetPieces::Grey, 8);
    assert_eq!(grey.objects, again.objects);
    assert_eq!(grey.changed_roads, again.changed_roads);
    // and the same without the fits kept from the brown build before
    let stages_fresh = Stages {
        cache: false,
        ..with_grey_streets()
    };
    let fresh = generate_with(&proj, &p, &env.tools(), stages_fresh, &quiet).unwrap();
    assert_eq!(grey.objects, fresh.objects);
    // the archive of the grey pieces is unpacked for binarize
    let out = build_with(&proj, &env.tools(), with_grey_streets(), &quiet).unwrap();
    let log = std::fs::read_to_string(proj.join("build/logs/binarize.log")).unwrap();
    assert!(log.contains("sakhal models on P: yes"), "{log}");
    assert!(out.mod_dir.is_dir());
    // and the report names every road that changed, once, with its rules (the map is 0.2 % longer than the fixture)
    let report = || -> serde_json::Value {
        let text = std::fs::read_to_string(proj.join("build/report.json")).unwrap();
        serde_json::from_str(&text).unwrap()
    };
    let streets = report()["roads"]["streets"].clone();
    assert_eq!(
        streets["changed"],
        serde_json::json!([
            {
                "road": "osm/way/700",
                "name": "Dorfstraße",
                "metres_by_rule": { "grey_road": 303.8 },
            },
            {
                "road": "osm/way/701",
                "metres_by_rule": { "grey_road": 200.3, "small_street": 200.3 },
            },
            { "road": "osm/way/702", "metres_by_rule": { "small_street": 200.4 } },
        ])
    );
    assert_eq!(
        streets["rules"],
        serde_json::json!({
            "grey_road": { "roads": 2, "metres": 504.1 },
            "small_street": { "roads": 2, "metres": 400.8 },
        })
    );
    // nothing of it without the small streets
    build_with(&proj, &env.tools(), stages(true), &quiet).unwrap();
    assert!(report()["roads"].get("streets").is_none());
}

#[test]
fn a_road_the_user_drew_is_told_by_its_own_name_or_by_none() {
    let (_dir, env, proj) = setup();
    let p = project_village(&proj);
    let drawn = |n: u64, nodes: [i64; 2], tags: &[(&str, &str)]| WayEdit {
        id: ElementId::User(n),
        action: WayAction::Add,
        tags: tags
            .iter()
            .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
            .collect(),
        nodes: nodes.map(ElementId::Osm).to_vec(),
        base: None,
        by: By::User,
    };
    let street = ("highway", "residential");
    let edits = WayEdits {
        next_id: 3,
        ways: vec![
            drawn(1, [500, 504], &[street, ("name", "Neue Gasse")]),
            drawn(2, [502, 505], &[street]),
        ],
        ..WayEdits::default()
    };
    edits.save(&proj).unwrap();
    let out = generate_with(&proj, &p, &env.tools(), with_grey_streets(), &quiet).unwrap();
    let changed = out.changed_roads.unwrap();
    let names: Vec<(&str, Option<&str>)> = changed
        .iter()
        .map(|road| (road.road.as_str(), road.name.as_deref()))
        .collect();
    for told in [
        ("osm/way/700", Some("Dorfstraße")),
        ("user/way/1", Some("Neue Gasse")),
        ("user/way/2", None),
    ] {
        assert!(names.contains(&told), "{told:?} in {names:?}");
    }
}

#[test]
fn without_a_village_the_small_streets_are_brown_and_nothing_is_said() {
    let (_dir, env, proj) = setup();
    let p = streets_project(&proj);
    let out = generate_with(&proj, &p, &env.tools(), with_grey_streets(), &quiet).unwrap();
    let names = piece_names(&out);
    assert!(names.iter().any(|n| n.starts_with("asf3_")), "{names:?}");
    assert!(names.iter().all(|n| !n.contains("sakhal")), "{names:?}");
    assert!(!out.warnings.iter().any(|w| w.contains("grey")));
}

#[test]
fn without_the_archive_of_the_grey_road_the_village_is_brown_and_the_build_says_so() {
    let (_dir, env, proj) = setup();
    let p = project_village(&proj);
    std::fs::remove_file(env.server.join("sakhal/addons/structures_sakhal.pbo")).unwrap();
    let told = |out: &naves_export::generate::Generated| {
        out.warnings
            .iter()
            .filter(|w| w.contains("grey") && w.contains("structures_sakhal.pbo"))
            .count()
    };
    let out = generate_with(&proj, &p, &env.tools(), with_grey_streets(), &quiet).unwrap();
    let names = piece_names(&out);
    assert!(names.iter().any(|n| n.starts_with("asf3_")));
    assert!(names.iter().all(|n| !n.contains("sakhal")), "{names:?}");
    assert_eq!(told(&out), 1, "{:?}", out.warnings);
    // a map without small streets needs none of it
    let out = generate_with(&proj, &p, &env.tools(), stages(true), &quiet).unwrap();
    assert_eq!(told(&out), 0, "{:?}", out.warnings);
}

#[test]
fn with_rail_off_the_build_is_unchanged() {
    let (_dir, env, proj) = setup();
    let p = project(&proj, true);
    let with_rail = generate_with(&proj, &p, &env.tools(), stages(false), &quiet).unwrap();
    // no rail-derived feature, not even the path of the abandoned line, reaches the build
    assert!(
        with_rail
            .features
            .iter()
            .all(|f| matches!(f.kind, FeatureKind::Road { .. }))
    );
    let (_dir2, env2, proj2) = setup();
    let p2 = project(&proj2, false);
    let without = generate_with(&proj2, &p2, &env2.tools(), stages(false), &quiet).unwrap();
    assert_eq!(with_rail.heightmap.h, without.heightmap.h);
    assert_eq!(with_rail.surfaces, without.surfaces);
    assert_eq!(with_rail.features, without.features);
    assert_eq!(with_rail.violations, without.violations);
    assert_eq!(with_rail.warnings, without.warnings);
    // and every file the build writes is the same, byte for byte
    build_with(&proj, &env.tools(), stages(false), &quiet).unwrap();
    // each project makes its own signing key on its first build, and the signature and the public key follow it: the
    // second project signs with the key of the first
    copy_dir(&proj.join("secrets"), &proj2.join("secrets"));
    build_with(&proj2, &env2.tools(), stages(false), &quiet).unwrap();
    // the whole of `build/`: after a build `Layout::install` has moved the packed mod and the missions out of `staging`.
    // `logs/` holds the tools' own logs; `report.json` lists the input inventory under "osm", which names a Railway kind
    // for the project that has the railway, so that key is left out of the comparison
    let built = |dir: &Path| {
        tree(&dir.join("build"))
            .into_iter()
            .filter(|(name, _)| !name.starts_with("logs/"))
            .map(|(name, bytes)| {
                if name == "report.json" {
                    let mut report: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
                    report.as_object_mut().unwrap().remove("osm");
                    (name, serde_json::to_vec(&report).unwrap())
                } else {
                    (name, bytes)
                }
            })
            .collect::<Vec<_>>()
    };
    let (a, b) = (built(&proj), built(&proj2));
    assert!(a.iter().any(|(n, _)| n == "report.json"));
    assert!(a.iter().any(|(n, _)| n.starts_with("missions/")));
    assert!(a.iter().any(|(n, _)| n.starts_with("@naves_")));
    let names = |t: &[(String, Vec<u8>)]| t.iter().map(|(n, _)| n.clone()).collect::<Vec<_>>();
    assert_eq!(names(&a), names(&b));
    for ((name, left), (_, right)) in a.iter().zip(&b) {
        assert!(left == right, "{name} differs");
    }
}

#[test]
fn the_rail_fixture_builds_the_golden() {
    let (_dir, env, proj) = setup();
    // the fixture carries every kind of water besides the railway and the road, so that a water stage has something of
    // each kind to read and a build with it off has to leave all of it as it is
    let p = project_water(&proj);
    let out = generate_with(&proj, &p, &env.tools(), Stages::NO_PLANTS, &quiet).unwrap();
    assert!(
        out.features
            .iter()
            .any(|f| matches!(f.kind, FeatureKind::Rail { .. }))
    );
    assert_golden("rail_on_golden.txt", &golden_text(&out));
}

#[test]
fn with_rail_on_the_rail_features_reach_the_build() {
    let (_dir, env, proj) = setup();
    let p = project(&proj, true);
    let on = generate_with(&proj, &p, &env.tools(), stages(true), &quiet).unwrap();
    let rails = on
        .features
        .iter()
        .filter(|f| matches!(f.kind, FeatureKind::Rail { .. }))
        .count();
    assert_eq!(rails, 3);
    let trackbeds = on
        .features
        .iter()
        .filter(|f| matches!(f.kind, FeatureKind::Path { trackbed: true, .. }))
        .count();
    assert_eq!(trackbeds, 1);
    // the road is still there
    assert!(
        on.features
            .iter()
            .any(|f| matches!(f.kind, FeatureKind::Road { .. }))
    );
}

#[test]
fn with_rail_on_the_track_pieces_are_objects_with_stable_ids() {
    let (_dir, env, proj) = setup();
    let p = project(&proj, true);
    let on = generate_with(&proj, &p, &env.tools(), stages(true), &quiet).unwrap();
    let rail_objects: Vec<_> = on
        .objects
        .iter()
        .filter(|o| o.id.as_ref().is_some_and(|id| id.preset == "rail"))
        .collect();
    assert_ne!(rail_objects.len(), 0);
    // `rail/<stretch>/<slot>`: the stretch of way 20 (standard gauge) and of way 22 (narrow gauge), nothing for the
    // abandoned line of way 21 (a trackbed only)
    let ids: Vec<String> = rail_objects
        .iter()
        .map(|o| o.id.as_ref().unwrap().to_string())
        .collect();
    assert!(ids.iter().any(|id| id.starts_with("rail/20:")), "{ids:?}");
    assert!(ids.iter().any(|id| id.starts_with("rail/22:")), "{ids:?}");
    assert!(!ids.iter().any(|id| id.starts_with("rail/21:")), "{ids:?}");
    let first_standard = rail_objects
        .iter()
        .find(|o| o.id.as_ref().unwrap().to_string().starts_with("rail/20:"))
        .unwrap();
    assert!(
        first_standard.model.contains("rail_tracke_"),
        "{}",
        first_standard.model
    );
    let first_narrow = rail_objects
        .iter()
        .find(|o| o.id.as_ref().unwrap().to_string().starts_with("rail/22:"))
        .unwrap();
    assert!(
        first_narrow.model.contains("rail_tracksmall_"),
        "{}",
        first_narrow.model
    );
    // the same build twice gives the same objects
    let again = generate_with(&proj, &p, &env.tools(), stages(true), &quiet).unwrap();
    let ids_again: Vec<String> = again
        .objects
        .iter()
        .filter(|o| o.id.as_ref().is_some_and(|id| id.preset == "rail"))
        .map(|o| o.id.as_ref().unwrap().to_string())
        .collect();
    assert_eq!(ids, ids_again);
    // a straight line is never left out (its end may miss by what the straights' sums cannot reach: a reported miss)
    assert!(
        on.violations
            .iter()
            .all(|v| v.rule.id() != "rail_gap" || !v.message.contains("left out"))
    );
    // and with the stage off none of this exists
    let off = generate_with(&proj, &p, &env.tools(), stages(false), &quiet).unwrap();
    assert!(
        off.objects
            .iter()
            .all(|o| o.id.as_ref().is_none_or(|id| id.preset != "rail"))
    );
}

#[test]
fn with_rail_on_the_track_stands_on_the_rail_profile() {
    let (_dir, env, proj) = setup();
    let p = project(&proj, true);
    let on = generate_with(&proj, &p, &env.tools(), stages(true), &quiet).unwrap();
    // the pieces of way 20 across the hollow, in the order of their slots, with the height they stand at
    let mut track: Vec<(u32, f64, f64, f64)> = on
        .objects
        .iter()
        .zip(&on.heights)
        .filter_map(|(o, h)| {
            let id = o.id.as_ref()?;
            id.feature
                .starts_with("20:")
                .then_some((id.slot, o.x, o.y, f64::from(*h)))
        })
        .collect();
    track.sort_by_key(|t| t.0);
    assert!(track.len() > 10, "{} pieces", track.len());
    let grades: Vec<f64> = track
        .windows(2)
        .map(|w| (w[1].3 - w[0].3) / (w[1].1 - w[0].1).hypot(w[1].2 - w[0].2))
        .collect();
    let steepest = grades.iter().fold(0.0_f64, |m, g| m.max(g.abs()));
    assert!(steepest <= 0.04 + 1e-3, "steepest grade {steepest}");
    // the grade changes gently from piece to piece (the hollow's edges are a 3 % break in the ground)
    let change = grades
        .windows(2)
        .fold(0.0_f64, |m, w| m.max((w[1] - w[0]).abs()));
    assert!(change <= 0.005 + 2e-3, "biggest change of grade {change}");
    // so the track does not follow the ground into the hollow (the terrain is shaped to the track, the base is not)
    let off = track
        .iter()
        .map(|t| (t.3 - f64::from(on.base.sample(t.1, t.2).height)).abs())
        .fold(0.0_f64, f64::max);
    assert!(off > 0.3, "the track follows the ground: {off} m");
    // the same build twice stands at the same heights
    let again = generate_with(&proj, &p, &env.tools(), stages(true), &quiet).unwrap();
    assert_eq!(on.heights, again.heights);
}

#[test]
fn with_rail_on_the_grid_solve_the_track_keeps_the_rail_grade() {
    let (_dir, env, proj) = setup();
    let mut p = project(&proj, true);
    p.roads.height_solve = naves_core::project::HeightSolve::Grid;
    let on = generate_with(&proj, &p, &env.tools(), stages(true), &quiet).unwrap();
    let mut track: Vec<(u32, f64, f64, f64)> = on
        .objects
        .iter()
        .zip(&on.heights)
        .filter_map(|(o, h)| {
            let id = o.id.as_ref()?;
            id.feature
                .starts_with("20:")
                .then_some((id.slot, o.x, o.y, f64::from(*h)))
        })
        .collect();
    track.sort_by_key(|t| t.0);
    assert!(track.len() > 10, "{} pieces", track.len());
    let steepest = track
        .windows(2)
        .map(|w| ((w[1].3 - w[0].3) / (w[1].1 - w[0].1).hypot(w[1].2 - w[0].2)).abs())
        .fold(0.0_f64, f64::max);
    assert!(steepest <= 0.04 + 5e-3, "steepest grade {steepest}");
    // the road of the project is still there and the build says nothing about rail limits it could not keep
    assert!(
        on.violations.iter().all(|v| v.rule.id() != "rail_grade"),
        "{:?}",
        on.violations
    );
}

#[test]
fn a_rail_that_does_not_close_keeps_its_track_and_is_reported() {
    let (_dir, env, proj) = setup();
    let p = project_with(&proj, false, true);
    let on = generate_with(&proj, &p, &env.tools(), stages(true), &quiet).unwrap();
    let gaps: Vec<_> = on
        .violations
        .iter()
        .filter(|v| v.rule.id() == "rail_gap")
        .collect();
    assert_eq!(gaps.len(), 1, "{gaps:?}");
    assert!(gaps[0].message.contains("23:"), "{}", gaps[0].message);
    assert!(on.objects.iter().any(|o| {
        o.id.as_ref()
            .is_some_and(|id| id.to_string().starts_with("rail/23:"))
    }));
}

/// The piece of the track with the most fill or cut under it, among those of a stretch that starts with `prefix`: the
/// place, the height of the track and the ground there.
fn deepest(on: &naves_export::generate::Generated, prefix: &str) -> (f64, f64, f64, f64) {
    let mut best = (0.0_f64, 0.0_f64, 0.0_f64, 0.0_f64);
    for (o, h) in on.objects.iter().zip(&on.heights) {
        if !o
            .id
            .as_ref()
            .is_some_and(|id| id.feature.starts_with(prefix))
        {
            continue;
        }
        let ground = f64::from(on.base.sample(o.x, o.y).height);
        // the track stands below the height of its bed by the sink of its set (R38)
        let sink = if prefix.starts_with("22:") {
            naves_core::rail::RAIL_SINK_SMALL_M
        } else {
            naves_core::rail::RAIL_SINK_M
        };
        let level = f64::from(*h) + sink;
        if (level - ground).abs() > (best.2 - best.3).abs() {
            best = (o.x, o.y, level, ground);
        }
    }
    best
}

fn at(on: &naves_export::generate::Generated, x: f64, y: f64) -> f64 {
    f64::from(on.heightmap.sample(x, y).height)
}

#[test]
fn with_rail_on_the_bed_is_level_across_and_double_track_is_wider() {
    let (_dir, env, proj) = setup();
    let p = project(&proj, true);
    let on = generate_with(&proj, &p, &env.tools(), stages(true), &quiet).unwrap();
    // the double track (way 20) is held level to 5.25 m and its ring; the single narrow gauge line (way 22) is not
    let (x, y, track, ground) = deepest(&on, "20:");
    assert!((track - ground).abs() > 0.5, "{track} over {ground}");
    for dy in [0.0, 3.0, -3.0, 6.0, -6.0] {
        let h = at(&on, x, y + dy);
        assert!(
            (h - track).abs() < 0.1,
            "double track, {dy} m across: {h} not {track}"
        );
    }
    assert!(
        (at(&on, x, y + 11.0) - ground).abs() < 0.1,
        "the slope has ended"
    );
    let (x, y, track, ground) = deepest(&on, "22:");
    assert!((track - ground).abs() > 0.5, "{track} over {ground}");
    for dy in [0.0, 3.0, -3.0] {
        assert!((at(&on, x, y + dy) - track).abs() < 0.1);
    }
    assert!(
        at(&on, x, y + 6.0) < track - 0.3,
        "single track: the bed is narrower, the slope starts at 6 m"
    );
}

#[test]
fn with_rail_on_a_trackbed_gets_the_profile_and_the_bed() {
    let (_dir, env, proj) = setup();
    let p = project(&proj, true);
    let off = generate_with(&proj, &p, &env.tools(), stages(false), &quiet).unwrap();
    let on = generate_with(&proj, &p, &env.tools(), stages(true), &quiet).unwrap();
    // the abandoned line (way 21) has no pieces, but it is shaped: along it the ground differs from the build without
    // the stage, and the bed is level across
    let y = 300.0;
    let shaped = (400..=600)
        .step_by(10)
        .map(|x| (at(&on, f64::from(x), y) - at(&off, f64::from(x), y)).abs())
        .fold(0.0_f64, f64::max);
    assert!(shaped > 0.3, "the trackbed is not shaped: {shaped}");
    let x = (400..=600)
        .step_by(10)
        .max_by(|a, b| {
            let d = |x: &i32| (at(&on, f64::from(*x), y) - at(&off, f64::from(*x), y)).abs();
            d(a).total_cmp(&d(b))
        })
        .map(f64::from)
        .unwrap();
    for dy in [-4.0, -2.0, 2.0, 4.0] {
        assert!((at(&on, x, y + dy) - at(&on, x, y)).abs() < 0.1, "{dy}");
    }
    assert!(on.objects.iter().all(|o| {
        o.id.as_ref()
            .is_none_or(|id| !id.feature.starts_with("21:"))
    }));
}

#[test]
fn the_grid_solve_gives_the_double_track_its_wider_bed() {
    let (_dir, env, proj) = setup();
    let mut p = project(&proj, true);
    p.roads.height_solve = naves_core::project::HeightSolve::Grid;
    let on = generate_with(&proj, &p, &env.tools(), stages(true), &quiet).unwrap();
    let (x, y, track, ground) = deepest(&on, "20:");
    assert!((track - ground).abs() > 0.5, "{track} over {ground}");
    for dy in [0.0, 4.0, -4.0] {
        assert!((at(&on, x, y + dy) - track).abs() < 0.2, "{dy}");
    }
    // beyond the bed the bank leaves it and meets the ground again
    assert!(at(&on, x, y + 11.0) - f64::from(on.base.sample(x, y + 11.0).height) < 0.01);
}

#[test]
fn a_track_beside_a_road_is_not_on_it() {
    // R65: the road (way 30) runs 4 m from the line of way 20 the length of the map; where the line's held ends keep the track
    // that close, its centre runs outside the road's surface (half width 3.5 m): the rails touch the edge but stand beside the
    // road, and every piece is made
    let (_dir, env, proj) = setup();
    let p = project_full(&proj, rails_and(|w| w.beside = true));
    let on = generate_with(&proj, &p, &env.tools(), stages(true), &quiet).unwrap();
    assert!(
        on.violations
            .iter()
            .all(|v| v.rule.id() != "rail_piece_on_road"),
        "{:?}",
        on.violations
    );
    let ends: Vec<_> = stretch_objects(&on, "20:")
        .into_iter()
        .filter(|q| q.2 < 160.0 || q.2 > 840.0)
        .collect();
    assert!(
        !ends.is_empty(),
        "the beside fixture has pieces off the road"
    );
}

#[test]
fn the_ground_between_a_rail_and_a_road_beside_it_is_one_slope_within_the_limits() {
    // R52, maintainer finding 2: a single track 6 m from the edge of a road 2 m higher (the rail cuts into the hillside) and one 2 m
    // lower (the rail stands on a fill): after the build the ground between the bed's edge and the road's edge lies between the two
    // and is nowhere steeper than the rail's cut (1:1.5) or fill (1:2) slope, in both solves
    for rise in [2.0, -2.0] {
        for grid in [false, true] {
            check_ground_between(rise, grid);
        }
    }
}

#[test]
fn a_platform_between_its_track_and_a_loop_too_close_to_it_is_told_and_not_placed() {
    // R54: the loop shares the nodes of its switches with the platform's track, yet it is another track: 4.5 m from the track, on
    // a loop too short to be moved far, the platform between them stands on it; the platform on the other side is made
    let on = station_build(4.5, false);
    let told = platform_findings(&on);
    assert_eq!(told.len(), 1, "{told:?}");
    assert_eq!(platform_starts(&on), 2, "one platform of two ends");
}

#[test]
fn a_platform_that_is_not_placed_explains_the_runs_around_it() {
    // R54 and plan Task 16: a loop 4.5 m from the platform's track is too close for its room and cannot be moved far (the
    // loop is short): the platform is not placed. Its own finding says the roads beside it could not be moved far enough
    // (roads move since the corridor step), and the clearance runs of the tracks around it are the platform's: a
    // `corridor_exception` with `Cause::Platform`, held by the stretch the platform lies beside
    let (_dir, env, proj) = setup();
    let p = project_full(
        &proj,
        rails_and(|w| {
            w.station = Some((4.5, false));
            w.corridor = true;
        }),
    );
    let on = generate_with(&proj, &p, &env.tools(), stages(true), &quiet).unwrap();
    let told = platform_findings(&on);
    assert_eq!(told.len(), 1, "{told:?}");
    assert!(
        told[0].contains("the roads beside it could not be moved far enough"),
        "{told:?}"
    );
    assert!(!told[0].contains("never moves"), "{told:?}");
    let report = on.corridor.as_ref().expect("a corridor report");
    let own = report
        .unplaced_platforms
        .iter()
        .next()
        .unwrap_or_else(|| panic!("no platform is not placed: {report:?}"))
        .clone();
    assert!(
        own.starts_with("27:"),
        "the platform's track is way 27: {own}"
    );
    let explained: Vec<&str> = on
        .violations
        .iter()
        .filter(|v| v.rule == naves_core::validate::Rule::CorridorException)
        .map(|v| v.message.as_str())
        .collect();
    assert!(!explained.is_empty(), "{:?}", on.violations);
    for message in &explained {
        assert!(message.contains("platform of "), "{message}");
        assert!(message.contains(&own), "{message}");
        assert!(
            message.contains("could not be moved far enough"),
            "{message}"
        );
    }
}

#[test]
fn the_track_after_a_platform_on_the_same_line_does_not_count_against_it() {
    // the loop far enough (12 m): both platforms of the station are made, the main track goes on through both switches
    let on = station_build(12.0, true);
    assert!(
        platform_findings(&on).is_empty(),
        "{:?}",
        platform_findings(&on)
    );
    assert_eq!(platform_starts(&on), 4);
}

#[test]
fn a_loop_too_close_to_a_platform_is_moved_away_from_it() {
    // R54: the platform between the track and a loop 7.5 m from it lacks 0.2 m; the loop is moved away from the platform before
    // the track is fitted (as from a road), and both platforms are made. (At 7 m the move sharpens the kink of the loop's broken
    // join at its turnout by 1.01 degrees, so it is dropped: a move must not make a broken join worse.)
    let on = station_build(7.5, true);
    assert!(
        platform_findings(&on).is_empty(),
        "{:?}",
        platform_findings(&on)
    );
    assert_eq!(platform_starts(&on), 4);
}

#[test]
fn the_joints_of_a_graded_curve_meet_at_the_rail_top() {
    check_curve_joints(false);
}

#[test]
fn the_joints_of_a_graded_curve_meet_at_the_rail_top_in_the_grid_solve_with_a_crossing() {
    check_curve_joints(true);
}

/// R37: the loop of a station on ground that rises 2 % to the east leaves the track and comes back to it with curves, turned and
/// upright; at every joint of two pieces the rail tops of both, from the end poses of the catalog, meet within a centimetre. In the
/// grid solve a road crosses the track and the loop on the curves.
fn check_curve_joints(grid: bool) {
    let (_dir, env, proj) = setup();
    let mut project = project_full(
        &proj,
        rails_and(|w| {
            w.rail = false;
            w.road = false;
            w.crossing = true;
            w.station = Some((12.0, true));
            w.tilt = Some((0.02, grid));
        }),
    );
    if grid {
        project.roads.height_solve = naves_core::project::HeightSolve::Grid;
    }
    let on = generate_with(&proj, &project, &env.tools(), stages(true), &quiet).unwrap();
    let (ends, curves, turned) = rail_ends(&on, "");
    let mut joints = 0;
    for ((a, pa), (b, pb)) in rail_joints(&ends) {
        joints += 1;
        assert!(
            (pa.2 - pb.2).abs() < 0.01,
            "grid {grid}: the joint of {a} and {b} at ({:.1}, {:.1}): rail tops {:.3} and {:.3}",
            pa.0,
            pa.1,
            pa.2,
            pb.2
        );
    }
    let pitched = on
        .objects
        .iter()
        .zip(&on.pitches)
        .filter(|(o, p)| o.id.as_ref().is_some_and(|id| id.preset == "rail") && p.abs() > 0.004)
        .count();
    assert!(pitched >= 20, "{pitched} pitched pieces");
    assert!(turned >= 4, "{turned} turned pieces");
    if grid {
        // the road crosses the track and the loop 6 m apart: each crossing gets its block, the humps of the two do not add up
        let steps: Vec<&String> = on
            .violations
            .iter()
            .filter(|v| v.rule.id() == "rail_level_crossing_step")
            .map(|v| &v.message)
            .collect();
        assert!(steps.is_empty(), "{steps:?}");
        let blocks = on
            .objects
            .iter()
            .filter(|o| {
                o.model == naves_core::rail::CROSSING_BLOCK_10
                    || o.model == naves_core::rail::CROSSING_BLOCK_25
            })
            .count();
        assert_eq!(blocks, 2);
    }
    assert!(curves >= 4, "{curves} curves");
    assert!(joints >= 30, "{joints} joints");
}

/// An end of a rail piece ([`rail_ends`]): the piece and the place and height of the rail top there.
type RailEnd = (String, (f64, f64, f64));

/// The ends of the rail pieces of the stretches whose ids start with `prefix` (all with ""), from the end poses of the catalog:
/// the piece (`<stretch>/<slot>`) and the place and height of the rail top there (a bridge's deck, where the rails lie on it);
/// and how many of the pieces are curves and how many lie turned.
fn rail_ends(on: &naves_export::generate::Generated, prefix: &str) -> (Vec<RailEnd>, usize, usize) {
    let catalog = naves_core::catalog::testing::synthetic_catalog();
    let mut ends: Vec<RailEnd> = Vec::new();
    let (mut curves, mut turned) = (0, 0);
    for ((o, h), pitch) in on.objects.iter().zip(&on.heights).zip(&on.pitches) {
        let Some(id) = o.id.as_ref() else { continue };
        if id.preset != "rail"
            || id.slot >= naves_core::rail::POINT_SLOT_BASE
            || !id.feature.starts_with(prefix)
        {
            continue;
        }
        let model = o.model.to_lowercase().replace('/', "\\");
        let Some(piece) = catalog
            .rail(naves_core::catalog::Family::Rail)
            .iter()
            .find(|p| p.model.to_lowercase() == model)
        else {
            continue;
        };
        if piece.part == naves_core::catalog::RailPart::Arc {
            curves += 1;
        }
        let top = naves_core::rail::bridge_deck_y(piece).unwrap_or(naves_core::rail::RAIL_TOP_Y);
        let (sin, cos) = o.yaw.sin_cos();
        for port in &piece.ports {
            ends.push((
                format!("{}/{}", id.feature, id.slot),
                (
                    o.x + port.x * cos + port.y * sin,
                    o.y - port.x * sin + port.y * cos,
                    f64::from(*h) + top + port.y * pitch.sin(),
                ),
            ));
        }
        if (piece.ports.first().map_or(0.0, |p| p.heading) - o.yaw).cos() < 0.0 {
            turned += 1;
        }
    }
    (ends, curves, turned)
}

/// The joints of `ends` ([`rail_ends`]): the pairs of ends of two pieces within 5 cm of each other.
fn rail_joints(ends: &[RailEnd]) -> Vec<(&RailEnd, &RailEnd)> {
    let mut out = Vec::new();
    for (i, a) in ends.iter().enumerate() {
        for b in ends.iter().skip(i + 1) {
            if a.0 != b.0 && (a.1.0 - b.1.0).hypot(a.1.1 - b.1.1) <= 0.05 {
                out.push((a, b));
            }
        }
    }
    out
}

fn station_build(spacing: f64, long: bool) -> naves_export::generate::Generated {
    let (_dir, env, proj) = setup();
    let project = project_full(
        &proj,
        rails_and(|w| {
            // a road away from the station: a project without roads makes no railway points
            w.rail = false;
            w.road = false;
            w.crossing = true;
            w.station = Some((spacing, long));
        }),
    );
    generate_with(&proj, &project, &env.tools(), stages(true), &quiet).unwrap()
}

fn platform_findings(on: &naves_export::generate::Generated) -> Vec<String> {
    on.violations
        .iter()
        .filter(|v| v.message.starts_with("platform at"))
        .map(|v| v.message.clone())
        .collect()
}

fn platform_starts(on: &naves_export::generate::Generated) -> usize {
    on.objects
        .iter()
        .filter(|o| o.model == naves_core::rail::PLATFORM_START_MODEL)
        .count()
}

#[test]
fn a_signal_on_a_line_moved_away_from_a_road_is_made() {
    // the line beside the road on the hillside is moved away from it (no longer through its nodes): its signal is found on the line
    // of OpenStreetMap and made on the moved line
    let (_dir, env, proj) = setup();
    let project = project_full(
        &proj,
        rails_and(|w| {
            w.rail = false;
            w.road = false;
            w.hillside = Some(2.0);
        }),
    );
    let on = generate_with(&proj, &project, &env.tools(), stages(true), &quiet).unwrap();
    let signals = on
        .objects
        .iter()
        .filter(|o| o.model == naves_core::rail::SIGNAL_MODEL)
        .count();
    assert_eq!(signals, 1);
}

fn check_ground_between(rise: f64, grid: bool) {
    let (_dir, env, proj) = setup();
    let mut project = project_full(
        &proj,
        rails_and(|w| {
            w.rail = false;
            w.road = false;
            w.hillside = Some(rise);
        }),
    );
    if grid {
        project.roads.height_solve = naves_core::project::HeightSolve::Grid;
    }
    let on = generate_with(&proj, &project, &env.tools(), stages(true), &quiet).unwrap();
    let road: Vec<(f64, f64)> = on
        .objects
        .iter()
        .filter(|o| {
            o.id.as_ref()
                .is_some_and(|id| id.feature.starts_with("36:"))
        })
        .map(|o| (o.x, o.y))
        .collect();
    assert!(road.len() > 4, "{:?}", on.objects.len());
    let mut checked = 0;
    for piece in stretch_objects(&on, "26:") {
        // the middle of the line: the ends are held where they are and may stay short (and are told)
        if (piece.2 - 500.0).abs() > 120.0 {
            continue;
        }
        let profile = piece.4 + naves_core::rail::RAIL_SINK_M;
        // the road's centre line through its two pieces nearest to the piece, and the way across to it
        let mut by_distance = road.clone();
        by_distance.sort_by(|a, b| {
            (a.0 - piece.2)
                .hypot(a.1 - piece.3)
                .total_cmp(&(b.0 - piece.2).hypot(b.1 - piece.3))
        });
        let [first, second, ..] = by_distance[..] else {
            unreachable!("more than four road pieces")
        };
        let t = ((piece.2 - first.0) * (second.0 - first.0)
            + (piece.3 - first.1) * (second.1 - first.1))
            / ((second.0 - first.0).powi(2) + (second.1 - first.1).powi(2));
        let foot = (
            first.0 + t * (second.0 - first.0),
            first.1 + t * (second.1 - first.1),
        );
        let dy = foot.1 - piece.3;
        let across = dy.signum();
        let road_edge =
            (foot.0 - piece.2).hypot(dy) - naves_core::catalog::Family::Asf3.width_m() / 2.0;
        let surface = f64::from(on.heightmap.sample(foot.0, foot.1).height);
        let (low, high) = (profile.min(surface), profile.max(surface));
        let limit = if surface > profile {
            naves_core::rail::RAIL_CUT_SLOPE
        } else {
            naves_core::rail::RAIL_FILL_SLOPE
        };
        let bed_edge = naves_core::rail::RAIL_BED_SINGLE_M / 2.0;
        assert!(
            road_edge > bed_edge + 1.0,
            "rise {rise} grid {grid}: the road's edge {road_edge} m from the track"
        );
        let height = |d: f64| f64::from(on.heightmap.sample(piece.2, piece.3 + across * d).height);
        let mut d = bed_edge;
        while d < road_edge {
            let (h, next) = (height(d), height((d + 0.5).min(road_edge)));
            assert!(
                h >= low - 0.1 && h <= high + 0.1,
                "rise {rise} grid {grid} at {piece:?}: {h} at {d} m outside {low}..{high}"
            );
            assert!(
                (next - h).abs() / 0.5 <= limit + 0.05,
                "rise {rise} grid {grid} at {piece:?}: {:.3} at {d} m, steeper than {limit} (road edge {road_edge} m)",
                (next - h).abs() / 0.5
            );
            d += 0.5;
        }
        checked += 1;
    }
    assert!(checked >= 3, "rise {rise} grid {grid}: {checked}");
}

#[test]
fn a_project_with_rails_and_no_road_shapes_the_terrain_to_them() {
    let (_dir, env, proj) = setup();
    let p = project_full(
        &proj,
        Ways {
            rail: true,
            short: false,
            beside: false,
            road: false,
            crossing: false,
            bridges: false,
            grade: false,
            lake: false,
            tunnel: false,
            edge: None,
            deep: false,
            kinked: false,
            trackbed_crossed: false,
            hillside: None,
            station: None,
            tilt: None,
            corridor: false,
            water: false,
        },
    );
    let off = generate_with(&proj, &p, &env.tools(), stages(false), &quiet).unwrap();
    let on = generate_with(&proj, &p, &env.tools(), stages(true), &quiet).unwrap();
    let (x, y, track, ground) = deepest(&on, "20:");
    assert!((track - ground).abs() > 0.5, "{track} over {ground}");
    assert!((at(&on, x, y) - track).abs() < 0.1);
    assert!((at(&off, x, y) - ground).abs() < 0.1);
}

/// The objects of the crossings of way 20: `(model, slot, x, y, height)`, in the order of their slots.
fn crossing_objects(on: &naves_export::generate::Generated) -> Vec<(String, u32, f64, f64, f64)> {
    let mut found: Vec<_> = on
        .objects
        .iter()
        .zip(&on.heights)
        .filter_map(|(o, h)| {
            let id = o.id.as_ref()?;
            (id.preset == "rail" && id.feature.starts_with("20:") && id.slot >= 1_000_000)
                .then(|| (o.model.clone(), id.slot, o.x, o.y, f64::from(*h)))
        })
        .collect();
    found.sort_by_key(|f| f.1);
    found
}

#[test]
fn a_level_crossing_gets_a_block_and_barriers_by_the_class_of_the_road() {
    let (_dir, env, proj) = setup();
    let p = project_full(
        &proj,
        Ways {
            rail: true,
            short: false,
            beside: false,
            road: false,
            crossing: true,
            bridges: false,
            grade: false,
            lake: false,
            tunnel: false,
            edge: None,
            deep: false,
            kinked: false,
            trackbed_crossed: false,
            hillside: None,
            station: None,
            tilt: None,
            corridor: false,
            water: false,
        },
    );
    let on = generate_with(&proj, &p, &env.tools(), stages(true), &quiet).unwrap();
    let found = crossing_objects(&on);
    // the tertiary road at x = 300: a block of the narrow kind (7 m) and two barriers; the street at x = 800: a block
    // for the wider road (10 m) and no barriers
    let models: Vec<&str> = found.iter().map(|f| f.0.as_str()).collect();
    assert_eq!(
        models,
        [
            naves_core::rail::CROSSING_BLOCK_10,
            naves_core::rail::CROSSING_BARRIER,
            naves_core::rail::CROSSING_BARRIER,
            naves_core::rail::CROSSING_BLOCK_25
        ],
        "{found:?}"
    );
    // the slots are their own namespace, the crossings counted along the stretch
    assert_eq!(
        found.iter().map(|f| f.1).collect::<Vec<_>>(),
        [1_000_000, 1_000_001, 1_000_002, 1_000_008]
    );
    // the block lies on the track at the crossing, the barriers on each side of it along the road
    let block = &found[0];
    // (the map's axes are turned against the parallels by the convergence of the grid, 1.5 degrees here)
    assert!(
        (block.2 - 300.0).abs() < 12.0 && (block.3 - 800.0).abs() < 12.0,
        "{block:?}"
    );
    let (a, b) = (&found[1], &found[2]);
    assert!((a.2 - block.2).abs() < 8.0 && (b.2 - block.2).abs() < 8.0);
    assert!(
        (a.3 - block.3) * (b.3 - block.3) < 0.0,
        "one barrier on each side: {a:?} {b:?}"
    );
    // the block stands like the track (R44): the road's surface is held at its top, 0.558 m above the rail's profile, and the
    // barriers stand at the block's height
    let surface = block.4 + naves_core::rail::CROSSING_BLOCK_TOP_Y;
    assert!(
        found[1..3].iter().all(|f| (f.4 - block.4).abs() < 1e-3),
        "{found:?}"
    );
    let road = on
        .objects
        .iter()
        .zip(&on.heights)
        .filter(|(o, _)| {
            o.id.as_ref()
                .is_some_and(|id| id.feature.starts_with("40:"))
                && (o.x - block.2).abs() < 13.0
                && (o.y - block.3).abs() < 13.0
        })
        .map(|(_, h)| f64::from(*h))
        .collect::<Vec<_>>();
    assert_ne!(road.len(), 0);
    assert!(
        road.iter().all(|h| (h - surface).abs() < 0.2),
        "road {road:?} against the rail {surface}"
    );
    // the same build twice gives the same objects
    let again = generate_with(&proj, &p, &env.tools(), stages(true), &quiet).unwrap();
    assert_eq!(found, crossing_objects(&again));
    // and with the stage off none of this exists
    let off = generate_with(&proj, &p, &env.tools(), stages(false), &quiet).unwrap();
    assert_eq!(crossing_objects(&off).len(), 0);
    assert!(
        off.objects
            .iter()
            .all(|o| !o.model.to_lowercase().contains("\\rail\\"))
    );
}

/// The ways of the crossing project: the double track of way 20 and the roads across it.
fn crossing_ways() -> Ways {
    rails_and(|w| {
        w.road = false;
        w.crossing = true;
    })
}

#[test]
fn a_crossing_block_is_drivable_the_road_is_tied_to_its_top_and_the_rails_are_below_it() {
    let (_dir, env, proj) = setup();
    let p = project_full(&proj, crossing_ways());
    let on = generate_with(&proj, &p, &env.tools(), stages(true), &quiet).unwrap();
    check_crossing(&on);
    // the same with the grid solve
    let mut p = p;
    p.roads.height_solve = naves_core::project::HeightSolve::Grid;
    let on = generate_with(&proj, &p, &env.tools(), stages(true), &quiet).unwrap();
    check_crossing(&on);
}

fn check_crossing(on: &naves_export::generate::Generated) {
    let found = crossing_objects(on);
    let block = found
        .iter()
        .find(|f| f.0 == naves_core::rail::CROSSING_BLOCK_10)
        .unwrap();
    let top = block.4 + naves_core::rail::CROSSING_BLOCK_TOP_Y;
    // the ground at the crossing (the road's surface) is the block's top to 2 cm; the rail heads (0.945 m above the origin) are
    // below it
    let ground = f64::from(on.heightmap.sample(block.2, block.3).height);
    assert!(
        (top - ground).abs() < 0.02,
        "block top {top} against the road {ground}"
    );
    assert!(block.4 + 0.945 < top);
    // the barriers stand with the block
    let barrier = found
        .iter()
        .find(|f| f.0 == naves_core::rail::CROSSING_BARRIER)
        .unwrap();
    assert!((barrier.4 - block.4).abs() < 1e-3);
}

#[test]
fn a_level_crossing_bends_no_track_piece_and_the_road_rises_to_the_block() {
    check_crossing_track(false);
}

#[test]
fn a_level_crossing_bends_no_track_piece_and_the_road_rises_to_the_block_in_the_grid_solve() {
    check_crossing_track(true);
}

/// R50: a rigid piece cannot dip under a crossing block. Every piece of the double track within 60 m of the block of the tertiary
/// road keeps the rail grade, the road's surface meets the block's top, and the bed, raised under the block, is back at the rail's
/// profile a few metres beyond the raised part and its ramp.
fn check_crossing_track(grid: bool) {
    let (_dir, env, proj) = setup();
    let mut p = project_full(&proj, crossing_ways());
    if grid {
        p.roads.height_solve = naves_core::project::HeightSolve::Grid;
    }
    let on = generate_with(&proj, &p, &env.tools(), stages(true), &quiet).unwrap();
    let block = on
        .objects
        .iter()
        .zip(&on.heights)
        .find(|(o, _)| o.model == naves_core::rail::CROSSING_BLOCK_10)
        .map(|(o, h)| (o.x, o.y, o.yaw, f64::from(*h)))
        .unwrap();
    let pieces = stretch_objects(&on, "20:");
    let near: Vec<_> = pieces
        .iter()
        .filter(|q| (q.2 - block.0).hypot(q.3 - block.1) < 60.0)
        .collect();
    assert!(near.len() >= 3, "{pieces:?}");
    // the nearest joint between two pieces lies this far from the crossing
    let joint = pieces
        .windows(2)
        .filter_map(|w| match w {
            [a, b] => {
                Some((f64::midpoint(a.2, b.2) - block.0).hypot(f64::midpoint(a.3, b.3) - block.1))
            }
            _ => None,
        })
        .fold(f64::INFINITY, f64::min);
    for q in &near {
        assert!(
            q.5.tan().abs() <= naves_core::rail::RAIL_MAX_GRADE + 0.005,
            "a piece {:.0} m from the crossing (the nearest joint {joint:.2} m from it) pitched {:.3}: {near:?}",
            (q.2 - block.0).hypot(q.3 - block.1),
            q.5.tan()
        );
    }
    // the road and the rail meet at the block in both solves, and no piece is steeper than the rail grade
    assert!(
        findings(&on, "rail_level_crossing_step").is_empty()
            && findings(&on, "rail_grade").is_empty(),
        "{:?}",
        on.violations
    );
    // the road's surface (the ground at the crossing) is the block's top
    let top = block.3 + naves_core::rail::CROSSING_BLOCK_TOP_Y;
    let ground = f64::from(on.heightmap.sample(block.0, block.1).height);
    assert!(
        (top - ground).abs() < 0.02,
        "block top {top} against the road {ground}"
    );
    // along the rail, beyond the raised part (half the road's width and a metre), its ramp and 4 m more, the ground is the rail's
    // profile: the height of the piece there plus its sink, along its pitch
    let sink = naves_core::rail::RAIL_SINK_M;
    for side in [1.0, -1.0] {
        let d = 14.0;
        let at = (
            block.0 + side * d * block.2.sin(),
            block.1 + side * d * block.2.cos(),
        );
        // the straight piece nearest to it: x, y, yaw, height, pitch (the pitch along its own yaw)
        let piece = pitched_pieces(&on, "20:")
            .into_iter()
            .min_by(|a, b| {
                (a.0 - at.0)
                    .hypot(a.1 - at.1)
                    .total_cmp(&(b.0 - at.0).hypot(b.1 - at.1))
            })
            .unwrap();
        let along = (at.0 - piece.0) * piece.2.sin() + (at.1 - piece.1) * piece.2.cos();
        let profile = piece.3 + sink + along * piece.4.tan();
        let ground = f64::from(on.heightmap.sample(at.0, at.1).height);
        assert!(
            (ground - profile).abs() < 0.03,
            "{d} m from the crossing on side {side}: ground {ground} against the profile {profile} (piece {piece:?}, block {block:?})"
        );
    }
}

#[test]
fn track_pieces_sink_into_the_bed_by_the_sink_of_their_set() {
    let (_dir, env, proj) = setup();
    let p = project_full(&proj, rails_and(|w| w.road = false));
    let on = generate_with(&proj, &p, &env.tools(), stages(true), &quiet).unwrap();
    // the double track (way 20) stands RAIL_SINK_M below the bed, the narrow gauge line (way 22) RAIL_SINK_SMALL_M
    let mut checked = (0, 0);
    for (way, sink, counter) in [
        ("20:", naves_core::rail::RAIL_SINK_M, 0),
        ("22:", naves_core::rail::RAIL_SINK_SMALL_M, 1),
    ] {
        let pieces: Vec<_> = stretch_objects(&on, way);
        assert!(!pieces.is_empty(), "{way}");
        for piece in &pieces {
            let ground = f64::from(on.heightmap.sample(piece.2, piece.3).height);
            // the small set stands on level ground within 3 cm, the double track's pieces follow a grade within a piece
            let tolerance = if counter == 1 { 0.03 } else { 0.3 };
            assert!(
                (piece.4 + sink - ground).abs() < tolerance,
                "{way} {piece:?}: height + sink {} against the bed {ground}",
                piece.4 + sink
            );
            if counter == 0 {
                checked.0 += 1;
            } else {
                checked.1 += 1;
            }
        }
    }
    assert!(checked.0 > 3 && checked.1 > 3, "{checked:?}");
}

#[test]
fn the_ground_beside_the_track_stands_at_the_models_ground_line_to_the_edge_of_the_ballast() {
    let _ = check_ballast_ground(rails_and(|w| w.road = false), false);
}

#[test]
fn the_ground_beside_the_track_stands_at_the_ground_line_in_deep_cuts_and_fills() {
    // R55: the same on the hollow whose lines need cuts and fills of more than 10 m, and on the slope with a bridge, both solves
    for grid in [false, true] {
        let (cut, fill) = check_ballast_ground(
            rails_and(|w| {
                w.road = false;
                w.deep = true;
            }),
            grid,
        );
        assert!(cut < -10.0 && fill > 10.0, "{cut} .. {fill}");
        let (cut, fill) = check_ballast_ground(
            rails_and(|w| {
                w.road = false;
                w.grade = true;
            }),
            grid,
        );
        assert!(cut < -2.0 && fill > 2.0, "{cut} .. {fill}");
    }
}

/// The flank of the model reaches its ground line (the bed's height) about 1.8 m from the centre: the terrain there must be at that
/// height or above, or the ground would cut into the ballast (R49). Checked on the double track (way 20) of `ways`; the deepest cut
/// and the highest fill under it (the bed's height less the ground's before the build), in metres.
fn check_ballast_ground(ways: Ways, grid: bool) -> (f64, f64) {
    let (_dir, env, proj) = setup();
    let mut p = project_full(&proj, ways);
    if grid {
        p.roads.height_solve = naves_core::project::HeightSolve::Grid;
    }
    let on = generate_with(&proj, &p, &env.tools(), stages(true), &quiet).unwrap();
    let mut checked = 0;
    let (mut lowest, mut highest) = (f64::INFINITY, f64::NEG_INFINITY);
    for piece in stretch_objects(&on, "20:") {
        let level = piece.4 + naves_core::rail::RAIL_SINK_M;
        // the model's front is along its yaw (the pitch tilts it, the yaw stays the line's)
        let yaw = pitched_pieces(&on, "20:")
            .iter()
            .find(|q| (q.0 - piece.2).abs() < 1e-6 && (q.1 - piece.3).abs() < 1e-6)
            .map(|q| q.2);
        let Some(yaw) = yaw else { continue };
        for side in [1.8, -1.8] {
            let (x, y) = (piece.2 + side * yaw.cos(), piece.3 - side * yaw.sin());
            let ground = f64::from(on.heightmap.sample(x, y).height);
            assert!(
                ground >= level - 0.03,
                "grid {grid}: {piece:?}: {ground} at {side} m, bed {level}"
            );
        }
        // how deep the line lies in the ground it was given (a cut below it, a fill above)
        let natural = f64::from(on.base.sample(piece.2, piece.3).height);
        lowest = lowest.min(level - natural);
        highest = highest.max(level - natural);
        checked += 1;
    }
    assert!(checked > 3, "{checked}");
    (lowest, highest)
}

#[test]
fn a_road_across_an_abandoned_line_gets_no_crossing_block_and_no_barriers() {
    // R41: the trackbed is a gravel path, there is no track to block
    let (_dir, env, proj) = setup();
    let p = project_full(
        &proj,
        rails_and(|w| {
            w.road = false;
            w.trackbed_crossed = true;
        }),
    );
    let on = generate_with(&proj, &p, &env.tools(), stages(true), &quiet).unwrap();
    let near = |o: &naves_core::objects::PlacedObject| {
        (o.x - 300.0).abs() < 60.0 && (o.y - 300.0).abs() < 60.0
    };
    let built: Vec<_> = on
        .objects
        .iter()
        .filter(|o| near(o) && o.model.to_lowercase().contains("crossing"))
        .collect();
    assert!(built.is_empty(), "{built:?}");
}

#[test]
fn with_the_grid_solve_the_crossing_objects_are_made_too() {
    let (_dir, env, proj) = setup();
    let mut p = project_full(
        &proj,
        Ways {
            rail: true,
            short: false,
            beside: false,
            road: false,
            crossing: true,
            bridges: false,
            grade: false,
            lake: false,
            tunnel: false,
            edge: None,
            deep: false,
            kinked: false,
            trackbed_crossed: false,
            hillside: None,
            station: None,
            tilt: None,
            corridor: false,
            water: false,
        },
    );
    p.roads.height_solve = naves_core::project::HeightSolve::Grid;
    let on = generate_with(&proj, &p, &env.tools(), stages(true), &quiet).unwrap();
    assert_eq!(crossing_objects(&on).len(), 4);
}

fn bridge_project(proj: &Path) -> Project {
    project_full(
        proj,
        Ways {
            rail: false,
            short: false,
            beside: false,
            road: false,
            crossing: false,
            bridges: true,
            grade: false,
            lake: false,
            tunnel: false,
            edge: None,
            deep: false,
            kinked: false,
            trackbed_crossed: false,
            hillside: None,
            station: None,
            tilt: None,
            corridor: false,
            water: false,
        },
    )
}

#[test]
fn a_rail_bridge_at_the_foot_of_a_slope_has_a_continuous_deck_and_pitched_ends() {
    let (_dir, env, proj) = setup();
    let p = project_full(
        &proj,
        Ways {
            rail: false,
            short: false,
            beside: false,
            road: false,
            crossing: false,
            bridges: false,
            grade: true,
            lake: false,
            tunnel: false,
            edge: None,
            deep: false,
            kinked: false,
            trackbed_crossed: false,
            hillside: None,
            station: None,
            tilt: None,
            corridor: false,
            water: false,
        },
    );
    let on = generate_with(&proj, &p, &env.tools(), stages(true), &quiet).unwrap();
    let bridge = stretch_objects(&on, "68:");
    assert!(bridge.len() >= 3, "{bridge:?}");
    let catalog = naves_core::catalog::testing::synthetic_catalog();
    let stem = |b: &(String, u32, f64, f64, f64, f64)| {
        b.0.rsplit('\\')
            .next()
            .unwrap_or_default()
            .trim_end_matches(".p3d")
            .to_string()
    };
    let piece = |b: &(String, u32, f64, f64, f64, f64)| {
        catalog
            .rail(naves_core::catalog::Family::Rail)
            .iter()
            .find(|p| {
                p.model.to_lowercase().replace('\\', "/") == b.0.to_lowercase().replace('\\', "/")
            })
            .unwrap()
            .clone()
    };
    let deck = |b: &(String, u32, f64, f64, f64, f64)| {
        b.4 + naves_core::rail::bridge_deck_y(&piece(b)).unwrap()
    };
    let first = &bridge[0];
    let last = bridge.last().unwrap();
    assert_eq!(stem(first), "rail_bridge_15_end");
    assert_eq!(stem(last), "rail_bridge_15_end");
    // the last end stands turned round (its origin is at the far end), so the same grade pitches it the other way
    assert!((last.5 + first.5).abs() < 1e-6, "{bridge:?}");
    assert!(
        bridge[1..bridge.len() - 1]
            .iter()
            .all(|b| (b.5 - first.5).abs() < 1e-6),
        "{bridge:?}"
    );
    // the deck surface is continuous at each joint: a piece's end is the next piece's start, along the pitch
    let slope = first.5.tan();
    for pair in bridge.windows(2) {
        let (a, b) = (&pair[0], &pair[1]);
        let end_of_a = deck(a) + slope * piece(a).length_m;
        let start_of_b = if std::ptr::eq(b, last) {
            deck(b) - slope * piece(b).length_m
        } else {
            deck(b)
        };
        assert!(
            (end_of_a - start_of_b).abs() < 0.05,
            "{a:?} -> {b:?}: {end_of_a} vs {start_of_b}"
        );
    }
}

/// The rail top of a bridge and of the track before and after it meet: a step of a few decimetres at each end was the sink of the
/// track, which a bridge does not have. Checked as the height at the bridge's end of both the bridge piece and the track piece
/// next to it, the track piece's extended along its own pitch to the place.
fn check_bridge_ends_meet(grid: bool) {
    // R55: at both ends of the bridge, at the joint of its end model with the track next to it (from the end poses of the catalog),
    // the rail top of the track and the one on the deck meet within a centimetre, in both solves
    let (_dir, env, proj) = setup();
    let mut p = bridge_project(&proj);
    if grid {
        p.roads.height_solve = naves_core::project::HeightSolve::Grid;
    }
    let on = generate_with(&proj, &p, &env.tools(), stages(true), &quiet).unwrap();
    let bridge = stretch_objects(&on, "38:");
    assert!(bridge.len() >= 3, "{bridge:?}");
    let ends: Vec<_> = ["28:", "38:", "48:"]
        .iter()
        .flat_map(|prefix| rail_ends(&on, prefix).0)
        .collect();
    let at_bridge: Vec<_> = rail_joints(&ends)
        .into_iter()
        .filter(|(a, b)| a.0.starts_with("38:") != b.0.starts_with("38:"))
        .collect();
    assert_eq!(
        at_bridge.len(),
        2,
        "the two ends of the bridge: {at_bridge:?}"
    );
    for ((a, pa), (b, pb)) in at_bridge {
        assert!(
            (pa.2 - pb.2).abs() < 0.01,
            "grid {grid}: the joint of {a} and {b} at ({:.1}, {:.1}): rail tops {:.3} and {:.3}",
            pa.0,
            pa.1,
            pa.2,
            pb.2
        );
    }
}

#[test]
fn the_track_next_to_a_bridge_stands_on_its_bed() {
    // R55, the bridge-end piece without ballast of the game report: the first piece of track beyond each end of the bridge has its
    // bed under it, the ground at its middle and 1.8 m to each side at the bed's height, in both solves
    for grid in [false, true] {
        let (_dir, env, proj) = setup();
        let mut p = bridge_project(&proj);
        if grid {
            p.roads.height_solve = naves_core::project::HeightSolve::Grid;
        }
        let on = generate_with(&proj, &p, &env.tools(), stages(true), &quiet).unwrap();
        // the pieces that meet the bridge's end models
        let ends: Vec<_> = ["28:", "38:", "48:"]
            .iter()
            .flat_map(|prefix| rail_ends(&on, prefix).0)
            .collect();
        let next: Vec<String> = rail_joints(&ends)
            .into_iter()
            .filter(|(a, b)| a.0.starts_with("38:") != b.0.starts_with("38:"))
            .map(|(a, b)| {
                if a.0.starts_with("38:") {
                    b.0.clone()
                } else {
                    a.0.clone()
                }
            })
            .collect();
        assert_eq!(next.len(), 2, "{next:?}");
        for (o, h) in on.objects.iter().zip(&on.heights) {
            let Some(id) = o.id.as_ref() else { continue };
            if !next.contains(&format!("{}/{}", id.feature, id.slot)) {
                continue;
            }
            let level = f64::from(*h) + naves_core::rail::RAIL_SINK_M;
            for side in [0.0, 1.8, -1.8] {
                let (x, y) = (o.x + side * o.yaw.cos(), o.y - side * o.yaw.sin());
                let ground = f64::from(on.heightmap.sample(x, y).height);
                assert!(
                    (ground - level).abs() < 0.1,
                    "grid {grid}: {} at ({:.1}, {:.1}): the ground {ground} at {side} m, the bed {level}",
                    o.model,
                    o.x,
                    o.y
                );
            }
        }
    }
}

#[test]
fn the_rail_top_is_continuous_between_a_bridge_and_the_track_next_to_it() {
    check_bridge_ends_meet(false);
}

#[test]
fn the_rail_top_is_continuous_between_a_bridge_and_the_track_next_to_it_in_the_grid_solve() {
    check_bridge_ends_meet(true);
}

#[test]
fn a_rail_bridge_on_a_slope_keeps_the_rail_grade_in_the_grid_solve() {
    // the deck of a rail bridge that starts in a ravine stays level in the grid solve, so the pitch of its pieces stays within the
    // rail grade. This does NOT guard R33b (grid rows for rail bridge decks): it is green with and without them, the synthetic
    // bridge does not reproduce the steep pieces of the real example; it only guards the grade of a bridge in the grid solve
    let (_dir, env, proj) = setup();
    let mut p = project_full(
        &proj,
        Ways {
            rail: false,
            short: false,
            beside: false,
            road: false,
            crossing: false,
            bridges: false,
            grade: true,
            lake: false,
            tunnel: false,
            edge: None,
            deep: true,
            kinked: false,
            trackbed_crossed: false,
            hillside: None,
            station: None,
            tilt: None,
            corridor: false,
            water: false,
        },
    );
    p.roads.height_solve = naves_core::project::HeightSolve::Grid;
    let on = generate_with(&proj, &p, &env.tools(), stages(true), &quiet).unwrap();
    let bridge = stretch_objects(&on, "68:");
    assert!(bridge.len() >= 3, "{bridge:?}");
    for piece in &bridge {
        let grade = piece.5.tan().abs();
        assert!(
            grade <= naves_core::rail::RAIL_MAX_GRADE + 5e-3,
            "a rail bridge piece at {grade}: {bridge:?}"
        );
    }
    assert!(
        on.violations.iter().all(|v| v.rule.id() != "rail_grade"),
        "{:?}",
        on.violations
    );
}

#[test]
fn the_track_after_a_bridge_it_cannot_continue_restarts_where_the_bridge_ends() {
    // the bridge models overshoot their line by some metres and the line after the bridge leaves 8 degrees off the bridge's heading:
    // the track cannot continue the bridge's end pose and starts again. It starts at the foot of the bridge's end on its line, not at
    // the line's first point under the deck, so the join is reported with the small gap across the line, and no piece is held at
    // the ground under the deck (which made a 293 % piece in the grid solve)
    let (_dir, env, proj) = setup();
    let mut p = project_full(
        &proj,
        Ways {
            rail: false,
            short: false,
            beside: false,
            road: false,
            crossing: false,
            bridges: false,
            grade: true,
            lake: false,
            tunnel: false,
            edge: None,
            deep: true,
            kinked: true,
            trackbed_crossed: false,
            hillside: None,
            station: None,
            tilt: None,
            corridor: false,
            water: false,
        },
    );
    p.roads.height_solve = naves_core::project::HeightSolve::Grid;
    let on = generate_with(&proj, &p, &env.tools(), stages(true), &quiet).unwrap();
    let broken: Vec<_> = findings(&on, "rail_gap")
        .into_iter()
        .filter(|v| v.message.contains("cannot continue the track before it"))
        .collect();
    assert_eq!(broken.len(), 1, "{:?}", on.violations);
    let gap: f64 = broken[0]
        .message
        .split("starts ")
        .nth(1)
        .and_then(|m| m.split(" m from").next())
        .unwrap()
        .parse()
        .unwrap();
    // the bridge's models end about 7 m past their line, which the line after it leaves at 8 degrees: about 1 m across the line
    // (the line's first point, under the deck, was 7.2 m away)
    assert!(
        gap < 1.5,
        "the track starts again {gap} m from the bridge's end"
    );
    for piece in stretch_objects(&on, "78:") {
        let grade = piece.5.tan().abs();
        assert!(
            grade <= naves_core::rail::RAIL_MAX_GRADE + 5e-3,
            "a rail piece at {grade}: {piece:?}"
        );
    }
    assert!(
        findings(&on, "rail_grade").is_empty(),
        "{:?}",
        on.violations
    );
}

/// The objects of the stretch of way `way` with their heights: model, slot, x, y, height, pitch.
fn stretch_objects(
    on: &naves_export::generate::Generated,
    way: &str,
) -> Vec<(String, u32, f64, f64, f64, f64)> {
    let mut found: Vec<_> = on
        .objects
        .iter()
        .zip(on.heights.iter().zip(&on.pitches))
        .filter_map(|(o, (h, pitch))| {
            let id = o.id.as_ref()?;
            (id.preset == "rail" && id.feature.starts_with(way) && id.slot < 1_000_000)
                .then(|| (o.model.clone(), id.slot, o.x, o.y, f64::from(*h), *pitch))
        })
        .collect();
    found.sort_by_key(|f| f.1);
    found
}

/// The straight pieces of the stretches of way `way` of the standard set, in the order of their slots: x, y, yaw, height of the
/// origin, pitch and the length of the model along the track.
fn pitched_pieces(
    on: &naves_export::generate::Generated,
    way: &str,
) -> Vec<(f64, f64, f64, f64, f64, f64)> {
    let catalog = naves_core::catalog::testing::synthetic_catalog();
    let mut found: Vec<_> = on
        .objects
        .iter()
        .zip(on.heights.iter().zip(&on.pitches))
        .filter_map(|(o, (h, pitch))| {
            let id = o.id.as_ref()?;
            if id.preset != "rail" || !id.feature.starts_with(way) || id.slot >= 1_000_000 {
                return None;
            }
            let piece = catalog
                .rail(naves_core::catalog::Family::Rail)
                .iter()
                .find(|p| {
                    p.model.to_lowercase().replace('\\', "/")
                        == o.model.to_lowercase().replace('\\', "/")
                })?;
            (piece.part == naves_core::catalog::RailPart::Straight).then(|| {
                (
                    (id.feature.clone(), id.slot),
                    (o.x, o.y, o.yaw, f64::from(*h), *pitch, piece.length_m),
                )
            })
        })
        .collect();
    found.sort_by(|a, b| a.0.cmp(&b.0));
    found.into_iter().map(|(_, q)| q).collect()
}

#[test]
fn track_pieces_on_a_grade_are_pitched_and_their_joints_meet_to_a_centimetre() {
    check_pitched_joints(false);
}

#[test]
fn track_pieces_on_a_grade_are_pitched_and_their_joints_meet_in_the_grid_solve_too() {
    check_pitched_joints(true);
}

fn check_pitched_joints(grid: bool) {
    // a double track down the slope of a hollow: every piece leans with its own grade, and at each joint the rail top of the piece
    // before is the one of the piece after (the stairs of the draped track are gone)
    let (_dir, env, proj) = setup();
    let mut p = project_full(
        &proj,
        Ways {
            rail: true,
            short: false,
            beside: false,
            road: false,
            crossing: false,
            bridges: false,
            grade: true,
            lake: false,
            tunnel: false,
            edge: None,
            deep: false,
            kinked: false,
            trackbed_crossed: false,
            hillside: None,
            station: None,
            tilt: None,
            corridor: false,
            water: false,
        },
    );
    if grid {
        p.roads.height_solve = naves_core::project::HeightSolve::Grid;
    }
    let on = generate_with(&proj, &p, &env.tools(), stages(true), &quiet).unwrap();
    let pieces = pitched_pieces(&on, "20:");
    assert!(pieces.len() >= 6, "{pieces:?}");
    let leaning = pieces.iter().filter(|q| q.4.abs() > 0.004).count();
    assert!(
        leaning >= 4,
        "{leaning} of {} pieces lean: {pieces:?}",
        pieces.len()
    );
    // the height of a piece's rail top at the end that faces `towards`: the origin's height plus the rise along the model's axis
    let at_end = |q: &(f64, f64, f64, f64, f64, f64), towards: (f64, f64)| {
        let ahead = (q.2.sin(), q.2.cos());
        let side = (towards.0 - q.0) * ahead.0 + (towards.1 - q.1) * ahead.1;
        q.3 + side.signum() * q.5 / 2.0 * q.4.sin()
    };
    let mut joints = 0;
    for pair in pieces.windows(2) {
        let [a, b] = pair else { continue };
        if (a.0 - b.0).hypot(a.1 - b.1) > f64::midpoint(a.5, b.5) + 1.0 {
            continue;
        }
        joints += 1;
        let (end_a, start_b) = (at_end(a, (b.0, b.1)), at_end(b, (a.0, a.1)));
        assert!(
            (end_a - start_b).abs() < 0.01,
            "{a:?} -> {b:?}: {end_a} vs {start_b}"
        );
    }
    assert!(joints >= 4, "{joints} joints");
}

#[test]
fn with_rail_on_a_rail_bridge_is_a_chain_of_bridge_models_at_the_profile() {
    let (_dir, env, proj) = setup();
    let p = bridge_project(&proj);
    let on = generate_with(&proj, &p, &env.tools(), stages(true), &quiet).unwrap();
    let bridge = stretch_objects(&on, "38:");
    assert!(bridge.len() >= 3, "{bridge:?}");
    // an end at each side, bridges between, in the stable slots 0, 1, ...
    let name = |b: &(String, u32, f64, f64, f64, f64)| {
        b.0.rsplit('\\')
            .next()
            .unwrap_or_default()
            .trim_end_matches(".p3d")
            .to_string()
    };
    assert_eq!(name(&bridge[0]), "rail_bridge_15_end", "{bridge:?}");
    assert_eq!(name(bridge.last().unwrap()), "rail_bridge_15_end");
    assert!(
        bridge[1..bridge.len() - 1]
            .iter()
            .all(|b| matches!(name(b).as_str(), "rail_bridge_40" | "rail_bridge_15"))
    );
    assert_eq!(
        bridge.iter().map(|b| b.1).collect::<Vec<_>>(),
        (0..u32::try_from(bridge.len()).unwrap()).collect::<Vec<_>>()
    );
    // the track surface (the origin height plus the model's deck) follows one profile with the rail's grade limit: the
    // chain is pitched with it, and no step lies between neighbours
    let catalog = naves_core::catalog::testing::synthetic_catalog();
    let deck = |b: &(String, u32, f64, f64, f64, f64)| {
        let piece = catalog
            .rail(naves_core::catalog::Family::Rail)
            .iter()
            .find(|p| {
                p.model.to_lowercase().replace('\\', "/") == b.0.to_lowercase().replace('\\', "/")
            })
            .unwrap();
        b.4 + naves_core::rail::bridge_deck_y(piece).unwrap()
    };
    for pair in bridge.windows(2) {
        let run = (pair[1].2 - pair[0].2).hypot(pair[1].3 - pair[0].3);
        assert!(
            (deck(&pair[1]) - deck(&pair[0])).abs() <= 0.04 * run + 0.05,
            "{pair:?}"
        );
    }
    // the track before and after meets the bridge's decks (the same profile)
    let before = stretch_objects(&on, "28:");
    let last = before.last().unwrap();
    let step = (last.4 - deck(&bridge[0])).abs();
    assert!(step <= 0.04 * 40.0 + 0.1, "{step}");
    // the bridge's whole chain is the track's: 28, 38 and 48 are one line, so the next track starts at the bridge's end
    let after = stretch_objects(&on, "48:");
    assert_ne!(after.len(), 0);
    assert!(
        (after[0].2 - bridge.last().unwrap().2).hypot(after[0].3 - bridge.last().unwrap().3) < 40.0
    );
    // the same build twice gives the same objects
    let again = generate_with(&proj, &p, &env.tools(), stages(true), &quiet).unwrap();
    assert_eq!(bridge, stretch_objects(&again, "38:"));
    // the rail over the tertiary road (way 49) clears it by 4.5 m, the deck's thickness below the track: the road is the
    // terrain under it where the rail's line crosses it
    let crossing = bridge
        .iter()
        .min_by(|a, b| (a.2 - 350.0).abs().total_cmp(&(b.2 - 350.0).abs()))
        .unwrap();
    let road_x = on
        .objects
        .iter()
        .filter(|o| {
            o.id.as_ref()
                .is_some_and(|id| id.feature.starts_with("49:"))
                && (o.y - crossing.3).abs() < 15.0
        })
        .map(|o| o.x)
        .sum::<f64>()
        / 2.0;
    let road = at(&on, road_x, crossing.3);
    // the rail's profile at the road: the deck's height (the bridge is a straight deck)
    assert!(
        deck(crossing) - naves_core::rail::RAIL_BRIDGE_THICKNESS_M - road
            >= naves_core::profile::BRIDGE_CLEARANCE_M - 0.1,
        "deck {} over the road {road}",
        deck(crossing)
    );
    assert!(
        !on.violations
            .iter()
            .any(|v| v.rule == naves_core::validate::Rule::RailClearance),
        "{:?}",
        on.violations
    );
    // with the stage off there is none of it
    let off = generate_with(&proj, &p, &env.tools(), stages(false), &quiet).unwrap();
    assert!(
        off.objects
            .iter()
            .all(|o| !o.model.to_lowercase().contains("\\rail\\"))
    );
}

#[test]
fn a_trackbed_stops_at_a_bridge_gap() {
    let (_dir, env, proj) = setup();
    let p = bridge_project(&proj);
    let off = generate_with(&proj, &p, &env.tools(), stages(false), &quiet).unwrap();
    let on = generate_with(&proj, &p, &env.tools(), stages(true), &quiet).unwrap();
    // one finding for the gap, with the stretch's id, and no object for it
    let found: Vec<_> = on
        .violations
        .iter()
        .filter(|v| v.rule == naves_core::validate::Rule::RailBridgeNotBuilt)
        .collect();
    assert_eq!(found.len(), 1, "{found:?}");
    assert!(found[0].message.contains("39:"), "{}", found[0].message);
    assert!(
        (found[0].at.1 - 70.0).abs() < 20.0 && found[0].at.0 > 400.0 && found[0].at.0 < 560.0,
        "{:?}",
        found[0].at
    );
    assert!(on.objects.iter().all(|o| {
        o.id.as_ref()
            .is_none_or(|id| !id.feature.starts_with("39:") && !id.feature.starts_with("29:"))
    }));
    // the gravel path covers the two trackbeds and not the bridge
    let paths: Vec<_> = on
        .features
        .iter()
        .filter(|f| matches!(f.kind, FeatureKind::Path { trackbed: true, .. }))
        .map(|f| f.way_id)
        .collect();
    assert_eq!(paths, [29, 59], "{paths:?}");
    // the ground in the gap is not shaped for a bed, the ground at the ends of the trackbed is
    let y = 70.0;
    for x in [480.0, 500.0, 520.0] {
        assert!(
            (at(&on, x, y) - at(&off, x, y)).abs() < 0.02,
            "{x}: {} {}",
            at(&on, x, y),
            at(&off, x, y)
        );
    }
    let shaped = (400..=450)
        .step_by(5)
        .chain((550..=600).step_by(5))
        .map(|x| (at(&on, f64::from(x), y) - at(&off, f64::from(x), y)).abs())
        .fold(0.0_f64, f64::max);
    assert!(shaped > 0.02, "the trackbed ends are not shaped: {shaped}");
    // with the stage off the finding does not exist
    assert!(
        off.violations
            .iter()
            .all(|v| v.rule != naves_core::validate::Rule::RailBridgeNotBuilt)
    );
}

// --- the checks and the measures of the rail stage ---------------------------------------------------------------------

/// The ways of a project with the rails and one more feature switched on.
fn rails_and(more: impl FnOnce(&mut Ways)) -> Ways {
    let mut ways = Ways {
        rail: true,
        short: false,
        beside: false,
        road: true,
        crossing: false,
        bridges: false,
        grade: false,
        lake: false,
        tunnel: false,
        edge: None,
        deep: false,
        kinked: false,
        trackbed_crossed: false,
        hillside: None,
        station: None,
        tilt: None,
        corridor: false,
        water: false,
    };
    more(&mut ways);
    ways
}

fn findings<'a>(
    on: &'a naves_export::generate::Generated,
    rule: &str,
) -> Vec<&'a naves_core::validate::Violation> {
    on.violations
        .iter()
        .filter(|v| v.rule.id() == rule)
        .collect()
}

#[test]
fn a_rail_in_a_lake_is_reported_once_for_the_run() {
    let (_dir, env, proj) = setup();
    let p = project_full(&proj, rails_and(|w| w.lake = true));
    let on = generate_with(&proj, &p, &env.tools(), stages(true), &quiet).unwrap();
    let wet = findings(&on, "rail_in_water");
    assert_eq!(wet.len(), 1, "{wet:?}");
    assert!(wet[0].message.contains("20:"), "{}", wet[0].message);
    // the lake lies between x = 440 and 560 at the line of way 20 (y = 200 from the north edge, 800 on the map)
    assert!(
        wet[0].at.0 > 400.0 && wet[0].at.0 < 560.0 && (wet[0].at.1 - 800.0).abs() < 15.0,
        "{:?}",
        wet[0].at
    );
    // with no lake there is no finding
    let (_dir2, env2, proj2) = setup();
    let p2 = project_full(&proj2, rails_and(|_| {}));
    let dry = generate_with(&proj2, &p2, &env2.tools(), stages(true), &quiet).unwrap();
    assert_eq!(findings(&dry, "rail_in_water").len(), 0);
}

#[test]
fn a_tunnel_is_omitted_and_reported_with_its_stretch() {
    let (_dir, env, proj) = setup();
    let p = project_full(&proj, rails_and(|w| w.tunnel = true));
    let on = generate_with(&proj, &p, &env.tools(), stages(true), &quiet).unwrap();
    let omitted = findings(&on, "rail_tunnel_omitted");
    assert_eq!(omitted.len(), 1, "{omitted:?}");
    assert!(omitted[0].message.contains("24:"), "{}", omitted[0].message);
    assert!(
        (omitted[0].at.1 - 400.0).abs() < 15.0,
        "{:?}",
        omitted[0].at
    );
    // nothing is placed for it, and no other finding blames it
    assert!(!on.objects.iter().any(|o| {
        o.id.as_ref()
            .is_some_and(|id| id.to_string().starts_with("rail/24:"))
    }));
    assert!(
        findings(&on, "rail_gap")
            .iter()
            .all(|v| !v.message.contains("24:"))
    );
}

/// The objects of the stretches that start with `prefix` and whether the stretch's findings say it reaches over the edge.
fn edge_case(x: f64, bridge: bool) -> (Vec<(f64, f64)>, Vec<String>) {
    let (_dir, env, proj) = setup();
    let p = project_full(&proj, rails_and(|w| w.edge = Some((x, bridge))));
    let on = generate_with(&proj, &p, &env.tools(), stages(true), &quiet).unwrap();
    let at: Vec<(f64, f64)> = on
        .objects
        .iter()
        .filter(|o| o.id.as_ref().is_some_and(|id| id.preset == "rail"))
        .map(|o| (o.x, o.y))
        .collect();
    let edge: Vec<String> = findings(&on, "rail_gap")
        .iter()
        .filter(|v| v.message.contains("edge of the map"))
        .map(|v| v.message.clone())
        .collect();
    (at, edge)
}

#[test]
fn a_bridge_cut_cleanly_at_the_map_edge_loses_no_piece_and_is_no_gap() {
    // the chain from x = 938 ends on the edge (the map is 1000 m, not one terrain cell less)
    let (at, edge) = edge_case(938.0, true);
    assert_eq!(edge.len(), 0, "{edge:?}");
    assert!(
        at.iter()
            .all(|p| (0.0..=MAP_M).contains(&p.0) && (0.0..=MAP_M).contains(&p.1))
    );
    // the pieces of the bridge reach the last 15 m of the map
    assert!(at.iter().any(|p| p.0 > 985.0), "{at:?}");
}

#[test]
fn a_bridge_chain_that_overshoots_the_map_edge_is_cut_and_reported() {
    // from x = 954 the chain of models reaches beyond x = 1000: the pieces past the edge are not placed
    let (at, edge) = edge_case(954.0, true);
    assert_eq!(edge.len(), 1, "{edge:?}");
    assert!(edge[0].contains("35:"), "{}", edge[0]);
    for p in &at {
        assert!(
            (0.0..=MAP_M).contains(&p.0) && (0.0..=MAP_M).contains(&p.1),
            "{p:?}"
        );
    }
}

#[test]
fn the_report_has_rail_measures() {
    let (_dir, env, proj) = setup();
    project_full(&proj, rails_and(|w| w.crossing = true));
    build_with(&proj, &env.tools(), stages(true), &quiet).unwrap();
    let report: serde_json::Value =
        serde_json::from_slice(&std::fs::read(proj.join("build/report.json")).unwrap()).unwrap();
    let rail = &report["rail"];
    assert!(rail.is_object(), "{report}");
    let number = |key: &str| {
        rail[key]
            .as_f64()
            .unwrap_or_else(|| panic!("{key}: {rail}"))
    };
    // the standard line of way 20 (800 m), the narrow gauge line (800 m); the abandoned line (800 m) is trackbed
    assert!(
        number("track_km") > 1.5 && number("track_km") < 1.7,
        "{rail}"
    );
    assert!((number("trackbed_km") - 0.8).abs() < 0.05, "{rail}");
    assert!(number("pieces") > 20.0, "{rail}");
    let per_km = number("pieces_per_km");
    assert!((per_km - number("pieces") / number("track_km")).abs() < 1e-6);
    assert!(
        number("max_grade") >= 0.0 && number("max_grade") <= 0.045,
        "{rail}"
    );
    assert!(number("max_grade_change") >= 0.0, "{rail}");
    assert!(
        number("cut_m3") >= 0.0 && number("fill_m3") >= 0.0,
        "{rail}"
    );
    assert!(
        number("cut_m3") + number("fill_m3") > 0.0,
        "the beds move earth: {rail}"
    );
    // the tertiary road and the residential street cross the standard line level
    assert!(rail["crossings"]["level"].as_u64().unwrap() >= 1, "{rail}");
    assert!(rail["crossings"]["separated"].is_u64());
    assert!(rail["crossings"]["level_blocks"].is_u64());
    assert!(rail["bridges"].is_u64() && rail["signals"].is_u64() && rail["platforms"].is_u64());
    // one standard and one small set stretch, each named
    assert_eq!(rail["sets"]["standard"], 1, "{rail}");
    assert_eq!(rail["sets"]["small"], 1, "{rail}");
    let stretch_sets = rail["stretch_sets"].as_object().unwrap();
    assert!(
        stretch_sets
            .iter()
            .any(|(k, v)| k.starts_with("20:") && v == "standard")
    );
    assert!(
        stretch_sets
            .iter()
            .any(|(k, v)| k.starts_with("22:") && v == "small")
    );
    // the same numbers are on the generated result
    let (_dir2, env2, proj2) = setup();
    let p2 = project_full(&proj2, rails_and(|w| w.crossing = true));
    let on = generate_with(&proj2, &p2, &env2.tools(), stages(true), &quiet).unwrap();
    let measures = on.rail.expect("a rail report with the stage on");
    assert!((measures.track_km - number("track_km")).abs() < 1e-9);
    // with the stage off there is no rail section at all
    let (_dir3, env3, proj3) = setup();
    let p3 = project_full(&proj3, rails_and(|_| {}));
    let off = generate_with(&proj3, &p3, &env3.tools(), stages(false), &quiet).unwrap();
    assert!(off.rail.is_none());
}

#[test]
fn a_cut_or_fill_over_the_limit_at_the_bed_is_a_rail_earthwork_large_finding() {
    let (_dir, env, proj) = setup();
    let p = project_full(&proj, rails_and(|w| w.deep = true));
    let on = generate_with(&proj, &p, &env.tools(), stages(true), &quiet).unwrap();
    let ids: Vec<_> = on.violations.iter().map(|v| v.rule.id()).collect();
    let large = findings(&on, "rail_earthwork_large");
    assert!(!large.is_empty(), "{ids:?}");
    assert!(
        large[0].message.contains("more than 10 m"),
        "{}",
        large[0].message
    );
}

#[test]
fn a_road_only_build_does_not_warn_about_missing_rail_archives() {
    let (_dir, env, proj) = setup();
    for pbo in ["structures_rail.pbo", "structures_rail_bliss.pbo"] {
        std::fs::remove_file(env.server.join("addons").join(pbo)).unwrap();
    }
    let p = project(&proj, true);
    // the rail stage off: the build uses no rail model, so the archives are no concern of it
    let off = generate_with(&proj, &p, &env.tools(), stages(false), &quiet).unwrap();
    assert!(
        !off.warnings.iter().any(|w| w.contains("structures_rail")),
        "{:?}",
        off.warnings
    );
    // the rail stage on: the build is told
    let on = generate_with(&proj, &p, &env.tools(), stages(true), &quiet).unwrap();
    for pbo in ["structures_rail.pbo", "structures_rail_bliss.pbo"] {
        assert!(
            on.warnings.iter().any(|w| w.contains(pbo)),
            "{pbo}: {:?}",
            on.warnings
        );
    }
}

#[test]
fn an_incomplete_grey_set_concerns_only_a_build_with_grey_streets() {
    let (_dir, env, proj) = setup();
    let p = streets_project(&proj);
    let parts = env.root.join("pbo-trees/structures_sakhal/roads/parts");
    // one piece is missing, one cannot be read
    std::fs::remove_file(parts.join("Asf3sakhal_12.p3d")).unwrap();
    std::fs::write(parts.join("Asf3sakhal_6.p3d"), b"ODOL damaged").unwrap();
    env.repack().unwrap();
    let about = |stages: Stages| {
        let out = generate_with(&proj, &p, &env.tools(), stages, &quiet).unwrap();
        out.warnings
            .into_iter()
            .filter(|w| naves_export::catalog_read::is_grey_warning(w))
            .collect::<Vec<_>>()
    };
    assert_eq!(about(stages(true)), Vec::<String>::new());
    assert_eq!(about(with_small_streets()), Vec::<String>::new());
    let on = about(with_grey_streets());
    for name in ["\\asf3_12.p3d", "\\asf3_6.p3d", "\\asf3sakhal_6.p3d"] {
        assert_eq!(
            on.iter().filter(|w| w.contains(name)).count(),
            1,
            "{name}: {on:?}"
        );
    }
}

#[test]
fn two_builds_with_one_catalog_each_start_with_a_fresh_memo() {
    use naves_core::catalog::testing::synthetic_catalog;
    use naves_core::dem::Dem;
    use naves_core::features::{Feature, FeatureKind, Oneway, Source};
    use naves_core::heightmap::{MapGeo, build_heightmap};
    use naves_core::project::Project;
    use naves_export::generate::{place_once, plan_roads_with};
    use naves_export::timing::with_timings;

    let project = Project::new("FreshMemo", 47.601, 12.985, 1000.0);
    let frame = MapGeo::new(&project).unwrap();
    let window = frame.window(200.0).unwrap();
    let dem = Dem::from_fn(
        window.west,
        window.south,
        window.east,
        window.north,
        0.0005,
        |_, _| 500.0,
    );
    let base = build_heightmap(&project, &dem).unwrap();
    let features = vec![Feature {
        id: "osm/way/1/0".to_string(),
        way_id: 1,
        source: Source::Osm,
        kind: FeatureKind::Road {
            service: false,
            family: naves_core::catalog::Family::Asf3,
            drivable: true,
            bridge: false,
            tunnel: false,
            roundabout: false,
            layer: 0,
            use_sidepath: false,
            oneway: Oneway::No,
            paving: None,
            held: false,
            plan: false,
            earthwork: true,
            link: false,
            unclassified: false,
            small_street: false,
            look: naves_core::catalog::RoadLook::Own,
        },
        points: vec![(100.0, 200.0), (500.0, 200.0), (800.0, 400.0)],
        nodes: vec![1, 2, 3],
    }];
    let graph = naves_core::roadnet::build_graph(&features);
    let catalog = synthetic_catalog();

    let (first_once, t1) = with_timings(|| place_once(&graph, &catalog, &base));
    first_once.unwrap();
    let (second_once, t2) = with_timings(|| place_once(&graph, &catalog, &base));
    second_once.unwrap();
    let c1 = t1.stats()["fn.roadfit.fit_line_with"].calls;
    let c2 = t2.stats()["fn.roadfit.fit_line_with"].calls;
    assert!(c1 > 0);
    assert_eq!(c1, c2);
    assert_eq!(catalog.fits().counts(), (0, 0, 0));

    let (first_plan, p1) = with_timings(|| {
        plan_roads_with(
            &features,
            &catalog,
            &base,
            &[],
            &[],
            &frame,
            stages(false),
            &[],
            &quiet,
        )
    });
    first_plan.unwrap();
    let (second_plan, p2) = with_timings(|| {
        plan_roads_with(
            &features,
            &catalog,
            &base,
            &[],
            &[],
            &frame,
            stages(false),
            &[],
            &quiet,
        )
    });
    second_plan.unwrap();
    let pc1 = p1.stats()["fn.roadfit.fit_line_with"].calls;
    let pc2 = p2.stats()["fn.roadfit.fit_line_with"].calls;
    assert!(pc1 > 0);
    assert_eq!(pc1, pc2);
    assert_eq!(catalog.fits().counts(), (0, 0, 0));
}
