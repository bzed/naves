// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The OSM feature table: one test per row of spec 5.4, and the cross-checks with the road and lot code.

#![expect(
    clippy::unwrap_used,
    reason = "test helper code; failing loudly is the point"
)]

use std::collections::BTreeMap;

use naves_core::features::{FeatureKind, classify};
use naves_core::heightmap::MapGeo;
use naves_core::osm::lot_tags_of;
use naves_core::osmkind::{ElementRef, Kind, NameKind, Shape, index, kinds, place_names};
use naves_core::project::Project;
use naves_formats::osm::{Member, MemberType, Node, OsmData, Relation, Way};

fn tags(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
    pairs
        .iter()
        .map(|(k, v)| ((*k).to_string(), (*v).to_string()))
        .collect()
}

fn kinds_of(pairs: &[(&str, &str)], shape: Shape) -> Vec<Kind> {
    kinds(&tags(pairs), shape)
}

#[test]
fn railway_rail_way_is_railway() {
    assert_eq!(
        kinds_of(&[("railway", "rail")], Shape::Way),
        [Kind::Railway]
    );
    assert_eq!(
        kinds_of(&[("railway", "light_rail")], Shape::Way),
        [Kind::Railway]
    );
}

#[test]
fn level_crossing_node_is_rail_point() {
    assert_eq!(
        kinds_of(&[("railway", "level_crossing")], Shape::Node),
        [Kind::RailPoint]
    );
}

#[test]
fn platform_way_is_platform() {
    assert_eq!(
        kinds_of(&[("railway", "platform")], Shape::Way),
        [Kind::Platform]
    );
    assert_eq!(
        kinds_of(&[("railway", "platform")], Shape::ClosedWay),
        [Kind::Platform]
    );
    assert_eq!(
        kinds_of(
            &[("public_transport", "platform"), ("train", "yes")],
            Shape::AreaRelation
        ),
        [Kind::Platform]
    );
    // a bus platform is not a rail platform
    assert_eq!(
        kinds_of(&[("public_transport", "platform")], Shape::Way),
        Vec::<Kind>::new()
    );
}

#[test]
fn stream_way_is_waterway() {
    assert_eq!(
        kinds_of(&[("waterway", "stream")], Shape::Way),
        [Kind::Waterway]
    );
}

#[test]
fn ford_node_is_water_point() {
    assert_eq!(
        kinds_of(&[("ford", "yes")], Shape::Node),
        [Kind::WaterPoint]
    );
    assert_eq!(kinds_of(&[("ford", "yes")], Shape::Way), [Kind::WaterPoint]);
}

#[test]
fn lake_area_is_water_area() {
    assert_eq!(
        kinds_of(&[("natural", "water"), ("water", "lake")], Shape::ClosedWay),
        [Kind::WaterArea]
    );
}

#[test]
fn meadow_area_is_ground() {
    assert_eq!(
        kinds_of(&[("landuse", "meadow")], Shape::ClosedWay),
        [Kind::Ground]
    );
}

#[test]
fn leisure_park_is_ground() {
    assert_eq!(
        kinds_of(&[("leisure", "park")], Shape::ClosedWay),
        [Kind::Ground]
    );
}

#[test]
fn piste_way_is_piste() {
    assert_eq!(
        kinds_of(&[("piste:type", "downhill")], Shape::Way),
        [Kind::Piste]
    );
    assert_eq!(
        kinds_of(&[("piste:type", "nordic")], Shape::ClosedWay),
        [Kind::Piste]
    );
}

#[test]
fn forest_area_is_woodland() {
    assert_eq!(
        kinds_of(&[("landuse", "forest")], Shape::ClosedWay),
        [Kind::Woodland]
    );
}

#[test]
fn hedge_way_is_tree_line() {
    assert_eq!(
        kinds_of(&[("barrier", "hedge")], Shape::Way),
        [Kind::TreeLine]
    );
    assert_eq!(
        kinds_of(&[("natural", "tree_row")], Shape::Way),
        [Kind::TreeLine]
    );
}

#[test]
fn tree_node_is_tree() {
    assert_eq!(kinds_of(&[("natural", "tree")], Shape::Node), [Kind::Tree]);
}

#[test]
fn building_yes_is_building() {
    assert_eq!(
        kinds_of(&[("building", "yes")], Shape::ClosedWay),
        [Kind::Building]
    );
    assert_eq!(
        kinds_of(&[("building", "church")], Shape::AreaRelation),
        [Kind::Building]
    );
}

#[test]
fn building_no_is_nothing() {
    assert_eq!(
        kinds_of(&[("building", "no")], Shape::ClosedWay),
        Vec::<Kind>::new()
    );
}

#[test]
fn military_area_is_settlement() {
    assert_eq!(
        kinds_of(&[("landuse", "military")], Shape::ClosedWay),
        [Kind::Settlement]
    );
    assert_eq!(
        kinds_of(&[("military", "barracks")], Shape::ClosedWay),
        [Kind::Settlement]
    );
}

#[test]
fn village_node_with_name_is_place() {
    assert_eq!(
        kinds_of(&[("place", "village"), ("name", "Schönau")], Shape::Node),
        [Kind::Place]
    );
}

#[test]
fn village_node_without_name_is_nothing() {
    assert_eq!(
        kinds_of(&[("place", "village")], Shape::Node),
        Vec::<Kind>::new()
    );
}

#[test]
fn fence_is_barrier() {
    assert_eq!(
        kinds_of(&[("barrier", "fence")], Shape::Way),
        [Kind::Barrier]
    );
}

#[test]
fn power_tower_is_power() {
    assert_eq!(kinds_of(&[("power", "tower")], Shape::Node), [Kind::Power]);
    assert_eq!(kinds_of(&[("power", "line")], Shape::Way), [Kind::Power]);
}

#[test]
fn aerialway_line_is_aerialway() {
    assert_eq!(
        kinds_of(&[("aerialway", "cable_car")], Shape::Way),
        [Kind::Aerialway]
    );
    assert_eq!(
        kinds_of(&[("aerialway", "pylon")], Shape::Node),
        [Kind::Aerialway]
    );
}

#[test]
fn bench_node_is_point_object() {
    assert_eq!(
        kinds_of(&[("amenity", "bench")], Shape::Node),
        [Kind::PointObject]
    );
}

#[test]
fn highway_kinds_match_features_classify() {
    // every highway value features::classify names, and values it rejects
    let values = [
        "motorway",
        "motorway_link",
        "trunk",
        "trunk_link",
        "primary",
        "primary_link",
        "secondary",
        "secondary_link",
        "tertiary",
        "tertiary_link",
        "unclassified",
        "residential",
        "living_street",
        "service",
        "track",
        "path",
        "footway",
        "cycleway",
        "bridleway",
        "steps",
        "pedestrian",
        "construction",
        "proposed",
        "raceway",
        "platform",
        "abandoned",
        "razed",
        "rest_area",
        "street_lamp",
        "bus_stop",
        "not_a_highway_value",
    ];
    // tag variants that change classify's answer
    let variants: [&[(&str, &str)]; 17] = [
        &[],
        &[("service", "driveway")],
        &[("service", "parking_aisle")],
        &[("service", "alley")],
        &[("area", "yes")],
        &[("trail_visibility", "bad")],
        &[("trail_visibility", "horrible")],
        &[("sac_scale", "hiking")],
        &[("sac_scale", "mountain_hiking")],
        &[("sac_scale", "demanding_mountain_hiking")],
        &[("sac_scale", "alpine_hiking")],
        &[("sac_scale", "demanding_alpine_hiking")],
        &[("tracktype", "grade1")],
        &[("tracktype", "grade5")],
        &[("smoothness", "horrible")],
        &[("surface", "asphalt")],
        &[("bridge", "yes"), ("layer", "1")],
    ];
    for value in values {
        for extra in variants {
            let mut pairs = vec![("highway", value)];
            pairs.extend_from_slice(extra);
            let t = tags(&pairs);
            let expected = match classify(&t) {
                Some(FeatureKind::Road { .. }) => vec![Kind::Road],
                Some(FeatureKind::Path { .. }) => vec![Kind::Path],
                Some(FeatureKind::Rail { .. }) => vec![Kind::Railway],
                // the water features come from the water stage's own reader; `classify` never makes one
                Some(FeatureKind::Waterway { .. } | FeatureKind::WaterPoint { .. }) | None => {
                    vec![]
                }
            };
            assert_eq!(kinds(&t, Shape::Way), expected, "{pairs:?} as Way");
            // a closed way that lot_tags_of takes (highway=rest_area) is also a lot
            let mut area_expected = expected.clone();
            if lot_tags_of(&t).is_some() {
                area_expected.push(Kind::Lot);
            }
            area_expected.sort();
            assert_eq!(
                kinds(&t, Shape::ClosedWay),
                area_expected,
                "{pairs:?} as ClosedWay"
            );
            // street lamps and bus stops are single objects
            let on_node = if matches!(value, "street_lamp" | "bus_stop") {
                vec![Kind::PointObject]
            } else {
                vec![]
            };
            assert_eq!(kinds(&t, Shape::Node), on_node, "{pairs:?} as Node");
        }
    }
}

#[test]
fn military_no_is_nothing() {
    assert_eq!(
        kinds_of(&[("military", "no")], Shape::ClosedWay),
        Vec::<Kind>::new()
    );
}

#[test]
fn ford_no_is_nothing() {
    assert_eq!(kinds_of(&[("ford", "no")], Shape::Way), Vec::<Kind>::new());
    assert_eq!(kinds_of(&[("ford", "no")], Shape::Node), Vec::<Kind>::new());
}

#[test]
fn lot_kinds_match_lot_tags() {
    let samples: [&[(&str, &str)]; 6] = [
        &[("amenity", "parking")],
        &[("tourism", "camp_site"), ("name", "Hirschau")],
        &[("highway", "rest_area")],
        &[("amenity", "parking_space")],
        &[("tourism", "camp_pitch")],
        &[("landuse", "forest")],
    ];
    for pairs in samples {
        let t = tags(pairs);
        let is_lot = lot_tags_of(&t).is_some();
        for shape in [Shape::ClosedWay, Shape::AreaRelation] {
            assert_eq!(
                kinds(&t, shape).contains(&Kind::Lot),
                is_lot,
                "{pairs:?} {shape:?}"
            );
        }
    }
    assert_eq!(
        kinds_of(&[("amenity", "parking")], Shape::ClosedWay),
        [Kind::Lot]
    );
}

#[test]
fn one_element_can_have_two_kinds() {
    assert_eq!(
        kinds_of(
            &[("landuse", "meadow"), ("piste:type", "downhill")],
            Shape::ClosedWay
        ),
        [Kind::Ground, Kind::Piste]
    );
    assert_eq!(
        kinds_of(&[("railway", "level_crossing")], Shape::Node),
        [Kind::RailPoint]
    );
    assert_eq!(
        kinds_of(
            &[("natural", "wood"), ("leaf_type", "mixed")],
            Shape::ClosedWay
        ),
        [Kind::Woodland]
    );
}

#[test]
fn unknown_tags_have_no_kind() {
    let t = tags(&[("name", "Nothing here"), ("foo", "bar")]);
    for shape in [
        Shape::Node,
        Shape::Way,
        Shape::ClosedWay,
        Shape::AreaRelation,
        Shape::OtherRelation,
    ] {
        assert_eq!(kinds(&t, shape), Vec::<Kind>::new(), "{shape:?}");
    }
}

#[test]
fn kinds_are_sorted_and_unique() {
    let got = kinds_of(
        &[("place", "village"), ("name", "A"), ("place", "village")],
        Shape::ClosedWay,
    );
    assert_eq!(got, [Kind::Settlement, Kind::Place]);
}

fn node(id: i64, pairs: &[(&str, &str)]) -> Node {
    Node {
        id,
        lat: 47.5,
        lon: 13.0,
        tags: tags(pairs),
    }
}

fn way(id: i64, nodes: &[i64], pairs: &[(&str, &str)]) -> Way {
    Way {
        id,
        nodes: nodes.to_vec(),
        tags: tags(pairs),
    }
}

fn relation(id: i64, pairs: &[(&str, &str)]) -> Relation {
    Relation {
        id,
        members: vec![Member {
            kind: MemberType::Way,
            id: 1,
            role: "outer".to_string(),
        }],
        tags: tags(pairs),
    }
}

#[test]
fn index_lists_each_kind_in_id_order() {
    let mut data = OsmData::default();
    for n in [
        node(5, &[("natural", "tree")]),
        node(2, &[("natural", "tree")]),
    ] {
        data.nodes.insert(n.id, n);
    }
    // ways 9 and 3 are both tree lines; way 4 is a closed forest (first == last, four nodes)
    for w in [
        way(9, &[1, 2], &[("barrier", "hedge")]),
        way(3, &[1, 2], &[("barrier", "hedge")]),
        way(4, &[1, 2, 3, 1], &[("landuse", "forest")]),
        way(6, &[1, 2, 1], &[("landuse", "forest")]),
    ] {
        data.ways.insert(w.id, w);
    }
    for r in [
        relation(8, &[("type", "multipolygon"), ("landuse", "forest")]),
        relation(7, &[("type", "route"), ("landuse", "forest")]),
    ] {
        data.relations.insert(r.id, r);
    }
    let got = index(&data);
    assert_eq!(got[&Kind::Tree], [ElementRef::Node(2), ElementRef::Node(5)]);
    assert_eq!(
        got[&Kind::TreeLine],
        [ElementRef::Way(3), ElementRef::Way(9)]
    );
    // a way of three nodes is not closed; a route relation has no area kind
    assert_eq!(
        got[&Kind::Woodland],
        [ElementRef::Way(4), ElementRef::Relation(8)]
    );
    assert_eq!(got.len(), 3);
}

// the place names: a 1000 m map (2000 m real at scale 0.5) around 47.585 N, 12.965 E
fn name_project() -> Project {
    Project::new("Test", 47.585, 12.965, 2000.0)
}

fn pnode(id: i64, lat: f64, lon: f64, pairs: &[(&str, &str)]) -> Node {
    Node {
        id,
        lat,
        lon,
        tags: tags(pairs),
    }
}

fn names_of(data: &OsmData) -> Vec<naves_core::osmkind::PlaceName> {
    let project = name_project();
    let frame = MapGeo::new(&project).unwrap();
    place_names(data, &frame, project.map_size_m())
}

#[test]
fn village_node_becomes_a_name() {
    let mut data = OsmData::default();
    data.nodes.insert(
        7,
        pnode(
            7,
            47.585,
            12.965,
            &[("place", "village"), ("name", "Ramsau")],
        ),
    );
    let names = names_of(&data);
    assert_eq!(names.len(), 1);
    assert_eq!(names[0].osm_id, "n7");
    assert_eq!(names[0].name, "Ramsau");
    assert_eq!(names[0].kind, NameKind::Village);
    assert!((names[0].x - 500.0).abs() < 0.5 && (names[0].y - 500.0).abs() < 0.5);
}

#[test]
fn place_types_map_to_name_kinds() {
    let kinds_of_place = |place: &str| {
        let mut data = OsmData::default();
        data.nodes.insert(
            1,
            pnode(1, 47.585, 12.965, &[("place", place), ("name", "X")]),
        );
        names_of(&data).first().map(|n| n.kind)
    };
    assert_eq!(kinds_of_place("city"), Some(NameKind::City));
    assert_eq!(kinds_of_place("town"), Some(NameKind::City));
    for local in ["hamlet", "isolated_dwelling", "farm", "locality"] {
        assert_eq!(kinds_of_place(local), Some(NameKind::Local), "{local}");
    }
    assert_eq!(kinds_of_place("suburb"), None);
    assert_eq!(NameKind::City.config_type(), "City");
    assert_eq!(NameKind::Village.config_type(), "Village");
    assert_eq!(NameKind::Local.config_type(), "Local");
}

#[test]
fn area_place_uses_its_centroid() {
    let mut data = OsmData::default();
    // a square of about 200 m centred on the map centre, as a closed way
    let (dlat, dlon) = (0.0009, 0.0013);
    for (id, la, lo) in [
        (1, 47.585 - dlat, 12.965 - dlon),
        (2, 47.585 - dlat, 12.965 + dlon),
        (3, 47.585 + dlat, 12.965 + dlon),
        (4, 47.585 + dlat, 12.965 - dlon),
    ] {
        data.nodes.insert(id, pnode(id, la, lo, &[]));
    }
    data.ways.insert(
        20,
        Way {
            id: 20,
            nodes: vec![1, 2, 3, 4, 1],
            tags: tags(&[("place", "hamlet"), ("name", "Mitte")]),
        },
    );
    // a relation whose largest outer ring is the same way
    data.relations.insert(
        30,
        Relation {
            id: 30,
            members: vec![Member {
                kind: MemberType::Way,
                id: 20,
                role: "outer".into(),
            }],
            tags: tags(&[("type", "multipolygon"), ("place", "town"), ("name", "Rel")]),
        },
    );
    let names = names_of(&data);
    assert_eq!(names.len(), 2, "{names:?}");
    for n in &names {
        assert!(
            (n.x - 500.0).abs() < 1.0 && (n.y - 500.0).abs() < 1.0,
            "{n:?}"
        );
    }
    assert_eq!(names[0].osm_id, "w20");
    assert_eq!(names[1].osm_id, "r30");
}

#[test]
fn a_place_node_and_its_area_are_one_place() {
    let mut data = OsmData::default();
    let (dlat, dlon) = (0.0009, 0.0013);
    for (id, la, lo) in [
        (1, 47.585 - dlat, 12.965 - dlon),
        (2, 47.585 - dlat, 12.965 + dlon),
        (3, 47.585 + dlat, 12.965 + dlon),
        (4, 47.585 + dlat, 12.965 - dlon),
    ] {
        data.nodes.insert(id, pnode(id, la, lo, &[]));
    }
    let place = [("place", "village"), ("name", "Ramsau")];
    data.nodes.insert(7, pnode(7, 47.5852, 12.9652, &place));
    data.ways.insert(
        20,
        Way {
            id: 20,
            nodes: vec![1, 2, 3, 4, 1],
            tags: tags(&place),
        },
    );
    // the same name but another kind of place, and the same kind with another name, stay
    data.ways.insert(
        21,
        Way {
            id: 21,
            nodes: vec![1, 2, 3, 4, 1],
            tags: tags(&[("place", "hamlet"), ("name", "Ramsau")]),
        },
    );
    data.ways.insert(
        22,
        Way {
            id: 22,
            nodes: vec![1, 2, 3, 4, 1],
            tags: tags(&[("place", "village"), ("name", "Other")]),
        },
    );
    let ids: Vec<String> = names_of(&data).into_iter().map(|n| n.osm_id).collect();
    assert_eq!(
        ids,
        ["n7", "w21", "w22"],
        "the node is kept, its area dropped"
    );
}

#[test]
fn places_outside_the_map_are_dropped() {
    let mut data = OsmData::default();
    data.nodes.insert(
        1,
        pnode(1, 47.7, 12.965, &[("place", "village"), ("name", "Far")]),
    );
    assert_eq!(names_of(&data).len(), 0);
}

#[test]
fn names_sorted_by_osm_id() {
    let mut data = OsmData::default();
    for id in [9, 3, 5] {
        data.nodes.insert(
            id,
            pnode(id, 47.585, 12.965, &[("place", "hamlet"), ("name", "H")]),
        );
    }
    let ids: Vec<String> = names_of(&data).into_iter().map(|n| n.osm_id).collect();
    assert_eq!(ids, ["n3", "n5", "n9"]);
}

#[test]
fn place_without_name_is_skipped() {
    let mut data = OsmData::default();
    data.nodes
        .insert(1, pnode(1, 47.585, 12.965, &[("place", "village")]));
    data.nodes.insert(
        2,
        pnode(2, 47.585, 12.965, &[("place", "village"), ("name", "  ")]),
    );
    assert_eq!(names_of(&data).len(), 0);
}

#[test]
fn every_kind_is_found_again_by_its_id() {
    for kind in Kind::ALL {
        assert_eq!(Kind::from_id(kind.id()), Some(kind));
    }
    let mut sorted = Kind::ALL;
    sorted.sort();
    assert_eq!(sorted, Kind::ALL, "ALL is in the order of the table");
    assert_eq!(Kind::from_id("no_such_kind"), None);
}

#[test]
fn game_feeding_is_a_point_object() {
    for value in ["game_feeding", "hunting_stand"] {
        for shape in [Shape::Node, Shape::ClosedWay, Shape::AreaRelation] {
            assert_eq!(
                kinds_of(&[("amenity", value)], shape),
                [Kind::PointObject],
                "{value} {shape:?}"
            );
        }
        assert_eq!(kinds_of(&[("amenity", value)], Shape::Way), []);
    }
}
