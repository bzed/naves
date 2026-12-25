// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The road rules of the buildings design (6.6). So far rule 1: the small streets.

#![expect(
    clippy::unwrap_used,
    clippy::panic,
    reason = "test code; failing loudly is the point"
)]

use std::collections::BTreeMap;

use naves_core::catalog::Family;
use naves_core::features::{
    Feature, FeatureKind, SMALL_STREETS_ENABLED, Source, classify, small_streets,
};
use naves_core::heightmap::Heightmap;
use naves_core::lot::{LotArea, LotKind, Paving, Placement, assess, surfaces_with_sources};
use naves_core::netclean;
use naves_core::rail::has_barriers;
use naves_core::roadnet::build_graph;

/// A road way as `classify` makes it from these tags.
fn road(id: i64, tags: &[(&str, &str)], nodes: &[i64], points: &[(f64, f64)]) -> Feature {
    let tags: BTreeMap<String, String> = tags
        .iter()
        .map(|(k, v)| ((*k).to_string(), (*v).to_string()))
        .collect();
    Feature {
        id: format!("osm/way/{id}/0"),
        way_id: id,
        source: Source::Osm,
        kind: classify(&tags).unwrap(),
        points: points.to_vec(),
        nodes: nodes.to_vec(),
    }
}

/// A short road with these tags, on its own.
fn lone(tags: &[(&str, &str)]) -> Feature {
    road(1, tags, &[1, 2], &[(0.0, 0.0), (50.0, 0.0)])
}

fn family_and_unclassified(feature: &Feature) -> (Family, bool) {
    match feature.kind {
        FeatureKind::Road {
            family,
            unclassified,
            ..
        } => (family, unclassified),
        _ => panic!("not a road: {:?}", feature.kind),
    }
}

fn made_small(tags: &[(&str, &str)]) -> Feature {
    let mut features = [lone(tags)];
    small_streets(&mut features);
    let [feature] = features;
    feature
}

#[test]
fn residential_living_and_service_become_asf3() {
    for highway in ["residential", "living_street", "service"] {
        let before = lone(&[("highway", highway)]);
        assert_eq!(family_and_unclassified(&before).0, Family::City);
        let after = made_small(&[("highway", highway)]);
        assert_eq!(family_and_unclassified(&after).0, Family::Asf3, "{highway}");
    }
}

#[test]
fn a_small_street_gets_no_barriers_at_a_level_crossing() {
    // a town street had none as `City`, and `Asf3` alone would give it some
    for highway in ["residential", "living_street", "service"] {
        let (family, unclassified) = family_and_unclassified(&made_small(&[("highway", highway)]));
        assert!(!has_barriers(family, unclassified), "{highway}");
    }
    let (family, unclassified) = family_and_unclassified(&made_small(&[("highway", "tertiary")]));
    assert!(has_barriers(family, unclassified));
}

#[test]
fn bridges_roundabouts_and_links_of_streets_become_small_too() {
    for extra in [
        ("bridge", "yes"),
        ("junction", "roundabout"),
        ("tunnel", "yes"),
    ] {
        let after = made_small(&[("highway", "residential"), extra]);
        assert_eq!(family_and_unclassified(&after).0, Family::Asf3, "{extra:?}");
    }
}

#[test]
fn tertiary_and_above_are_unchanged() {
    for highway in [
        "motorway",
        "motorway_link",
        "trunk",
        "primary",
        "secondary",
        "secondary_link",
        "tertiary",
        "unclassified",
        "track",
        "footway",
    ] {
        let before = lone(&[("highway", highway)]);
        assert_eq!(made_small(&[("highway", highway)]), before, "{highway}");
    }
}

#[test]
fn a_kept_road_keeps_its_width() {
    let tags = [("highway", "residential"), ("naves:keep", "yes")];
    assert_eq!(made_small(&tags), lone(&tags));
}

#[test]
fn switched_off_the_features_are_equal() {
    // the switch is off until the maintainer has seen it in the game, and `classify` never makes a street small: only
    // the build does, where the switch is on
    assert_eq!(format!("{SMALL_STREETS_ENABLED}"), "false");
    assert_eq!(
        family_and_unclassified(&lone(&[("highway", "residential")])),
        (Family::City, false)
    );
}

fn car_park(id: i64, x: f64, y: f64) -> LotArea {
    let side = 60.0;
    LotArea {
        id: format!("osm/way/{id}"),
        kind: LotKind::CarPark,
        placement: Placement::Ground,
        outer: vec![
            (x, y),
            (x + side, y),
            (x + side, y + side),
            (x, y + side),
            (x, y),
        ],
        holes: Vec::new(),
        area_m2: side * side,
        surface_tag: None,
        holes_dropped: 0,
    }
}

#[test]
fn a_car_park_on_a_small_street_stays_paved() {
    let residential = |id: i64, nodes: &[i64], points: &[(f64, f64)]| {
        road(id, &[("highway", "residential")], nodes, points)
    };
    // one car park with a street inside, one with a street beside it, one with a gravel-surfaced street inside, one
    // with nothing near
    let features = vec![
        residential(1, &[1, 2], &[(100.0, 130.0), (160.0, 130.0)]),
        residential(2, &[3, 4], &[(365.0, 100.0), (365.0, 160.0)]),
        road(
            3,
            &[("highway", "service"), ("surface", "gravel")],
            &[5, 6],
            &[(500.0, 130.0), (560.0, 130.0)],
        ),
    ];
    let lots = [
        car_park(10, 100.0, 100.0),
        car_park(11, 300.0, 100.0),
        car_park(12, 500.0, 100.0),
        car_park(13, 700.0, 100.0),
    ];
    let base = Heightmap {
        size: 250,
        cell_m: 4.0,
        h: vec![100.0; 250 * 250],
    };
    let decide = |features: &[Feature]| {
        let graph = build_graph(features);
        let (assessed, _) = assess(&lots, &base, &|_| false);
        let groups = netclean::lot::groups(&assessed);
        let (_, clean) =
            netclean::clean_with(&graph, &|f| f.width_m(), f64::from(base.cell_m), &groups);
        surfaces_with_sources(&assessed, &graph, &clean, f64::from(base.cell_m), features)
    };
    let mut small = features.clone();
    small_streets(&mut small);
    let (before, after) = (decide(&features), decide(&small));
    assert_eq!(before, after);
    // the case is not empty: a street does pave a car park here
    assert!(
        before
            .iter()
            .any(|(_, class, _)| *class == naves_core::surface::SurfaceClass::Tarmac),
        "{before:?}"
    );
    // the gravel tag still counts for the street that has one
    assert_eq!(
        features
            .iter()
            .filter_map(|f| match f.kind {
                FeatureKind::Road { paving, .. } => paving,
                _ => None,
            })
            .collect::<Vec<_>>(),
        vec![Paving::Unpaved]
    );
}
