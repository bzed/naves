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
    ChangedRoad, Extent, RoadChanges, RoadRule, StretchChange, apply, changed_roads, grey_roads,
    in_colours, one_piece,
};
use naves_core::buildings::{BuildingId, Site, groups};
use naves_core::catalog::testing::synthetic_catalog;
use naves_core::catalog::{Family, RoadLook};
use naves_core::features::{
    Feature, FeatureKind, SMALL_STREETS_ENABLED, Source, classify, small_streets,
};
use naves_core::flat::Rect;
use naves_core::heightmap::Heightmap;
use naves_core::lot::{LotArea, LotKind, Paving, Placement, assess, surfaces_with_sources};
use naves_core::netclean;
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
            area_m2: 80.0,
            tags: BTreeMap::new(),
            around: None,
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
