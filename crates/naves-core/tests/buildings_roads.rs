// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The road rules of the buildings design (6.6). So far rule 1: the small streets.

#![expect(
    clippy::unwrap_used,
    clippy::panic,
    reason = "test code; failing loudly is the point"
)]

use std::collections::BTreeMap;

use naves_core::catalog::testing::synthetic_catalog;
use naves_core::catalog::{Family, RoadLook};
use naves_core::features::{
    Feature, FeatureKind, SMALL_STREETS_ENABLED, Source, classify, small_streets,
};
use naves_core::heightmap::Heightmap;
use naves_core::lot::{LotArea, LotKind, Paving, Placement, assess, surfaces_with_sources};
use naves_core::netclean;
use naves_core::rail::{RailCrossing, classify_crossings};
use naves_core::roadnet::{RoadGraph, build_graph, chains};
use naves_core::roadplace::{PlacedKind, place_network};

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
    small_streets(&mut features, RoadLook::Grey);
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

/// A railway across the road at `x`.
fn rail_at(id: i64, x: f64) -> Feature {
    road(
        id,
        &[("railway", "rail")],
        &[id * 10, id * 10 + 1],
        &[(x, -100.0), (x, 100.0)],
    )
}

/// Whether the level crossing at `x` has barriers.
fn barrier_at(graph: &RoadGraph, x: f64) -> bool {
    let base = Heightmap {
        size: 250,
        cell_m: 4.0,
        h: vec![100.0; 250 * 250],
    };
    let mut found: Vec<bool> = classify_crossings(graph, &base, &[], &[])
        .iter()
        .filter_map(|c| match *c {
            RailCrossing::Level { at, barrier, .. } if (at.0 - x).abs() < 1.0 => Some(barrier),
            _ => None,
        })
        .collect();
    assert_eq!(found.len(), 1, "one crossing at {x}: {found:?}");
    found.remove(0)
}

#[test]
fn a_small_street_gets_no_barriers_at_a_level_crossing() {
    // a town street had none as a wide one, and the 7 m family alone would give it some
    for highway in ["residential", "living_street", "service"] {
        let mut features = vec![
            road(
                1,
                &[("highway", highway)],
                &[1, 2],
                &[(0.0, 0.0), (200.0, 0.0)],
            ),
            rail_at(5, 100.0),
        ];
        small_streets(&mut features, RoadLook::Grey);
        assert!(!barrier_at(&build_graph(&features), 100.0), "{highway}");
    }
}

#[test]
fn a_street_that_goes_on_as_a_tertiary_road_is_one_road_with_barriers_only_on_the_tertiary_part() {
    let mut features = vec![
        road(
            1,
            &[("highway", "residential")],
            &[1, 2],
            &[(100.0, 0.0), (300.0, 0.0)],
        ),
        road(
            2,
            &[("highway", "tertiary")],
            &[2, 3],
            &[(300.0, 0.0), (500.0, 0.0)],
        ),
        rail_at(5, 200.0),
        rail_at(6, 400.0),
    ];
    small_streets(&mut features, RoadLook::Grey);
    let graph = build_graph(&features);
    assert!(!barrier_at(&graph, 200.0), "the street");
    assert!(barrier_at(&graph, 400.0), "the tertiary road");
    // and the two are laid as one road: one chain of the same pieces, no gap, overlay or join at the node
    let (roads, _) = naves_core::roadnet::split_rails(&graph);
    assert_eq!(chains(&roads).len(), 1);
    let net = place_network(&roads, &synthetic_catalog()).unwrap();
    assert!(net.gaps.is_empty(), "{:?}", net.gaps);
    assert!(net.overlays.is_empty(), "{:?}", net.overlays);
    assert_eq!(net.joins_without_junction, []);
    assert!(net.roads.iter().all(|r| r.family == Family::Asf3));
    assert!(net.roads.iter().all(|r| r.kind != PlacedKind::Junction));
    assert_eq!(
        net.roads
            .iter()
            .filter(|r| r.kind == PlacedKind::EndCap)
            .count(),
        2
    );
}

/// The stretches left after the clean-up of these features, and the ways whose parts beside another road were dropped.
fn cleaned(features: &[Feature]) -> (RoadGraph, Vec<i64>) {
    let (graph, report) = netclean::clean_with(&build_graph(features), &|f| f.width_m(), 4.0, &[]);
    let dropped = report
        .sidepaths
        .iter()
        .flat_map(|d| naves_core::roadnet::stretch_ways(&d.stretch))
        .collect();
    (graph, dropped)
}

#[test]
fn a_small_street_directly_beside_a_tertiary_road_is_dropped_as_a_parallel_road() {
    // whichever of the two is the longer: the street gives way
    for (tertiary, street) in [
        ((100.0, 500.0), (150.0, 450.0)),
        ((200.0, 400.0), (100.0, 500.0)),
    ] {
        let mut features = vec![
            road(
                1,
                &[("highway", "tertiary")],
                &[1, 2],
                &[(tertiary.0, 500.0), (tertiary.1, 500.0)],
            ),
            road(
                2,
                &[("highway", "residential")],
                &[3, 4],
                &[(street.0, 507.0), (street.1, 507.0)],
            ),
        ];
        small_streets(&mut features, RoadLook::Grey);
        let (graph, dropped) = cleaned(&features);
        assert_eq!(dropped, [2]);
        assert!(graph.stretches.iter().any(|s| s.made_of() == [1]));
    }
}

#[test]
fn a_tertiary_road_goes_through_a_junction_although_a_small_street_runs_straighter() {
    // the tertiary road bends by 20 degrees at node 2, where a small street goes straight on from its western arm
    let mut features = vec![
        road(
            1,
            &[("highway", "tertiary")],
            &[1, 2],
            &[(100.0, 500.0), (500.0, 500.0)],
        ),
        road(
            2,
            &[("highway", "tertiary")],
            &[2, 3],
            &[(500.0, 500.0), (876.0, 637.0)],
        ),
        road(
            3,
            &[("highway", "residential")],
            &[2, 4],
            &[(500.0, 500.0), (900.0, 500.0)],
        ),
    ];
    small_streets(&mut features, RoadLook::Grey);
    let graph = build_graph(&features);
    let through = chains(&graph)
        .into_iter()
        .find(|c| c.links.len() == 2)
        .unwrap();
    let ways: Vec<Vec<i64>> = through
        .links
        .iter()
        .map(|l| graph.stretches[l.stretch].made_of())
        .collect();
    assert!(!ways.contains(&vec![3]), "{ways:?}");
}

#[test]
fn bridges_roundabouts_and_tunnels_of_streets_become_small_too() {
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
fn the_switch_is_off_and_classify_keeps_streets_wide() {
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
        // 14 m from the lot's edge: within the reach of a 10 m street on a 4 m grid (15 m), beyond that of a 7 m one
        residential(2, &[3, 4], &[(374.0, 100.0), (374.0, 160.0)]),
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
    small_streets(&mut small, RoadLook::Grey);
    let (before, after) = (decide(&features), decide(&small));
    assert_eq!(before, after);
    // the case is not empty: the street 14 m away does pave its car park
    assert!(
        before.iter().any(|(id, class, _)| id == "osm/way/11"
            && *class == naves_core::surface::SurfaceClass::Tarmac),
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
