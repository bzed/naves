// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The road rules of the buildings design (6.6): the small streets, the grey roads inside villages and towns, and how
//! changes are made to the road graph.

#![expect(
    clippy::unwrap_used,
    clippy::panic,
    reason = "test code; failing loudly is the point"
)]

use std::collections::BTreeMap;

use naves_core::buildings::network::{
    ChangedRoad, Extent, Landmark, NarrowBlocks, NetInput, RoadChanges, RoadRule, Served,
    StreetClass, StretchChange, apart_paths, apply, at_lots, changed_roads, cut_driveways,
    dead_ends, driveways, exempt, farm_roads, few_paths, grey_roads, in_colours, narrow_blocks,
    one_piece, service_roads, street_classes, street_net,
};
use naves_core::buildings::{BuildingId, Foot, Role, SideId, Site, feet, groups, roles};
use naves_core::catalog::testing::synthetic_catalog;
use naves_core::catalog::{Family, LineKind, RoadLook};
use naves_core::features::{
    Feature, FeatureKind, SMALL_STREETS_ENABLED, Source, classify, small_streets,
};
use naves_core::flat::{Rect, segment_distance};
use naves_core::heightmap::Heightmap;
use naves_core::lot::{LotArea, LotKind, Paving, Placement, assess, surfaces_with_sources};
use naves_core::netclean;
use naves_core::osm::{OsmWay, OsmWays};
use naves_core::project::Scale;
use naves_core::rail::{RailCrossing, classify_crossings};
use naves_core::roadnet::{RoadGraph, Stretch, build_graph, chains, polyline_length, split_rails};
use naves_core::roadplace::{PlacedKind, place_network};
use proptest::prelude::*;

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
        small_streets(&mut features);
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
    small_streets(&mut features);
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
        small_streets(&mut features);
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
    small_streets(&mut features);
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
    small_streets(&mut small);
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

/// One metre on the map for each real metre.
const FULL: Scale = Scale {
    horizontal: 1.0,
    height: 1.0,
};

/// Buildings of 10 m (east and west) by 8 m with their centres at these places of the map.
fn sites_at(places: impl IntoIterator<Item = (f64, f64)>) -> Vec<Site> {
    places
        .into_iter()
        .zip(1..)
        .map(|(centre, id)| Site {
            id: BuildingId::Way(id),
            rect: Rect {
                centre,
                along: (1.0, 0.0),
                half: (5.0, 4.0),
            },
            long_m: 10.0,
            area_m2: 80.0,
            tags: BTreeMap::new(),
            around: None,
            farmyard: None,
            setting: naves_core::buildings::Setting::default(),
            inside: Vec::new(),
        })
        .collect()
}

/// A row of buildings 20 m north of the line y = 500, so 40 m around them the line is inside from 36.66 m before the
/// first wall to 36.66 m behind the last.
fn row(from: i32, to: i32) -> impl Iterator<Item = (f64, f64)> {
    (from..=to).step_by(20).map(|x| (f64::from(x), 520.0))
}

/// The village of most of these tests: the line y = 500 is inside it from 258.34 to 741.66.
fn village() -> Vec<Site> {
    sites_at(row(300, 700))
}

const IN: f64 = 295.0 - 36.660_605_559_646_72;
const OUT: f64 = 705.0 + 36.660_605_559_646_72;

fn way(id: i64, highway: &str, nodes: &[i64], points: &[(f64, f64)]) -> Feature {
    road(id, &[("highway", highway)], nodes, points)
}

/// The roads of `features` with the streets made small, before and after the grey rule.
fn greyed_at(features: &[Feature], sites: &[Site], scale: &Scale) -> (RoadGraph, RoadGraph) {
    let mut features = features.to_vec();
    small_streets(&mut features);
    let graph = build_graph(&features);
    let mut changes = RoadChanges::default();
    grey_roads(&graph, sites, &groups(sites, scale), scale, &mut changes);
    let (roads, _) = split_rails(&graph);
    let after = apply(&roads, &changes);
    (roads, after)
}

fn greyed(features: &[Feature], sites: &[Site]) -> RoadGraph {
    greyed_at(features, sites, &FULL).1
}

/// The colours of a road along the line y = 500 from west to east: where each part starts and ends, and whether it is
/// grey.
fn along_x(graph: &RoadGraph) -> Vec<(f64, f64, bool)> {
    let mut parts: Vec<(f64, f64, bool)> = graph
        .stretches
        .iter()
        .map(|s| {
            let (a, b) = (s.points.first().unwrap().0, s.points.last().unwrap().0);
            (a.min(b), a.max(b), s.look == RoadLook::Grey)
        })
        .collect();
    parts.sort_by(|a, b| a.0.total_cmp(&b.0));
    parts
}

fn assert_parts(graph: &RoadGraph, wanted: &[(f64, f64, bool)]) {
    let found = along_x(graph);
    assert!(
        found.len() == wanted.len()
            && found.iter().zip(wanted).all(|(f, w)| {
                (f.0 - w.0).abs() < 1e-6 && (f.1 - w.1).abs() < 1e-6 && f.2 == w.2
            }),
        "{found:?} instead of {wanted:?}"
    );
}

fn straight(highway: &str, from: f64, to: f64) -> Vec<Feature> {
    vec![way(1, highway, &[1, 2], &[(from, 500.0), (to, 500.0)])]
}

#[test]
fn every_7_m_road_in_a_village_is_grey() {
    for highway in [
        "residential",
        "living_street",
        "service",
        "tertiary",
        "unclassified",
    ] {
        let at = [(300.0, 500.0), (450.0, 500.0), (700.0, 500.0)];
        let mut features = vec![way(1, highway, &[1, 3, 2], &at)];
        // a side street of 30 m is inside as well, however short
        features.push(way(2, highway, &[3, 4], &[(450.0, 500.0), (450.0, 470.0)]));
        let after = greyed(&features, &village());
        assert_eq!(after.stretches.len(), 3, "{highway}: nothing is split");
        assert!(
            after.stretches.iter().all(|s| s.look == RoadLook::Grey),
            "{highway}: {after:?}"
        );
    }
    // the other families have no grey pieces
    for highway in ["secondary", "track"] {
        let (before, after) = greyed_at(&straight(highway, 0.0, 1000.0), &village(), &FULL);
        assert_eq!(before, after, "{highway}");
    }
}

#[test]
fn a_tertiary_road_in_a_town_keeps_its_rank_and_barriers() {
    let mut features = straight("tertiary", 300.0, 700.0);
    // a longer street made small crosses it, and a railway
    features.push(way(
        2,
        "residential",
        &[3, 4],
        &[(400.0, 0.0), (400.0, 900.0)],
    ));
    features.push(rail_at(5, 600.0));
    features[2].points = vec![(600.0, 400.0), (600.0, 600.0)];
    // 126 buildings: a town
    let town = sites_at(
        (0..6).flat_map(|k| row(300, 700).map(move |(x, y)| (x, y + 20.0 * f64::from(k)))),
    );
    small_streets(&mut features);
    let graph = build_graph(&features);
    let found = groups(&town, &FULL);
    assert_eq!(found[0].kind, naves_core::buildings::GroupKind::Town);
    let mut changes = RoadChanges::default();
    grey_roads(&graph, &town, &found, &FULL, &mut changes);
    let (roads, rails) = split_rails(&graph);
    let after = apply(&roads, &changes);
    let of = |graph: &RoadGraph, way: i64| -> Stretch {
        graph
            .stretches
            .iter()
            .find(|s| s.made_of() == [way])
            .unwrap()
            .clone()
    };
    assert_eq!(of(&after, 1).look, RoadLook::Grey);
    // only the colour is another one
    let mut brown = of(&after, 1);
    brown.look = RoadLook::Own;
    assert_eq!(brown, of(&roads, 1));
    let first = &chains(&after)[0];
    assert_eq!(after.stretches[first.links[0].stretch].made_of(), [1]);
    assert!(barrier_at(
        &naves_core::roadnet::join_rails(&after, &rails),
        600.0
    ));
}

#[test]
fn a_7_m_road_outside_stays_brown() {
    // 45 m from the walls of the village
    let mut far = straight("residential", 300.0, 700.0);
    for p in &mut far[0].points {
        p.1 = 471.0;
    }
    let (before, after) = greyed_at(&far, &village(), &FULL);
    assert_eq!(before, after);
    assert!(after.stretches[0].small_street && after.stretches[0].look == RoadLook::Own);
    // a farm of 8 is no village
    let (before, after) = greyed_at(
        &straight("tertiary", 300.0, 700.0),
        &sites_at(row(400, 540)),
        &FULL,
    );
    assert_eq!(before, after);
    // and without any building everything is brown
    let (before, after) = greyed_at(&straight("tertiary", 300.0, 700.0), &[], &FULL);
    assert_eq!(before, after);
}

#[test]
fn a_road_is_split_at_the_edge_of_the_village() {
    let (before, after) = greyed_at(&straight("tertiary", 0.0, 1000.0), &village(), &FULL);
    assert_parts(
        &after,
        &[(0.0, IN, false), (IN, OUT, true), (OUT, 1000.0, false)],
    );
    // two new nodes above all others, in the order along the stretch, each with the two parts that meet there
    let nodes: Vec<(i64, usize)> = after
        .crossings
        .iter()
        .map(|c| (c.node, c.stretches.len()))
        .collect();
    assert_eq!(nodes, [(3, 2), (4, 2)]);
    let ids: Vec<&str> = after.stretches.iter().map(|s| s.id.as_str()).collect();
    assert_eq!(ids, ["1:1-2", "1:1-2/look1", "1:1-2/look2"]);
    assert!(after.stretches.iter().all(|s| s.start < s.end));
    // the parts are one road: one chain, that the clean-up leaves in its three colours
    assert_eq!(chains(&after).len(), 1);
    let (cleaned, report) = netclean::clean_with(&after, &|f| f.width_m(), 4.0, &[]);
    assert_eq!(cleaned, after);
    assert!(report.merged.is_empty() && report.not_merged.is_empty() && report.stubs.is_empty());
    // and it is laid piece by piece like the road that is not split
    let catalog = synthetic_catalog();
    let (whole, split) = (
        place_network(&before, &catalog).unwrap(),
        place_network(&after, &catalog).unwrap(),
    );
    assert!(split.gaps.is_empty() && split.overlays.is_empty());
    assert_eq!(split.joins_without_junction, []);
    let places = |net: &naves_core::roadplace::PlacedNetwork| {
        net.roads
            .iter()
            .map(|r| (r.kind, r.origin))
            .collect::<Vec<_>>()
    };
    assert_eq!(places(&whole), places(&split));
    assert!(split.roads.iter().any(|r| r.model.contains("sakhal")));
    assert!(split.roads.iter().any(|r| !r.model.contains("sakhal")));
}

#[test]
fn inside_is_40_real_metres_from_the_wall_at_any_scale() {
    // at 1:2 the buildings keep their size and stand half as far apart; the edge is the same real place
    let half = Scale {
        horizontal: 0.5,
        height: 0.5,
    };
    let sites: Vec<Site> = village()
        .into_iter()
        .map(|mut s| {
            s.rect.centre = (s.rect.centre.0 / 2.0, s.rect.centre.1 / 2.0);
            s
        })
        .collect();
    let features = [way(1, "tertiary", &[1, 2], &[(0.0, 250.0), (500.0, 250.0)])];
    let (_, after) = greyed_at(&features, &sites, &half);
    assert_parts(
        &after,
        &[
            (0.0, IN / 2.0, false),
            (IN / 2.0, OUT / 2.0, true),
            (OUT / 2.0, 500.0, false),
        ],
    );
}

#[test]
fn an_edge_near_the_end_of_a_stretch_moves_to_the_end() {
    // 18 m of the village's edge are cut off at the west, 18 m are left over at the east
    assert_parts(
        &greyed(&straight("tertiary", 240.0, 760.0), &village()),
        &[(240.0, 760.0, true)],
    );
    // the same at a crossing in the middle of the road, from both sides of it
    for at in [IN - 20.0, IN + 20.0] {
        let features = [
            way(1, "tertiary", &[1, 2], &[(0.0, 500.0), (at, 500.0)]),
            way(2, "tertiary", &[2, 3], &[(at, 500.0), (700.0, 500.0)]),
            way(3, "track", &[2, 4], &[(at, 500.0), (at, 300.0)]),
        ];
        let after = greyed(&features, &village());
        assert_eq!(after.stretches.len(), 3);
        let looks: Vec<RoadLook> = after.stretches.iter().map(|s| s.look).collect();
        assert_eq!(looks, [RoadLook::Own, RoadLook::Grey, RoadLook::Own]);
    }
}

#[test]
fn a_short_gap_between_two_places_is_grey_and_a_long_one_brown() {
    let two = |second: i32| sites_at(row(100, 300).chain(row(second, second + 200)));
    let road = straight("tertiary", 70.0, 1000.0);
    // 105 m between the parts inside
    let after = greyed(&road, &two(480));
    assert_parts(
        &after,
        &[
            (70.0, 685.0 + OUT - 705.0, true),
            (685.0 + OUT - 705.0, 1000.0, false),
        ],
    );
    // 197 m
    assert_eq!(along_x(&greyed(&road, &two(580))).len(), 2);
    // 217 m
    assert_eq!(along_x(&greyed(&road, &two(600))).len(), 4);
    // the gap counts along the road, also where a track joins in the middle of it
    let mut crossed = vec![
        way(1, "tertiary", &[1, 2], &[(70.0, 500.0), (390.0, 500.0)]),
        way(2, "tertiary", &[2, 3], &[(390.0, 500.0), (720.0, 500.0)]),
    ];
    crossed.push(way(3, "track", &[2, 4], &[(390.0, 500.0), (390.0, 300.0)]));
    let after = greyed(&crossed, &two(480));
    let grey = |way| {
        after
            .stretches
            .iter()
            .filter(|s| s.made_of() == [way])
            .all(|s| s.look == RoadLook::Grey)
    };
    assert_eq!(after.stretches.len(), 3);
    assert!(grey(1) && grey(2) && !grey(3));
}

#[test]
fn a_part_that_is_short_stays_brown() {
    // a village north of the road that comes within 40 m of it over 45 m only
    let north = sites_at((0..12).map(|k| (500.0, 540.0 + 20.0 * f64::from(k))));
    let (before, after) = greyed_at(&straight("tertiary", 0.0, 1000.0), &north, &FULL);
    assert_eq!(before, after);
    // the same part is grey where it is most of a short road
    let after = greyed(&straight("tertiary", 480.0, 530.0), &north);
    assert_parts(&after, &[(480.0, 530.0, true)]);
}

/// Whether each stretch of a way is grey, in the order of the graph.
fn grey_of(graph: &RoadGraph, way: i64) -> Vec<bool> {
    let own = graph.stretches.iter().filter(|s| s.made_of() == [way]);
    own.map(|s| s.look == RoadLook::Grey).collect()
}

#[test]
fn a_short_brown_rest_at_the_end_of_a_grey_road_is_grey() {
    // 48 m behind the edge the road ends, 52 m behind it
    let after = greyed(&straight("tertiary", 300.0, OUT + 48.0), &village());
    assert_parts(&after, &[(300.0, OUT + 48.0, true)]);
    let after = greyed(&straight("tertiary", 300.0, OUT + 52.0), &village());
    assert_parts(&after, &[(300.0, OUT, true), (OUT, OUT + 52.0, false)]);
    // at both ends
    let after = greyed(&straight("tertiary", IN - 40.0, OUT + 40.0), &village());
    assert_parts(&after, &[(IN - 40.0, OUT + 40.0, true)]);
    // each end is judged on its own: a road that comes from outside and ends right behind the village
    let after = greyed(&straight("tertiary", 0.0, OUT + 48.0), &village());
    assert_parts(&after, &[(0.0, IN, false), (IN, OUT + 48.0, true)]);
    let after = greyed(&straight("tertiary", IN - 48.0, 1000.0), &village());
    assert_parts(&after, &[(IN - 48.0, OUT, true), (OUT, 1000.0, false)]);
    // and one that goes through two places
    let two = sites_at(row(100, 300).chain(row(600, 800)));
    let end = OUT + 148.0;
    let parts = along_x(&greyed(&straight("tertiary", 0.0, end), &two));
    assert_eq!(
        parts.iter().map(|p| p.2).collect::<Vec<_>>(),
        [false, true, false, true]
    );
    assert_eq!(parts.last().map(|p| p.1), Some(end));
    // it ends on a main road, or on a brown road that goes by
    let end = OUT + 48.0;
    for highway in ["primary", "tertiary"] {
        let mut features = straight("tertiary", 300.0, end);
        let by = [(end, 200.0), (end, 500.0), (end, 800.0)];
        features.push(way(2, highway, &[5, 2, 6], &by));
        let after = greyed(&features, &village());
        assert_eq!(grey_of(&after, 1), [true], "{highway}");
        assert!(!grey_of(&after, 2).contains(&true), "{highway}");
    }
}

#[test]
fn a_short_brown_rest_stays_where_the_road_goes_on_brown() {
    let end = OUT + 48.0;
    let first = way(1, "tertiary", &[1, 2], &[(300.0, 500.0), (end, 500.0)]);
    // through a plain node: over a bridge, straight on or round a corner that is no through road
    let bridge = [("highway", "tertiary"), ("bridge", "yes")];
    for to in [(end + 200.0, 500.0), (end - 60.0, 300.0)] {
        let on = road(2, &bridge, &[2, 3], &[(end, 500.0), to]);
        let after = greyed(&[first.clone(), on], &village());
        assert_eq!(grey_of(&after, 1), [true, false], "{to:?}");
        assert_eq!(grey_of(&after, 2), [false]);
    }
    // as the through road at a crossing
    let on = way(
        2,
        "tertiary",
        &[2, 3],
        &[(end, 500.0), (end + 200.0, 500.0)],
    );
    let track = way(3, "track", &[2, 4], &[(end, 500.0), (end, 300.0)]);
    let after = greyed(&[first, on, track], &village());
    assert_eq!(grey_of(&after, 1), [true, false]);
    assert_eq!(grey_of(&after, 2), [false]);
}

/// Two places with a gap of 105 m in the middle of the road along y = 500, which is grey all the same, and a road of
/// 40 m from the middle of the gap to the south. Nothing of that one is inside.
fn road_from_a_gap() -> (Vec<Site>, Vec<Feature>) {
    let sites = sites_at(row(100, 300).chain(row(480, 680)));
    let along = [(100.0, 500.0), (390.0, 500.0), (700.0, 500.0)];
    let features = vec![
        way(1, "tertiary", &[1, 2, 3], &along),
        way(2, "service", &[2, 4], &[(390.0, 500.0), (390.0, 460.0)]),
    ];
    (sites, features)
}

#[test]
fn a_short_road_has_the_colour_of_the_roads_it_joins() {
    let (sites, features) = road_from_a_gap();
    let across = |highway| {
        let line = [(350.0, 460.0), (390.0, 460.0), (430.0, 460.0)];
        way(3, highway, &[5, 4, 6], &line)
    };
    let colour = |more: &[Feature], reversed: bool| {
        let mut all = [&features, more].concat();
        if reversed {
            all.reverse();
        }
        let after = greyed(&all, &sites);
        assert!(!grey_of(&after, 1).contains(&false));
        grey_of(&after, 2)
    };
    for reversed in [false, true] {
        // a dead end, and one that ends on a road of another family
        assert_eq!(colour(&[], reversed), [true]);
        assert_eq!(colour(&[across("track")], reversed), [true]);
        assert_eq!(colour(&[across("primary")], reversed), [true]);
        // one that joins a brown road at the other end
        assert_eq!(colour(&[across("tertiary")], reversed), [false]);
    }
    // a road of 60 m is no short one
    let mut long = features.clone();
    long[1].points[1].1 = 440.0;
    assert_eq!(grey_of(&greyed(&long, &sites), 2), [false]);
    // a road kept as drawn does not change
    let mut held = features.clone();
    held[1] = road(
        2,
        &[("highway", "service"), ("naves:keep", "yes")],
        &[2, 4],
        &[(390.0, 500.0), (390.0, 460.0)],
    );
    assert_eq!(grey_of(&greyed(&held, &sites), 2), [false]);
}

#[test]
fn a_short_road_between_two_grey_roads_is_grey() {
    let (_, mut features) = road_from_a_gap();
    let rows = row(100, 300).chain(row(480, 680));
    let sites = sites_at(rows.flat_map(|(x, y)| [(x, y), (x, 440.0)]));
    let along = [(100.0, 460.0), (390.0, 460.0), (700.0, 460.0)];
    features.push(way(3, "tertiary", &[5, 4, 6], &along));
    let after = greyed(&features, &sites);
    assert!(after.stretches.iter().all(|s| s.look == RoadLook::Grey));
}

#[test]
fn a_short_grey_road_on_a_brown_one_is_brown() {
    // the road along y = 470 is 46 m from the walls; 24 m of its side road of 30 m are inside
    let along = [(100.0, 470.0), (500.0, 470.0), (900.0, 470.0)];
    let features = [
        way(1, "tertiary", &[1, 2, 3], &along),
        way(2, "service", &[2, 4], &[(500.0, 470.0), (500.0, 500.0)]),
    ];
    let after = greyed(&features, &village());
    assert!(after.stretches.iter().all(|s| s.look == RoadLook::Own));
    // one that nothing joins is grey
    let after = greyed(&features[1..], &village());
    assert_eq!(grey_of(&after, 2), [true]);
}

/// A road with a special part from `from` to `to`.
fn with_part(tag: (&str, &str), from: f64, to: f64) -> Vec<Feature> {
    vec![
        way(1, "tertiary", &[1, 2], &[(0.0, 500.0), (from, 500.0)]),
        road(
            2,
            &[("highway", "tertiary"), tag],
            &[2, 3],
            &[(from, 500.0), (to, 500.0)],
        ),
        way(3, "tertiary", &[3, 4], &[(to, 500.0), (700.0, 500.0)]),
    ]
}

#[test]
fn a_bridge_a_tunnel_or_a_roundabout_across_the_edge_is_of_one_colour() {
    for tag in [
        ("bridge", "yes"),
        ("tunnel", "yes"),
        ("junction", "roundabout"),
    ] {
        // most of it is inside: the colour changes at its western end
        let after = greyed(&with_part(tag, 200.0, 330.0), &village());
        assert_parts(
            &after,
            &[
                (0.0, 200.0, false),
                (200.0, 330.0, true),
                (330.0, 700.0, true),
            ],
        );
        // most of it is outside: at its eastern end
        let after = greyed(&with_part(tag, 170.0, 300.0), &village());
        assert_parts(
            &after,
            &[
                (0.0, 170.0, false),
                (170.0, 300.0, false),
                (300.0, 700.0, true),
            ],
        );
    }
    // and a change that names a part of one is taken the same way
    let (graph, _) = greyed_at(&with_part(("bridge", "yes"), 200.0, 330.0), &[], &FULL);
    let bridge = &graph.stretches[1];
    assert!(bridge.bridge);
    for (part, look) in [
        ((60.0, 130.0), RoadLook::Grey),
        ((70.0, 130.0), RoadLook::Own),
    ] {
        let after = apply(&graph, &grey_part(&bridge.id, part));
        assert_eq!(after.stretches.len(), 3);
        assert_eq!(after.stretches[1].look, look);
    }
}

fn grey_part(id: &str, part: (f64, f64)) -> RoadChanges {
    changes([(
        id,
        StretchChange {
            grey: vec![part],
            ..StretchChange::default()
        },
    )])
}

fn changes<const N: usize>(list: [(&str, StretchChange); N]) -> RoadChanges {
    RoadChanges {
        stretches: list
            .into_iter()
            .map(|(id, change)| (id.to_string(), change))
            .collect(),
        ..RoadChanges::default()
    }
}

/// `n` points of a circle around `centre` from `from` to `to` degrees, counter-clockwise from east.
fn arc(centre: (f64, f64), radius: f64, from: f64, to: f64, n: u32) -> Vec<(f64, f64)> {
    (0..=n)
        .map(|k| {
            let a = (from + (to - from) * f64::from(k) / f64::from(n)).to_radians();
            (centre.0 + radius * a.cos(), centre.1 + radius * a.sin())
        })
        .collect()
}

#[test]
fn a_ring_on_the_edge_is_of_one_colour() {
    let ring = |x: f64| {
        let tags = [("highway", "tertiary"), ("junction", "roundabout")];
        // the roads join in the west and the east, so the northern and the southern half are two stretches
        vec![
            way(1, "tertiary", &[1, 2], &[(0.0, 500.0), (x - 15.0, 500.0)]),
            road(2, &tags, &[3, 9, 2], &arc((x, 500.0), 15.0, 0.0, 180.0, 2)),
            road(
                3,
                &tags,
                &[2, 10, 3],
                &arc((x, 500.0), 15.0, 180.0, 360.0, 2),
            ),
            way(4, "tertiary", &[3, 4], &[(x + 15.0, 500.0), (700.0, 500.0)]),
        ]
    };
    for (x, look) in [(IN + 8.0, RoadLook::Grey), (IN - 4.0, RoadLook::Own)] {
        let after = greyed(&ring(x), &village());
        assert_eq!(after.stretches.len(), 4);
        for s in after.stretches.iter().filter(|s| s.roundabout) {
            assert_eq!(s.look, look, "{x}");
        }
    }
}

#[test]
fn the_colour_does_not_change_on_a_level_crossing() {
    for (rail, edge) in [(262.0, 252.0), (255.0, 265.0)] {
        let mut features = straight("tertiary", 0.0, 700.0);
        let mut line = rail_at(5, rail);
        line.points = vec![(rail, 400.0), (rail, 600.0)];
        features.push(line);
        assert_parts(
            &greyed(&features, &village()),
            &[(0.0, edge, false), (edge, 700.0, true)],
        );
    }
}

#[test]
fn a_loop_that_leaves_the_village_is_split_and_a_small_one_is_not() {
    // both start and end at the node of the crossing in the village
    let with_loop = |radius: f64| {
        let mut round = arc((400.0, 500.0 - radius), radius, 90.0, 450.0, 36);
        round.push(round[0]);
        round.remove(36);
        let mut nodes: Vec<i64> = (100..136).collect();
        nodes[0] = 2;
        nodes.push(2);
        vec![
            way(1, "tertiary", &[1, 2], &[(300.0, 500.0), (400.0, 500.0)]),
            way(2, "tertiary", &nodes, &round),
        ]
    };
    let (before, after) = greyed_at(&with_loop(100.0), &village(), &FULL);
    assert_eq!((before.stretches.len(), after.stretches.len()), (2, 4));
    assert_eq!(netclean::components(&after), 1);
    let looks: Vec<RoadLook> = after.stretches.iter().map(|s| s.look).collect();
    let (grey, brown) = (RoadLook::Grey, RoadLook::Own);
    assert_eq!(looks, [grey, grey, brown, grey]);
    // a small one can still become a plain end of the road (`collapse_small_rings`)
    let after = greyed(&with_loop(25.0), &village());
    assert_eq!(after.stretches.len(), 2);
}

#[test]
fn an_edge_next_to_a_point_of_the_line_is_put_on_it() {
    // 0.3 m from the edge the road bends; the clean-up takes out a point so near to the end of a stretch
    for bend in [OUT - 0.3, OUT + 0.3] {
        let line = [(300.0, 500.0), (bend, 500.0), (1000.0, 530.0)];
        let features = [way(1, "tertiary", &[1, 2, 3], &line)];
        let after = greyed(&features, &village());
        assert_eq!(grey_of(&after, 1), [true, false]);
        let (cleaned, _) = netclean::clean_with(&after, &|f| f.width_m(), 4.0, &[]);
        let points: Vec<_> = cleaned.stretches.iter().map(|s| s.points.clone()).collect();
        // the second part runs from the lower node, the end of the road, to the new one
        assert_eq!(points, [vec![line[0], line[1]], vec![line[2], line[1]]]);
    }
}

/// A road with a bend, brown for 300 m, grey and brown again, whose ids run against the line for some parts.
fn in_three_colours() -> (RoadGraph, RoadGraph) {
    let line = [(0.0, 500.0), (500.0, 500.0), (1000.0, 600.0)];
    let mut feature = way(1, "tertiary", &[1, 3, 2], &line);
    if let FeatureKind::Road { paving, .. } = &mut feature.kind {
        *paving = Some(Paving::Paved);
    }
    let graph = greyed_at(&[feature], &[], &FULL).0;
    let split = apply(&graph, &grey_part("1:1-2", (300.0, 700.0)));
    assert_eq!(split.stretches.len(), 3);
    (graph, split)
}

#[test]
fn a_road_split_for_its_colour_is_put_together_and_split_again() {
    let (graph, split) = in_three_colours();
    let (whole, colours) = one_piece(&split);
    let (was, now) = (&graph.stretches[0], &whole.stretches[0]);
    assert_eq!(whole.stretches.len(), 1);
    assert!((was.paved_m - now.paved_m).abs() < 1e-6 && was.paved_m > 1000.0);
    let same = naves_core::roadnet::Stretch {
        paved_m: was.paved_m,
        ..now.clone()
    };
    assert_eq!(&same, was);
    let looks = |graph: &RoadGraph| {
        let parts = along_x(graph).into_iter();
        parts
            .map(|(a, b, grey)| (a.round(), b.round(), grey))
            .collect::<Vec<_>>()
    };
    assert_eq!(looks(&in_colours(&whole, &colours)), looks(&split));
    // the line moved a little, and its end is another place
    let mut moved = whole.clone();
    for p in &mut moved.stretches[0].points {
        p.1 += 4.0;
    }
    moved.stretches[0].points[0].0 = 3.0;
    let after = in_colours(&moved, &colours);
    let found = looks(&after);
    assert_eq!(found.len(), 3);
    assert_eq!((found[0].0, found[2].1), (3.0, 1000.0));
    assert_eq!(
        found.iter().map(|p| p.2).collect::<Vec<_>>(),
        [false, true, false]
    );
    assert!((found[0].1 - 300.0).abs() < 5.0, "{found:?}");
    // a part of it was cut out: what is left keeps its colours
    let mut cut = moved;
    let mut rest = cut.stretches[0].clone();
    rest.id = "1:1-2/part1".to_string();
    rest.points = vec![(600.0, 520.0), (1000.0, 600.0)];
    (rest.start, rest.end) = (9, 2);
    cut.stretches[0].points = vec![(0.0, 500.0), (200.0, 500.0)];
    cut.stretches[0].end = 8;
    cut.stretches.push(rest);
    let after = in_colours(&cut, &colours);
    let greys: Vec<bool> = along_x(&after).iter().map(|p| p.2).collect();
    assert_eq!(greys, [false, true, false]);
}

/// A 7 m road along `line` split at its grey parts. A line that ends where it starts is a loop.
fn split_at(line: &[(f64, f64)], grey: &[(f64, f64)]) -> RoadGraph {
    let mut nodes: Vec<i64> = (1..).take(line.len()).collect();
    if line.first() == line.last() {
        *nodes.last_mut().unwrap() = 1;
    }
    let graph = greyed_at(&[way(1, "tertiary", &nodes, line)], &[], &FULL).0;
    let [road] = &graph.stretches[..] else {
        panic!("one road: {graph:?}");
    };
    let change = StretchChange {
        grey: grey.to_vec(),
        ..StretchChange::default()
    };
    let split = apply(&graph, &changes([(road.id.as_str(), change)]));
    assert!(split.stretches.len() > 1);
    split
}

/// The length of each part of the road and whether it is grey, in the order along it.
fn parts_of(graph: &RoadGraph) -> Vec<(f64, bool)> {
    let part = |s: &Stretch| (polyline_length(&s.points), s.look == RoadLook::Grey);
    graph.stretches.iter().map(part).collect()
}

/// Puts a split road together, moves it with `moved` and splits it again: every part is grey or brown as before and as
/// long as before but for `slack` metres.
fn assert_round_trip(split: &RoadGraph, moved: impl Fn((f64, f64)) -> (f64, f64), slack: f64) {
    let (mut whole, colours) = one_piece(split);
    assert_eq!(whole.stretches.len(), 1, "{whole:?}");
    for p in whole.stretches.iter_mut().flat_map(|s| &mut s.points) {
        *p = moved(*p);
    }
    let (was, now) = (parts_of(split), parts_of(&in_colours(&whole, &colours)));
    assert_eq!(was.len(), now.len(), "{was:?} became {now:?}");
    for (a, b) in was.iter().zip(&now) {
        let same = a.1 == b.1 && (a.0 - b.0).abs() <= slack;
        assert!(same, "{was:?} became {now:?}");
    }
}

#[test]
fn a_loop_keeps_its_colours() {
    let ring = [
        (0.0, 0.0),
        (200.0, 0.0),
        (200.0, 200.0),
        (0.0, 200.0),
        (0.0, 0.0),
    ];
    for grey in [
        // around the node where it starts and ends, on one side of it only, and away from it
        &[(0.0, 150.0), (700.0, 800.0)][..],
        &[(0.0, 150.0)],
        &[(700.0, 800.0)],
        &[(150.0, 650.0)],
    ] {
        let split = split_at(&ring, grey);
        assert_round_trip(&split, |p| p, 1e-6);
        // every side moved out by 4 m, and all of it to one side
        let out = |v: f64| 100.0 + (v - 100.0) * 1.04;
        assert_round_trip(&split, |p| (out(p.0), out(p.1)), 32.0);
        assert_round_trip(&split, |p| (p.0 + 4.0, p.1 + 3.0), 11.0);
    }
}

#[test]
fn a_road_that_passes_near_itself_keeps_its_colours() {
    // it comes back 8 m beside itself; moved 5 m, its first leg is nearer to where the edge on the second one was
    let back = [(0.0, 0.0), (400.0, 0.0), (400.0, 8.0), (0.0, 8.0)];
    // it crosses itself, on a bridge or in the drawing, right where the colour changes
    let over = [
        (0.0, 0.0),
        (300.0, 0.0),
        (300.0, 100.0),
        (150.0, 100.0),
        (150.0, -200.0),
    ];
    for (line, grey) in [
        (&back[..], (500.0, 808.0)),
        (&back, (100.0, 500.0)),
        (&over, (650.0, 850.0)),
        (&over, (150.0, 650.0)),
    ] {
        let split = split_at(line, &[grey]);
        assert_round_trip(&split, |p| p, 1e-6);
        assert_round_trip(&split, |p| (p.0, p.1 + 5.0), 11.0);
        assert_round_trip(&split, |p| (p.0 + 3.0, p.1 - 5.0), 11.0);
    }
}

#[test]
fn a_grey_part_without_a_finite_end_is_left_out() {
    let (graph, _) = greyed_at(&straight("tertiary", 0.0, 1000.0), &[], &FULL);
    for bad in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        for part in [(bad, 500.0), (500.0, bad), (bad, bad)] {
            assert_eq!(apply(&graph, &grey_part("1:1-2", part)), graph, "{part:?}");
            // the others stay
            let mut both = grey_part("1:1-2", (700.0, 1000.0));
            let change = both.stretches.get_mut("1:1-2").unwrap();
            change.grey.insert(0, part);
            assert_parts(
                &apply(&graph, &both),
                &[(0.0, 700.0, false), (700.0, 1000.0, true)],
            );
        }
    }
}

#[test]
fn only_a_road_that_changes_nothing_but_its_colour_is_put_together() {
    // nothing is split
    let (graph, split) = in_three_colours();
    assert_eq!(one_piece(&graph).0, graph);
    assert_eq!(in_colours(&graph, &one_piece(&graph).1), graph);
    // another road joins where two parts meet
    let mut joined = split.clone();
    let mut other = graph.stretches[0].clone();
    other.id = "7:3-9".to_string();
    (other.start, other.end) = (3, 9);
    joined.stretches.push(other);
    assert_eq!(one_piece(&joined).0, joined);
    // one part was changed alone
    let mut held = split.clone();
    held.stretches[1].held = true;
    assert_eq!(one_piece(&held).0, held);
    // one part is gone
    let mut gone = split;
    gone.stretches.remove(1);
    assert_eq!(one_piece(&gone).0, gone);
}

#[test]
fn an_edge_is_not_put_in_a_hairpin() {
    // the road turns back within a few metres right at the edge
    let features = [way(
        1,
        "tertiary",
        &[1, 2, 3],
        &[(500.0, 501.0), (IN, 500.0), (700.0, 499.0)],
    )];
    let west = sites_at((0..12).map(|k| (IN - 45.0, 500.0 + 20.0 * f64::from(k))));
    let mut west_too = west.clone();
    for site in &mut west_too {
        // so near that only the few metres around the bend are inside
        site.rect.centre.0 += 40.0;
    }
    for sites in [west, west_too] {
        let after = greyed(&features, &sites);
        assert_eq!(chains(&after).len(), 1, "{:?}", along_x(&after));
    }
}

#[test]
fn a_kept_road_is_untouched() {
    let held = [road(
        1,
        &[("highway", "tertiary"), ("naves:keep", "yes")],
        &[1, 2],
        &[(0.0, 500.0), (1000.0, 500.0)],
    )];
    let (before, after) = greyed_at(&held, &village(), &FULL);
    assert_eq!(before, after);
    // no rule may change it, whatever it says
    let all = StretchChange {
        gravel: Some(RoadRule::FarmRoad),
        extent: Some((RoadRule::ServiceRoad, Extent::Remove)),
        grey: vec![(0.0, 500.0)],
    };
    assert_eq!(apply(&before, &changes([("1:1-2", all)])), before);
}

#[test]
fn no_changes_is_the_same_graph() {
    let (graph, _) = greyed_at(&with_part(("bridge", "yes"), 200.0, 330.0), &[], &FULL);
    assert_eq!(apply(&graph, &RoadChanges::default()), graph);
    // changes that name no stretch are ignored, and so are empty ones
    let changes = changes([
        (
            "7:1-2",
            StretchChange {
                extent: Some((RoadRule::ServiceRoad, Extent::Remove)),
                ..StretchChange::default()
            },
        ),
        ("1:1-2", StretchChange::default()),
    ]);
    assert_eq!(apply(&graph, &changes), graph);
}

fn gravel(extent: Option<Extent>) -> StretchChange {
    StretchChange {
        gravel: Some(RoadRule::FarmRoad),
        extent: extent.map(|e| (RoadRule::ServiceRoad, e)),
        grey: vec![(100.0, 300.0)],
    }
}

#[test]
fn a_gravel_road_is_no_small_street_and_has_no_look() {
    let (graph, _) = greyed_at(&straight("residential", 0.0, 400.0), &[], &FULL);
    let after = apply(&graph, &changes([("1:1-2", gravel(None))]));
    let [s] = &after.stretches[..] else {
        panic!("the grey part splits nothing: {after:?}");
    };
    assert_eq!((s.family, s.small_street), (Family::Grav, false));
    assert_eq!(s.look, RoadLook::Own);
    assert_eq!(s.points, graph.stretches[0].points);
}

#[test]
fn a_gravel_road_ranks_as_gravel() {
    // the longer of the two streets becomes gravel and gives way to the other one
    let features = [
        way(1, "residential", &[1, 2], &[(0.0, 0.0), (900.0, 0.0)]),
        way(2, "residential", &[3, 4], &[(0.0, 50.0), (100.0, 50.0)]),
    ];
    let (graph, _) = greyed_at(&features, &[], &FULL);
    let order = |graph: &RoadGraph| -> Vec<Vec<i64>> {
        let ways = |c: &naves_core::roadnet::Chain| graph.stretches[c.links[0].stretch].made_of();
        chains(graph).iter().map(ways).collect()
    };
    assert_eq!(order(&graph), [[1], [2]]);
    let after = apply(&graph, &changes([("1:1-2", gravel(None))]));
    assert_eq!(order(&after), [[2], [1]]);
}

#[test]
fn a_road_is_cut_and_made_gravel_at_once() {
    let features = [
        road(
            1,
            &[("highway", "service"), ("surface", "asphalt")],
            &[1, 2],
            &[(0.0, 0.0), (400.0, 0.0)],
        ),
        way(2, "tertiary", &[1, 3], &[(0.0, 0.0), (0.0, 200.0)]),
        way(3, "tertiary", &[2, 4], &[(400.0, 0.0), (400.0, 200.0)]),
    ];
    let (graph, _) = greyed_at(&features, &[], &FULL);
    let cut = |from_m, to_m| gravel(Some(Extent::Cut { from_m, to_m }));
    let after = apply(&graph, &changes([("1:1-2", cut(0.0, 150.0))]));
    let s = &after.stretches[0];
    assert_eq!(s.family, Family::Grav);
    assert_eq!(s.points, [(0.0, 0.0), (150.0, 0.0)]);
    assert_eq!((s.start, s.end), (1, 5), "the cut end is a new node");
    assert!((s.paved_m - 150.0).abs() < 1e-9);
    // the road at the end that was cut off joins nothing there any more
    assert_eq!(after.crossings.len(), 1);
    // cut at both ends; the new nodes are counted along the stretch
    let after = apply(&graph, &changes([("1:1-2", cut(100.0, 150.0))]));
    let s = &after.stretches[0];
    assert_eq!((s.start, s.end), (5, 6));
    assert_eq!(s.points, [(100.0, 0.0), (150.0, 0.0)]);
    // without its first part the stretch turns round: its lower node comes first
    let after = apply(&graph, &changes([("1:1-2", cut(100.0, 400.0))]));
    let s = &after.stretches[0];
    assert_eq!((s.start, s.end), (2, 5));
    assert_eq!(s.points, [(400.0, 0.0), (100.0, 0.0)]);
    // nothing left of it, or removed: it is gone, whatever else is said
    for extent in [
        Extent::Remove,
        Extent::Cut {
            from_m: 200.0,
            to_m: 200.0,
        },
        Extent::Cut {
            from_m: 500.0,
            to_m: 600.0,
        },
    ] {
        let after = apply(&graph, &changes([("1:1-2", gravel(Some(extent)))]));
        assert_eq!(after.stretches.len(), 2, "{extent:?}");
        assert_eq!(after.crossings, []);
    }
    // a cut that is no number is none
    let after = apply(&graph, &changes([("1:1-2", cut(f64::NAN, 150.0))]));
    assert!((polyline_length(&after.stretches[0].points) - 400.0).abs() < 1e-9);
}

#[test]
fn what_a_cut_leaves_is_grey_where_the_whole_road_was() {
    let (graph, _) = greyed_at(&straight("residential", 0.0, 400.0), &[], &FULL);
    let change = StretchChange {
        gravel: None,
        extent: Some((
            RoadRule::ServiceRoad,
            Extent::Cut {
                from_m: 50.0,
                to_m: 250.0,
            },
        )),
        // in any order, one of them past the cut, two that touch
        grey: vec![(200.0, 300.0), (60.0, 100.0), (100.0, 130.0)],
    };
    let after = apply(&graph, &changes([("1:1-2", change)]));
    assert_parts(
        &after,
        &[
            (50.0, 60.0, false),
            (60.0, 130.0, true),
            (130.0, 200.0, false),
            (200.0, 250.0, true),
        ],
    );
}

#[test]
fn each_changed_street_is_in_the_report_with_its_rule() {
    let mut features = vec![
        // one stretch of two ways: only the first is inside
        way(1, "tertiary", &[1, 2], &[(300.0, 500.0), (740.0, 500.0)]),
        way(
            2,
            "unclassified",
            &[2, 3],
            &[(740.0, 500.0), (1000.0, 500.0)],
        ),
        // small and partly grey, small only, neither
        way(3, "residential", &[4, 5], &[(100.0, 510.0), (500.0, 510.0)]),
        way(4, "service", &[6, 7], &[(100.0, 900.0), (200.0, 900.0)]),
        way(5, "secondary", &[8, 9], &[(300.0, 505.0), (700.0, 505.0)]),
        // gravel and cut
        way(6, "residential", &[10, 11], &[(0.0, 50.0), (400.0, 50.0)]),
    ];
    small_streets(&mut features);
    let graph = build_graph(&features);
    let sites = village();
    let mut found = RoadChanges::default();
    grey_roads(&graph, &sites, &groups(&sites, &FULL), &FULL, &mut found);
    let six = gravel(Some(Extent::Cut {
        from_m: 0.0,
        to_m: 150.0,
    }));
    found.stretches.insert("6:10-11".to_string(), six);
    let name = |way: i64| (way == 3).then(|| "Dorfstraße".to_string());
    let list = changed_roads(&features, &graph, &found, &name);
    let told = |way: i64| -> Vec<(&str, f64)> {
        let id = format!("osm/way/{way}");
        let of: Vec<&ChangedRoad> = list.iter().filter(|r| r.road == id).collect();
        assert!(of.len() < 2, "{way} once: {of:?}");
        of.iter()
            .flat_map(|r| r.rules.iter().map(|(&rule, &m)| (rule, m.round())))
            .collect()
    };
    assert_eq!(told(1), [("grey_road", 440.0)]);
    assert_eq!(told(2), [("grey_road", 2.0)]);
    assert_eq!(told(3), [("grey_road", 245.0), ("small_street", 400.0)]);
    assert_eq!(told(4), [("small_street", 100.0)]);
    assert_eq!(told(5), []);
    assert_eq!(
        told(6),
        [
            ("farm_road", 150.0),
            ("service_road", 250.0),
            ("small_street", 400.0)
        ]
    );
    let names: Vec<Option<&str>> = list.iter().map(|r| r.name.as_deref()).collect();
    assert_eq!(names, [None, None, Some("Dorfstraße"), None, None]);
}

fn any_change() -> impl Strategy<Value = StretchChange> {
    let at = prop_oneof![
        4 => -50.0..900.0_f64,
        1 => Just(f64::NAN),
        1 => Just(f64::INFINITY),
        1 => Just(0.0)
    ];
    (
        any::<bool>(),
        proptest::collection::vec((at.clone(), at), 0..4),
    )
        .prop_map(|(gravel, grey)| StretchChange {
            gravel: gravel.then_some(RoadRule::FarmRoad),
            extent: None,
            grey,
        })
}

proptest! {
    // as far as `apply` alone can promise it: gravel and colours take nothing out
    #[test]
    fn the_network_never_falls_apart(
        roads in proptest::collection::vec((0_i64..12, 0_i64..12, 0_u8..5), 1..20),
        list in proptest::collection::vec(any_change(), 20),
    ) {
        let place = |n: i64| {
            #[expect(clippy::cast_precision_loss, reason = "small numbers")]
            let n = n as f64;
            (100.0 + 400.0 * (n % 4.0), 100.0 + 300.0 * (n / 4.0).floor() + 7.0 * n)
        };
        let features: Vec<Feature> = roads
            .iter()
            .zip(1..)
            .map(|(&(a, b, kind), id)| {
                let (highway, extra) = match kind {
                    0 => ("tertiary", ("bridge", "yes")),
                    1 => ("tertiary", ("naves:keep", "yes")),
                    2 => ("residential", ("x", "y")),
                    3 => ("residential", ("junction", "roundabout")),
                    _ => ("tertiary", ("x", "y")),
                };
                let (p, q) = (place(a), place(b));
                let middle = (f64::midpoint(p.0, q.0) + 90.0, f64::midpoint(p.1, q.1));
                road(id, &[("highway", highway), extra], &[a, 100 + id, b], &[p, middle, q])
            })
            .collect();
        let (graph, _) = greyed_at(&features, &[], &FULL);
        let changes = RoadChanges {
            stretches: graph.stretches.iter().map(|s| s.id.clone()).zip(list).collect(),
            ..RoadChanges::default()
        };
        let after = apply(&graph, &changes);
        prop_assert_eq!(netclean::components(&after), netclean::components(&graph));
        let length = |g: &RoadGraph| -> f64 {
            g.stretches.iter().map(|s| polyline_length(&s.points)).sum()
        };
        prop_assert!((length(&after) - length(&graph)).abs() < 1e-6 * length(&graph).max(1.0));
        // the crossings are those of the stretches, the ids are ascending and there once
        prop_assert_eq!(&naves_core::roadnet::crossings_of(&after.stretches), &after.crossings);
        prop_assert!(after.stretches.windows(2).all(|w| w[0].id < w[1].id));
        // the nodes that had a crossing have it still, with as many ends
        let ends = |g: &RoadGraph, node: i64| {
            g.stretches.iter().flat_map(|s| [s.start, s.end]).filter(|n| *n == node).count()
        };
        for c in &graph.crossings {
            prop_assert_eq!(ends(&graph, c.node), ends(&after, c.node));
        }
    }
}

/// A way for the rules that need its class: id, tags, nodes and places in real metres.
type Way<'a> = (i64, &'a [(&'a str, &'a str)], &'a [i64], &'a [(f64, f64)]);

/// Roads and buildings for the rules that follow the choice of buildings.
struct Case {
    features: Vec<Feature>,
    classes: BTreeMap<i64, StreetClass>,
    sites: Vec<Site>,
    chosen: Vec<bool>,
    lots: Vec<LotArea>,
    scale: Scale,
}

impl Case {
    /// Buildings of 10 m by 8 m with their centres at `houses`, in real metres, all chosen.
    fn new(ways: &[Way], houses: &[(f64, f64)]) -> Case {
        Case::at(&FULL, ways, houses)
    }

    fn at(scale: &Scale, ways: &[Way], houses: &[(f64, f64)]) -> Case {
        let k = scale.horizontal;
        let on_map = |p: &(f64, f64)| (p.0 * k, p.1 * k);
        let mut features: Vec<Feature> = ways
            .iter()
            .map(|(id, tags, nodes, points)| {
                let points: Vec<(f64, f64)> = points.iter().map(on_map).collect();
                road(*id, tags, nodes, &points)
            })
            .collect();
        small_streets(&mut features);
        let ways = ways
            .iter()
            .map(|(id, tags, ..)| OsmWay {
                id: *id,
                tags: tags
                    .iter()
                    .map(|(k, v)| ((*k).to_string(), (*v).to_string()))
                    .collect(),
                nodes: Vec::new(),
                points: Vec::new(),
            })
            .collect();
        Case {
            features,
            classes: street_classes(&OsmWays { ways, skipped: 0 }),
            sites: sites_at(houses.iter().map(on_map)),
            chosen: vec![true; houses.len()],
            lots: Vec::new(),
            scale: scale.clone(),
        }
    }

    /// Only these buildings are chosen.
    fn choose(mut self, chosen: &[usize]) -> Case {
        self.chosen = (0..self.sites.len()).map(|i| chosen.contains(&i)).collect();
        self
    }

    fn graph(&self) -> RoadGraph {
        build_graph(&self.features)
    }

    /// What the rules change: the narrow blocks first, then the three that follow the choice of the buildings.
    fn changes(&self) -> RoadChanges {
        let groups = groups(&self.sites, &self.scale);
        let served = Served {
            sites: &self.sites,
            groups: &groups,
            chosen: &self.chosen,
            classes: &self.classes,
            scale: &self.scale,
        };
        let graph = self.graph();
        let exempt = exempt(&self.lots, 4.0);
        let mut out = self.narrow().0;
        let at_lots = at_lots(&self.lots, 4.0);
        farm_roads(&graph, &served, &exempt, &at_lots, &mut out);
        driveways(&self.features, &served, &self.lots, &mut out);
        service_roads(&graph, &self.features, &served, &exempt, &mut out);
        out
    }

    /// The ways that became gravel.
    fn gravel(&self) -> Vec<i64> {
        let of = self.changes().stretches;
        let mut ways: Vec<i64> = of
            .iter()
            .filter(|(_, c)| c.gravel == Some(RoadRule::FarmRoad))
            .flat_map(|(id, _)| naves_core::roadnet::stretch_ways(id))
            .collect();
        ways.sort_unstable();
        ways
    }

    /// What service roads and driveways lose, by way.
    fn extents(&self) -> Vec<(i64, Extent)> {
        let changes = self.changes();
        let mut list: Vec<(i64, Extent)> = changes
            .stretches
            .iter()
            .filter_map(|(id, c)| {
                let (rule, extent) = c.extent?;
                // what the narrow blocks take away is told apart
                if rule != RoadRule::ServiceRoad {
                    return None;
                }
                let way = naves_core::roadnet::stretch_ways(id).first().copied()?;
                Some((way, extent))
            })
            .chain(
                changes
                    .driveways
                    .iter()
                    .map(|(id, extent)| (id.split('/').nth(2).unwrap().parse().unwrap(), *extent)),
            )
            .collect();
        list.sort_by_key(|e| e.0);
        list
    }
}

fn cut(from_m: f64, to_m: f64) -> Extent {
    Extent::Cut { from_m, to_m }
}

/// The extents, the ends of the cuts to the centimetre.
fn rounded(list: &[(i64, Extent)]) -> Vec<(i64, Extent)> {
    let round = |v: f64| (v * 100.0).round() / 100.0;
    list.iter()
        .map(|&(id, e)| match e {
            Extent::Cut { from_m, to_m } => (id, cut(round(from_m), round(to_m))),
            Extent::Remove => (id, e),
        })
        .collect()
}

const HALF: Scale = Scale {
    horizontal: 0.5,
    height: 0.5,
};
const TERTIARY: &[(&str, &str)] = &[("highway", "tertiary")];
const RESIDENTIAL: &[(&str, &str)] = &[("highway", "residential")];
const UNCLASSIFIED: &[(&str, &str)] = &[("highway", "unclassified")];
const LIVING: &[(&str, &str)] = &[("highway", "living_street")];
const SERVICE: &[(&str, &str)] = &[("highway", "service")];
const DRIVEWAY: &[(&str, &str)] = &[("highway", "service"), ("service", "driveway")];
const TRACK: &[(&str, &str)] = &[("highway", "track")];
const FOOTWAY: &[(&str, &str)] = &[("highway", "footway")];
/// A footpath the user holds: no rule may change it.
const KEPT_PATH: &[(&str, &str)] = &[("highway", "footway"), ("naves:keep", "yes")];
const AISLE: &[(&str, &str)] = &[("highway", "service"), ("service", "parking_aisle")];
const KEPT_DRIVEWAY: &[(&str, &str)] = &[
    ("highway", "service"),
    ("service", "driveway"),
    ("naves:keep", "yes"),
];
/// The road everything hangs on: y = 100 from x = 0 to 2000, with nodes at 500, 700 and 900.
const MAIN: Way = (
    1,
    TERTIARY,
    &[1, 2, 3, 4, 5],
    &[
        (0.0, 100.0),
        (500.0, 100.0),
        (700.0, 100.0),
        (900.0, 100.0),
        (2000.0, 100.0),
    ],
);
/// A farm at the end of a lane from (500, 100) to (500, 400).
const FARM: [(f64, f64); 4] = [
    (480.0, 370.0),
    (520.0, 370.0),
    (480.0, 410.0),
    (520.0, 410.0),
];

fn lane(tags: &'static [(&'static str, &'static str)]) -> Way<'static> {
    (2, tags, &[2, 12], &[(500.0, 100.0), (500.0, 400.0)])
}

#[test]
fn the_class_of_a_way_is_its_highway_value() {
    let ways = [
        ("motorway_link", Some(StreetClass::Main)),
        ("secondary", Some(StreetClass::Main)),
        ("tertiary_link", Some(StreetClass::Tertiary)),
        ("unclassified", Some(StreetClass::Unclassified)),
        ("residential", Some(StreetClass::Residential)),
        ("living_street", Some(StreetClass::LivingStreet)),
        ("service", Some(StreetClass::Service)),
        ("track", Some(StreetClass::Track)),
        ("Residential", None),
        ("residential;service", None),
        ("", None),
        ("\u{0}\u{202e}", None),
        ("footway", Some(StreetClass::Path)),
        // a pedestrian line is a street, and a street beside houses as a residential one is
        ("pedestrian", Some(StreetClass::Residential)),
    ];
    let mut list: Vec<OsmWay> = ways
        .iter()
        .zip(1..)
        .map(|((value, _), id)| OsmWay {
            id,
            tags: BTreeMap::from([("highway".to_string(), (*value).to_string())]),
            nodes: Vec::new(),
            points: Vec::new(),
        })
        .collect();
    // no highway at all; and what the user keeps has no class for any rule
    for (id, tags) in [
        (100, vec![("waterway", "stream")]),
        (101, vec![("highway", "service"), ("naves:keep", "yes")]),
    ] {
        list.push(OsmWay {
            id,
            tags: tags
                .into_iter()
                .map(|(k, v)| (k.to_string(), v.to_string()))
                .collect(),
            nodes: Vec::new(),
            points: Vec::new(),
        });
    }
    let classes = street_classes(&OsmWays {
        ways: list,
        skipped: 0,
    });
    for ((value, wanted), id) in ways.iter().zip(1..) {
        assert_eq!(classes.get(&id), wanted.as_ref(), "{value:?}");
    }
    assert!(!classes.contains_key(&100) && !classes.contains_key(&101));
    assert!(StreetClass::Service < StreetClass::Residential);
    assert!(StreetClass::Unclassified < StreetClass::Tertiary);
}

#[test]
fn a_farm_lane_becomes_gravel() {
    for scale in [&FULL, &HALF] {
        for tags in [SERVICE, RESIDENTIAL, UNCLASSIFIED] {
            let case = Case::at(scale, &[MAIN, lane(tags)], &FARM);
            assert_eq!(case.gravel(), [2], "{tags:?}");
            let after = apply(&case.graph(), &case.changes());
            let lane = after.stretches.iter().find(|s| s.made_of() == [2]).unwrap();
            assert_eq!((lane.family, lane.small_street), (Family::Grav, false));
        }
        // two houses are no farm, nine are a village
        let single = Case::at(scale, &[MAIN, lane(RESIDENTIAL)], &FARM[..2]);
        assert_eq!(single.gravel(), [0_i64; 0]);
        let mut more = FARM.to_vec();
        more.extend((0..5).map(|i| (480.0, 330.0 - 40.0 * f64::from(i))));
        let village = Case::at(scale, &[MAIN, lane(RESIDENTIAL)], &more);
        assert_eq!(village.gravel(), [0_i64; 0]);
    }
}

#[test]
fn a_farm_yard_is_gravel_whole() {
    // the lane ends on a ring round the yard, which has a dead end of its own
    let ring: [Way; 2] = [
        (
            3,
            SERVICE,
            &[12, 13, 14],
            &[(500.0, 400.0), (550.0, 400.0), (550.0, 450.0)],
        ),
        (
            4,
            SERVICE,
            &[14, 15, 12],
            &[(550.0, 450.0), (500.0, 450.0), (500.0, 400.0)],
        ),
    ];
    let end: Way = (5, SERVICE, &[14, 16], &[(550.0, 450.0), (650.0, 450.0)]);
    let houses = [
        (480.0, 370.0),
        (520.0, 390.0),
        (495.0, 420.0),
        (545.0, 415.0),
        (575.0, 440.0),
    ];
    let case = Case::new(&[MAIN, lane(RESIDENTIAL), ring[0], ring[1], end], &houses);
    assert_eq!(case.gravel(), [2, 3, 4, 5]);
}

#[test]
fn a_lane_that_goes_on_past_a_car_park_stays_paved_also_where_the_user_changed_it() {
    for tags in [
        SERVICE,
        &[("highway", "service"), ("naves:keep", "yes")][..],
        &[("highway", "service"), ("bridge", "yes")],
        &[("highway", "service"), ("tunnel", "yes")],
        &[("highway", "service"), ("junction", "roundabout")],
    ] {
        let on: Way = (3, tags, &[12, 13], &[(500.0, 400.0), (500.0, 700.0)]);
        let mut case = Case::new(&[MAIN, lane(SERVICE), on], &FARM);
        assert!(case.gravel().contains(&2), "{tags:?}");
        case.lots.push(car_park(10, 505.0, 620.0));
        assert_eq!(case.gravel(), [0_i64; 0], "{tags:?}");
    }
}

#[test]
fn a_road_to_the_next_village_stays_paved() {
    let on: Way = (3, RESIDENTIAL, &[12, 13], &[(500.0, 400.0), (500.0, 900.0)]);
    // it goes on to a house of another place, to another road, out of the map, or to a car park
    let mut houses = FARM.to_vec();
    houses.push((480.0, 880.0));
    assert_eq!(
        Case::new(&[MAIN, lane(RESIDENTIAL), on], &houses).gravel(),
        [0_i64; 0]
    );
    // the last house alone at the end of one and the same road
    let long: Way = (2, RESIDENTIAL, &[2, 13], &[(500.0, 100.0), (500.0, 900.0)]);
    assert_eq!(Case::new(&[MAIN, long], &houses).gravel(), [0_i64; 0]);
    let back: Way = (
        3,
        RESIDENTIAL,
        &[12, 13, 4],
        &[(500.0, 400.0), (900.0, 400.0), (900.0, 100.0)],
    );
    assert_eq!(
        Case::new(&[MAIN, lane(RESIDENTIAL), back], &FARM).gravel(),
        [0_i64; 0]
    );
    let out: Way = (3, RESIDENTIAL, &[12, -1], &[(500.0, 400.0), (500.0, 900.0)]);
    assert_eq!(
        Case::new(&[MAIN, lane(RESIDENTIAL), out], &FARM).gravel(),
        [0_i64; 0]
    );
    let mut to_lot = Case::new(&[MAIN, lane(RESIDENTIAL), on], &FARM);
    to_lot.lots.push(car_park(10, 505.0, 850.0));
    assert_eq!(to_lot.gravel(), [0_i64; 0]);
    // and with nothing there it ends there
    assert_eq!(
        Case::new(&[MAIN, lane(RESIDENTIAL), on], &FARM).gravel(),
        [2]
    );
    // a lane that comes in from outside the map is the road of the farm to there
    let from_outside: Way = (2, RESIDENTIAL, &[-1, 12], &[(500.0, 100.0), (500.0, 400.0)]);
    assert_eq!(Case::new(&[from_outside], &FARM).gravel(), [0_i64; 0]);
}

#[test]
fn a_residential_road_that_is_one_stretch_with_a_tertiary_one_is_no_farm_road() {
    // an unclassified road and a tertiary one of the same family are one stretch; the higher class counts
    let first: Way = (2, UNCLASSIFIED, &[2, 11], &[(500.0, 100.0), (500.0, 250.0)]);
    for (tags, wanted) in [(UNCLASSIFIED, true), (TERTIARY, false)] {
        let second: Way = (3, tags, &[11, 12], &[(500.0, 250.0), (500.0, 400.0)]);
        let case = Case::new(&[MAIN, first, second], &FARM);
        let one = case.graph();
        assert!(one.stretches.iter().any(|s| s.made_of() == [2, 3]));
        assert_eq!(!case.gravel().is_empty(), wanted, "{tags:?}");
    }
    // a way whose class is not known is not judged at all
    let second: Way = (
        3,
        UNCLASSIFIED,
        &[11, 12],
        &[(500.0, 250.0), (500.0, 400.0)],
    );
    let mut case = Case::new(&[MAIN, first, second], &FARM);
    case.classes.remove(&3);
    assert_eq!(case.gravel(), [0_i64; 0]);
}

/// A hamlet along the tertiary road, so that a road between its houses is inside a place.
const HAMLET: [(f64, f64); 6] = [
    (480.0, 130.0),
    (520.0, 130.0),
    (560.0, 130.0),
    (600.0, 130.0),
    (640.0, 130.0),
    (680.0, 130.0),
];

#[test]
fn a_service_road_of_a_dropped_house_goes() {
    let road: Way = (2, SERVICE, &[2, 12], &[(500.0, 100.0), (500.0, 190.0)]);
    let mut houses = HAMLET.to_vec();
    houses.push((520.0, 180.0));
    for scale in [&FULL, &HALF] {
        let all = Case::at(scale, &[MAIN, road], &houses);
        assert_eq!(all.extents(), []);
        let some = all.choose(&[2, 3, 4, 5]);
        assert_eq!(some.extents(), [(2, Extent::Remove)]);
    }
    // the same road outside a place leads somewhere else
    let far: Way = (2, SERVICE, &[4, 12], &[(900.0, 100.0), (900.0, 400.0)]);
    assert_eq!(Case::new(&[MAIN, far], &HAMLET).extents(), []);
    // and so does a long one that only starts in a place
    let long: Way = (2, SERVICE, &[2, 12], &[(500.0, 100.0), (500.0, 700.0)]);
    let case = Case::new(&[MAIN, long], &HAMLET).choose(&[2, 3]);
    assert_eq!(case.extents(), []);
    // two houses are no place
    let case = Case::new(&[MAIN, road], &[(480.0, 160.0), (520.0, 180.0)]).choose(&[]);
    assert_eq!(case.extents(), []);
}

#[test]
fn a_lane_that_ends_at_chosen_houses_stays_also_where_another_road_is_nearer() {
    let lane: Way = (2, SERVICE, &[2, 12], &[(500.0, 100.0), (500.0, 700.0)]);
    let track: Way = (3, TRACK, &[21, 22], &[(522.0, 600.0), (522.0, 900.0)]);
    let houses = [(530.0, 690.0), (530.0, 720.0), (530.0, 750.0)];
    let case = Case::new(&[MAIN, lane, track], &houses);
    assert_eq!(case.extents(), []);
    assert_eq!(case.choose(&[]).extents(), [(2, Extent::Remove)]);
}

#[test]
fn a_chain_of_service_roads_goes_from_its_end() {
    // the first of them is judged first and needed then; the last one leaves it a dead end
    let first: Way = (2, SERVICE, &[2, 12], &[(500.0, 100.0), (500.0, 150.0)]);
    let second: Way = (3, SERVICE, &[12, 13], &[(500.0, 150.0), (540.0, 150.0)]);
    let third: Way = (4, SERVICE, &[12, 14], &[(500.0, 150.0), (460.0, 150.0)]);
    let case = Case::new(&[MAIN, first, second, third], &HAMLET).choose(&[4, 5]);
    let gone = Extent::Remove;
    assert_eq!(case.extents(), [(2, gone), (3, gone), (4, gone)]);
    // a turning loop at the end goes too
    let turn: Way = (
        3,
        SERVICE,
        &[12, 13, 14, 12],
        &[
            (500.0, 150.0),
            (520.0, 170.0),
            (480.0, 170.0),
            (500.0, 150.0),
        ],
    );
    let case = Case::new(&[MAIN, first, turn], &HAMLET).choose(&[4, 5]);
    assert_eq!(case.extents(), [(2, gone), (3, gone)]);
}

#[test]
fn one_of_a_chosen_house_is_cut_behind_it() {
    // a dead end of 300 real metres between houses 15 m beside it; the last chosen one stands at y = 200
    let road: Way = (2, SERVICE, &[2, 12], &[(500.0, 100.0), (500.0, 400.0)]);
    let houses: Vec<(f64, f64)> = (0..7)
        .map(|i| (515.0, 150.0 + 40.0 * f64::from(i)))
        .collect();
    let case = Case::new(&[MAIN, road], &houses).choose(&[0, 1]);
    assert_eq!(rounded(&case.extents()), [(2, cut(0.0, 92.0))]);
    // on the map of half size the foot point is at half the way, and the 2 m are those of the map
    let case = Case::at(&HALF, &[MAIN, road], &houses).choose(&[0, 1]);
    assert_eq!(rounded(&case.extents()), [(2, cut(0.0, 47.0))]);
    // the free end can be the start of the stretch
    let turned: Way = (2, SERVICE, &[5, 12], &[(500.0, 400.0), (500.0, 100.0)]);
    let main: Way = (
        1,
        TERTIARY,
        &[11, 12, 13],
        &[(0.0, 100.0), (500.0, 100.0), (900.0, 100.0)],
    );
    let case = Case::new(&[main, turned], &houses).choose(&[0, 1]);
    assert_eq!(rounded(&case.extents()), [(2, cut(208.0, 300.0))]);
    // all but the last 8 m are needed: not worth a cut
    let road: Way = (2, SERVICE, &[2, 12], &[(500.0, 100.0), (500.0, 400.0)]);
    let case = Case::new(&[MAIN, road], &houses).choose(&[6]);
    assert_eq!(case.extents(), []);
}

#[test]
fn a_cut_leaves_enough_to_lay_and_does_not_end_on_a_railway() {
    let road: Way = (2, SERVICE, &[2, 12], &[(500.0, 100.0), (500.0, 220.0)]);
    // the chosen house stands at the turn-off and is nearer to the service road
    let mut houses = HAMLET.to_vec();
    houses.push((509.0, 110.0));
    houses.push((515.0, 200.0));
    let case = Case::new(&[MAIN, road], &houses).choose(&[6]);
    assert_eq!(rounded(&case.extents()), [(2, cut(0.0, 15.0))]);
    // a railway crosses the road where it would be cut: it ends behind the crossing
    let mut case = Case::new(&[MAIN, road], &houses).choose(&[7]);
    case.sites[7].rect.centre = (515.0, 150.0);
    assert_eq!(rounded(&case.extents()), [(2, cut(0.0, 52.0))]);
    let mut rail = rail_at(50, 0.0);
    rail.points = vec![(300.0, 155.0), (800.0, 155.0)];
    case.features.push(rail);
    let [(2, Extent::Cut { to_m, .. })] = case.extents()[..] else {
        panic!("{:?}", case.extents());
    };
    assert!((60.0..=80.0).contains(&to_m), "{to_m}");
}

#[test]
fn one_that_joins_two_roads_stays_only_if_needed() {
    let gone = Extent::Remove;
    // a second way round between two junctions of the tertiary road
    let round: Way = (
        2,
        SERVICE,
        &[2, 12, 3],
        &[
            (500.0, 100.0),
            (500.0, 160.0),
            (700.0, 160.0),
            (700.0, 100.0),
        ],
    );
    let nodes = [2, 12, 13, 3];
    let round: Way = (round.0, round.1, &nodes, round.3);
    let case = Case::new(&[MAIN, round], &HAMLET).choose(&[]);
    assert_eq!(case.extents(), [(2, gone)]);
    // two of them between the same nodes: both are more than needed; with only the two, one stays
    let twin: Way = (3, SERVICE, &[2, 3], &[(500.0, 150.0), (700.0, 150.0)]);
    let case = Case::new(&[MAIN, round, twin], &HAMLET).choose(&[]);
    assert_eq!(case.extents(), [(2, gone), (3, gone)]);
    let ends: [Way; 2] = [
        (4, TERTIARY, &[2, 21], &[(500.0, 100.0), (100.0, 100.0)]),
        (5, TERTIARY, &[3, 22], &[(700.0, 100.0), (1200.0, 100.0)]),
    ];
    let case = Case::new(&[round, twin, ends[0], ends[1]], &HAMLET).choose(&[]);
    assert_eq!(case.extents(), [(2, gone)]);
    // a track is no way round for a paved road
    let track: Way = (3, TRACK, twin.2, twin.3);
    let case = Case::new(&[round, track, ends[0], ends[1]], &HAMLET).choose(&[]);
    assert_eq!(case.extents(), []);
    // it leads to a road that is joined to nothing else
    let farther: Way = (6, RESIDENTIAL, &[12, 23], &[(500.0, 160.0), (300.0, 160.0)]);
    let leads: Way = (2, SERVICE, &[2, 12], &[(500.0, 100.0), (500.0, 160.0)]);
    let case = Case::new(&[MAIN, leads, farther], &HAMLET).choose(&[]);
    assert_eq!(case.extents(), []);
    // or out of the map
    let out: Way = (2, SERVICE, &[2, -7], &[(500.0, 100.0), (500.0, 160.0)]);
    let case = Case::new(&[MAIN, out], &HAMLET).choose(&[]);
    assert_eq!(case.extents(), []);
}

#[test]
fn a_service_road_to_a_bridge_stays_with_it() {
    let first: Way = (2, SERVICE, &[2, 12], &[(500.0, 100.0), (500.0, 140.0)]);
    let bridge: Way = (
        3,
        &[("highway", "service"), ("bridge", "yes")],
        &[12, 13],
        &[(500.0, 140.0), (500.0, 150.0)],
    );
    let behind: Way = (4, SERVICE, &[13, 14], &[(500.0, 150.0), (560.0, 150.0)]);
    let case = Case::new(&[MAIN, first, bridge, behind], &HAMLET).choose(&[]);
    assert_eq!(case.extents(), []);
}

/// A service road of 200 m between dropped houses, with a node in the middle at y = 200.
const BETWEEN: Way = (
    2,
    SERVICE,
    &[2, 12, 13],
    &[(500.0, 100.0), (500.0, 200.0), (500.0, 300.0)],
);
/// Four houses beside it. A fifth one at (570, 330) is 53 real metres from its end.
const BESIDE: [(f64, f64); 5] = [
    (515.0, 150.0),
    (515.0, 190.0),
    (515.0, 230.0),
    (515.0, 280.0),
    (570.0, 330.0),
];

#[test]
fn a_service_road_stays_as_far_as_an_aisle_that_starts_at_it() {
    // the car park is out of reach of the road, and only its aisle comes to it
    for tags in [AISLE, KEPT_DRIVEWAY] {
        let at_end: Way = (3, tags, &[13, 21], &[(500.0, 300.0), (500.0, 340.0)]);
        let case = Case::new(&[MAIN, BETWEEN, at_end], &BESIDE).choose(&[]);
        assert_eq!(case.extents(), [], "{tags:?}");
        let midway: Way = (3, tags, &[21, 12], &[(460.0, 200.0), (500.0, 200.0)]);
        let case = Case::new(&[MAIN, BETWEEN, midway], &BESIDE).choose(&[]);
        assert_eq!(rounded(&case.extents()), [(2, cut(0.0, 102.0))], "{tags:?}");
        // a chosen house before it does not shorten the road further
        let case = case.choose(&[0]);
        assert_eq!(rounded(&case.extents()), [(2, cut(0.0, 102.0))], "{tags:?}");
    }
    // where another road stays at the node, the aisle still has one
    let round: Way = (4, SERVICE, &[2, 3], &[(500.0, 130.0), (700.0, 130.0)]);
    let aisle: Way = (3, AISLE, &[2, 21], &[(500.0, 100.0), (480.0, 80.0)]);
    let case = Case::new(&[MAIN, round, aisle], &HAMLET).choose(&[]);
    assert_eq!(case.extents(), [(4, Extent::Remove)]);
    // and of two that lead to it the last one stays
    let first: Way = (4, SERVICE, &[2, 12], &[(500.0, 100.0), (560.0, 150.0)]);
    let second: Way = (5, SERVICE, &[3, 12], &[(700.0, 100.0), (560.0, 150.0)]);
    let aisle: Way = (3, AISLE, &[12, 21], &[(560.0, 150.0), (560.0, 170.0)]);
    let third: Way = (6, SERVICE, &[12, 22], &[(560.0, 150.0), (600.0, 150.0)]);
    let case = Case::new(&[MAIN, first, second, third, aisle], &HAMLET).choose(&[]);
    let gone = Extent::Remove;
    assert_eq!(case.extents(), [(4, gone), (6, gone)]);
}

#[test]
fn a_service_road_stays_as_far_as_a_driveway_of_a_chosen_house() {
    let gone = Extent::Remove;
    let at_end: Way = (3, DRIVEWAY, &[13, 21], &[(500.0, 300.0), (560.0, 320.0)]);
    let midway: Way = (3, DRIVEWAY, &[12, 21], &[(500.0, 200.0), (560.0, 320.0)]);
    for (drive, left) in [(at_end, None), (midway, Some(102.0))] {
        for (scale, k) in [(&FULL, 1.0), (&HALF, 0.5)] {
            let case = Case::at(scale, &[MAIN, BETWEEN, drive], &BESIDE).choose(&[4]);
            let list = rounded(&case.extents());
            let road: Vec<_> = list.iter().filter(|e| e.0 == 2).copied().collect();
            let wanted = left.map(|m: f64| (2, cut(0.0, (m - 2.0) * k + 2.0)));
            assert_eq!(road, Vec::from_iter(wanted), "{list:?}");
            assert!(!list.contains(&(3, gone)), "{list:?}");
            // a driveway that goes holds nothing
            assert_eq!(case.choose(&[]).extents(), [(2, gone), (3, gone)]);
        }
    }
}

#[test]
fn a_track_or_a_gravel_road_is_no_way_round() {
    let ends: [Way; 2] = [
        (4, TERTIARY, &[2, 21], &[(500.0, 100.0), (100.0, 100.0)]),
        (5, TERTIARY, &[3, 22], &[(700.0, 100.0), (1200.0, 100.0)]),
    ];
    let one: Way = (2, SERVICE, &[2, 3], &[(500.0, 150.0), (700.0, 150.0)]);
    let two: Way = (3, SERVICE, &[2, 3], &[(500.0, 160.0), (700.0, 160.0)]);
    let case = Case::new(&[one, two, ends[0], ends[1]], &HAMLET).choose(&[]);
    let graph = case.graph();
    let groups = groups(&case.sites, &FULL);
    let served = Served {
        sites: &case.sites,
        groups: &groups,
        chosen: &case.chosen,
        classes: &case.classes,
        scale: &FULL,
    };
    let gravel = |ways: &[i64]| {
        let list = graph
            .stretches
            .iter()
            .filter(|s| ways.contains(&s.made_of()[0]));
        let change = StretchChange {
            gravel: Some(RoadRule::FarmRoad),
            ..StretchChange::default()
        };
        let mut out = RoadChanges::default();
        out.stretches
            .extend(list.map(|s| (s.id.clone(), change.clone())));
        service_roads(&graph, &case.features, &served, &|_| false, &mut out);
        let gone = out.stretches.iter().filter(|(_, c)| c.extent.is_some());
        gone.flat_map(|(id, _)| naves_core::roadnet::stretch_ways(id))
            .collect::<Vec<i64>>()
    };
    assert_eq!(gravel(&[]), [2]);
    // the paved one stays, and the gravel one is not needed beside it
    assert_eq!(gravel(&[3]), [3]);
    // for a gravel road another one will do
    assert_eq!(gravel(&[2, 3]), [2]);
}

#[test]
fn a_kept_a_main_and_a_round_road_are_untouched_by_the_choice() {
    let mut houses = HAMLET.to_vec();
    houses.push((520.0, 180.0));
    for tags in [
        &[("highway", "service"), ("naves:keep", "yes")][..],
        &[("highway", "secondary")],
        &[("highway", "primary")],
        &[("highway", "tertiary")],
        &[("highway", "track")],
        &[("highway", "service"), ("bridge", "yes")],
        &[("highway", "service"), ("tunnel", "yes")],
        &[("highway", "service"), ("junction", "roundabout")],
    ] {
        let road: Way = (2, tags, &[2, 12], &[(500.0, 100.0), (500.0, 200.0)]);
        let case = Case::new(&[MAIN, road], &houses).choose(&[]);
        assert_eq!(case.changes(), RoadChanges::default(), "{tags:?}");
        let farm = Case::new(
            &[MAIN, (2, tags, &[2, 12], &[(500.0, 100.0), (500.0, 400.0)])],
            &FARM,
        );
        assert_eq!(farm.changes(), RoadChanges::default(), "{tags:?}");
    }
}

#[test]
fn aisles_of_a_farm_car_park_are_untouched_and_the_lot_keeps_its_surface() {
    // the lane ends in a car park with a street inside; one more runs 14 m beside it
    let inside: Way = (3, SERVICE, &[12, 13], &[(500.0, 400.0), (500.0, 440.0)]);
    let beside: Way = (4, SERVICE, &[4, 14], &[(900.0, 100.0), (900.0, 460.0)]);
    let aisle: Way = (
        5,
        &[("highway", "service"), ("service", "parking_aisle")],
        &[13, 15],
        &[(500.0, 440.0), (520.0, 440.0)],
    );
    let approach: Way = (6, DRIVEWAY, &[4, 16], &[(900.0, 100.0), (541.0, 430.0)]);
    let ways = [MAIN, lane(SERVICE), inside, beside, aisle, approach];
    let mut case = Case::new(&ways, &FARM).choose(&[]);
    case.lots.push(car_park(10, 480.0, 390.0));
    case.lots.push(car_park(11, 826.0, 390.0));
    let changes = case.changes();
    assert_eq!(changes, RoadChanges::default());
    let base = Heightmap {
        size: 512,
        cell_m: 4.0,
        h: vec![100.0; 512 * 512],
    };
    let (assessed, _) = assess(&case.lots, &base, &|_| false);
    let lot_groups = netclean::lot::groups(&assessed);
    let decide = |graph: &RoadGraph| {
        let (_, clean) = netclean::clean_with(graph, &|f| f.width_m(), 4.0, &lot_groups);
        surfaces_with_sources(&assessed, graph, &clean, 4.0, &case.features)
    };
    // without the lots the lane would go, and a car park would turn to grass
    let lots = std::mem::take(&mut case.lots);
    let free = case.changes();
    assert_eq!(free.stretches.len(), 1, "{free:?}");
    let graph = case.graph();
    assert_ne!(decide(&graph), decide(&apply(&graph, &free)));
    case.lots = lots;
    assert_eq!(decide(&graph), decide(&apply(&graph, &case.changes())));
}

#[test]
fn a_small_street_is_exempt_as_far_from_a_lot_as_a_town_street() {
    let lots = [car_park(10, 300.0, 100.0)];
    let exempt = exempt(&lots, 4.0);
    // a 10 m street reaches 15 m on a 4 m grid, a 7 m road 13.5 m
    for (highway, reach) in [("residential", 15.0), ("tertiary", 13.5)] {
        for (away, wanted) in [(reach - 0.1, true), (reach + 0.1, false)] {
            let x = 360.0 + away;
            let mut features = vec![way(1, highway, &[1, 2], &[(x, 0.0), (x, 400.0)])];
            small_streets(&mut features);
            let graph = build_graph(&features);
            assert_eq!(exempt(&graph.stretches[0]), wanted, "{highway} {away}");
        }
    }
    // inside, across, and in a hole of it
    let of = |points: &[(f64, f64)]| {
        let graph = build_graph(&[way(1, "tertiary", &[1, 2], points)]);
        exempt(&graph.stretches[0])
    };
    assert!(of(&[(325.0, 128.0), (335.0, 132.0)]));
    assert!(of(&[(200.0, 130.0), (500.0, 130.0)]));
    assert!(!of(&[(200.0, 330.0), (500.0, 330.0)]));
}

#[test]
fn a_driveway_ends_at_its_house() {
    let road: Way = (2, DRIVEWAY, &[2, 12], &[(500.0, 100.0), (500.0, 250.0)]);
    // both houses are nearer to the driveway than to the road
    let houses = [(510.0, 180.0), (510.0, 240.0)];
    for (scale, half) in [(&FULL, 1.0), (&HALF, 0.5)] {
        let case = Case::at(scale, &[MAIN, road], &houses);
        assert_eq!(
            rounded(&case.extents()),
            [(2, cut(0.0, 140.0 * half))],
            "to the last house"
        );
        let case = case.choose(&[0]);
        assert_eq!(rounded(&case.extents()), [(2, cut(0.0, 80.0 * half))]);
        let case = case.choose(&[]);
        assert_eq!(case.extents(), [(2, Extent::Remove)]);
    }
    // drawn towards the road
    let turned: Way = (2, DRIVEWAY, &[12, 2], &[(500.0, 250.0), (500.0, 100.0)]);
    let case = Case::new(&[MAIN, turned], &houses).choose(&[0]);
    assert_eq!(rounded(&case.extents()), [(2, cut(70.0, 150.0))]);
    // one that comes back to the road, or to the driveway it leaves, stays whole for a house and goes without
    let arch: Way = (
        2,
        DRIVEWAY,
        &[2, 12, 13, 3],
        &[
            (500.0, 100.0),
            (500.0, 200.0),
            (700.0, 200.0),
            (700.0, 100.0),
        ],
    );
    let ring: Way = (
        3,
        DRIVEWAY,
        &[12, 14, 15, 12],
        &[
            (500.0, 250.0),
            (520.0, 280.0),
            (480.0, 280.0),
            (500.0, 250.0),
        ],
    );
    let gone = Extent::Remove;
    let case = Case::new(&[MAIN, arch], &[(515.0, 185.0)]);
    assert_eq!(case.extents(), []);
    assert_eq!(case.choose(&[]).extents(), [(2, gone)]);
    let case = Case::new(&[MAIN, road, ring], &[(530.0, 270.0)]);
    assert_eq!(case.extents(), []);
    assert_eq!(case.choose(&[]).extents(), [(2, gone), (3, gone)]);
    // a house beside the road does not need the driveway of its neighbour
    let case = Case::new(&[MAIN, road], &[(520.0, 112.0)]);
    assert_eq!(case.extents(), [(2, Extent::Remove)]);
}

#[test]
fn a_driveway_stays_as_far_as_one_that_leaves_it() {
    let first: Way = (
        2,
        DRIVEWAY,
        &[2, 12, 13],
        &[(500.0, 100.0), (500.0, 180.0), (500.0, 260.0)],
    );
    let second: Way = (3, DRIVEWAY, &[12, 14], &[(500.0, 180.0), (600.0, 180.0)]);
    let houses = [(600.0, 192.0), (510.0, 250.0)];
    let case = Case::new(&[MAIN, first, second], &houses).choose(&[0]);
    assert_eq!(rounded(&case.extents()), [(2, cut(0.0, 80.0))]);
    let case = case.choose(&[1]);
    let left = rounded(&case.extents());
    assert_eq!(left, [(2, cut(0.0, 150.0)), (3, Extent::Remove)]);
    // where the second one also ends at a track, one still comes from the street
    let track: Way = (4, TRACK, &[14, 15], &[(600.0, 180.0), (700.0, 300.0)]);
    let middle = Case::new(&[MAIN, first, second, track], &[(550.0, 192.0)]);
    let left = rounded(&middle.extents());
    assert_eq!(left, [(2, cut(0.0, 80.0)), (3, cut(0.0, 50.0))]);
    // one the user keeps stays whole, and what it hangs on up to it
    let mut case = case.choose(&[]);
    case.classes.remove(&3);
    assert_eq!(rounded(&case.extents()), [(2, cut(0.0, 80.0))]);
}

#[test]
fn a_driveway_is_not_cut_in_its_turning_loop() {
    // 50 m to the loop, which is round the middle (500, 180) and passes a house on its far side
    let lasso: Way = (
        2,
        DRIVEWAY,
        &[2, 12, 13, 14, 15, 12],
        &[
            (500.0, 100.0),
            (500.0, 150.0),
            (530.0, 180.0),
            (500.0, 210.0),
            (470.0, 180.0),
            (500.0, 150.0),
        ],
    );
    let houses = [(545.0, 180.0), (510.0, 140.0)];
    let case = Case::new(&[MAIN, lasso], &houses);
    assert_eq!(case.extents(), []);
    // before the loop it can be cut
    let case = case.choose(&[1]);
    assert_eq!(rounded(&case.extents()), [(2, cut(0.0, 40.0))]);
    // the way goes on behind the loop: that part is not needed
    let on: Way = (
        2,
        DRIVEWAY,
        &[2, 12, 13, 14, 15, 12, 16],
        &[
            (500.0, 100.0),
            (500.0, 150.0),
            (530.0, 180.0),
            (500.0, 210.0),
            (470.0, 180.0),
            (500.0, 150.0),
            (440.0, 150.0),
        ],
    );
    let case = Case::new(&[MAIN, on], &houses).choose(&[0]);
    let round = 50.0 + 4.0 * 30.0 * std::f64::consts::SQRT_2;
    assert_eq!(rounded(&case.extents()), rounded(&[(2, cut(0.0, round))]));
    // drawn from the far end
    let mut turned = on;
    let (nodes, points): (Vec<i64>, Vec<_>) = (
        on.2.iter().rev().copied().collect(),
        on.3.iter().rev().copied().collect(),
    );
    (turned.2, turned.3) = (&nodes, &points);
    let case = Case::new(&[MAIN, turned], &houses).choose(&[0]);
    let left = rounded(&[(2, cut(60.0, 60.0 + round))]);
    assert_eq!(rounded(&case.extents()), left);
}

#[test]
fn a_loop_of_two_driveways_is_kept_or_opened_whole() {
    let first: Way = (
        2,
        DRIVEWAY,
        &[2, 12, 13],
        &[(500.0, 100.0), (500.0, 200.0), (500.0, 300.0)],
    );
    let second: Way = (
        3,
        DRIVEWAY,
        &[3, 14, 12],
        &[(700.0, 100.0), (700.0, 200.0), (500.0, 200.0)],
    );
    // both have a house, each before the place where they meet
    let houses = [(510.0, 170.0), (710.0, 170.0)];
    let case = Case::new(&[MAIN, first, second], &houses);
    assert_eq!(rounded(&case.extents()), [(2, cut(0.0, 100.0))]);
    // when the second one goes there is no loop
    let case = case.choose(&[0]);
    let left = rounded(&case.extents());
    assert_eq!(left, [(2, cut(0.0, 70.0)), (3, Extent::Remove)]);
}

#[test]
fn a_short_way_that_closes_a_turning_loop_stays_with_it() {
    let gone = Extent::Remove;
    // round three sides of a yard with a house in it; another way closes the loop at the road, 20 m or 60 m long
    let round: Way = (
        2,
        DRIVEWAY,
        &[2, 12, 13, 14],
        &[
            (500.0, 100.0),
            (500.0, 160.0),
            (520.0, 160.0),
            (520.0, 120.0),
        ],
    );
    let closing: Way = (3, DRIVEWAY, &[14, 3], &[(520.0, 120.0), (520.0, 100.0)]);
    let house = [(490.0, 160.0)];
    for (scale, k) in [(&FULL, 1.0), (&HALF, 0.5)] {
        let case = Case::at(scale, &[MAIN, round, closing], &house);
        assert_eq!(case.extents(), []);
        assert_eq!(case.choose(&[]).extents(), [(2, gone), (3, gone)]);
        // also when it is made of two ways
        let one: Way = (3, DRIVEWAY, &[14, 15], &[(520.0, 120.0), (520.0, 110.0)]);
        let two: Way = (4, DRIVEWAY, &[3, 15], &[(520.0, 100.0), (520.0, 110.0)]);
        let case = Case::at(scale, &[MAIN, round, one, two], &house);
        assert_eq!(case.extents(), []);
        // or when it leads to the driveway of another house
        let other: Way = (5, DRIVEWAY, &[3, 15], &[(600.0, 100.0), (540.0, 120.0)]);
        let one: Way = (3, DRIVEWAY, &[14, 15], &[(520.0, 120.0), (540.0, 120.0)]);
        let both = [house[0], (560.0, 126.0)];
        let case = Case::at(scale, &[MAIN, round, one, other], &both);
        assert_eq!(case.extents(), []);
        let long: Way = (3, DRIVEWAY, &[14, 3], &[(520.0, 120.0), (580.0, 120.0)]);
        let case = Case::at(scale, &[MAIN, round, long], &house);
        assert_eq!(
            rounded(&case.extents()),
            [(2, cut(0.0, 60.0 * k)), (3, gone)]
        );
    }
    // a turning circle of two ways: the house stands at the first half
    let first: Way = (
        2,
        DRIVEWAY,
        &[2, 12, 13, 14],
        &[
            (500.0, 100.0),
            (500.0, 150.0),
            (510.0, 160.0),
            (500.0, 170.0),
        ],
    );
    let second: Way = (
        3,
        DRIVEWAY,
        &[14, 15, 12],
        &[(500.0, 170.0), (490.0, 160.0), (500.0, 150.0)],
    );
    let case = Case::new(&[MAIN, first, second], &[(520.0, 160.0), (510.0, 130.0)]);
    assert_eq!(case.extents(), []);
    // before the circle both can go
    let case = case.choose(&[1]);
    assert_eq!(rounded(&case.extents()), [(2, cut(0.0, 30.0)), (3, gone)]);
}

#[test]
fn a_changed_driveway_is_in_the_report() {
    let road: Way = (2, DRIVEWAY, &[2, 12], &[(500.0, 100.0), (500.0, 250.0)]);
    let case = Case::new(&[MAIN, road], &[(510.0, 180.0)]);
    let list = changed_roads(&case.features, &case.graph(), &case.changes(), &|_| None);
    let [told] = &list[..] else {
        panic!("{list:?}");
    };
    assert_eq!(told.road, "osm/way/2");
    assert!((told.rules["driveway"] - 70.0).abs() < 1e-6, "{told:?}");
}

/// A driveway of two segments: 100 m east and 100 m north from (0, 0), with a node at the bend.
fn driveway() -> Feature {
    road(
        7,
        DRIVEWAY,
        &[70, 71, 72],
        &[(0.0, 0.0), (100.0, 0.0), (100.0, 100.0)],
    )
}

/// The points of `feature`, to the centimetre.
fn points_of(feature: &Feature) -> Vec<(f64, f64)> {
    feature
        .points
        .iter()
        .map(|&(x, y)| ((x * 100.0).round() / 100.0, (y * 100.0).round() / 100.0))
        .collect()
}

/// The driveways of `changes` for `feature`, cut in it.
fn cut_list(feature: &Feature, extent: Extent) -> Vec<Feature> {
    let mut changes = RoadChanges::default();
    changes.driveways.insert(feature.id.clone(), extent);
    let mut features = vec![feature.clone()];
    cut_driveways(&mut features, &changes);
    features
}

#[test]
fn a_driveway_is_cut_at_mid_segment_and_at_its_ends() {
    // from its start to the middle of the first segment
    let [first] = &cut_list(&driveway(), cut(0.0, 50.0))[..] else {
        panic!("one driveway")
    };
    assert_eq!(points_of(first), [(0.0, 0.0), (50.0, 0.0)]);
    // from the middle of the second segment to its end
    let [last] = &cut_list(&driveway(), cut(150.0, 200.0))[..] else {
        panic!("one driveway")
    };
    assert_eq!(points_of(last), [(100.0, 50.0), (100.0, 100.0)]);
    // across the bend, both ends new and the node of the bend kept
    let [middle] = &cut_list(&driveway(), cut(50.0, 150.0))[..] else {
        panic!("one driveway")
    };
    assert_eq!(
        points_of(middle),
        [(50.0, 0.0), (100.0, 0.0), (100.0, 50.0)]
    );
    assert_eq!(middle.nodes.len(), middle.points.len());
    assert_eq!(middle.nodes.get(1), Some(&71));
    // a cut that begins exactly on the node of the bend takes the node, not one of its own
    let [bend] = &cut_list(&driveway(), cut(100.0, 200.0))[..] else {
        panic!("one driveway")
    };
    assert_eq!(points_of(bend), [(100.0, 0.0), (100.0, 100.0)]);
    assert_eq!(bend.nodes, [71, 72]);
    // and so does one that ends on it
    let [start] = &cut_list(&driveway(), cut(0.0, 100.0))[..] else {
        panic!("one driveway")
    };
    assert_eq!(start.nodes, [70, 71]);
    // what is cut away is beyond the ends of the driveway
    let [all] = &cut_list(&driveway(), cut(-10.0, 400.0))[..] else {
        panic!("one driveway")
    };
    assert_eq!(all.points, driveway().points);
    assert_eq!(all.nodes, driveway().nodes);
    // the feature keeps its id and its way, whatever it loses
    for feature in [first, last, middle] {
        assert_eq!(feature.id, driveway().id);
        assert_eq!(feature.way_id, driveway().way_id);
    }
    // nothing left, and a removal: the driveway goes
    assert_eq!(cut_list(&driveway(), cut(100.0, 100.0)).len(), 0);
    assert_eq!(cut_list(&driveway(), Extent::Remove).len(), 0);
}

#[test]
fn a_cut_end_is_no_node_of_a_way_or_of_the_map_edge() {
    let [first] = &cut_list(&driveway(), cut(0.0, 50.0))[..] else {
        panic!("one driveway")
    };
    let end = *first.nodes.last().unwrap();
    // a cut end cannot be an OpenStreetMap node, and no edge cut takes its number
    assert!(end < 0, "{end}");
    assert!(end < -(7 * 4096 + 2), "{end}");
    // the two ends of one cut differ
    let [middle] = &cut_list(&driveway(), cut(50.0, 150.0))[..] else {
        panic!("one driveway")
    };
    assert_ne!(middle.nodes.first(), middle.nodes.last());
}

#[test]
fn what_is_no_number_and_what_is_no_driveway_changes_nothing() {
    let before = driveway();
    for extent in [
        cut(f64::NAN, 50.0),
        cut(10.0, f64::INFINITY),
        cut(f64::NEG_INFINITY, f64::NAN),
    ] {
        let mut changes = RoadChanges::default();
        changes.driveways.insert(before.id.clone(), extent);
        let mut features = vec![before.clone()];
        cut_driveways(&mut features, &changes);
        assert_eq!(features, std::slice::from_ref(&before), "{extent:?}");
    }
    // a road is no driveway: a change that names it leaves it as it is
    let lane = road(8, SERVICE, &[80, 81], &[(0.0, 0.0), (50.0, 0.0)]);
    let [kept] = &cut_list(&lane, Extent::Remove)[..] else {
        panic!("the road is still there")
    };
    assert_eq!(kept, &lane);
    // and a driveway no change names stays whole
    let mut features = vec![before.clone()];
    cut_driveways(&mut features, &RoadChanges::default());
    assert_eq!(features, [before]);
}

#[test]
fn the_changes_of_two_stages_meet_on_one_road() {
    let grey_change = StretchChange {
        grey: vec![(10.0, 40.0)],
        ..StretchChange::default()
    };
    let mut grey = RoadChanges::default();
    grey.stretches
        .insert("osm/way/2".to_string(), grey_change.clone());
    let mut plan = RoadChanges::default();
    plan.stretches.insert(
        "osm/way/2".to_string(),
        StretchChange {
            gravel: Some(RoadRule::FarmRoad),
            extent: Some((RoadRule::ServiceRoad, cut(0.0, 30.0))),
            grey: vec![(40.0, 60.0)],
        },
    );
    plan.stretches.insert(
        "osm/way/3".to_string(),
        StretchChange {
            extent: Some((RoadRule::NarrowBlock, Extent::Remove)),
            ..StretchChange::default()
        },
    );
    plan.driveways
        .insert("osm/way/7/0".to_string(), cut(5.0, 25.0));

    grey.merge(&plan);
    let both = grey.stretches.get("osm/way/2").expect("the road is there");
    // the grey parts of the two stages are one list, in ascending order
    assert_eq!(both.grey, [(10.0, 60.0)], "{both:?}");
    assert_eq!(both.gravel, Some(RoadRule::FarmRoad));
    assert_eq!(both.extent, Some((RoadRule::ServiceRoad, cut(0.0, 30.0))));
    assert_eq!(
        grey.stretches.get("osm/way/3").map(|c| c.extent),
        Some(Some((RoadRule::NarrowBlock, Extent::Remove)))
    );
    assert_eq!(grey.driveways.get("osm/way/7/0"), Some(&cut(5.0, 25.0)));

    // what the first stage said stays: it was decided there
    let mut first = RoadChanges::default();
    first.stretches.insert(
        "osm/way/2".to_string(),
        StretchChange {
            extent: Some((RoadRule::NarrowBlock, Extent::Remove)),
            ..StretchChange::default()
        },
    );
    first.merge(&plan);
    let kept = first.stretches.get("osm/way/2").expect("the road is there");
    assert_eq!(kept.extent, Some((RoadRule::NarrowBlock, Extent::Remove)));
    assert_eq!(kept.gravel, Some(RoadRule::FarmRoad));

    // merging the same changes again adds nothing
    let once = grey.clone();
    grey.merge(&plan);
    assert_eq!(grey, once);
    // and into a list of nothing, the changes are those of the second stage
    let mut empty = RoadChanges::default();
    empty.merge(&plan);
    assert_eq!(empty, plan);
}

#[test]
fn a_change_of_another_rule_is_there_already() {
    // two service roads round the houses; an earlier rule took one, so the other is needed
    let round = |id: i64, y: f64| -> (i64, Vec<(f64, f64)>) {
        (
            id,
            vec![(500.0, 100.0), (500.0, y), (700.0, y), (700.0, 100.0)],
        )
    };
    let (a, b) = (round(2, 160.0), round(3, 170.0));
    let ends: [Way; 2] = [
        (4, TERTIARY, &[2, 21], &[(500.0, 100.0), (100.0, 100.0)]),
        (5, TERTIARY, &[3, 22], &[(700.0, 100.0), (1200.0, 100.0)]),
    ];
    let ways = [
        (a.0, SERVICE, &[2, 31, 32, 3][..], &a.1[..]),
        (b.0, SERVICE, &[2, 41, 42, 3][..], &b.1[..]),
        ends[0],
        ends[1],
    ];
    let case = Case::new(&ways, &HAMLET).choose(&[]);
    let graph = case.graph();
    let id = |way: i64| {
        let s = graph.stretches.iter().find(|s| s.made_of() == [way]);
        s.unwrap().id.clone()
    };
    let gone = StretchChange {
        extent: Some((RoadRule::NarrowBlock, Extent::Remove)),
        ..StretchChange::default()
    };
    let mut out = changes([(id(3).as_str(), gone.clone())]);
    let groups = groups(&case.sites, &FULL);
    let served = Served {
        sites: &case.sites,
        groups: &groups,
        chosen: &case.chosen,
        classes: &case.classes,
        scale: &FULL,
    };
    service_roads(&graph, &case.features, &served, &|_| false, &mut out);
    assert_eq!(out, changes([(id(3).as_str(), gone)]));
}

#[test]
fn values_that_are_no_numbers_change_nothing_and_do_no_harm() {
    let road: Way = (2, SERVICE, &[2, 12], &[(500.0, 100.0), (500.0, 200.0)]);
    let bad: Way = (3, SERVICE, &[3, 13], &[(700.0, 100.0), (700.0, f64::NAN)]);
    let path: Way = (
        4,
        DRIVEWAY,
        &[3, 14],
        &[(700.0, 100.0), (f64::INFINITY, 0.0)],
    );
    let mut houses = HAMLET.to_vec();
    houses.extend([(500.0, 170.0), (540.0, 170.0)]);
    let mut case = Case::new(&[MAIN, road, bad, path], &houses);
    case.sites[6].rect.centre = (f64::NAN, 1.0);
    case.sites[7].rect.half = (f64::INFINITY, 1.0);
    // the others have no entry and count as dropped
    case.chosen.truncate(1);
    assert_eq!(rounded(&case.extents()), [(2, cut(0.0, 32.0))]);
    // they are a farm, and the broken road is not part of it
    assert_eq!(case.gravel(), [2]);
    // broken ones that are chosen serve and hold nothing
    case.chosen = (0..8).map(|i| i == 0 || i > 5).collect();
    assert_eq!(rounded(&case.extents()), [(2, cut(0.0, 32.0))]);
}

/// How far the wall of a building is from the nearest road, to half a metre, on a map of full size.
#[expect(clippy::indexing_slicing, reason = "windows of two")]
fn away(graph: &RoadGraph, site: &Site) -> f64 {
    let roads = graph.stretches.iter();
    roads
        .filter(|s| s.drivable && !s.bridge && !s.tunnel)
        .flat_map(|s| s.points.windows(2))
        .flat_map(|pair| {
            let (a, b) = (pair[0], pair[1]);
            let steps = (polyline_length(pair) * 2.0).ceil().max(1.0);
            std::iter::successors(Some(0.0_f64), move |k| (*k < steps).then_some(k + 1.0))
                .map(move |k| (a.0 + k / steps * (b.0 - a.0), a.1 + k / steps * (b.1 - a.1)))
        })
        .map(|p| site.rect.distance(p))
        .fold(f64::INFINITY, f64::min)
}

/// A road or path of the property test, with its own nodes and points.
type OwnWay = (
    i64,
    &'static [(&'static str, &'static str)],
    Vec<i64>,
    Vec<(f64, f64)>,
);

/// The places where the street paths begin or end at a road, or pass one, as far as the paths stay: way and point.
#[expect(
    clippy::indexing_slicing,
    reason = "windows of two, and one point more each time"
)]
fn on_roads(case: &Case, graph: &RoadGraph, changes: &RoadChanges) -> Vec<(i64, (f64, f64))> {
    let mut found = Vec::new();
    for f in &case.features {
        if !matches!(f.kind, FeatureKind::Path { street: true, .. }) {
            continue;
        }
        let (from, to) = match changes.driveways.get(&f.id) {
            Some(Extent::Remove) => continue,
            Some(Extent::Cut { from_m, to_m }) => (*from_m, *to_m),
            None => (0.0, f64::INFINITY),
        };
        for (n, &p) in f.points.iter().enumerate() {
            let at = polyline_length(&f.points[..=n]);
            let on_road = |s: &Stretch| {
                let line = s.points.windows(2);
                s.family.line_kind() == LineKind::Road
                    && line
                        .into_iter()
                        .any(|w| segment_distance(p, w[0], w[1]) < 0.01)
            };
            if from - 0.01 <= at && at <= to + 0.01 && graph.stretches.iter().any(on_road) {
                found.push((f.way_id, p));
            }
        }
    }
    found
}

/// Corners of the streets of the property test: 6 by 4 of them, 60 m apart.
const CORNERS: (i64, i64) = (6, 4);

proptest! {
    #[test]
    fn the_network_never_falls_apart_with_the_choice_of_the_buildings(
        streets in proptest::collection::vec(0_usize..14, 38),
        paths in proptest::collection::vec((0_i64..62, 0_i64..62, 0_usize..5, any::<bool>()), 0..12),
        houses in proptest::collection::vec((5.0..295.0_f64, 5.0..175.0_f64), 0..45),
        chosen in proptest::collection::vec(proptest::bool::weighted(0.3), 45),
        lot in proptest::option::weighted(0.3, (0.0..240.0_f64, 0.0..120.0_f64)),
        rail in proptest::bool::weighted(0.3),
        out in proptest::bool::weighted(0.3),
    ) {
        #[expect(clippy::cast_precision_loss, reason = "small numbers")]
        let corner = |n: i64| (60.0 * (n % CORNERS.0) as f64, 60.0 * (n / CORNERS.0) as f64);
        let kinds: [&'static [(&str, &str)]; 6] = [
            TERTIARY,
            RESIDENTIAL,
            UNCLASSIFIED,
            TRACK,
            &[("highway", "service"), ("bridge", "yes")],
            &[("highway", "service"), ("naves:keep", "yes")],
        ];
        let right = (0..CORNERS.0 * CORNERS.1)
            .filter(|n| n % CORNERS.0 < CORNERS.0 - 1)
            .map(|n| (n, n + 1));
        let up = (0..CORNERS.0 * (CORNERS.1 - 1)).map(|n| (n, n + CORNERS.0));
        let edges: Vec<(i64, i64)> = right.chain(up).collect();
        // corners are the nodes 0 to 23, the middles of the streets 24 to 61, the free ends of paths follow
        let place = |n: i64| match usize::try_from(n - CORNERS.0 * CORNERS.1) {
            Ok(edge) => {
                let (a, b) = edges[edge];
                let (p, q) = (corner(a), corner(b));
                (f64::midpoint(p.0, q.0) + 2.0, f64::midpoint(p.1, q.1) + 1.0)
            }
            Err(_) => corner(n),
        };
        // the last corner can be a place where the road leaves the map
        let id = |n: i64| if out && n == 23 { -3 } else { n };
        let mut ways: Vec<OwnWay> = Vec::new();
        for ((&(a, b), kind), middle) in edges.iter().zip(&streets).zip(24..) {
            // 0 to 5 the kinds above, 6 to 8 no street, the others a service road
            if !(6..9).contains(kind) {
                let points = [a, middle, b].map(place).to_vec();
                let tags = *kinds.get(*kind).unwrap_or(&SERVICE);
                ways.push((middle, tags, vec![id(a), middle, id(b)], points));
            }
        }
        for (&(a, b, kind, through), n) in paths.iter().zip(100..) {
            let tags = [DRIVEWAY, DRIVEWAY, DRIVEWAY, AISLE, KEPT_DRIVEWAY][kind];
            let (p, q) = (place(a), place(b));
            // to another street, or 30 m towards it
            let far = (q.0 - p.0).hypot(q.1 - p.1).max(1.0);
            let end = (p.0 + 30.0 * (q.0 - p.0) / far, p.1 + 30.0 * (q.1 - p.1) / far + 5.0);
            let (last, points) = if through { (id(b), vec![p, end, q]) } else { (n + 100, vec![p, end]) };
            let mut nodes = vec![id(a), last];
            if through {
                nodes.insert(1, n + 100);
            }
            ways.push((n, tags, nodes, points));
        }
        let ways: Vec<Way> = ways.iter().map(|w| (w.0, w.1, &w.2[..], &w.3[..])).collect();
        let mut case = Case::new(&ways, &houses);
        case.chosen = chosen;
        case.lots.extend(lot.map(|(x, y)| car_park(1000, x, y)));
        if rail {
            let mut rail = rail_at(500, 250.0);
            rail.points = vec![(140.0, -10.0), (140.0, 500.0)];
            case.features.push(rail);
        }
        let graph = case.graph();
        let changes = case.changes();
        let after = apply(&graph, &changes);
        let parts = |g: &RoadGraph| netclean::components(&split_rails(g).0);
        prop_assert!(parts(&after) <= parts(&graph));
        // no chosen building loses the road it stands at
        for (site, _) in case.sites.iter().zip(&case.chosen).filter(|(_, c)| **c) {
            let before = away(&graph, site);
            if before <= 39.0 {
                let now = away(&after, site);
                prop_assert!(now <= before + 1.0, "{:?}: {before}, {now}", site.rect.centre);
            }
        }
        // no path that stays loses a road it starts from
        prop_assert_eq!(on_roads(&case, &graph, &changes), on_roads(&case, &after, &changes));
        // what may not change is as it was
        let exempt = exempt(&case.lots, 4.0);
        for s in graph.stretches.iter().filter(|s| exempt(s)) {
            prop_assert!(after.stretches.contains(s), "{}", s.id);
        }
        // the same answer again
        prop_assert_eq!(case.changes(), changes);
    }
}

// ---- rule 5: blocks too narrow for houses ----

/// A road of a class that may never go: a secondary road, the 9 m family.
const SECONDARY: &[(&str, &str)] = &[("highway", "secondary")];

/// A service road the user holds: no rule may change it, and it has no class.
const KEPT_SERVICE: &[(&str, &str)] = &[("highway", "service"), ("naves:keep", "yes")];

/// The east-west streets of the grids below: the 7 m family like the small streets, but no small street itself, so that
/// a street that turns a corner stays a stretch of its own.
const CROSS: &[(&str, &str)] = TERTIARY;

/// The ways of a grid: north-south streets at `xs`, joined by one east-west street at each of `ys`. The way ids are
/// 10, 11, 12 ... for the north-south streets and 100 and 101 for the east-west ones.
fn grid_ways(
    xs: &[f64],
    ys: [f64; 2],
    class: &dyn Fn(usize) -> &'static [(&'static str, &'static str)],
) -> Vec<OwnWay> {
    let node = |at: usize, high: bool| i64::try_from(10 * at + usize::from(high) + 1).unwrap();
    let mut ways: Vec<OwnWay> = Vec::new();
    for (at, &x) in xs.iter().enumerate() {
        ways.push((
            i64::try_from(10 + at).unwrap(),
            class(at),
            vec![node(at, false), node(at, true)],
            vec![(x, ys[0]), (x, ys[1])],
        ));
    }
    for (n, &y) in ys.iter().enumerate() {
        ways.push((
            i64::try_from(100 + n).unwrap(),
            CROSS,
            (0..xs.len()).map(|at| node(at, n == 1)).collect(),
            xs.iter().map(|&x| (x, y)).collect(),
        ));
    }
    ways
}

/// A village in a grid of streets at 1:1, so a metre on the map is a metre in reality: `extra` ways (paths, a lane)
/// beyond the grid, and a house of 10 by 8 m at each of `houses`.
fn grid_with(
    xs: &[f64],
    ys: [f64; 2],
    class: &dyn Fn(usize) -> &'static [(&'static str, &'static str)],
    extra: &[OwnWay],
    houses: &[(f64, f64)],
) -> Case {
    let mut owned = grid_ways(xs, ys, class);
    owned.extend(extra.iter().cloned());
    let ways: Vec<Way> = owned
        .iter()
        .map(|(id, tags, nodes, points)| (*id, *tags, &nodes[..], &points[..]))
        .collect();
    Case::new(&ways, houses)
}

/// The same grid without extra ways, from y = 0 to y = 40.
fn grid(
    xs: &[f64],
    class: &dyn Fn(usize) -> &'static [(&'static str, &'static str)],
    houses: &[(f64, f64)],
) -> Case {
    grid_with(xs, [0.0, 40.0], class, &[], houses)
}

/// Five houses in each block of the grid `xs`: enough of them for a village.
fn houses_in(xs: &[f64]) -> Vec<(f64, f64)> {
    let mut houses = Vec::new();
    for pair in xs.windows(2) {
        let (from, to) = (pair.first().copied(), pair.last().copied());
        if let (Some(from), Some(to)) = (from, to) {
            let middle = f64::midpoint(from, to);
            houses.extend([7.0, 14.0, 21.0, 28.0, 35.0].map(|y| (middle, y)));
        }
    }
    houses
}

/// The way of a street path from `from` to `to`, with these tags.
fn street_path(
    id: i64,
    tags: &'static [(&'static str, &'static str)],
    from: i64,
    to: i64,
    at: [(f64, f64); 2],
) -> OwnWay {
    (id, tags, vec![from, to], at.to_vec())
}

impl Case {
    /// The sides of the landmarks, as `plan` hands them to the rule, on `graph`.
    fn landmarks_of(&self, graph: &RoadGraph) -> Vec<SideId> {
        let found = groups(&self.sites, &self.scale);
        let assigned = roles(&self.sites, &found, &self.scale);
        let beside = feet(&self.sites, &found, &assigned, graph, &self.scale);
        let roles = &assigned;
        let of = beside.iter().zip(roles);
        of.filter(|(_, role)| **role == Role::Landmark)
            .filter_map(|(foot, _)| foot.as_ref().map(|foot| foot.side.clone()))
            .collect()
    }

    /// What the narrow blocks rule makes of `graph`, on this case's ways and buildings.
    fn narrow_of(&self, graph: &RoadGraph) -> (RoadChanges, NarrowBlocks) {
        let found = groups(&self.sites, &self.scale);
        let served = Served {
            sites: &self.sites,
            groups: &found,
            chosen: &self.chosen,
            classes: &self.classes,
            scale: &self.scale,
        };
        let exempt = exempt(&self.lots, 4.0);
        let mut out = RoadChanges::default();
        let count = narrow_blocks(
            graph,
            &self.features,
            &served,
            &self.lots,
            &self.landmarks_of(graph),
            &exempt,
            &mut out,
        );
        (out, count)
    }

    /// What the narrow blocks rule changes, and what it found.
    fn narrow(&self) -> (RoadChanges, NarrowBlocks) {
        self.narrow_of(&self.graph())
    }

    /// The ways the narrow blocks rule removes, ascending.
    fn narrow_ways(&self) -> Vec<i64> {
        let (changes, _) = self.narrow();
        let mut ways: Vec<i64> = changes
            .stretches
            .iter()
            .filter(|(_, c)| {
                c.extent
                    .is_some_and(|(rule, _)| rule == RoadRule::NarrowBlock)
            })
            .flat_map(|(id, _)| naves_core::roadnet::stretch_ways(id))
            .collect();
        ways.sort_unstable();
        ways
    }
}

#[test]
fn two_streets_14_m_apart_become_one() {
    // blocks of 14 m: between two 7 m small streets 7 m of free ground is left, less than a house and its distances
    let case = grid(
        &[0.0, 14.0, 42.0],
        &|_| RESIDENTIAL,
        &houses_in(&[0.0, 14.0, 42.0]),
    );
    let (changes, count) = case.narrow();
    assert_eq!(count.blocks, 2);
    assert_eq!(count.narrow, 1);
    assert_eq!(case.narrow_ways(), [11]);
    let removed = changes
        .stretches
        .iter()
        .find(|(id, _)| id.starts_with("11:"))
        .map(|(_, c)| c.extent);
    assert_eq!(removed, Some(Some((RoadRule::NarrowBlock, Extent::Remove))));
    assert_eq!(
        count.taken.get(&StreetClass::Residential).map(|t| t.0),
        Some(1)
    );
}

#[test]
fn at_30_m_both_stay() {
    // 23 m of free ground between the roads: a house fits, with room to spare
    let case = grid(
        &[0.0, 30.0, 60.0],
        &|_| RESIDENTIAL,
        &houses_in(&[0.0, 30.0, 60.0]),
    );
    let (_, count) = case.narrow();
    assert_eq!(count.blocks, 2);
    assert_eq!(count.narrow, 0);
    assert_eq!(case.narrow_ways(), [0_i64; 0]);
}

#[test]
fn the_service_road_goes_before_the_residential_one() {
    // the block between the two middle streets has a service road on one side and a residential one on the other, and
    // both lead on to another block, so the service road goes although its way has the lower id
    let houses = [houses_in(&[-14.0, 0.0]), houses_in(&[14.0, 42.0])].concat();
    let both = grid(&[-28.0, -14.0, 0.0, 14.0, 42.0], &|_| RESIDENTIAL, &houses);
    let service = grid(
        &[-28.0, -14.0, 0.0, 14.0, 42.0],
        &|at| if at == 1 { SERVICE } else { RESIDENTIAL },
        &houses,
    );
    // of two roads of one class the higher way id goes
    assert_eq!(both.narrow_ways(), [12]);
    // the class counts before the id
    assert_eq!(service.narrow_ways(), [11]);
}

#[test]
fn a_main_road_and_a_landmarks_street_stay() {
    // a secondary road on one side of the block and a street with a church on the other: neither may go
    let mut houses = vec![(-5.0, 20.0)];
    houses.extend(houses_in(&[14.0, 42.0]));
    houses.extend(houses_in(&[-14.0, 0.0]));
    let case = grid(
        &[-28.0, -14.0, 0.0, 14.0, 42.0],
        &|at| if at == 1 { SECONDARY } else { RESIDENTIAL },
        &houses,
    );
    let mut case = case;
    if let Some(church) = case.sites.first_mut() {
        church
            .tags
            .insert("building".to_string(), "church".to_string());
    }
    let graph = case.graph();
    assert!(
        case.landmarks_of(&graph)
            .iter()
            .any(|side| side.stretch.starts_with("12:"))
    );
    let (_, count) = case.narrow();
    assert_eq!(count.narrow, 1);
    assert_eq!(case.narrow_ways(), [0_i64; 0]);
    assert_eq!(count.kept.get("main_road"), Some(&1));
    assert_eq!(count.kept.get("landmark"), Some(&1));
}

#[test]
fn a_street_the_user_holds_stays() {
    // the service road is the user's: the residential one goes, although it is the more important one
    let houses = [houses_in(&[-14.0, 0.0]), houses_in(&[14.0, 42.0])].concat();
    let case = grid(
        &[-28.0, -14.0, 0.0, 14.0, 42.0],
        &|at| {
            if at == 1 { KEPT_SERVICE } else { RESIDENTIAL }
        },
        &houses,
    );
    assert_eq!(case.narrow_ways(), [12]);
}

#[test]
fn a_dead_end_is_no_block() {
    // a service lane that ends inside the block separates nothing: the residential street goes, the lane stays
    let houses = [houses_in(&[-14.0, 0.0]), houses_in(&[14.0, 42.0])].concat();
    let lane = street_path(200, SERVICE, 21, 201, [(0.0, 0.0), (-7.0, 20.0)]);
    let case = grid_with(
        &[-28.0, -14.0, 0.0, 14.0, 42.0],
        [0.0, 40.0],
        &|at| if at == 1 { SECONDARY } else { RESIDENTIAL },
        &[lane],
        &houses,
    );
    assert_eq!(case.narrow_ways(), [12]);
    let (changes, _) = case.narrow();
    assert!(
        !changes.stretches.keys().any(|id| id.starts_with("200:")),
        "{:?}",
        changes.stretches.keys().collect::<Vec<_>>()
    );
}

#[test]
fn a_block_without_buildings_is_left_alone() {
    // only the two first blocks hold houses: the third one is narrow too, but no rule looks at it
    let houses = houses_in(&[0.0, 14.0, 28.0]);
    let case = grid(&[0.0, 14.0, 28.0, 42.0], &|_| RESIDENTIAL, &houses);
    let (_, count) = case.narrow();
    assert_eq!(count.blocks, 2);
    assert_eq!(case.narrow_ways(), [11]);
}

#[test]
fn a_street_with_a_car_park_aisle_stays() {
    // the aisle of a car park that no rule may cut begins at the street: the street may not go
    let aisle = street_path(900, AISLE, 30, 901, [(14.0, 20.0), (24.0, 20.0)]);
    let mut ways = grid_ways(&[0.0, 14.0, 42.0], [0.0, 40.0], &|_| RESIDENTIAL);
    // the street that would go has a node where the aisle begins
    for way in &mut ways {
        if way.0 == 11 {
            way.2 = vec![11, 30, 12];
            way.3 = vec![(14.0, 0.0), (14.0, 20.0), (14.0, 40.0)];
        }
    }
    ways.push(aisle);
    let ways: Vec<Way> = ways
        .iter()
        .map(|(id, tags, nodes, points)| (*id, *tags, &nodes[..], &points[..]))
        .collect();
    let case = Case::new(&ways, &houses_in(&[0.0, 14.0, 42.0]));
    let (_, count) = case.narrow();
    assert_eq!(count.narrow, 1);
    assert_eq!(case.narrow_ways(), [0_i64; 0]);
    assert_eq!(count.kept.get("path"), Some(&1));
}

#[test]
fn the_driveway_of_a_removed_street_goes() {
    // one driveway leaves the street that goes and touches nothing else, the other leaves a street that stays
    let goes = street_path(900, DRIVEWAY, 30, 901, [(14.0, 20.0), (24.0, 20.0)]);
    let stays = street_path(902, DRIVEWAY, 22, 903, [(42.0, 40.0), (48.0, 52.0)]);
    let mut ways = grid_ways(&[0.0, 14.0, 42.0], [0.0, 40.0], &|_| RESIDENTIAL);
    for way in &mut ways {
        if way.0 == 11 {
            way.2 = vec![11, 30, 12];
            way.3 = vec![(14.0, 0.0), (14.0, 20.0), (14.0, 40.0)];
        }
    }
    ways.extend([goes, stays]);
    let ways: Vec<Way> = ways
        .iter()
        .map(|(id, tags, nodes, points)| (*id, *tags, &nodes[..], &points[..]))
        .collect();
    let case = Case::new(&ways, &houses_in(&[0.0, 14.0, 42.0]));
    let (changes, _) = case.narrow();
    assert_eq!(
        changes.driveways.get("osm/way/900/0"),
        Some(&Extent::Remove)
    );
    assert!(!changes.driveways.contains_key("osm/way/902/0"));
}

#[test]
fn three_narrow_blocks_in_a_row_are_judged_again_after_each() {
    // four blocks of 14 m and three streets between them: the first and the last street between two blocks go, the
    // middle one stays, which is only so because the joined blocks are measured anew
    let xs = [0.0, 14.0, 28.0, 42.0, 56.0];
    let case = grid(&xs, &|_| RESIDENTIAL, &houses_in(&xs));
    let (_, count) = case.narrow();
    assert_eq!(count.blocks, 4);
    assert_eq!(count.narrow, 4);
    assert_eq!(case.narrow_ways(), [11, 13]);
}

#[test]
fn the_houses_of_the_removed_street_belong_to_the_other() {
    let mut houses = houses_in(&[0.0, 14.0, 42.0]);
    houses[0] = (8.0, 20.0);
    let case = grid(&[0.0, 14.0, 42.0], &|_| RESIDENTIAL, &houses);
    let found = groups(&case.sites, &case.scale);
    let before = feet(
        &case.sites,
        &found,
        &roles(&case.sites, &found, &case.scale),
        &case.graph(),
        &case.scale,
    );
    let front = before.first().cloned().flatten();
    assert!(
        front
            .as_ref()
            .is_some_and(|f| f.side.stretch.starts_with("11:")),
        "{front:?}"
    );
    let (changes, _) = case.narrow();
    let after = apply(&case.graph(), &changes);
    let sides = feet(
        &case.sites,
        &found,
        &roles(&case.sites, &found, &case.scale),
        &after,
        &case.scale,
    );
    let front = sides.first().cloned().flatten();
    assert!(
        front
            .as_ref()
            .is_some_and(|f| f.side.stretch.starts_with("10:")),
        "{front:?}"
    );
}

#[test]
fn the_narrow_blocks_do_not_depend_on_the_input_order() {
    let xs = [0.0, 14.0, 28.0, 42.0, 56.0];
    let houses = houses_in(&xs);
    let first = grid(&xs, &|_| RESIDENTIAL, &houses);
    let mut ways = grid_ways(&xs, [0.0, 40.0], &|_| RESIDENTIAL);
    ways.reverse();
    let ways: Vec<Way> = ways
        .iter()
        .map(|(id, tags, nodes, points)| (*id, *tags, &nodes[..], &points[..]))
        .collect();
    let other = Case::new(&ways, &houses.iter().rev().copied().collect::<Vec<_>>());
    let (a, count_a) = first.narrow();
    let (b, count_b) = other.narrow();
    assert_eq!(count_a, count_b);
    assert_eq!(a, b);
}

#[test]
fn an_empty_block_beside_a_narrow_one_widens_it() {
    // the block with the houses is 10 m wide, the empty block beside it 20 m: joined they are 30 m wide, so the street
    // on the other side stays. Measured without the empty block the joined one would still be narrow and take it.
    let houses: Vec<(f64, f64)> = [3.0, 7.0, 11.0, 15.0, 19.0, 23.0, 27.0, 31.0, 35.0, 39.0]
        .iter()
        .map(|&y| (5.0, y))
        .collect();
    let case = grid(&[-60.0, 0.0, 10.0, 30.0], &|_| RESIDENTIAL, &houses);
    let (_, count) = case.narrow();
    assert_eq!(count.blocks, 1);
    assert_eq!(count.narrow, 1);
    assert_eq!(case.narrow_ways(), [12]);
}

#[test]
fn a_joined_block_that_is_joined_again_is_measured_whole() {
    // blocks of 7 m, so that a joined block stays narrow and is joined once more: each street goes once, and the
    // union of two blocks is what is measured
    let xs = [0.0, 7.0, 14.0, 21.0, 28.0, 35.0];
    let case = grid(&xs, &|_| RESIDENTIAL, &houses_in(&xs));
    let (_, count) = case.narrow();
    assert_eq!(count.blocks, 5);
    let taken: usize = count.taken.values().map(|t| t.0).sum();
    assert_eq!(case.narrow_ways(), [11, 12, 13, 14]);
    assert_eq!(taken, 4);
}

#[test]
fn a_track_between_two_blocks_stays() {
    // a track is no small street a rule may take
    let case = grid(
        &[0.0, 14.0, 42.0],
        &|at| if at == 1 { TRACK } else { RESIDENTIAL },
        &houses_in(&[0.0, 14.0, 42.0]),
    );
    let (_, count) = case.narrow();
    assert_eq!(count.narrow, 1);
    assert_eq!(case.narrow_ways(), [0_i64; 0]);
    assert_eq!(count.kept.get("class"), Some(&1));
}

#[test]
fn a_street_of_class_main_stays() {
    // the way is small, but the ways after the user's edits give it the class of a main road: it stays
    let mut case = grid(
        &[0.0, 14.0, 42.0],
        &|_| RESIDENTIAL,
        &houses_in(&[0.0, 14.0, 42.0]),
    );
    case.classes.insert(11, StreetClass::Main);
    let (_, count) = case.narrow();
    assert_eq!(count.narrow, 1);
    assert_eq!(case.narrow_ways(), [0_i64; 0]);
    assert_eq!(count.kept.get("class"), Some(&1));
}

#[test]
fn a_driveway_into_a_car_park_keeps_the_street() {
    // a path to a lot is no driveway a rule may cut: the street it begins at stays
    let drive = street_path(900, DRIVEWAY, 30, 901, [(14.0, 20.0), (35.0, -5.0)]);
    let mut ways = grid_ways(&[0.0, 14.0, 42.0], [0.0, 40.0], &|_| RESIDENTIAL);
    for way in &mut ways {
        if way.0 == 11 {
            way.2 = vec![11, 30, 12];
            way.3 = vec![(14.0, 0.0), (14.0, 20.0), (14.0, 40.0)];
        }
    }
    ways.push(drive);
    let ways: Vec<Way> = ways
        .iter()
        .map(|(id, tags, nodes, points)| (*id, *tags, &nodes[..], &points[..]))
        .collect();
    let mut case = Case::new(&ways, &houses_in(&[0.0, 14.0, 42.0]));
    case.lots.push(car_park(1000, 30.0, -30.0));
    let (changes, count) = case.narrow();
    assert_eq!(count.narrow, 1);
    assert_eq!(case.narrow_ways(), [0_i64; 0]);
    assert_eq!(count.kept.get("path"), Some(&1));
    assert!(changes.driveways.is_empty());
}

#[test]
fn a_driveway_with_an_aisle_behind_it_keeps_the_street() {
    // the driveway and the aisle hang on one another: the set holds a path no rule may cut, so the street stays
    let drive = street_path(900, DRIVEWAY, 30, 901, [(14.0, 20.0), (24.0, 20.0)]);
    let aisle = street_path(902, AISLE, 901, 902, [(24.0, 20.0), (24.0, 32.0)]);
    let mut ways = grid_ways(&[0.0, 14.0, 42.0], [0.0, 40.0], &|_| RESIDENTIAL);
    for way in &mut ways {
        if way.0 == 11 {
            way.2 = vec![11, 30, 12];
            way.3 = vec![(14.0, 0.0), (14.0, 20.0), (14.0, 40.0)];
        }
    }
    ways.extend([drive, aisle]);
    let ways: Vec<Way> = ways
        .iter()
        .map(|(id, tags, nodes, points)| (*id, *tags, &nodes[..], &points[..]))
        .collect();
    let case = Case::new(&ways, &houses_in(&[0.0, 14.0, 42.0]));
    let (changes, count) = case.narrow();
    assert_eq!(count.narrow, 1);
    assert_eq!(case.narrow_ways(), [0_i64; 0]);
    assert_eq!(count.kept.get("path"), Some(&1));
    assert!(changes.driveways.is_empty());
}

#[test]
fn the_driveways_on_a_driveway_go_with_it() {
    // both hang on the street that goes and on nothing else: the whole set goes
    let drive = street_path(900, DRIVEWAY, 30, 901, [(14.0, 20.0), (24.0, 20.0)]);
    let behind = street_path(902, DRIVEWAY, 901, 903, [(24.0, 20.0), (24.0, 32.0)]);
    let mut ways = grid_ways(&[0.0, 14.0, 42.0], [0.0, 40.0], &|_| RESIDENTIAL);
    for way in &mut ways {
        if way.0 == 11 {
            way.2 = vec![11, 30, 12];
            way.3 = vec![(14.0, 0.0), (14.0, 20.0), (14.0, 40.0)];
        }
    }
    ways.extend([drive, behind]);
    let ways: Vec<Way> = ways
        .iter()
        .map(|(id, tags, nodes, points)| (*id, *tags, &nodes[..], &points[..]))
        .collect();
    let case = Case::new(&ways, &houses_in(&[0.0, 14.0, 42.0]));
    let (changes, _) = case.narrow();
    assert_eq!(
        changes.driveways.get("osm/way/900/0"),
        Some(&Extent::Remove)
    );
    assert_eq!(
        changes.driveways.get("osm/way/902/0"),
        Some(&Extent::Remove)
    );
}

#[test]
fn a_set_of_driveways_that_joins_another_road_stays() {
    // the second driveway of the set reaches a street that stays: the set stays whole
    let drive = street_path(900, DRIVEWAY, 30, 901, [(14.0, 20.0), (24.0, 20.0)]);
    let through = street_path(902, DRIVEWAY, 901, 903, [(24.0, 20.0), (42.0, 20.0)]);
    let mut ways = grid_ways(&[0.0, 14.0, 42.0], [0.0, 40.0], &|_| RESIDENTIAL);
    for way in &mut ways {
        if way.0 == 11 {
            way.2 = vec![11, 30, 12];
            way.3 = vec![(14.0, 0.0), (14.0, 20.0), (14.0, 40.0)];
        }
    }
    ways.extend([drive, through]);
    let ways: Vec<Way> = ways
        .iter()
        .map(|(id, tags, nodes, points)| (*id, *tags, &nodes[..], &points[..]))
        .collect();
    let case = Case::new(&ways, &houses_in(&[0.0, 14.0, 42.0]));
    let (changes, _) = case.narrow();
    assert!(changes.driveways.is_empty(), "{:?}", changes.driveways);
}

/// A class for a street of the random grid: the five the rule may take, a track, a main road, or none at all.
fn grid_class(kind: usize) -> Option<&'static [(&'static str, &'static str)]> {
    match kind {
        0 => Some(SERVICE),
        1 => Some(LIVING),
        2 => Some(RESIDENTIAL),
        3 => Some(UNCLASSIFIED),
        4 => Some(TERTIARY),
        5 => Some(TRACK),
        6 => Some(SECONDARY),
        _ => None,
    }
}

/// A grid of `columns` by `rows` streets at the spacings of `steps`, each of the class `kinds` gives it (a street may be
/// missing), and three houses in each of the blocks `houses` marks: the ways and the places of the houses.
fn random_grid(
    columns: usize,
    rows: usize,
    steps: &[f64],
    kinds: &[usize],
    houses: &[bool],
) -> (Vec<OwnWay>, Vec<(f64, f64)>) {
    let mut x: Vec<f64> = vec![0.0];
    for k in 0..columns.saturating_sub(1) {
        x.push(x.last().copied().unwrap_or_default() + steps.get(k).copied().unwrap_or(20.0));
    }
    let mut y: Vec<f64> = vec![0.0];
    for k in 0..rows.saturating_sub(1) {
        y.push(y.last().copied().unwrap_or_default() + steps.get(6 + k).copied().unwrap_or(20.0));
    }
    let node = |at: usize, other: usize| i64::try_from(100 * at + other + 1).unwrap();
    let mut ways: Vec<OwnWay> = Vec::new();
    for (i, &at) in x.iter().enumerate() {
        let Some(tags) = kinds.get(i).and_then(|&k| grid_class(k)) else {
            continue;
        };
        let (low, high) = (y.first().copied(), y.last().copied());
        let (Some(low), Some(high)) = (low, high) else {
            continue;
        };
        ways.push((
            i64::try_from(10 + i).unwrap(),
            tags,
            vec![node(i, 0), node(i, rows.saturating_sub(1))],
            vec![(at, low), (at, high)],
        ));
    }
    for (j, &at) in y.iter().enumerate() {
        let Some(tags) = kinds.get(columns + j).and_then(|&k| grid_class(k)) else {
            continue;
        };
        let points: Vec<(f64, f64)> = x.iter().map(|&across| (across, at)).collect();
        ways.push((
            i64::try_from(40 + j).unwrap(),
            tags,
            (0..x.len()).map(|i| node(i, j)).collect(),
            points,
        ));
    }
    let mut places: Vec<(f64, f64)> = Vec::new();
    for i in 0..columns.saturating_sub(1) {
        for j in 0..rows.saturating_sub(1) {
            if !houses.get(i * rows + j).copied().unwrap_or(false) {
                continue;
            }
            let (Some(&left), Some(&right)) = (x.get(i), x.get(i + 1)) else {
                continue;
            };
            let (Some(&low), Some(&high)) = (y.get(j), y.get(j + 1)) else {
                continue;
            };
            for share in [0.25, 0.5, 0.75] {
                places.push((f64::midpoint(left, right), low + share * (high - low)));
            }
        }
    }
    (ways, places)
}

proptest! {
    // the bookkeeping of the joined blocks, told by the faces walked anew after the removals
    #[test]
    fn the_narrow_blocks_are_done_when_the_blocks_are_joined(
        columns in 3_usize..6,
        rows in 3_usize..6,
        steps in proptest::collection::vec(6.0..22.0_f64, 12),
        kinds in proptest::collection::vec(0_usize..8, 12),
        houses in proptest::collection::vec(proptest::bool::weighted(0.55), 25),
    ) {
        let (owned, places) = random_grid(columns, rows, &steps, &kinds, &houses);
        let ways: Vec<Way> = owned
            .iter()
            .map(|(id, tags, nodes, points)| (*id, *tags, &nodes[..], &points[..]))
            .collect();
        let case = Case::new(&ways, &places);
        let graph = case.graph();
        let changes = case.changes();
        let after = apply(&graph, &changes);
        // the number of connected parts of the network never grows
        let parts = |g: &RoadGraph| netclean::components(&split_rails(g).0);
        prop_assert!(parts(&after) <= parts(&graph), "{} instead of {}", parts(&after), parts(&graph));
        // on the roads as they are now, the rule takes nothing more
        let (more, _) = case.narrow_of(&after);
        prop_assert!(more.stretches.is_empty(), "{:?}", more.stretches.keys().collect::<Vec<_>>());
        prop_assert!(more.driveways.is_empty(), "{:?}", more.driveways.keys().collect::<Vec<_>>());
        // the order of the ways and of the houses does not matter
        let mut backwards = owned;
        backwards.reverse();
        let ways: Vec<Way> = backwards
            .iter()
            .map(|(id, tags, nodes, points)| (*id, *tags, &nodes[..], &points[..]))
            .collect();
        let places: Vec<(f64, f64)> = places.iter().rev().copied().collect();
        prop_assert_eq!(Case::new(&ways, &places).changes(), changes);
    }
}

// ---- rule 6: fewer streets and paths in villages and towns at a scale under 1:1 ----

impl Case {
    /// The landmarks of the place with their outlines at their places on the map, as `plan` hands them to rule 6.
    fn beside_landmarks(&self, graph: &RoadGraph) -> Vec<Landmark> {
        let found = groups(&self.sites, &self.scale);
        let assigned = roles(&self.sites, &found, &self.scale);
        let beside = feet(&self.sites, &found, &assigned, graph, &self.scale);
        beside
            .iter()
            .zip(&assigned)
            .enumerate()
            .filter(|(_, (_, role))| **role == Role::Landmark)
            .filter_map(|(i, (foot, _))| {
                Some(Landmark {
                    side: foot.as_ref()?.side.clone(),
                    rect: self.sites.get(i)?.rect,
                })
            })
            .collect()
    }

    /// The buildings of a village or a town as the rules that follow the choice read them.
    fn served<'a>(&'a self, found: &'a [naves_core::buildings::Group]) -> Served<'a> {
        Served {
            sites: &self.sites,
            groups: found,
            chosen: &self.chosen,
            classes: &self.classes,
            scale: &self.scale,
        }
    }

    /// Every rule of the roads in the order `plan` asks them for, on this case's graph and buildings.
    fn everything(&self, graph: &RoadGraph, out: &mut RoadChanges) {
        let found = groups(&self.sites, &self.scale);
        let served = self.served(&found);
        let exempt = exempt(&self.lots, 4.0);
        let near_a_lot = at_lots(&self.lots, 4.0);
        let assigned = roles(&self.sites, &found, &self.scale);
        let net = street_net(
            &NetInput {
                graph,
                sites: &self.sites,
                groups: &found,
                roles: &assigned,
                classes: &self.classes,
                lots: &self.lots,
                scale: &self.scale,
            },
            out,
        );
        let _blocks = narrow_blocks(
            &apply(graph, out),
            &self.features,
            &served,
            &self.lots,
            &self.landmarks_of(graph),
            &exempt,
            out,
        );
        farm_roads(graph, &served, &exempt, &near_a_lot, out);
        driveways(&self.features, &served, &self.lots, out);
        let held = |s: &Stretch| exempt(s) || net.streets.contains(&s.id);
        service_roads(graph, &self.features, &served, &held, out);
        self.scaled(graph, out);
    }

    /// Rules 6.3 to 6.5, in the order `plan` asks them for, on a graph and on what is changed already.
    fn scaled(&self, graph: &RoadGraph, out: &mut RoadChanges) {
        let found = groups(&self.sites, &self.scale);
        let served = self.served(&found);
        let exempt = exempt(&self.lots, 4.0);
        let near_a_lot = at_lots(&self.lots, 4.0);
        let marks = self.beside_landmarks(graph);
        let assigned = roles(&self.sites, &found, &self.scale);
        let beside = feet(
            &self.sites,
            &found,
            &assigned,
            &apply(graph, out),
            &self.scale,
        );
        dead_ends(
            graph,
            &self.features,
            &served,
            &self.lots,
            &exempt,
            &near_a_lot,
            &marks,
            &beside,
            out,
        );
        apart_paths(graph, &self.features, &served, &self.lots, &marks, out);
        few_paths(graph, &self.features, &served, &self.lots, out);
    }

    /// Rules 6.3 and 6.4 alone, on a network nothing has changed yet.
    fn dead_ends_and_paths(&self) -> RoadChanges {
        let graph = self.graph();
        let found = groups(&self.sites, &self.scale);
        let served = self.served(&found);
        let exempt = exempt(&self.lots, 4.0);
        let near_a_lot = at_lots(&self.lots, 4.0);
        let marks = self.beside_landmarks(&graph);
        let mut out = RoadChanges::default();
        dead_ends(
            &graph,
            &self.features,
            &served,
            &self.lots,
            &exempt,
            &near_a_lot,
            &marks,
            &[],
            &mut out,
        );
        apart_paths(
            &graph,
            &self.features,
            &served,
            &self.lots,
            &marks,
            &mut out,
        );
        out
    }

    /// The ways that go by `rule`, ascending.
    fn gone(changes: &RoadChanges, rule: RoadRule) -> Vec<i64> {
        let mut ways: Vec<i64> = changes
            .stretches
            .iter()
            .filter(|(_, c)| c.extent.is_some_and(|(one, _)| one == rule))
            .flat_map(|(id, _)| naves_core::roadnet::stretch_ways(id))
            .collect();
        ways.sort_unstable();
        ways
    }

    /// What one way of the changes keeps, if the rule is `rule`.
    fn extent_of(changes: &RoadChanges, way: i64, rule: RoadRule) -> Option<Extent> {
        changes
            .stretches
            .iter()
            .filter(|(id, _)| naves_core::roadnet::stretch_ways(id).contains(&way))
            .filter_map(|(_, c)| c.extent)
            .find(|&(one, _)| one == rule)
            .map(|(_, extent)| extent)
    }

    /// Whether the path of `way` goes.
    fn path_gone(changes: &RoadChanges, way: i64) -> bool {
        let id = format!("osm/way/{way}/0");
        changes.driveways.get(&id) == Some(&Extent::Remove)
    }
}

/// Houses in a row along `y`, from `from` to `to` every `step`, in real metres.
fn row_houses(from: f64, to: f64, step: f64, y: f64) -> Vec<(f64, f64)> {
    let mut found = Vec::new();
    let mut at = from;
    while at <= to + 1e-9 {
        found.push((at, y));
        at += step;
    }
    found
}

/// The ways of a case built from its own `ways` at `scale`, with houses in real metres.
fn case_at(scale: &Scale, ways: &[OwnWay], houses: &[(f64, f64)]) -> Case {
    let ways: Vec<Way> = ways
        .iter()
        .map(|(id, tags, nodes, points)| (*id, *tags, &nodes[..], &points[..]))
        .collect();
    Case::at(scale, &ways, houses)
}

/// A landmark of 10 by 8 m with its centre at `at`, in real metres, and `building=church`.
fn church(id: i64, at: (f64, f64), chosen: bool) -> (Site, bool) {
    (
        Site {
            id: BuildingId::Way(id),
            rect: Rect {
                centre: at,
                along: (1.0, 0.0),
                half: (5.0, 4.0),
            },
            long_m: 10.0,
            area_m2: 80.0,
            tags: BTreeMap::from([("building".to_string(), "church".to_string())]),
            around: None,
            farmyard: None,
            setting: naves_core::buildings::Setting::default(),
            inside: Vec::new(),
        },
        chosen,
    )
}

/// Adds a building to a case, at the end of its sites.
fn with(mut case: Case, site: (Site, bool)) -> Case {
    case.sites.push(site.0);
    case.chosen.push(site.1);
    case
}

#[test]
fn a_dead_end_of_a_small_street_without_a_building_goes() {
    // a 24 m alley off the main road, with houses along the road that stand nearer the road than the alley
    let main: OwnWay = (40, TERTIARY, vec![1, 2], vec![(-400.0, 0.0), (800.0, 0.0)]);
    let alley: OwnWay = (41, RESIDENTIAL, vec![2, 3], vec![(0.0, 0.0), (0.0, 24.0)]);
    let mut houses = row_houses(-80.0, -20.0, 20.0, 10.0);
    houses.extend(row_houses(20.0, 120.0, 20.0, 10.0));
    let case = case_at(&HALF, &[main, alley], &houses);
    let changes = case.dead_ends_and_paths();
    assert_eq!(Case::gone(&changes, RoadRule::DeadEnd), [41]);
    assert_eq!(
        Case::extent_of(&changes, 41, RoadRule::DeadEnd),
        Some(Extent::Remove)
    );
}

#[test]
fn a_dead_end_is_cut_back_to_the_last_building_it_serves() {
    // the alley with houses beside it, each of them nearer the track behind it: no house has the alley as its nearest
    // street, so it goes back to 2 map metres behind the last house of its row
    let main: OwnWay = (40, TERTIARY, vec![1, 2], vec![(-400.0, 0.0), (800.0, 0.0)]);
    let alley: OwnWay = (41, RESIDENTIAL, vec![2, 3], vec![(0.0, 0.0), (0.0, 240.0)]);
    let track: OwnWay = (42, TRACK, vec![4, 5], vec![(40.0, 0.0), (40.0, 240.0)]);
    let houses: Vec<(f64, f64)> = (1..=10).map(|n| (20.0, 20.0 * f64::from(n))).collect();
    let case = case_at(&HALF, &[main, alley, track], &houses);
    let changes = case.dead_ends_and_paths();
    let extent = Case::extent_of(&changes, 41, RoadRule::DeadEnd);
    let Some(Extent::Cut { from_m, to_m }) = extent else {
        panic!("the alley is cut back: {extent:?}");
    };
    assert!((from_m - 0.0).abs() < 1.0, "{from_m}");
    assert!((to_m - 102.0).abs() < 1.5, "{to_m}");
}

#[test]
fn a_dead_end_is_cut_the_same_way_whichever_end_it_is_drawn_from() {
    // the alley of the test above, once with the junction at the lower node id and once with it at the higher one: a
    // stretch is drawn from its lower node id, so what stays of the second lies at the other end of the same metres
    let houses: Vec<(f64, f64)> = (1..=10).map(|n| (20.0, 20.0 * f64::from(n))).collect();
    let track: OwnWay = (42, TRACK, vec![7, 8], vec![(40.0, 0.0), (40.0, 240.0)]);
    let near: OwnWay = (
        40,
        TERTIARY,
        vec![1, 2, 6],
        vec![(-400.0, 0.0), (0.0, 0.0), (800.0, 0.0)],
    );
    let from_junction: OwnWay = (41, RESIDENTIAL, vec![2, 3], vec![(0.0, 0.0), (0.0, 240.0)]);
    let far: OwnWay = (
        40,
        TERTIARY,
        vec![1, 5, 6],
        vec![(-400.0, 0.0), (0.0, 0.0), (800.0, 0.0)],
    );
    let from_end: OwnWay = (41, RESIDENTIAL, vec![5, 3], vec![(0.0, 0.0), (0.0, 240.0)]);
    let cut = |main: OwnWay, alley: OwnWay| {
        let case = case_at(&HALF, &[main, alley, track.clone()], &houses);
        let changes = case.dead_ends_and_paths();
        Case::extent_of(&changes, 41, RoadRule::DeadEnd)
    };
    let Some(Extent::Cut { from_m, to_m }) = cut(near, from_junction) else {
        panic!("the alley drawn from its junction is cut back");
    };
    assert!((from_m - 0.0).abs() < 1.0, "{from_m}");
    assert!((to_m - 102.0).abs() < 1.5, "{to_m}");
    let Some(Extent::Cut { from_m, to_m }) = cut(far, from_end) else {
        panic!("the alley drawn from its far end is cut back");
    };
    assert!((from_m - 18.0).abs() < 1.5, "{from_m}");
    assert!((to_m - 120.0).abs() < 1.0, "{to_m}");
}

#[test]
fn a_dead_end_a_parking_aisle_begins_at_stays_whole() {
    // the alley ends where a parking aisle begins: cutting it back would leave the aisle on no road, and no cut of the
    // alley saves enough to be worth making, so it stays as it is
    let main: OwnWay = (40, TERTIARY, vec![1, 2], vec![(-400.0, 0.0), (800.0, 0.0)]);
    let alley: OwnWay = (41, RESIDENTIAL, vec![2, 3], vec![(0.0, 0.0), (0.0, 24.0)]);
    let aisle: OwnWay = (50, AISLE, vec![3, 4], vec![(0.0, 24.0), (0.0, 60.0)]);
    let mut houses = row_houses(-80.0, -20.0, 20.0, 10.0);
    houses.extend(row_houses(20.0, 120.0, 20.0, 10.0));
    let case = case_at(&HALF, &[main.clone(), alley.clone(), aisle], &houses);
    let changes = case.dead_ends_and_paths();
    assert_eq!(
        Case::extent_of(&changes, 41, RoadRule::DeadEnd),
        None,
        "the alley stays whole: {changes:?}"
    );
    // the control: without the aisle nothing needs the alley and it goes
    let alone = case_at(&HALF, &[main, alley], &houses);
    assert_eq!(
        Case::extent_of(&alone.dead_ends_and_paths(), 41, RoadRule::DeadEnd),
        Some(Extent::Remove)
    );
}

#[test]
fn a_dead_end_at_a_lot_or_beside_a_landmark_stays() {
    let main: OwnWay = (40, TERTIARY, vec![1, 2], vec![(-400.0, 0.0), (800.0, 0.0)]);
    let alley: OwnWay = (41, RESIDENTIAL, vec![2, 3], vec![(0.0, 0.0), (0.0, 24.0)]);
    let mut houses = row_houses(-80.0, -20.0, 20.0, 10.0);
    houses.extend(row_houses(20.0, 120.0, 20.0, 10.0));
    let mut at_a_lot = case_at(&HALF, &[main.clone(), alley.clone()], &houses);
    at_a_lot.lots.push(car_park(500, -30.0, -30.0));
    let changes = at_a_lot.dead_ends_and_paths();
    assert_eq!(changes, RoadChanges::default(), "a lot keeps the alley");
    let beside_a_landmark = with(
        case_at(&HALF, &[main, alley], &houses),
        church(90, (16.0, 16.0), false),
    );
    let changes = beside_a_landmark.dead_ends_and_paths();
    assert_eq!(
        changes,
        RoadChanges::default(),
        "the church keeps the alley it stands at"
    );
}

#[test]
fn a_dead_end_the_user_holds_stays() {
    const KEPT_ALLEY: &[(&str, &str)] = &[("highway", "residential"), ("naves:keep", "yes")];
    let main: OwnWay = (40, TERTIARY, vec![1, 2], vec![(-400.0, 0.0), (800.0, 0.0)]);
    let alley: OwnWay = (41, KEPT_ALLEY, vec![2, 3], vec![(0.0, 0.0), (0.0, 24.0)]);
    let mut houses = row_houses(-80.0, -20.0, 20.0, 10.0);
    houses.extend(row_houses(20.0, 120.0, 20.0, 10.0));
    let case = case_at(&HALF, &[main, alley], &houses);
    assert_eq!(case.dead_ends_and_paths(), RoadChanges::default());
}

#[test]
fn a_path_beside_a_road_goes() {
    // a footpath that leaves the road, runs 5 map metres beside it and comes back: most of it is a second way of the
    // same way
    let main: OwnWay = (40, TERTIARY, vec![1, 2], vec![(-400.0, 0.0), (800.0, 0.0)]);
    let path: OwnWay = (
        50,
        FOOTWAY,
        vec![3, 4, 5, 6],
        vec![(-40.0, 0.0), (-40.0, -10.0), (120.0, -10.0), (120.0, 0.0)],
    );
    let houses = row_houses(-80.0, 120.0, 20.0, -24.0);
    let case = case_at(&HALF, &[main, path], &houses);
    let changes = case.dead_ends_and_paths();
    assert!(Case::path_gone(&changes, 50), "{changes:?}");
}

#[test]
fn a_path_the_user_holds_stays_beside_the_same_road() {
    let main: OwnWay = (40, TERTIARY, vec![1, 2], vec![(-400.0, 0.0), (800.0, 0.0)]);
    let path: OwnWay = (
        50,
        KEPT_PATH,
        vec![3, 4, 5, 6],
        vec![(-40.0, 0.0), (-40.0, -10.0), (120.0, -10.0), (120.0, 0.0)],
    );
    let houses = row_houses(-80.0, 120.0, 20.0, -24.0);
    let case = case_at(&HALF, &[main, path], &houses);
    assert_eq!(case.dead_ends_and_paths(), RoadChanges::default());
}

#[test]
fn of_two_paths_side_by_side_the_shorter_one_goes() {
    // two footpaths between the same roads, 10 map metres apart: the long one stays, the short one is a second way of it
    let roads: Vec<OwnWay> = vec![
        (40, TERTIARY, vec![1, 2], vec![(0.0, 0.0), (400.0, 0.0)]),
        (41, TERTIARY, vec![2, 3], vec![(400.0, 0.0), (400.0, 200.0)]),
        (42, TERTIARY, vec![3, 4], vec![(400.0, 200.0), (0.0, 200.0)]),
        (
            43,
            TERTIARY,
            vec![4, 5, 1],
            vec![(0.0, 200.0), (0.0, 120.0), (0.0, 0.0)],
        ),
        (44, TERTIARY, vec![5, 6], vec![(0.0, 120.0), (400.0, 120.0)]),
    ];
    let long: OwnWay = (51, FOOTWAY, vec![7, 8], vec![(100.0, 0.0), (100.0, 200.0)]);
    let short: OwnWay = (52, FOOTWAY, vec![9, 10], vec![(120.0, 0.0), (120.0, 120.0)]);
    let houses: Vec<(f64, f64)> = (0..=12).map(|n| (110.0, 16.0 * f64::from(n))).collect();
    let mut ways = roads.clone();
    ways.extend([long, short]);
    let case = case_at(&HALF, &ways, &houses);
    let changes = case.dead_ends_and_paths();
    assert!(Case::path_gone(&changes, 52), "{changes:?}");
    assert!(!Case::path_gone(&changes, 51), "{changes:?}");
}

#[test]
fn a_path_that_is_the_only_way_between_two_parts_stays() {
    // a footpath over a 10 map metre gap between two roads no other road joins
    let west: OwnWay = (40, TERTIARY, vec![1, 2], vec![(0.0, 0.0), (200.0, 0.0)]);
    let east: OwnWay = (41, TERTIARY, vec![3, 4], vec![(220.0, 0.0), (600.0, 0.0)]);
    let path: OwnWay = (50, FOOTWAY, vec![2, 3], vec![(200.0, 0.0), (220.0, 0.0)]);
    let houses = row_houses(170.0, 250.0, 10.0, 24.0);
    let case = case_at(&HALF, &[west.clone(), east.clone(), path.clone()], &houses);
    let changes = case.dead_ends_and_paths();
    assert!(!Case::path_gone(&changes, 50), "{changes:?}");
    // the same path with a road that joins the two parts: it is no way of its own any more
    let link: OwnWay = (
        42,
        TERTIARY,
        vec![2, 5, 6, 3],
        vec![(200.0, 0.0), (200.0, 60.0), (220.0, 60.0), (220.0, 0.0)],
    );
    let joined = case_at(&HALF, &[west, east, link, path], &houses);
    let changes = joined.dead_ends_and_paths();
    assert!(Case::path_gone(&changes, 50), "{changes:?}");
}

#[test]
fn a_footpath_of_two_ways_between_two_parts_stays() {
    // the connector of the test above as two ways, one of 350 m from the west road and one of 50 m to the east road,
    // with the village beside the long one: OpenStreetMap's way boundary turns no through path into two dead ends
    let west: OwnWay = (40, TERTIARY, vec![1, 2], vec![(-200.0, 0.0), (0.0, 0.0)]);
    let east: OwnWay = (41, TERTIARY, vec![3, 4], vec![(400.0, 0.0), (600.0, 0.0)]);
    let long: OwnWay = (50, FOOTWAY, vec![2, 7], vec![(0.0, 0.0), (350.0, 0.0)]);
    let short: OwnWay = (51, FOOTWAY, vec![7, 3], vec![(350.0, 0.0), (400.0, 0.0)]);
    let houses: Vec<(f64, f64)> = (0..=10).map(|n| (30.0 * f64::from(n), 20.0)).collect();
    let case = case_at(&HALF, &[west, east, long, short], &houses);
    let changes = case.dead_ends_and_paths();
    assert!(!Case::path_gone(&changes, 50), "{changes:?}");
    assert!(!Case::path_gone(&changes, 51), "{changes:?}");
}

#[test]
fn a_footpath_of_two_ways_that_ends_at_a_house_stays_whole() {
    // an L of two ways from the main road, the second one ending 30 m from a house: the way is one dead end and the
    // house at its end keeps both of its ways, not only the one the house stands at
    let main: OwnWay = (40, TERTIARY, vec![1, 2], vec![(-400.0, 0.0), (800.0, 0.0)]);
    let up: OwnWay = (50, FOOTWAY, vec![2, 7], vec![(0.0, 0.0), (0.0, 60.0)]);
    let on: OwnWay = (51, FOOTWAY, vec![7, 8], vec![(0.0, 60.0), (120.0, 60.0)]);
    // a village around both of them, none of its houses within 40 m of the corner they meet at
    let houses: Vec<(f64, f64)> = vec![
        (-30.0, 10.0),
        (-30.0, 20.0),
        (-30.0, 30.0),
        (-5.0, 5.0),
        (30.0, 20.0),
        (30.0, 30.0),
        (45.0, 70.0),
        (60.0, 90.0),
        (80.0, 90.0),
        (100.0, 90.0),
        (120.0, 90.0),
    ];
    let case = case_at(&HALF, &[main.clone(), up.clone(), on.clone()], &houses);
    let changes = case.dead_ends_and_paths();
    assert!(!Case::path_gone(&changes, 50), "{changes:?}");
    assert!(!Case::path_gone(&changes, 51), "{changes:?}");
    // the same L as one way, as the rule reads a way that OpenStreetMap does not split
    let whole: OwnWay = (
        50,
        FOOTWAY,
        vec![2, 7, 8],
        vec![(0.0, 0.0), (0.0, 60.0), (120.0, 60.0)],
    );
    let case = case_at(&HALF, &[main.clone(), whole], &houses);
    assert!(!Case::path_gone(&case.dead_ends_and_paths(), 50));
}

#[test]
fn a_footpath_of_two_ways_that_ends_at_nothing_goes_whole() {
    // the same L with its house gone: the way leads to nothing and neither of its ways stays
    let main: OwnWay = (40, TERTIARY, vec![1, 2], vec![(-400.0, 0.0), (800.0, 0.0)]);
    let up: OwnWay = (50, FOOTWAY, vec![2, 7], vec![(0.0, 0.0), (0.0, 60.0)]);
    let on: OwnWay = (51, FOOTWAY, vec![7, 8], vec![(0.0, 60.0), (120.0, 60.0)]);
    let houses: Vec<(f64, f64)> = vec![
        (-30.0, 10.0),
        (-30.0, 20.0),
        (-30.0, 30.0),
        (-5.0, 5.0),
        (30.0, 20.0),
        (30.0, 30.0),
        (45.0, 70.0),
        (60.0, 90.0),
        (80.0, 90.0),
    ];
    let case = case_at(&HALF, &[main.clone(), up.clone(), on.clone()], &houses);
    let changes = case.dead_ends_and_paths();
    assert!(Case::path_gone(&changes, 50), "{changes:?}");
    assert!(Case::path_gone(&changes, 51), "{changes:?}");
    // and the same L as one way goes as well, as the rule reads it
    let whole: OwnWay = (
        50,
        FOOTWAY,
        vec![2, 7, 8],
        vec![(0.0, 0.0), (0.0, 60.0), (120.0, 60.0)],
    );
    let case = case_at(&HALF, &[main.clone(), whole], &houses);
    assert!(Case::path_gone(&case.dead_ends_and_paths(), 50));
}

#[test]
fn a_spur_goes_and_the_way_it_hangs_on_stays() {
    // three ways meet at node 7: two make the only way between two parts of the network, the third forks
    // into two that lead to nothing
    let west: OwnWay = (40, TERTIARY, vec![1, 2], vec![(-200.0, 0.0), (0.0, 0.0)]);
    let east: OwnWay = (41, TERTIARY, vec![3, 4], vec![(400.0, 0.0), (600.0, 0.0)]);
    let one: OwnWay = (50, FOOTWAY, vec![2, 7], vec![(0.0, 0.0), (200.0, 0.0)]);
    let two: OwnWay = (51, FOOTWAY, vec![7, 3], vec![(200.0, 0.0), (400.0, 0.0)]);
    // the fork and the two ends are more than 40 m from every house
    let spur: OwnWay = (52, FOOTWAY, vec![7, 8], vec![(200.0, 0.0), (200.0, -28.0)]);
    let on: OwnWay = (
        53,
        FOOTWAY,
        vec![8, 9, 10, 11],
        vec![
            (200.0, -28.0),
            (230.0, -10.0),
            (260.0, -10.0),
            (260.0, -28.0),
        ],
    );
    let and: OwnWay = (
        54,
        FOOTWAY,
        vec![8, 12, 13, 14],
        vec![
            (200.0, -28.0),
            (170.0, -10.0),
            (140.0, -10.0),
            (140.0, -28.0),
        ],
    );
    let houses: Vec<(f64, f64)> = (0..=13).map(|n| (30.0 * f64::from(n), 20.0)).collect();
    let case = case_at(&HALF, &[west, east, one, two, spur, on, and], &houses);
    let graph = case.graph();
    let mut everything = RoadChanges::default();
    case.everything(&graph, &mut everything);
    for changes in [case.dead_ends_and_paths(), everything] {
        for stays in [50, 51] {
            assert!(!Case::path_gone(&changes, stays), "{stays}: {changes:?}");
        }
        for goes in [52, 53, 54] {
            assert!(Case::path_gone(&changes, goes), "{goes}: {changes:?}");
        }
    }
}

#[test]
fn the_only_way_to_two_paths_that_lead_to_houses_stays_beside_its_road() {
    // a path runs 10 map metres beside the main road and forks; both branches end at a house. It is a second way of the
    // road, but without it the branches would hang on nothing
    let main: OwnWay = (40, TERTIARY, vec![1, 2], vec![(-400.0, 0.0), (800.0, 0.0)]);
    let stem: OwnWay = (
        50,
        FOOTWAY,
        vec![3, 4, 5],
        vec![(0.0, 0.0), (0.0, -10.0), (160.0, -10.0)],
    );
    let one: OwnWay = (
        51,
        FOOTWAY,
        vec![5, 6],
        vec![(160.0, -10.0), (160.0, -40.0)],
    );
    let two: OwnWay = (
        52,
        FOOTWAY,
        vec![5, 7],
        vec![(160.0, -10.0), (200.0, -40.0)],
    );
    let mut houses = row_houses(-20.0, 200.0, 20.0, 24.0);
    houses.extend([(160.0, -50.0), (200.0, -50.0)]);
    let case = case_at(
        &HALF,
        &[main.clone(), stem.clone(), one.clone(), two.clone()],
        &houses,
    );
    let changes = case.dead_ends_and_paths();
    for stays in [50, 51, 52] {
        assert!(!Case::path_gone(&changes, stays), "{stays}: {changes:?}");
    }
    // with a way of its own from the fork to the road the one beside it is a double again
    let other: OwnWay = (53, FOOTWAY, vec![5, 8], vec![(160.0, -10.0), (160.0, 0.0)]);
    let case = case_at(&HALF, &[main, stem, one, two, other], &houses);
    let changes = case.dead_ends_and_paths();
    assert!(Case::path_gone(&changes, 50), "{changes:?}");
    for stays in [51, 52, 53] {
        assert!(!Case::path_gone(&changes, stays), "{stays}: {changes:?}");
    }
}

#[test]
fn the_arms_of_a_fork_between_three_parts_of_the_network_stay() {
    // three roads no other road joins, and a fork of three paths between them: the first arm runs beside its own road,
    // but it is the only way from there to the others, also where the place has more paths than it may have
    let a: OwnWay = (40, TERTIARY, vec![1, 2], vec![(-400.0, 0.0), (800.0, 0.0)]);
    let b: OwnWay = (
        41,
        TERTIARY,
        vec![3, 4],
        vec![(160.0, -160.0), (600.0, -160.0)],
    );
    let c: OwnWay = (
        42,
        TERTIARY,
        vec![5, 6],
        vec![(200.0, -200.0), (600.0, -200.0)],
    );
    let to_a: OwnWay = (
        50,
        FOOTWAY,
        vec![7, 8, 9],
        vec![(0.0, 0.0), (0.0, -10.0), (160.0, -10.0)],
    );
    let to_b: OwnWay = (
        51,
        FOOTWAY,
        vec![9, 3],
        vec![(160.0, -10.0), (160.0, -160.0)],
    );
    let to_c: OwnWay = (
        52,
        FOOTWAY,
        vec![9, 5],
        vec![(160.0, -10.0), (200.0, -200.0)],
    );
    let near: Vec<(f64, f64)> = (row_houses(-20.0, 200.0, 20.0, 24.0).into_iter())
        .chain((1..=8).map(|n| (130.0, -24.0 * f64::from(n))))
        .collect();
    let ways = [a, b, c, to_a, to_b, to_c];
    let case = case_at(&HALF, &ways, &near);
    let changes = case.dead_ends_and_paths();
    for stays in [50, 51, 52] {
        assert!(!Case::path_gone(&changes, stays), "{stays}: {changes:?}");
    }
    // houses 60 m from the paths: in reality they are nobody's, on the map they fill the room of the place
    let far: Vec<(f64, f64)> = (0..12).map(|n| (20.0 * f64::from(n), 60.0)).collect();
    let case = case_at(&HALF, &ways, &far);
    let graph = case.graph();
    let mut changes = RoadChanges::default();
    case.everything(&graph, &mut changes);
    for stays in [50, 51, 52] {
        assert!(!Case::path_gone(&changes, stays), "{stays}: {changes:?}");
    }
}

#[test]
fn of_two_paths_between_the_same_forks_the_shorter_one_stays() {
    // two roads no other road joins, and between them a path that parts in two and comes together again: either of the
    // two arms would do, but without both the roads are apart. The place has more paths than it may have
    let a: OwnWay = (40, TERTIARY, vec![1, 2], vec![(-320.0, 0.0), (-160.0, 0.0)]);
    let b: OwnWay = (41, TERTIARY, vec![3, 4], vec![(480.0, 0.0), (640.0, 0.0)]);
    let to_a: OwnWay = (50, FOOTWAY, vec![2, 5], vec![(-160.0, 0.0), (0.0, 0.0)]);
    let to_b: OwnWay = (51, FOOTWAY, vec![6, 3], vec![(320.0, 0.0), (480.0, 0.0)]);
    let arm = |id: i64, node: i64, y: f64| -> OwnWay {
        (
            id,
            FOOTWAY,
            vec![5, node, node + 1, 6],
            vec![(0.0, 0.0), (0.0, y), (320.0, y), (320.0, 0.0)],
        )
    };
    let houses: Vec<(f64, f64)> = (0..10)
        .map(|n| (-20.0 + 40.0 * f64::from(n), 0.0))
        .collect();
    for (upper, lower, stays, goes) in [(80.0, -90.0, 52, 53), (90.0, -80.0, 53, 52)] {
        let ways = [
            a.clone(),
            b.clone(),
            to_a.clone(),
            to_b.clone(),
            arm(52, 10, upper),
            arm(53, 20, lower),
        ];
        let case = case_at(&HALF, &ways, &houses);
        let graph = case.graph();
        let mut changes = RoadChanges::default();
        case.everything(&graph, &mut changes);
        for id in [50, 51, stays] {
            assert!(!Case::path_gone(&changes, id), "{id}: {changes:?}");
        }
        assert!(Case::path_gone(&changes, goes), "{goes}: {changes:?}");
    }
}

#[test]
fn three_paths_from_three_roads_to_one_place_stay() {
    // each of them ends where the others do and at a road: none of them is a dead end
    let road: OwnWay = (
        40,
        TERTIARY,
        vec![1, 2, 3, 4, 5],
        vec![
            (0.0, 0.0),
            (200.0, 0.0),
            (400.0, 0.0),
            (400.0, 300.0),
            (0.0, 300.0),
        ],
    );
    let back: OwnWay = (41, TERTIARY, vec![5, 1], vec![(0.0, 300.0), (0.0, 0.0)]);
    let south: OwnWay = (50, FOOTWAY, vec![2, 9], vec![(200.0, 0.0), (200.0, 150.0)]);
    let north: OwnWay = (51, FOOTWAY, vec![9, 5], vec![(200.0, 150.0), (0.0, 300.0)]);
    let east: OwnWay = (
        52,
        FOOTWAY,
        vec![9, 4],
        vec![(200.0, 150.0), (400.0, 300.0)],
    );
    let houses: Vec<(f64, f64)> = (0..=14).map(|n| (230.0, 20.0 * f64::from(n))).collect();
    let case = case_at(&HALF, &[road, back, south, north, east], &houses);
    let changes = case.dead_ends_and_paths();
    for stays in [50, 51, 52] {
        assert!(!Case::path_gone(&changes, stays), "{stays}: {changes:?}");
    }
}

#[test]
fn a_path_that_is_the_only_way_between_two_parts_stays_over_the_room_too() {
    // the connector of the test above, with the houses 60 real metres from it: at 1:2 they lie 30 map metres away, so
    // it fills their room as the metre count sees it while it counts for none of their paths in reality. It is still the
    // only way between the two parts, so the room of the place does not take it away
    let west: OwnWay = (40, TERTIARY, vec![1, 2], vec![(0.0, 0.0), (200.0, 0.0)]);
    let east: OwnWay = (41, TERTIARY, vec![3, 4], vec![(220.0, 0.0), (600.0, 0.0)]);
    let path: OwnWay = (50, FOOTWAY, vec![2, 3], vec![(200.0, 0.0), (220.0, 0.0)]);
    let houses: Vec<(f64, f64)> = (0..12)
        .map(|n| (170.0 + 8.0 * f64::from(n), 60.0))
        .collect();
    let case = case_at(&HALF, &[west, east, path], &houses);
    let graph = case.graph();
    let mut changes = RoadChanges::default();
    case.everything(&graph, &mut changes);
    assert!(!Case::path_gone(&changes, 50), "{changes:?}");
}

#[test]
fn a_dead_end_a_house_was_given_to_stays() {
    // no house has the alley as its nearest street, but the choice gave one a place at it
    let main: OwnWay = (40, TERTIARY, vec![1, 2], vec![(-400.0, 0.0), (800.0, 0.0)]);
    let alley: OwnWay = (41, RESIDENTIAL, vec![2, 3], vec![(0.0, 0.0), (0.0, 24.0)]);
    let mut houses = row_houses(-80.0, -20.0, 20.0, 10.0);
    houses.extend(row_houses(20.0, 120.0, 20.0, 10.0));
    let case = case_at(&HALF, &[main, alley], &houses);
    let graph = case.graph();
    let found = groups(&case.sites, &case.scale);
    let dead_end = |beside: &[Option<Foot>]| {
        let mut out = RoadChanges::default();
        dead_ends(
            &graph,
            &case.features,
            &case.served(&found),
            &[],
            &exempt(&[], 4.0),
            &at_lots(&[], 4.0),
            &[],
            beside,
            &mut out,
        );
        Case::extent_of(&out, 41, RoadRule::DeadEnd)
    };
    assert_eq!(dead_end(&[]), Some(Extent::Remove));
    let of_alley = (graph.stretches.iter())
        .find(|s| naves_core::roadnet::stretch_ways(&s.id) == [41])
        .unwrap();
    let foot = Foot {
        side: SideId {
            stretch: of_alley.id.clone(),
            left: true,
        },
        along_m: 11.0,
        away_m: 5.0,
    };
    assert_eq!(dead_end(&[Some(foot)]), None);
}

/// The footpaths of the next case: `many` of them side by side between two roads, 40 map metres apart.
fn footpaths(many: i64) -> Vec<OwnWay> {
    #[expect(clippy::cast_precision_loss, reason = "small numbers")]
    let x = |n: i64| 80.0 * n as f64;
    let nodes = |from: i64| (0..many).map(|n| from + n).collect::<Vec<i64>>();
    let line = |y: f64| (0..many).map(|n| (x(n), y)).collect::<Vec<_>>();
    let mut ways: Vec<OwnWay> = vec![
        (40, TERTIARY, nodes(1), line(0.0)),
        (41, TERTIARY, nodes(101), line(160.0)),
        (42, TERTIARY, vec![1, 101], vec![(0.0, 0.0), (0.0, 160.0)]),
    ];
    // the first of them is the road
    ways.extend((1..many).map(|n| {
        (
            50 + n,
            FOOTWAY,
            vec![1 + n, 101 + n],
            vec![(x(n), 0.0), (x(n), 160.0)],
        )
    }));
    ways
}

#[test]
fn a_scaled_place_keeps_about_the_paths_of_reality() {
    let ways = footpaths(8);
    let houses: Vec<(f64, f64)> = (0..14)
        .flat_map(|n| (0..4).map(move |m| (20.0 + 40.0 * f64::from(n), 20.0 + 40.0 * f64::from(m))))
        .collect();
    let few = |scale: &Scale| {
        let case = case_at(scale, &ways, &houses);
        let graph = case.graph();
        let found = groups(&case.sites, &case.scale);
        let mut out = RoadChanges::default();
        few_paths(&graph, &case.features, &case.served(&found), &[], &mut out);
        (51..58).filter(|&way| Case::path_gone(&out, way)).count()
    };
    // all seven run wholly through the place, on the map and in reality: at 1:2 that is twice as much as in reality per
    // hectare, of which a place keeps 1.25 times
    assert_eq!(few(&HALF), 3);
    assert_eq!(few(&FULL), 0);
}

#[test]
fn a_path_that_hangs_on_nothing_goes() {
    let mut ways = footpaths(8);
    ways.push((
        70,
        FOOTWAY,
        vec![900, 901],
        vec![(40.0, 60.0), (40.0, 90.0)],
    ));
    let houses: Vec<(f64, f64)> = (0..12)
        .map(|n| (20.0 + 40.0 * f64::from(n), 80.0))
        .collect();
    let case = case_at(&HALF, &ways, &houses);
    let found = groups(&case.sites, &case.scale);
    let mut out = RoadChanges::default();
    few_paths(
        &case.graph(),
        &case.features,
        &case.served(&found),
        &[],
        &mut out,
    );
    assert!(Case::path_gone(&out, 70));
}

/// The part of the network every road is in, by the number of its first road.
fn part_of(graph: &RoadGraph) -> BTreeMap<String, usize> {
    let roads: Vec<&Stretch> = (graph.stretches.iter())
        .filter(|s| s.family.line_kind() == LineKind::Road)
        .collect();
    let mut part: Vec<usize> = (0..roads.len()).collect();
    loop {
        let mut lowest: BTreeMap<i64, usize> = BTreeMap::new();
        for (s, &own) in roads.iter().zip(&part) {
            for end in [s.start, s.end] {
                let slot = lowest.entry(end).or_insert(own);
                *slot = own.min(*slot);
            }
        }
        let next: Vec<usize> = (roads.iter())
            .filter_map(|s| Some(*lowest.get(&s.start)?.min(lowest.get(&s.end)?)))
            .collect();
        if next == part {
            return roads.iter().map(|s| s.id.clone()).zip(part).collect();
        }
        part = next;
    }
}

proptest! {
    #[test]
    fn the_streets_of_a_scaled_town_never_fall_apart(
        streets in proptest::collection::vec(0_usize..8, 38),
        houses in proptest::collection::vec((5.0..295.0_f64, 5.0..175.0_f64), 0..45),
        chosen in proptest::collection::vec(proptest::bool::weighted(0.3), 45),
        paths in proptest::collection::vec((0_i64..62, 0_i64..62, 0_usize..3), 0..8),
    ) {
        #[expect(clippy::cast_precision_loss, reason = "small numbers")]
        let corner = |n: i64| (120.0 * (n % CORNERS.0) as f64, 120.0 * (n / CORNERS.0) as f64);
        let kinds: [&'static [(&str, &str)]; 8] = [
            TERTIARY,
            RESIDENTIAL,
            UNCLASSIFIED,
            LIVING,
            SERVICE,
            TRACK,
            &[("highway", "service"), ("bridge", "yes")],
            &[("highway", "service"), ("naves:keep", "yes")],
        ];
        let right = (0..CORNERS.0 * CORNERS.1)
            .filter(|n| n % CORNERS.0 < CORNERS.0 - 1)
            .map(|n| (n, n + 1));
        let up = (0..CORNERS.0 * (CORNERS.1 - 1)).map(|n| (n, n + CORNERS.0));
        let edges: Vec<(i64, i64)> = right.chain(up).collect();
        let place = |n: i64| match usize::try_from(n - CORNERS.0 * CORNERS.1) {
            Ok(edge) => {
                let (a, b) = edges[edge];
                let (p, q) = (corner(a), corner(b));
                (f64::midpoint(p.0, q.0) + 4.0, f64::midpoint(p.1, q.1) + 2.0)
            }
            Err(_) => corner(n),
        };
        let mut ways: Vec<OwnWay> = Vec::new();
        for ((&(a, b), kind), middle) in edges.iter().zip(&streets).zip(24..) {
            let points = [a, middle, b].map(place).to_vec();
            let tags = kinds.get(*kind).copied().unwrap_or(SERVICE);
            ways.push((middle, tags, vec![a, middle, b], points));
        }
        for (&(a, b, kind), n) in paths.iter().zip(100..) {
            let tags: &'static [(&str, &str)] = [FOOTWAY, FOOTWAY, KEPT_PATH][kind];
            let (p, q) = (place(a), place(b));
            ways.push((n, tags, vec![a, n + 100, b], vec![p, q]));
        }
        let mut case = case_at(&HALF, &ways, &houses);
        case.chosen = chosen;
        let graph = case.graph();
        let mut out = RoadChanges::default();
        case.everything(&graph, &mut out);
        let after = apply(&graph, &out);
        // what was joined and stays is joined still
        let (before, now) = (part_of(&graph), part_of(&after));
        let mut same: BTreeMap<usize, usize> = BTreeMap::new();
        for (id, part) in &now {
            let was = before[id.split("/look").next().unwrap()];
            prop_assert_eq!(same.entry(was).or_insert(*part), part, "{} is cut off", id);
        }
        // a second run of rule 6 changes nothing (the other rules of the roads are judged from what they change
        // already, so they are no more a thing to run twice)
        let once = out.clone();
        case.scaled(&graph, &mut out);
        prop_assert_eq!(&once, &out);
        // the order of the ways does not matter
        let mut back = ways.clone();
        back.reverse();
        let mut other = case_at(&HALF, &back, &houses);
        other.chosen = case.chosen.clone();
        let mut reversed = RoadChanges::default();
        other.everything(&other.graph(), &mut reversed);
        prop_assert_eq!(&once, &reversed);
    }
}
