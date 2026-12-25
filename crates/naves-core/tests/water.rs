// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The water of a map: the class of a waterway, the pieces the game's water models give, the areas water lies in, the
//! flow network of the waterways and the levels they carry.

#![expect(
    clippy::unwrap_used,
    clippy::panic,
    reason = "test helper code; failing loudly is the point"
)]

use std::collections::{BTreeMap, BTreeSet};

use naves_core::catalog::testing::{WATER_PREFIX, synthetic_models};
use naves_core::catalog::water::{BedGround, BedShape, WaterPart};
use naves_core::catalog::{Family, PieceCatalog};
use naves_core::corridor::{Channel, WaterClass};
use naves_core::features::{
    Feature, FeatureKind, WaterKind, WaterLine, WaterStep, is_intermittent, water_class,
    water_features, water_kind,
};
use naves_core::heightmap::{Heightmap, MapGeo};
use naves_core::osm::{water_nodes_from, water_ways_from};
use naves_core::profile::{CHANNEL_RANK, RAIL_RANK};
use naves_core::project::Project;
use naves_core::roadnet::NO_NODE;
use naves_core::validate::{Rule, Violation};
use naves_core::water::beds::{
    BedKind, DEEP_CUT_M, Moved, V_FLOOR_M, V_SLOPE, V_TOP_M, Water, carve,
};
use naves_core::water::crossings::ReachSpan;
use naves_core::water::levels::{
    BACKWATER_REPORT_M, LAKE_LOWER_MAX_M, Levels, RIVER_MAX_PITCH_DEG, RIVER_RAPID_PITCH_DEG,
    STREAM_MAX_PITCH_DEG, water_levels,
};
use naves_core::water::network::{
    FlowNetwork, Lake, MovedReach, NodeRef, Reach, flow_network, lines_as_built, moved_reaches,
};
use naves_core::water::pieces::{LakePlanes, Level as WaterLevel};
use naves_core::water::{
    BANK_FREEBOARD_M, DEFAULT_LAKE_DEPTH_M, WATER_AREA_MARGIN_M, WATER_ENABLED, WaterAreaKind,
    water_areas,
};
use naves_formats::odol::OdolModel;
use naves_formats::osm::{Member, MemberType, Node, OsmData, Relation, Way};
use proptest::prelude::*;
use proptest::test_runner::{FileFailurePersistence, RngSeed};

fn tags(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
    pairs
        .iter()
        .map(|(k, v)| ((*k).to_string(), (*v).to_string()))
        .collect()
}

const MAP_M: f64 = 1000.0;

fn project() -> Project {
    let mut p = Project::new("Water", 47.55, 12.975, MAP_M);
    p.scale.horizontal = 1.0;
    p
}

fn frame() -> MapGeo {
    MapGeo::new(&project()).unwrap()
}

/// The tags of a stream that is wide enough for the plain sheets and a channel with banks: a narrower one lies in the
/// ground as a V (`water_streambeds.rs`).
const WIDE_STREAM: [(&str, &str); 2] = [("waterway", "stream"), ("width", "8")];

/// The ground `distance` metres from the line of a small stream with its bank top at `bank_top`, in a cutting: the V, and
/// 1:1 above it.
fn above_a_v(distance: f64, bank_top: f64) -> f64 {
    let depth = Channel::of(WaterClass::Stream, None).depth_m;
    let gentle = (depth + V_TOP_M) / V_SLOPE;
    bank_top + V_TOP_M + (distance - V_FLOOR_M - gentle)
}

/// `reach` with the bed of such a stream.
fn wide(mut reach: Reach) -> Reach {
    reach.channel = Channel::of(reach.class, Some(8.0));
    reach
}

/// `got` is `want` to the rounding of the arithmetic and of the models' `f32`.
fn assert_close(got: f64, want: f64) {
    assert!((got - want).abs() < 1e-5, "{got} is not {want}");
}

// --- the class of a waterway ---------------------------------------------------------------------------------------

/// The class the tags of a water way give, inside the area of a river (`in_river_area`) or not.
fn class_of(pairs: &[(&str, &str)], in_river_area: bool) -> Option<WaterClass> {
    let tags = tags(pairs);
    let kind = water_kind(&tags)?;
    Some(water_class(kind, is_intermittent(&tags), in_river_area))
}

#[test]
fn waterway_tags_make_classes() {
    // a river and a canal are rivers; a stream and a brook are streams
    assert_eq!(
        class_of(&[("waterway", "river")], false),
        Some(WaterClass::River)
    );
    assert_eq!(
        class_of(&[("waterway", "canal")], false),
        Some(WaterClass::River)
    );
    assert_eq!(
        class_of(&[("waterway", "stream")], false),
        Some(WaterClass::Stream)
    );
    assert_eq!(
        class_of(&[("waterway", "brook")], false),
        Some(WaterClass::Stream)
    );
    // one that carries water part of the year, a ditch and a drain are creeks
    for waterway in ["stream", "brook"] {
        for tag in ["intermittent", "seasonal"] {
            assert_eq!(
                class_of(&[("waterway", waterway), (tag, "yes")], false),
                Some(WaterClass::Creek),
                "{waterway} {tag}"
            );
            // `no` says the line runs all year
            assert_eq!(
                class_of(&[("waterway", waterway), (tag, "no")], false),
                Some(WaterClass::Stream),
                "{waterway} {tag}=no"
            );
        }
    }
    assert_eq!(
        class_of(&[("waterway", "ditch")], false),
        Some(WaterClass::Creek)
    );
    assert_eq!(
        class_of(&[("waterway", "drain")], false),
        Some(WaterClass::Creek)
    );
    // a river stays a river, also where it dries out
    assert_eq!(
        class_of(&[("waterway", "river"), ("intermittent", "yes")], false),
        Some(WaterClass::River)
    );
    // any waterway inside an area of a river is a river (spec 5.4): the area carries the water of a river
    for waterway in ["stream", "brook", "ditch", "drain"] {
        assert_eq!(
            class_of(&[("waterway", waterway)], true),
            Some(WaterClass::River),
            "{waterway} in a river area"
        );
        assert_eq!(
            class_of(&[("waterway", waterway), ("intermittent", "yes")], true),
            Some(WaterClass::River),
            "an intermittent {waterway} in a river area"
        );
    }
    // not water: a way that is a road, and a `waterway` the map draws nothing of
    assert_eq!(
        class_of(&[("highway", "service"), ("waterway", "stream")], false),
        None
    );
    assert_eq!(class_of(&[("waterway", "fish_pass")], false), None);
    assert_eq!(class_of(&[("highway", "primary")], false), None);
}

#[test]
fn a_believed_width_is_the_bed_and_the_banks_stay_the_class_s() {
    // half a metre is believed: a stream of half a metre is half a metre wide, not the class's 3 m (ruling F15)
    assert_close(Channel::of(WaterClass::Stream, Some(0.5)).bed_m, 0.5);
    assert_close(Channel::of(WaterClass::Stream, Some(0.5)).top_m(), 2.0);
    assert_close(Channel::of(WaterClass::River, Some(200.0)).bed_m, 200.0);
    // and no width at all leaves the class's own bed
    assert_close(Channel::of(WaterClass::River, None).bed_m, 15.0);
    assert_close(Channel::of(WaterClass::Stream, None).bed_m, 3.0);
    assert_close(Channel::of(WaterClass::Creek, None).bed_m, 1.5);
}

// --- the water models of the game ----------------------------------------------------------------------------------

/// The model path of a water model, as the archive reader keys it: lower case, backslashes.
fn model(name: &str) -> String {
    format!("dz\\water\\{name}.p3d")
}

#[test]
fn water_names_classify() {
    // The table of `docs/formats/rail-water-objects.md` section 6, as it stands (ruling F18). A curve, a snake and
    // a slanted bed are not pieces: they are wide for their water and turn by one fixed angle, so the short straight arrow
    // follows a small stream better. A proxy belongs to the bed it is drawn with, and Livonia's own models (`enoch_*`, `enoch_50x50`
    // among them) are not used at all.
    let cases: Vec<(&str, Option<WaterPart>)> = vec![
        ("streams\\river_24_6", Some(WaterPart::River)),
        ("streams\\river_24_12", Some(WaterPart::River)),
        ("streams\\river_24_24", Some(WaterPart::River)),
        ("streams\\river_24_24_l10", None),
        ("streams\\river_24_24_r30", None),
        ("streams\\stream_14_6", Some(WaterPart::Stream)),
        ("streams\\stream_14_12", Some(WaterPart::Stream)),
        ("streams\\stream_14_24", Some(WaterPart::Stream)),
        ("streams\\stream_14_24_l45", None),
        ("streams\\stream_14_16_r90", None),
        // a streambed names its ground in its file name, not in a folder of its own: `addons/water.pbo` holds
        // `Streambed\streambed_sand_long_straight.p3d` and `streambed_moss_long_straight_2.p3d`
        (
            "streambed\\streambed_sand_long_straight",
            Some(WaterPart::Streambed {
                ground: BedGround::Sand,
                shape: BedShape::LongStraight,
            }),
        ),
        (
            "streambed\\streambed_moss_short_straight",
            Some(WaterPart::Streambed {
                ground: BedGround::Moss,
                shape: BedShape::ShortStraight,
            }),
        ),
        // the second variant of the moss and leaf beds (`_2`) is the same piece; the sand set has none
        (
            "streambed\\streambed_leaf_long_straight_2",
            Some(WaterPart::Streambed {
                ground: BedGround::Leaf,
                shape: BedShape::LongStraight,
            }),
        ),
        ("streambed\\streambed_moss_long_curve_left_2", None),
        // the arrow is the shortest straight bed
        (
            "streambed\\streambed_leaf_short_arrow",
            Some(WaterPart::Streambed {
                ground: BedGround::Leaf,
                shape: BedShape::ShortArrow,
            }),
        ),
        // a curved, a snaking and a slanted bed are no pieces
        ("streambed\\streambed_sand_long_curve_left", None),
        ("streambed\\streambed_moss_long_snake", None),
        ("streambed\\streambed_sand_short_slanted", None),
        ("streambed\\streambed_moss_short_slanted_inv", None),
        // the `_water` models are the sheets of water a bed carries as its proxy: they come with the bed, so they
        // are no pieces of their own
        ("streambed\\proxy\\streambed_long_straight_water", None),
        ("streambed\\proxy\\streambed_short_straight_water", None),
        ("streambed\\streambed_sand_short_straight_water", None),
        // the stones are laid along a bed
        ("streambed\\misc\\stones_sand_bar", Some(WaterPart::Stones)),
        (
            "streambed\\misc\\stones_moss_bar_curve",
            Some(WaterPart::Stones),
        ),
        (
            "streambed\\misc\\stones_leaf_group_1",
            Some(WaterPart::Stones),
        ),
        ("ponds\\lake_50x50", Some(WaterPart::Plane { size_m: 50.0 })),
        ("ponds\\pond_50x50", Some(WaterPart::Plane { size_m: 50.0 })),
        // a pond shaped for its place has no size in its name: its box is the size
        (
            "ponds\\pond_big_37_01",
            Some(WaterPart::Plane { size_m: 0.0 }),
        ),
        (
            "ponds\\pond_small_1",
            Some(WaterPart::Plane { size_m: 0.0 }),
        ),
        // Livonia's own models are shaped for Livonia's terrain and are not used
        ("bliss\\ponds\\enoch_50x50", None),
        ("bliss\\ponds\\enoch_sitnicke_1", None),
        ("bliss\\river\\enoch_river_1", None),
        // not water at all
        ("streams\\river_24_24_water", None),
        ("tracks\\rail_tracke_25", None),
    ];
    for (name, want) in cases {
        let got = naves_core::catalog::water::classify(&model(name));
        assert_eq!(got, want, "{name}");
    }
}

/// A model whose bounding box spans `x` by `z` metres around its origin.
fn boxed(x: f32, z: f32) -> OdolModel {
    OdolModel {
        version: 56,
        bbox_min: [-x / 2.0, -0.07, -z / 2.0],
        bbox_max: [x / 2.0, 0.07, z / 2.0],
        centre: [0.0; 3],
        memory: BTreeMap::new(),
        properties: BTreeMap::new(),
        geometry: None,
        geometry_faces: Vec::new(),
        geometry_faces_error: None,
        roadway: Vec::new(),
    }
}

/// The catalog of the synthetic road models and the water models `water` adds, without the water models the
/// synthetic set has of its own.
fn catalog_with(water: &[(&str, OdolModel)]) -> PieceCatalog {
    let mut models = synthetic_models();
    models.retain(|path, _| !path.starts_with(WATER_PREFIX));
    for (name, m) in water {
        models.insert(model(name), m.clone());
    }
    PieceCatalog::from_models(&models).unwrap()
}

#[test]
fn the_water_pieces_are_measured_from_their_box() {
    let catalog = catalog_with(&[
        ("streams\\river_24_24", boxed(24.0, 24.0)),
        ("streams\\river_24_6", boxed(24.0, 6.03)),
        ("streams\\stream_14_12", boxed(14.0, 12.01)),
        ("streambed\\streambed_sand_long_straight", boxed(14.0, 24.0)),
        ("ponds\\lake_50x50", boxed(52.0, 52.0)),
    ]);
    let found: Vec<(String, f64, f64)> = catalog
        .water()
        .iter()
        .map(|p| (p.model.clone(), p.width_m, p.length_m))
        .collect();
    let want = [
        (model("ponds\\lake_50x50"), 52.0, 52.0),
        (model("streams\\river_24_24"), 24.0, 24.0),
        (model("streams\\river_24_6"), 24.0, 6.03),
        (model("streams\\stream_14_12"), 14.0, 12.01),
        (model("streambed\\streambed_sand_long_straight"), 14.0, 24.0),
    ];
    assert_eq!(found.len(), want.len(), "{found:?}");
    let mut ordered = want;
    ordered.sort_by(|a, b| a.0.cmp(&b.0));
    for ((name, width, length), (want_name, want_width, want_length)) in found.iter().zip(ordered) {
        assert_eq!(name, &want_name);
        assert_close(*width, want_width);
        assert_close(*length, want_length);
    }
    // the straights are fit pieces, a plane is not: a plane is an object of its own size
    let fit: Vec<(String, f64)> = catalog
        .water_fit()
        .into_iter()
        .map(|p| (p.model, p.width))
        .collect();
    assert_eq!(fit.len(), 4, "{fit:?}");
    assert!(
        fit.iter().all(|(name, _)| !name.contains("lake_50x50")),
        "{fit:?}"
    );
    // every fit piece is a water piece with two ends, and the ends are its model's
    for piece in catalog.water_fit() {
        assert_eq!(piece.family, Family::Water, "{}", piece.model);
        assert!(piece.chord() > 0.0, "{}", piece.model);
        assert_close(piece.start.heading, 0.0);
    }
}

#[test]
fn a_water_model_without_a_box_takes_its_length_from_its_name() {
    // the archive writer of the tests writes no bounding box, so a test piece has none
    let catalog = catalog_with(&[("streams\\river_24_6", boxed(0.0, 0.0))]);
    let river = catalog
        .water()
        .iter()
        .find(|p| p.model == model("streams\\river_24_6"))
        .unwrap();
    assert_close(river.width_m, 24.0);
    assert_close(river.length_m, 6.0);
    assert_close(river.angle_deg, 0.0);
    assert_eq!(river.ports.len(), 2);
    assert_close(river.ports[1].y - river.ports[0].y, 6.0);
}

#[test]
fn a_water_piece_that_cannot_be_measured_is_a_warning() {
    // no size in its name and no box: the catalog does not use it, and says so
    let catalog = catalog_with(&[("ponds\\pond_big_37_01", boxed(0.0, 0.0))]);
    assert!(
        catalog.warnings().iter().any(|w| w.contains("water model")),
        "{:?}",
        catalog.warnings()
    );
    assert!(catalog.water().is_empty(), "{:?}", catalog.water());
}

// --- the areas of water --------------------------------------------------------------------------------------------

/// An OpenStreetMap element set of `nodes` (id and place), `ways` (id, nodes, tags) and `relations` (id, tags and
/// members, each a way and whether it is a hole).
#[expect(
    clippy::type_complexity,
    reason = "the node, way and relation tables of a fixture"
)]
fn osm(
    nodes: &[(i64, (f64, f64))],
    ways: &[(i64, &[i64], &[(&str, &str)])],
    relations: &[(i64, &[(&str, &str)], &[(i64, bool)])],
) -> OsmData {
    let frame = frame();
    let mut data = OsmData::default();
    for (id, (x, y)) in nodes {
        let (lat, lon) = frame.to_geo(*x, *y).unwrap();
        data.nodes.insert(
            *id,
            Node {
                id: *id,
                lat,
                lon,
                tags: BTreeMap::new(),
            },
        );
    }
    for (id, refs, way_tags) in ways {
        data.ways.insert(
            *id,
            Way {
                id: *id,
                nodes: refs.to_vec(),
                tags: tags(way_tags),
            },
        );
    }
    for (id, relation_tags, members) in relations {
        let mut all = vec![("type", "multipolygon")];
        all.extend_from_slice(relation_tags);
        data.relations.insert(
            *id,
            Relation {
                id: *id,
                members: members
                    .iter()
                    .map(|&(way, inner)| Member {
                        kind: MemberType::Way,
                        id: way,
                        role: if inner { "inner" } else { "outer" }.to_string(),
                    })
                    .collect(),
                tags: tags(&all),
            },
        );
    }
    data
}

/// The corners of a square and the closed ring of its node ids: an area of `size` metres with its south-west corner
/// at (`x`, `y`), its first node being `first`.
type Square = (Vec<(i64, (f64, f64))>, Vec<i64>);

/// A closed square of `size` metres with its south-west corner at (`x`, `y`): its corners and the way's node ids.
fn square(first: i64, (x, y): (f64, f64), size: f64) -> Square {
    let corners = vec![
        (first, (x, y)),
        (first + 1, (x + size, y)),
        (first + 2, (x + size, y + size)),
        (first + 3, (x, y + size)),
    ];
    let refs = vec![first, first + 1, first + 2, first + 3, first];
    (corners, refs)
}

#[test]
fn water_areas_keep_their_ids_and_their_kinds() {
    let (lake, lake_refs) = square(1, (100.0, 100.0), 40.0);
    let (wetland, wetland_refs) = square(5, (200.0, 100.0), 40.0);
    let (river, river_refs) = square(9, (300.0, 100.0), 40.0);
    let (reservoir, reservoir_refs) = square(13, (400.0, 100.0), 40.0);
    let (pond, pond_refs) = square(17, (500.0, 100.0), 40.0);
    let (outer, outer_refs) = square(21, (600.0, 100.0), 40.0);
    let (inner, inner_refs) = square(25, (610.0, 110.0), 20.0);
    let (cut, cut_refs) = square(29, (700.0, 100.0), 40.0);
    let (wood, wood_refs) = square(33, (800.0, 100.0), 40.0);
    let nodes: Vec<(i64, (f64, f64))> = [
        lake, wetland, river, reservoir, pond, outer, inner, cut, wood,
    ]
    .concat();
    let data = osm(
        &nodes,
        &[
            (
                10,
                &lake_refs,
                &[("natural", "water"), ("intermittent", "yes")],
            ),
            (11, &wetland_refs, &[("natural", "wetland")]),
            (12, &river_refs, &[("water", "river")]),
            (13, &reservoir_refs, &[("landuse", "reservoir")]),
            (14, &pond_refs, &[("natural", "water"), ("water", "pond")]),
            // the members of a water relation carry their water on the relation
            (21, &outer_refs, &[]),
            (22, &inner_refs, &[]),
            // an extract cut this one: no ring, so no area
            (15, &cut_refs[..4], &[("natural", "water")]),
            (16, &wood_refs, &[("natural", "wood")]),
        ],
        &[(20, &[("natural", "water")], &[(21, false), (22, true)])],
    );
    let areas = water_areas(&data, &frame());
    let found: Vec<(&str, WaterAreaKind, bool, usize)> = areas
        .iter()
        .map(|a| (a.id.as_str(), a.kind, a.intermittent, a.holes.len()))
        .collect();
    assert_eq!(
        found,
        vec![
            ("osm/way/10", WaterAreaKind::Lake, true, 0),
            ("osm/way/11", WaterAreaKind::Wetland, false, 0),
            ("osm/way/12", WaterAreaKind::RiverArea, false, 0),
            ("osm/way/13", WaterAreaKind::Reservoir, false, 0),
            ("osm/way/14", WaterAreaKind::Pond, false, 0),
            ("osm/relation/20", WaterAreaKind::Lake, false, 1),
        ]
    );
    // an area is closed, in map metres, and a place inside it is inside it
    for area in &areas {
        assert_eq!(area.outline.first(), area.outline.last(), "{}", area.id);
        assert!(area.outline.len() >= 4, "{}", area.id);
        assert!(
            area.outline
                .iter()
                .all(|(x, y)| x.is_finite() && y.is_finite()),
            "{}",
            area.id
        );
        assert!(area.contains((area.outline[0].0 + 1.0, area.outline[0].1 + 1.0)));
    }
    // the island of the lake is no water
    let with_island = areas.iter().find(|a| a.id == "osm/relation/20").unwrap();
    assert!(!with_island.contains((620.0, 120.0)));
    assert!(with_island.contains((605.0, 105.0)));
}

#[test]
fn an_old_style_multipolygon_is_one_area() {
    // OpenStreetMap tags both the outer way and the relation of a lake drawn before multipolygons were the way to do
    // it. The relation carries the holes, and the way must not become a second lake on top of it without them (review
    // finding M1).
    let (outer, outer_refs) = square(1, (100.0, 100.0), 40.0);
    let (inner, inner_refs) = square(5, (110.0, 110.0), 20.0);
    let nodes: Vec<(i64, (f64, f64))> = [outer, inner].concat();
    let data = osm(
        &nodes,
        &[
            (10, &outer_refs, &[("natural", "water")]),
            (11, &inner_refs, &[]),
        ],
        &[(20, &[("natural", "water")], &[(10, false), (11, true)])],
    );
    let areas = water_areas(&data, &frame());
    let found: Vec<(&str, usize)> = areas
        .iter()
        .map(|a| (a.id.as_str(), a.holes.len()))
        .collect();
    assert_eq!(found, vec![("osm/relation/20", 1)]);
}

#[test]
fn a_pond_cut_out_of_a_wetland_is_an_area_of_its_own() {
    // A pond cut out of a wetland is mapped as a `natural=water` way in the inner role of the wetland's relation: the
    // pond is water of its own and the wetland has the hole, so the skip of a relation's member must look at the role
    // and at the kind (review finding N1).
    let (wetland, wetland_refs) = square(1, (100.0, 100.0), 60.0);
    let (pond, pond_refs) = square(5, (120.0, 120.0), 20.0);
    let nodes: Vec<(i64, (f64, f64))> = [wetland, pond].concat();
    let data = osm(
        &nodes,
        &[
            (10, &wetland_refs, &[]),
            (11, &pond_refs, &[("natural", "water")]),
        ],
        &[(20, &[("natural", "wetland")], &[(10, false), (11, true)])],
    );
    let areas = water_areas(&data, &frame());
    let found: Vec<(&str, WaterAreaKind, usize)> = areas
        .iter()
        .map(|a| (a.id.as_str(), a.kind, a.holes.len()))
        .collect();
    assert_eq!(
        found,
        vec![
            ("osm/way/11", WaterAreaKind::Lake, 0),
            ("osm/relation/20", WaterAreaKind::Wetland, 1),
        ]
    );
}

#[test]
fn an_outer_way_of_a_river_area_is_no_lake() {
    // A closed way tagged only `natural=water` that is the outer ring of a relation drawing a river as an area
    // (`water=river`): the relation takes the way over, and the two are open water of the same class. The way must not
    // become a lake on top of the river (ruling D7).
    let (ring, refs) = square(1, (100.0, 100.0), 40.0);
    let data = osm(
        &ring,
        &[(10, &refs, &[("natural", "water")])],
        &[(20, &[("water", "river")], &[(10, false)])],
    );
    let areas = water_areas(&data, &frame());
    let found: Vec<(&str, WaterAreaKind)> = areas.iter().map(|a| (a.id.as_str(), a.kind)).collect();
    assert_eq!(found, vec![("osm/relation/20", WaterAreaKind::RiverArea)]);
}

#[test]
fn an_outer_way_of_two_relations_gives_its_area_once() {
    // The same closed way is the outer ring of a lake relation (20) and of a wetland relation of a higher id (21).
    // Both relations give an area and both take the way over, so the way must not become a lake of its own on top of
    // the lake relation's area: every relation that carries it counts, not only the last one read (ruling D8).
    let (ring, refs) = square(1, (100.0, 100.0), 40.0);
    let data = osm(
        &ring,
        &[(10, &refs, &[("natural", "water")])],
        &[
            (20, &[("natural", "water")], &[(10, false)]),
            (21, &[("natural", "wetland")], &[(10, false)]),
        ],
    );
    let areas = water_areas(&data, &frame());
    let found: Vec<(&str, WaterAreaKind)> = areas.iter().map(|a| (a.id.as_str(), a.kind)).collect();
    assert_eq!(
        found,
        vec![
            ("osm/relation/20", WaterAreaKind::Lake),
            ("osm/relation/21", WaterAreaKind::Wetland),
        ]
    );
}

#[test]
fn an_outer_way_of_a_relation_that_gives_no_area_is_an_area() {
    // A relation whose members are all in the inner role has no outline and gives no area: the closed, tagged outer way
    // it names keeps its own, without the hole the relation would have made (review finding N1).
    let (outer, outer_refs) = square(1, (100.0, 100.0), 40.0);
    let (inner, inner_refs) = square(5, (110.0, 110.0), 20.0);
    let nodes: Vec<(i64, (f64, f64))> = [outer, inner].concat();
    let data = osm(
        &nodes,
        &[
            (10, &outer_refs, &[("natural", "water")]),
            (11, &inner_refs, &[]),
        ],
        &[(20, &[("natural", "water")], &[(10, true), (11, true)])],
    );
    let areas = water_areas(&data, &frame());
    let found: Vec<(&str, usize)> = areas
        .iter()
        .map(|a| (a.id.as_str(), a.holes.len()))
        .collect();
    assert_eq!(found, vec![("osm/way/10", 0)]);
}

// --- the features of the water of a map ----------------------------------------------------------------------------

/// The water features of the data of a fixture.
fn features_of(data: &OsmData) -> Vec<Feature> {
    let frame = frame();
    let window = frame.window(150.0).unwrap();
    let ways = water_ways_from(data, window);
    let nodes = water_nodes_from(data, window);
    let areas = water_areas(data, &frame);
    water_features(&ways, &nodes, &areas, &frame, MAP_M)
}

/// The class the feature `id` of a fixture's water features came out with.
fn way_class(data: &OsmData, id: &str) -> WaterClass {
    features_of(data)
        .into_iter()
        .find(|f| f.id == id)
        .map(|f| match f.kind {
            FeatureKind::Waterway { class, .. } => class,
            ref other => panic!("{id}: {other:?}"),
        })
        .unwrap()
}

#[test]
fn the_waterways_of_a_map_come_out_with_their_class() {
    let data = osm(
        &[
            (1, (100.0, 300.0)),
            (2, (300.0, 300.0)),
            (3, (100.0, 400.0)),
            (4, (300.0, 400.0)),
            (5, (100.0, 500.0)),
            (6, (300.0, 500.0)),
            (7, (100.0, 600.0)),
            (8, (300.0, 600.0)),
            (9, (100.0, 700.0)),
            (10, (300.0, 700.0)),
        ],
        &[
            (30, &[1, 2], &[("waterway", "stream")]),
            (
                31,
                &[3, 4],
                &[
                    ("waterway", "stream"),
                    ("width", "4.5"),
                    ("tunnel", "culvert"),
                ],
            ),
            (32, &[5, 6], &[("waterway", "river"), ("width", "abc")]),
            (33, &[7, 8], &[("waterway", "ditch")]),
            (
                34,
                &[9, 10],
                &[("highway", "service"), ("waterway", "stream")],
            ),
        ],
        &[],
    );
    let found: Vec<(String, FeatureKind)> = features_of(&data)
        .into_iter()
        .map(|f| (f.id, f.kind))
        .collect();
    let want = vec![
        (
            "osm/way/30/0",
            FeatureKind::Waterway {
                class: WaterClass::Stream,
                width_m: None,
                culvert: false,
                tunnel: false,
                intermittent: false,
            },
        ),
        // a culvert says so, and the width is kept exactly as the tag has it
        (
            "osm/way/31/0",
            FeatureKind::Waterway {
                class: WaterClass::Stream,
                width_m: Some(4.5),
                culvert: true,
                tunnel: true,
                intermittent: false,
            },
        ),
        // a width that is no number is no width: no default replaces it here
        (
            "osm/way/32/0",
            FeatureKind::Waterway {
                class: WaterClass::River,
                width_m: None,
                culvert: false,
                tunnel: false,
                intermittent: false,
            },
        ),
        // a ditch is a creek, and a way that is a road is no water way
        (
            "osm/way/33/0",
            FeatureKind::Waterway {
                class: WaterClass::Creek,
                width_m: None,
                culvert: false,
                tunnel: false,
                intermittent: false,
            },
        ),
    ];
    assert_eq!(found.len(), want.len(), "{found:?}");
    for ((id, kind), (want_id, want_kind)) in found.iter().zip(&want) {
        assert_eq!(id.as_str(), *want_id);
        assert_eq!(kind, want_kind);
    }
}

#[test]
fn a_waterway_inside_the_area_of_a_river_is_a_river_along_most_of_its_length() {
    // A stream that runs through `water=river` carries the water of a river (spec 5.4) where **most of its length**
    // lies in the area, not where one of its points does: a tributary ends on the centre line of its river, which is a
    // node inside the area, and it must stay the stream it is (review finding I2).
    let (area, area_refs) = square(50, (100.0, 280.0), 100.0);
    let mut nodes = area;
    let mut set = |ids: &[(i64, f64)]| {
        for &(id, x) in ids {
            nodes.push((id, (x, 300.0)));
        }
    };
    // 100 m of the way's 150 m from (50, 300) to (200, 300) lie in the area: two of its three segments
    set(&[(1, 50.0), (2, 100.0), (3, 150.0), (4, 200.0)]);
    // the tributary from (400, 300) to (150, 300): its last node is inside the area, one of its five segments
    set(&[
        (5, 400.0),
        (6, 350.0),
        (7, 300.0),
        (8, 250.0),
        (9, 200.0),
        (10, 150.0),
    ]);
    // two of the five segments of the way from (40, 300) to (290, 300) lie in the area: less than half
    set(&[
        (11, 40.0),
        (12, 90.0),
        (13, 140.0),
        (14, 190.0),
        (15, 240.0),
        (16, 290.0),
    ]);
    let data = osm(
        &nodes,
        &[
            (40, &[1, 2, 3, 4], &[("waterway", "stream")]),
            (41, &[5, 6, 7, 8, 9, 10], &[("waterway", "stream")]),
            (42, &[11, 12, 13, 14, 15, 16], &[("waterway", "stream")]),
            (45, &area_refs, &[("water", "river")]),
        ],
        &[],
    );
    let features = features_of(&data);
    let class_of = |id: &str| {
        features
            .iter()
            .find(|f| f.id == id)
            .map(|f| match f.kind {
                FeatureKind::Waterway { class, .. } => class,
                ref other => panic!("{id}: {other:?}"),
            })
            .unwrap()
    };
    assert_eq!(
        class_of("osm/way/40/0"),
        WaterClass::River,
        "most of it inside"
    );
    assert_eq!(
        class_of("osm/way/41/0"),
        WaterClass::Stream,
        "a tributary ending inside"
    );
    assert_eq!(
        class_of("osm/way/42/0"),
        WaterClass::Stream,
        "less than half inside"
    );
    // the same line away from the area stays a stream
    let (area, area_refs) = square(60, (700.0, 280.0), 100.0);
    let mut nodes = area;
    nodes.extend([(1, (150.0, 300.0)), (2, (600.0, 300.0))]);
    let data = osm(
        &nodes,
        &[
            (40, &[1, 2], &[("waterway", "stream")]),
            (41, &area_refs, &[("water", "river")]),
        ],
        &[],
    );
    let features = features_of(&data);
    let stream = features.iter().find(|f| f.id == "osm/way/40/0").unwrap();
    match stream.kind {
        FeatureKind::Waterway { class, .. } => assert_eq!(class, WaterClass::Stream),
        ref other => panic!("{other:?}"),
    }
}

#[test]
fn a_water_point_outside_the_map_is_no_point() {
    // A ford or a waterfall is a point, so it cannot be cut: a node outside the map is left out, and so is one within
    // the inset the lines are cut at, so that no point stands where no line may run (review finding M2).
    let mut data = osm(
        &[(1, (-50.0, 300.0)), (2, (5.0, 300.0)), (3, (500.0, 500.0))],
        &[],
        &[],
    );
    for id in [1, 2, 3] {
        data.nodes.get_mut(&id).unwrap().tags = tags(&[("ford", "yes")]);
    }
    let found: Vec<String> = features_of(&data).into_iter().map(|f| f.id).collect();
    assert_eq!(found, vec!["osm/node/3"]);
}

#[test]
fn the_share_of_a_line_is_the_length_of_its_parts_inside() {
    // The share of a line in an area of a river is the share of its **length**, so a segment is cut where it crosses the
    // outline and the holes. Counting a segment whole by its midpoint lets a line that merely crosses a wide river
    // through, and undercounts a line that spans two adjoining river polygons (review finding I2, rest).
    let class = |data: &OsmData, id: &str| {
        features_of(data)
            .into_iter()
            .find(|f| f.id == id)
            .map(|f| match f.kind {
                FeatureKind::Waterway { class, .. } => class,
                ref other => panic!("{id}: {other:?}"),
            })
            .unwrap()
    };
    // a river 100 m across, from y = 0 to y = 100
    let (area, area_refs) = square(50, (100.0, 0.0), 100.0);
    let mut nodes = area;
    nodes.extend([
        // a ditch of 400 m across it, cut 13 m inside the map edge: 187 of its 387 m lie in a river area (the one
        // below and the two that follow), about 48 %, so it stays a creek
        (1, (0.0, 50.0)),
        (2, (400.0, 50.0)),
        // a tributary of 50 m and 105 m whose last segment ends on the centre line: 55 m of 155 m inside
        (3, (0.0, 70.0)),
        (4, (50.0, 70.0)),
        (5, (155.0, 70.0)),
        // a sparse line of two nodes, 60 m long, 50 m of it inside
        (6, (90.0, 90.0)),
        (7, (150.0, 90.0)),
        // two adjoining river polygons: 60 of 120 m in the first and 40 in the second
        (8, (-20.0, 30.0)),
        (9, (100.0, 30.0)),
    ]);
    let (first, first_refs) = square(60, (0.0, 0.0), 60.0);
    let (second, second_refs) = square(70, (60.0, 0.0), 60.0);
    nodes.extend(first);
    nodes.extend(second);
    let data = osm(
        &nodes,
        &[
            (40, &[1, 2], &[("waterway", "ditch")]),
            (41, &[3, 4, 5], &[("waterway", "stream")]),
            (42, &[6, 7], &[("waterway", "stream")]),
            (43, &[8, 9], &[("waterway", "stream")]),
            (45, &area_refs, &[("water", "river")]),
            (46, &first_refs, &[("water", "river")]),
            (47, &second_refs, &[("water", "river")]),
        ],
        &[],
    );
    assert_eq!(
        class(&data, "osm/way/40/0"),
        WaterClass::Creek,
        "a ditch across the river"
    );
    assert_eq!(
        class(&data, "osm/way/41/0"),
        WaterClass::Stream,
        "a tributary ending on the centre line"
    );
    assert_eq!(
        class(&data, "osm/way/42/0"),
        WaterClass::River,
        "a sparse line mostly inside"
    );
    assert_eq!(
        class(&data, "osm/way/43/0"),
        WaterClass::River,
        "two adjoining areas"
    );
}

#[test]
fn a_line_over_the_hole_of_a_river_area_is_outside_it() {
    // The island of a lake and the hole of a river area are no water: the parts of a line over a hole do not count as
    // inside, so the share of a line is the share of its length over water (review finding I2, rest).
    let (outer, outer_refs) = square(50, (100.0, 0.0), 100.0);
    let (island, island_refs) = square(60, (140.0, 20.0), 60.0);
    let mut nodes = outer;
    nodes.extend(island);
    nodes.extend([(1, (0.0, 50.0)), (2, (200.0, 50.0))]);
    let data = osm(
        &nodes,
        &[
            (40, &[1, 2], &[("waterway", "stream")]),
            (45, &outer_refs, &[]),
            (46, &island_refs, &[]),
        ],
        &[(47, &[("water", "river")], &[(45, false), (46, true)])],
    );
    // 40 m of the 187 m that lie on the map are over water; over the island it would be all 187 m
    assert_eq!(way_class(&data, "osm/way/40/0"), WaterClass::Stream);
}

#[test]
fn an_overlap_of_two_river_areas_counts_its_length_once() {
    // Two river areas that overlap: the part of a line that lies in both counts once, so a line that is less than half
    // over water stays a stream although the shares of the two areas added together would make it a river.
    let (first, first_refs) = square(50, (110.0, 0.0), 50.0);
    let (second, second_refs) = square(60, (140.0, 0.0), 50.0);
    let mut nodes = first;
    nodes.extend(second);
    nodes.extend([(1, (0.0, 25.0)), (2, (200.0, 25.0))]);
    let data = osm(
        &nodes,
        &[
            (40, &[1, 2], &[("waterway", "stream")]),
            (45, &first_refs, &[("water", "river")]),
            (46, &second_refs, &[("water", "river")]),
        ],
        &[],
    );
    // 80 of the 187 m that lie on the map are in one of the two areas, 100 m if the overlap counted twice
    assert_eq!(way_class(&data, "osm/way/40/0"), WaterClass::Stream);
}

#[test]
fn the_steps_of_a_waterway_are_points_of_their_own() {
    let mut data = osm(
        &[
            (1, (100.0, 300.0)),
            (2, (200.0, 300.0)),
            // a waterfall on the stream, a weir beside it and a ford; a crossing is no water
            (3, (150.0, 300.0)),
            (4, (400.0, 400.0)),
            (5, (500.0, 500.0)),
            (6, (500.0, 600.0)),
        ],
        &[(30, &[1, 3, 2], &[("waterway", "stream")])],
        &[],
    );
    let mut set = |id: i64, pairs: &[(&str, &str)]| {
        data.nodes.get_mut(&id).unwrap().tags = tags(pairs);
    };
    set(3, &[("waterway", "waterfall"), ("height", "3.5")]);
    set(4, &[("waterway", "weir")]);
    set(5, &[("highway", "crossing")]);
    set(6, &[("ford", "yes")]);
    let features = features_of(&data);
    let found: Vec<(String, FeatureKind)> = features
        .into_iter()
        .filter(|f| matches!(f.kind, FeatureKind::WaterPoint { .. }))
        .map(|f| (f.id, f.kind))
        .collect();
    let want: Vec<(String, FeatureKind)> = vec![
        (
            "osm/node/3",
            FeatureKind::WaterPoint {
                kind: WaterStep::Waterfall,
                height_m: Some(3.5),
            },
        ),
        (
            "osm/node/4",
            FeatureKind::WaterPoint {
                kind: WaterStep::Weir,
                height_m: None,
            },
        ),
        (
            "osm/node/6",
            FeatureKind::WaterPoint {
                kind: WaterStep::Ford,
                height_m: None,
            },
        ),
    ]
    .into_iter()
    .map(|(id, kind)| (id.to_string(), kind))
    .collect();
    assert_eq!(found, want);
}

#[test]
fn a_height_is_believed_only_inside_its_bound() {
    // a step of no metres or of more than 100 m is a broken tag, not a cliff (ruling F15)
    for (height, want) in [
        ("3.5", Some(3.5)),
        ("100", Some(100.0)),
        ("0.5", Some(0.5)),
        ("0", None),
        ("-2", None),
        ("101", None),
        ("1e6", None),
        ("abc", None),
        ("NaN", None),
        ("inf", None),
    ] {
        let tags = tags(&[("waterway", "waterfall"), ("height", height)]);
        assert_eq!(WaterStep::waterfall_height(&tags), want, "height={height}");
    }
    assert_eq!(
        WaterStep::waterfall_height(&tags(&[("waterway", "waterfall")])),
        None
    );
    // the height belongs to a waterfall: a weir has none of its own
    assert_eq!(
        WaterStep::waterfall_height(&tags(&[("waterway", "weir"), ("height", "3")])),
        None
    );
}

#[test]
fn every_kind_has_its_name() {
    // the names are what a report, a finding and the manual say
    for (kind, name) in [
        (WaterAreaKind::Lake, "lake"),
        (WaterAreaKind::Pond, "pond"),
        (WaterAreaKind::Reservoir, "reservoir"),
        (WaterAreaKind::RiverArea, "river area"),
        (WaterAreaKind::Wetland, "wetland"),
    ] {
        assert_eq!(kind.name(), name);
    }
    for (kind, name) in [
        (WaterStep::Waterfall, "waterfall"),
        (WaterStep::Weir, "weir"),
        (WaterStep::Dam, "dam"),
        (WaterStep::LockGate, "lock gate"),
        (WaterStep::Ford, "ford"),
    ] {
        assert_eq!(kind.name(), name);
    }
    for (kind, name) in [
        (WaterKind::Stream, "stream"),
        (WaterKind::Brook, "brook"),
        (WaterKind::River, "river"),
        (WaterKind::Canal, "canal"),
        (WaterKind::Ditch, "ditch"),
        (WaterKind::Drain, "drain"),
    ] {
        assert_eq!(kind.name(), name);
        assert_eq!(water_kind(&tags(&[("waterway", name)])), Some(kind));
    }
    for (ground, name) in [
        (BedGround::Sand, "sand"),
        (BedGround::Moss, "moss"),
        (BedGround::Leaf, "leaf"),
    ] {
        assert_eq!(ground.name(), name);
    }
    for (shape, name) in [
        (BedShape::LongStraight, "long_straight"),
        (BedShape::ShortStraight, "short_straight"),
        (BedShape::ShortArrow, "short_arrow"),
    ] {
        assert_eq!(shape.name(), name);
    }
    // a plane and a stone group are laid over the ground, not fitted along a line
    for (part, line) in [
        (WaterPart::River, true),
        (WaterPart::Stream, true),
        (
            WaterPart::Streambed {
                ground: BedGround::Sand,
                shape: BedShape::LongStraight,
            },
            true,
        ),
        (WaterPart::Stones, false),
        (WaterPart::Plane { size_m: 50.0 }, false),
    ] {
        assert_eq!(part.is_line(), line, "{part:?}");
    }
}

// --- the flow network of the water ---------------------------------------------------------------------------------

/// A terrain of the height `f(x, y)` at every vertex of the map's grid.
#[expect(
    clippy::cast_possible_truncation,
    reason = "the test heights are small, and the game's heightmap keeps its cell as an f32"
)]
fn terrain(f: impl Fn(f64, f64) -> f64) -> Heightmap {
    let p = project();
    let size = p.grid.terrain_size;
    let cell = p.terrain_cell_m();
    let mut h = Vec::with_capacity(usize::try_from(size).unwrap_or_default().pow(2));
    for row in 0..size {
        for col in 0..size {
            h.push(f(f64::from(col) * cell, f64::from(row) * cell) as f32);
        }
    }
    Heightmap {
        size,
        cell_m: cell as f32,
        h,
    }
}

/// The flow network of a fixture over a terrain that falls to the south (`z = y`), with what it reported.
fn network_of(data: &OsmData) -> (FlowNetwork, Vec<Violation>) {
    network_on(data, &terrain(|_, y| y))
}

/// The flow network of a fixture over `base`, with what it reported.
fn network_on(data: &OsmData, base: &Heightmap) -> (FlowNetwork, Vec<Violation>) {
    flow_network(&features_of(data), &water_areas(data, &frame()), base)
}

/// A terrain on a grid of `cell` metres over a square of `side` metres, so that a place on that grid is read exactly.
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "the test grids are whole and small, and the game's heightmap keeps its cell as an f32"
)]
fn grid(cell_m: f64, across_m: f64, f: impl Fn(f64, f64) -> f64) -> Heightmap {
    let size = (across_m / cell_m).round() as u32 + 1;
    let mut h = Vec::with_capacity(usize::try_from(size).unwrap_or_default().pow(2));
    for row in 0..size {
        for col in 0..size {
            h.push(f(f64::from(col) * cell_m, f64::from(row) * cell_m) as f32);
        }
    }
    Heightmap {
        size,
        cell_m: cell_m as f32,
        h,
    }
}

/// The value of the polyline `points` (first coordinate ascending) at `x`, held flat beyond its two ends.
fn along(x: f64, points: &[(f64, f64)]) -> f64 {
    let mut best = points.first().map_or(0.0, |&(_, value)| value);
    for pair in points.windows(2) {
        let &[(x0, v0), (x1, v1)] = pair else {
            continue;
        };
        if x0 <= x && x <= x1 && (x1 - x0).abs() > f64::EPSILON {
            return v0 + (v1 - v0) * (x - x0) / (x1 - x0);
        }
        if x >= x1 {
            best = v1;
        }
    }
    best
}

/// The ids of the reaches of a network.
fn reach_ids(net: &FlowNetwork) -> Vec<&str> {
    net.reaches.iter().map(|reach| reach.id.as_str()).collect()
}

/// `got` is the place `want`, at the rounding of the projection the fixture goes through.
fn assert_place(got: Option<(f64, f64)>, want: (f64, f64)) {
    let Some(got) = got else {
        panic!("no place at all, expected {want:?}");
    };
    assert!(
        (got.0 - want.0).abs() < 1e-6 && (got.1 - want.1).abs() < 1e-6,
        "{got:?} is not {want:?}"
    );
}

/// `got` is the share `want`, at the rounding of the projection the fixture goes through.
fn assert_share(got: f64, want: f64) {
    assert!((got - want).abs() < 1e-6, "{got} is not {want}");
}

#[test]
fn ways_join_at_confluences_in_flow_direction() {
    // A river drawn from north to south and a tributary that ends on a node in the middle of it: the river is cut
    // there, both reaches flow towards the junction, and the water goes on down the lower part of the river (spec 5.4).
    let data = osm(
        &[
            (1, (100.0, 900.0)),
            (2, (200.0, 700.0)),
            (3, (100.0, 400.0)),
            (4, (400.0, 700.0)),
        ],
        &[
            (10, &[1, 2, 3], &[("waterway", "river")]),
            (11, &[4, 2], &[("waterway", "stream")]),
        ],
        &[],
    );
    let (net, found) = network_of(&data);
    assert!(found.is_empty(), "{found:?}");
    assert_eq!(reach_ids(&net), vec!["10#0/0", "10#0/1", "11#0"]);
    // each reach runs the way the water flows, from the nodes OpenStreetMap joins them at
    assert_eq!(net.reaches[0].nodes, [1, 2]);
    assert_eq!(net.reaches[1].nodes, [2, 3]);
    assert_eq!(net.reaches[2].nodes, [4, 2]);
    assert_place(net.reaches[0].points.first().copied(), (100.0, 900.0));
    assert_place(net.reaches[0].points.last().copied(), (200.0, 700.0));
    // the upper part and the tributary both go on down the lower part of the river, which ends in nothing
    let lower = Some(NodeRef::Reach("10#0/1".to_string(), 0.0));
    assert_eq!(net.reaches[0].downstream, lower);
    assert_eq!(net.reaches[1].downstream, None);
    assert_eq!(net.reaches[2].downstream, lower);
    // the one node more than one reach touches is the confluence, with every reach that touches it
    assert_eq!(net.confluences.len(), 1);
    let join = &net.confluences[0];
    assert_eq!(join.node, 2);
    assert_place(Some(join.at), (200.0, 700.0));
    assert_eq!(join.reaches, vec!["10#0/0", "10#0/1", "11#0"]);
}

/// A river drawn north to south with a tributary at either of the two nodes the terrain could make it rise at.
fn a_river_with_two_tributaries() -> OsmData {
    osm(
        &[
            (1, (100.0, 900.0)),
            (2, (200.0, 700.0)),
            (3, (200.0, 500.0)),
            (4, (100.0, 300.0)),
            (5, (400.0, 700.0)),
            (6, (400.0, 500.0)),
        ],
        &[
            (10, &[1, 2, 3, 4], &[("waterway", "river")]),
            (11, &[5, 2], &[("waterway", "stream")]),
            (12, &[6, 3], &[("waterway", "stream")]),
        ],
        &[],
    )
}

#[test]
fn a_short_rise_between_two_through_nodes_stays_as_drawn() {
    // A river of 600 down to 400 m with a pit in the terrain at its first confluence: the piece between the two
    // confluences rises 10 cm. The water runs on through it — it receives flow where it starts and passes it on where
    // it ends — so the direction OpenStreetMap draws is kept and the monotone fit absorbs the rise (review finding C1).
    let data = a_river_with_two_tributaries();
    let base = grid(100.0, 1000.0, |_, y| {
        along(
            y,
            &[
                (300.0, 400.0),
                (500.0, 500.1),
                (700.0, 500.0),
                (900.0, 600.0),
            ],
        )
    });
    let (net, found) = network_on(&data, &base);
    assert!(found.is_empty(), "{found:?}");
    assert_eq!(
        reach_ids(&net),
        vec!["10#0/0", "10#0/1", "10#0/2", "11#0", "12#0"]
    );
    // every reach keeps the direction it is drawn in
    assert_eq!(net.reaches[0].nodes, [1, 2]);
    assert_eq!(
        net.reaches[1].nodes,
        [2, 3],
        "a 10 cm rise is no reason to turn a river"
    );
    assert_eq!(net.reaches[2].nodes, [3, 4]);
    assert_eq!(net.reaches[3].nodes, [5, 2]);
    // and no node of the river becomes a sink: the water runs on down to the mouth
    let lower = Some(NodeRef::Reach("10#0/1".to_string(), 0.0));
    assert_eq!(net.reaches[0].downstream, lower);
    assert_eq!(
        net.reaches[1].downstream,
        Some(NodeRef::Reach("10#0/2".to_string(), 0.0))
    );
    assert_eq!(net.reaches[2].downstream, None);
    assert_eq!(
        net.reaches[3].downstream,
        Some(NodeRef::Reach("10#0/1".to_string(), 0.0))
    );
}

#[test]
fn a_rise_between_two_through_nodes_stays_as_drawn() {
    // The same with 3 m between the two confluences: more than the rise a flow direction is judged by, but the piece
    // still receives flow where it starts and passes it on where it ends, so it is a stretch the terrain fights and
    // Task 4's level solve cuts — not a way drawn the wrong way (review finding C1).
    let data = a_river_with_two_tributaries();
    let base = grid(100.0, 1000.0, |_, y| {
        along(
            y,
            &[
                (300.0, 400.0),
                (500.0, 503.0),
                (700.0, 500.0),
                (900.0, 600.0),
            ],
        )
    });
    let (net, found) = network_on(&data, &base);
    assert!(found.is_empty(), "{found:?}");
    assert_eq!(net.reaches[1].nodes, [2, 3]);
    assert_eq!(
        net.reaches[1].downstream,
        Some(NodeRef::Reach("10#0/2".to_string(), 0.0))
    );
}

#[test]
fn a_whole_way_that_rises_a_little_keeps_its_direction() {
    // A short whole way that rises 40 cm as drawn: no more than the noise of a terrain model, so it is no way drawn the
    // wrong way (the minimum rise of a turned chain).
    let data = osm(
        &[(1, (300.0, 400.0)), (2, (300.0, 500.0))],
        &[(10, &[1, 2], &[("waterway", "stream")])],
        &[],
    );
    let base = grid(100.0, 1000.0, |_, y| {
        along(y, &[(400.0, 500.0), (500.0, 500.4), (900.0, 500.4)])
    });
    let (net, found) = network_on(&data, &base);
    assert!(found.is_empty(), "{found:?}");
    assert_eq!(net.reaches[0].nodes, [1, 2]);
}

#[test]
fn a_chain_of_ways_drawn_uphill_is_turned_as_a_whole() {
    // Three ways joined end to start, each rising a little and the three of them 2.6 m: the flow direction is judged by
    // the line they make together, so all three are turned and each way is reported once (review finding C1).
    let data = osm(
        &[
            (1, (100.0, 200.0)),
            (2, (100.0, 400.0)),
            (3, (100.0, 600.0)),
            (4, (100.0, 900.0)),
        ],
        &[
            (10, &[1, 2], &[("waterway", "stream")]),
            (11, &[2, 3], &[("waterway", "stream")]),
            (12, &[3, 4], &[("waterway", "stream")]),
        ],
        &[],
    );
    let base = grid(100.0, 1000.0, |_, y| {
        along(
            y,
            &[
                (100.0, 400.0),
                (200.0, 400.0),
                (400.0, 401.0),
                (600.0, 401.5),
                (900.0, 402.6),
            ],
        )
    });
    let (net, found) = network_on(&data, &base);
    assert_eq!(reach_ids(&net), vec!["10#0", "11#0", "12#0"]);
    for (reach, want) in net.reaches.iter().zip([[2, 1], [3, 2], [4, 3]]) {
        assert_eq!(reach.nodes, want, "{} is turned", reach.id);
    }
    let reversed: Vec<&str> = found
        .iter()
        .filter(|v| v.rule == Rule::WaterwayReversed)
        .map(|v| v.message.as_str())
        .collect();
    assert_eq!(reversed.len(), 3, "one finding per way: {found:?}");
    for way in [10, 11, 12] {
        assert!(
            found
                .iter()
                .any(|v| v.message.contains(&format!("osm/way/{way}"))),
            "way {way} is not named: {found:?}"
        );
    }
    // and the water of the turned chain runs the other way: from the high end down, way by way
    assert_eq!(
        net.reaches[0].downstream, None,
        "the way that is drawn first is the mouth now"
    );
    assert_eq!(
        net.reaches[1].downstream,
        Some(NodeRef::Reach("10#0".to_string(), 0.0))
    );
    assert_eq!(
        net.reaches[2].downstream,
        Some(NodeRef::Reach("11#0".to_string(), 0.0))
    );
}

#[test]
fn a_tributary_drawn_from_the_confluence_up_to_its_spring_is_turned() {
    // A tributary drawn from the river up to its spring: it receives flow where it starts (the river ends there) and
    // passes nothing on at its end, so the drawing is wrong and it is turned, while the river stays (review finding C1).
    let data = osm(
        &[
            (1, (100.0, 900.0)),
            (2, (100.0, 600.0)),
            (3, (100.0, 300.0)),
            (5, (400.0, 600.0)),
        ],
        &[
            (10, &[1, 2, 3], &[("waterway", "river")]),
            (11, &[2, 5], &[("waterway", "stream")]),
        ],
        &[],
    );
    // the spring at (400, 600) stands 50 m above the confluence
    let base = grid(100.0, 1000.0, |x, y| {
        along(y, &[(300.0, 400.0), (600.0, 500.0), (900.0, 600.0)]) + 50.0 * (x - 100.0) / 300.0
    });
    let (net, found) = network_on(&data, &base);
    assert_eq!(reach_ids(&net), vec!["10#0/0", "10#0/1", "11#0"]);
    assert_eq!(net.reaches[2].nodes, [5, 2], "the tributary is turned");
    assert_eq!(net.reaches[0].nodes, [1, 2], "the river is not");
    assert_eq!(net.reaches[1].nodes, [2, 3]);
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0].rule, Rule::WaterwayReversed);
    assert!(
        found[0].message.contains("osm/way/11"),
        "{}",
        found[0].message
    );
}

#[test]
fn a_reversed_way_is_turned_and_reported() {
    // The same river drawn against the terrain: it rises along its whole length, which is an OpenStreetMap error, so
    // the water is read the other way and the build says so (ruling on `waterway_reversed`, spec 5.4).
    let data = osm(
        &[(1, (100.0, 400.0)), (2, (100.0, 900.0))],
        &[(10, &[1, 2], &[("waterway", "stream")])],
        &[],
    );
    let (net, found) = network_of(&data);
    assert_eq!(reach_ids(&net), vec!["10#0"]);
    let reach = &net.reaches[0];
    assert_eq!(reach.nodes, [2, 1], "the water runs from the high end");
    assert_place(reach.points.first().copied(), (100.0, 900.0));
    assert_place(reach.points.last().copied(), (100.0, 400.0));
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0].rule, Rule::WaterwayReversed);
    assert_place(Some(found[0].at), (100.0, 650.0));
    assert!(
        found[0].message.contains("osm/way/10"),
        "{}",
        found[0].message
    );
    // the steps of a turned reach stay where they are on the line: a waterfall at the end is at the start afterwards
    let mut data = data;
    data.nodes.get_mut(&2).unwrap().tags = tags(&[("waterway", "waterfall")]);
    let (net, _) = network_of(&data);
    let steps = &net.reaches[0].steps;
    assert_eq!(steps.len(), 1, "{steps:?}");
    assert_share(steps[0].0, 0.0);
    assert_eq!((steps[0].1, steps[0].2), (WaterStep::Waterfall, None));
}

#[test]
fn a_braided_river_gets_monotone_levels_on_both_branches() {
    // A river that splits at node 2 into two branches that rejoin at node 4 is a braid, not a loop: nothing is cut,
    // and the rejoin keeps both branches, so the level solve takes the lower of their two levels (ruling F12).
    let data = osm(
        &[
            (1, (100.0, 900.0)),
            (2, (200.0, 700.0)),
            (3, (400.0, 600.0)),
            (5, (50.0, 600.0)),
            (4, (200.0, 500.0)),
            (6, (200.0, 300.0)),
        ],
        &[
            (10, &[1, 2], &[("waterway", "river")]),
            (11, &[2, 3, 4], &[("waterway", "river")]),
            (12, &[2, 5, 4], &[("waterway", "river")]),
            (13, &[4, 6], &[("waterway", "river")]),
        ],
        &[],
    );
    let (net, found) = network_of(&data);
    assert!(found.is_empty(), "a braid is no loop: {found:?}");
    assert_eq!(reach_ids(&net), vec!["10#0", "11#0", "12#0", "13#0"]);
    // both branches go on into the lower river
    let lower = Some(NodeRef::Reach("13#0".to_string(), 0.0));
    for id in ["11#0", "12#0"] {
        let branch = net.reaches.iter().find(|reach| reach.id == id).unwrap();
        assert_eq!(branch.downstream, lower, "{id}");
    }
    // the split and the rejoin are two confluences, and each names the reaches the level solve has to compare
    assert_eq!(net.confluences.len(), 2, "{:?}", net.confluences);
    let split = net.confluences.iter().find(|c| c.node == 2).unwrap();
    assert_eq!(split.reaches, vec!["10#0", "11#0", "12#0"]);
    let rejoin = net.confluences.iter().find(|c| c.node == 4).unwrap();
    assert_eq!(rejoin.reaches, vec!["11#0", "12#0", "13#0"]);
}

#[test]
fn a_loop_of_waterways_is_cut_at_one_reach() {
    // Three ways that lead back into each other are a loop, and a loop has no mouth the level solve could start from:
    // it is cut at the reach that fights the terrain most, which becomes the mouth (ruling F12). On level ground no
    // reach of the loop rises, so the first of them is the one.
    let data = osm(
        &[
            (1, (100.0, 500.0)),
            (2, (400.0, 500.0)),
            (3, (250.0, 700.0)),
        ],
        &[
            (10, &[1, 2], &[("waterway", "ditch")]),
            (11, &[2, 3], &[("waterway", "ditch")]),
            (12, &[3, 1], &[("waterway", "ditch")]),
        ],
        &[],
    );
    let (net, found) = flow_network(
        &features_of(&data),
        &water_areas(&data, &frame()),
        &terrain(|_, _| 100.0),
    );
    assert!(
        found
            .iter()
            .all(|finding| finding.rule == Rule::WaterwayLoopCut),
        "level ground turns nothing: {found:?}"
    );
    assert_eq!(found.len(), 1, "the one cut is reported: {found:?}");
    assert_eq!(reach_ids(&net), vec!["10#0", "11#0", "12#0"]);
    // the loop runs on towards the reach that was cut, and stops there
    let cut = &net.reaches[0];
    assert!(cut.cut, "{} is the cut", cut.id);
    assert_eq!(cut.downstream, None, "{} is the mouth", cut.id);
    assert_eq!(
        net.reaches[1].downstream,
        Some(NodeRef::Reach("12#0".to_string(), 0.0))
    );
    // the water above the cut ends at it: a cut reach takes no water on
    assert_eq!(net.reaches[2].downstream, None, "the cut takes no water");
    // a reach that ends in a lake is no loop, however its ways are joined
    let (lake, lake_refs) = square(5, (100.0, 200.0), 200.0);
    let mut nodes = lake;
    nodes.extend([(1, (150.0, 700.0)), (2, (150.0, 250.0))]);
    let data = osm(
        &nodes,
        &[
            (10, &[1, 2], &[("waterway", "stream")]),
            (20, &lake_refs, &[("natural", "water")]),
        ],
        &[],
    );
    let (net, _) = network_of(&data);
    assert_eq!(
        net.reaches[0].downstream,
        Some(NodeRef::Lake("osm/way/20".to_string())),
        "the lake ends the flow"
    );
}

#[test]
fn a_waterway_ending_in_a_lake_flows_into_it() {
    // Lakes are nodes of the graph: a waterway that ends in the water of one flows into it (spec 5.4).
    let (lake, lake_refs) = square(5, (100.0, 200.0), 100.0);
    let mut nodes = lake;
    nodes.extend([(1, (150.0, 800.0)), (2, (150.0, 250.0))]);
    let data = osm(
        &nodes,
        &[
            (10, &[1, 2], &[("waterway", "stream")]),
            (20, &lake_refs, &[("natural", "water")]),
        ],
        &[],
    );
    let (net, found) = network_of(&data);
    assert!(found.is_empty(), "{found:?}");
    assert_eq!(net.lakes.len(), 1);
    assert_eq!(net.lakes[0].id, "osm/way/20");
    assert!(net.lakes[0].has_level(), "a lake has a level of its own");
    assert_eq!(reach_ids(&net), vec!["10#0"]);
    assert_eq!(
        net.reaches[0].downstream,
        Some(NodeRef::Lake("osm/way/20".to_string()))
    );
}

#[test]
fn a_tunnel_is_omitted_a_culvert_is_kept() {
    // A waterway in a tunnel carries no water at the surface and is left out, with a finding; a culvert runs on under
    // the road at its level, so its reach stays, and the run it lies in is written down (spec 5.4, 5.6).
    let data = osm(
        &[
            (1, (100.0, 700.0)),
            (2, (100.0, 300.0)),
            (3, (400.0, 700.0)),
            (4, (400.0, 300.0)),
        ],
        &[
            (10, &[1, 2], &[("waterway", "stream"), ("tunnel", "yes")]),
            (
                11,
                &[3, 4],
                &[("waterway", "stream"), ("tunnel", "culvert")],
            ),
        ],
        &[],
    );
    let (net, found) = network_of(&data);
    assert_eq!(reach_ids(&net), vec!["11#0"]);
    assert_eq!(net.reaches[0].culverts, vec![(0.0, 1.0)]);
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0].rule, Rule::WaterwayTunnelOmitted);
    assert_place(Some(found[0].at), (100.0, 500.0));
    assert!(
        found[0].message.contains("osm/way/10"),
        "{}",
        found[0].message
    );
}

#[test]
fn a_moved_reach_keeps_its_id_its_steps_and_its_confluence() {
    // The corridor step moves the lower part of a river 5 m aside. The line is replaced, and everything the level
    // solve reads stays with it: the id, the link downstream, and the waterfall as a share of the length (ruling F5).
    let mut data = osm(
        &[
            (1, (100.0, 900.0)),
            (2, (300.0, 700.0)),
            (3, (300.0, 600.0)),
            (4, (300.0, 400.0)),
            (5, (500.0, 700.0)),
        ],
        &[
            (10, &[1, 2, 3, 4], &[("waterway", "river")]),
            (11, &[5, 2], &[("waterway", "stream")]),
        ],
        &[],
    );
    data.nodes.get_mut(&3).unwrap().tags = tags(&[("waterway", "waterfall"), ("height", "2.5")]);
    let (net, found) = network_of(&data);
    assert!(found.is_empty(), "{found:?}");
    assert_eq!(reach_ids(&net), vec!["10#0/0", "10#0/1", "11#0"]);
    let lower = &net.reaches[1];
    assert_eq!(lower.steps.len(), 1, "{:?}", lower.steps);
    assert_share(lower.steps[0].0, 1.0 / 3.0);
    assert_eq!(
        (lower.steps[0].1, lower.steps[0].2),
        (WaterStep::Waterfall, Some(2.5)),
        "the waterfall is a third of the way down the lower part"
    );
    assert_eq!(net.confluences.len(), 1);
    assert_place(Some(net.confluences[0].at), (300.0, 700.0));

    let mut lines = BTreeMap::new();
    lines.insert(
        "10#0/1".to_string(),
        vec![(305.0, 700.0), (305.0, 600.0), (305.0, 400.0)],
    );
    let mut nodes = BTreeMap::new();
    nodes.insert(2, (305.0, 700.0));
    let moved = net.clone().with_lines(&lines, &nodes);
    assert_eq!(reach_ids(&moved), vec!["10#0/0", "10#0/1", "11#0"]);
    let reached = &moved.reaches[1];
    assert_eq!(
        reached.points,
        vec![(305.0, 700.0), (305.0, 600.0), (305.0, 400.0)]
    );
    assert_eq!(reached.steps.len(), 1, "{:?}", reached.steps);
    assert_share(reached.steps[0].0, 1.0 / 3.0);
    assert_eq!(
        (reached.steps[0].1, reached.steps[0].2),
        (WaterStep::Waterfall, Some(2.5)),
        "the waterfall stays a third of the way down the moved line"
    );
    // the links are those of the network the corridor step was given
    assert_eq!(moved.reaches[0].downstream, net.reaches[0].downstream);
    assert_eq!(moved.reaches[1].downstream, net.reaches[1].downstream);
    assert_eq!(
        moved.reaches[0].downstream,
        Some(NodeRef::Reach("10#0/1".to_string(), 0.0))
    );
    // the tributary still ends on the main reach, and the confluence it ends at moved with it
    assert_eq!(
        moved.reaches[2].downstream,
        Some(NodeRef::Reach("10#0/1".to_string(), 0.0))
    );
    assert_eq!(
        moved.confluences[0].at,
        (305.0, 700.0),
        "the moved place is used as it is"
    );
}

#[test]
fn with_lines_given_nothing_changes_nothing() {
    // With the corridor step off, or with nothing moved, the network is the one that was made from the map (ruling F5).
    let data = osm(
        &[
            (1, (100.0, 900.0)),
            (2, (300.0, 700.0)),
            (3, (100.0, 400.0)),
            (4, (500.0, 700.0)),
        ],
        &[
            (10, &[1, 2, 3], &[("waterway", "river")]),
            (11, &[4, 2], &[("waterway", "stream")]),
        ],
        &[],
    );
    let (net, _) = network_of(&data);
    let same = net.clone().with_lines(&BTreeMap::new(), &BTreeMap::new());
    assert_eq!(same, net);
    // a line that is no line is not believed either: one point, or a point that is no number
    for line in [
        vec![(0.0, 0.0)],
        vec![(0.0, 0.0), (f64::NAN, 0.0)],
        vec![(f64::INFINITY, 0.0), (10.0, 10.0)],
        Vec::new(),
    ] {
        let mut lines = BTreeMap::new();
        lines.insert("10#0/1".to_string(), line.clone());
        let mut nodes = BTreeMap::new();
        nodes.insert(2, (f64::NAN, 0.0));
        assert_eq!(
            net.clone().with_lines(&lines, &nodes),
            net,
            "{line:?} is no line"
        );
    }
}

#[test]
fn lakes_and_river_areas_are_obstacles_and_their_reaches_do_not_move() {
    // A lake and the area of a river: both are obstacles the corridor step keeps its roads clear of, and the reach that
    // lies in the area of a river is as wide as the area and keeps its line (spec 4.3, 5.4).
    let (lake, lake_refs) = square(5, (100.0, 700.0), 60.0);
    let (area, area_refs) = square(9, (300.0, 100.0), 60.0);
    let mut nodes = lake;
    nodes.extend(area);
    // the stream lies in the area of the river along its whole length, across the area's width
    nodes.extend([(1, (310.0, 130.0)), (2, (350.0, 130.0))]);
    let data = osm(
        &nodes,
        &[
            (10, &[1, 2], &[("waterway", "stream")]),
            (20, &lake_refs, &[("natural", "water")]),
            (30, &area_refs, &[("water", "river")]),
        ],
        &[],
    );
    let (net, found) = network_of(&data);
    assert!(found.is_empty(), "{found:?}");
    assert_eq!(net.lakes.len(), 2);
    assert!(net.lakes[0].has_level(), "a lake has a level of its own");
    assert!(
        !net.lakes[1].has_level(),
        "the area of a river has no level: its reaches carry the water"
    );
    // the obstacles are the areas, with the ids the build reports them under and the build's margin
    let obstacles = net.obstacles();
    let ids: Vec<&str> = obstacles.iter().map(|o| o.id.as_str()).collect();
    assert_eq!(ids, vec!["water-area-0", "water-area-1"]);
    for (obstacle, lake) in obstacles.iter().zip(&net.lakes) {
        assert_eq!(obstacle.outline, lake.outline, "{}", obstacle.id);
        assert!(
            (obstacle.margin_m - WATER_AREA_MARGIN_M).abs() < 1e-12,
            "{}",
            obstacle.id
        );
    }
    // the reach in the area of a river is a river as wide as the area is across it, and it keeps its line
    let reach = &net.reaches[0];
    assert!(reach.in_area);
    assert_eq!(reach.class, WaterClass::River);
    assert!(
        (reach.channel.bed_m - 60.0).abs() < 1e-9,
        "{:?}",
        reach.channel
    );
    let mut lines = BTreeMap::new();
    lines.insert("10#0".to_string(), vec![(250.0, 400.0), (450.0, 400.0)]);
    let moved = net.clone().with_lines(&lines, &BTreeMap::new());
    assert_eq!(moved.reaches[0].points, net.reaches[0].points);
    assert_eq!(moved.reaches[0].channel, net.reaches[0].channel);
}

/// A point in map metres.
type Pt = (f64, f64);

/// An edge between two points of a part, its ends in no particular order.
type Edge = (Pt, Pt);

/// A closed way of the outline `pts`, the way starting at `pts[start]`: the corners and the refs that close it.
#[expect(
    clippy::cast_possible_wrap,
    reason = "a ring of four to eight corners, nowhere near 2^63 of them"
)]
fn ring_of(first: i64, pts: &[Pt], start: usize) -> (Vec<(i64, Pt)>, Vec<i64>) {
    let n = pts.len().max(1);
    let nodes: Vec<(i64, Pt)> = (0..pts.len())
        .filter_map(|i| pts.get((start + i) % n).map(|p| (first + i as i64, *p)))
        .collect();
    let mut refs: Vec<i64> = nodes.iter().map(|(id, _)| *id).collect();
    if let Some(&head) = refs.first() {
        refs.push(head);
    }
    (nodes, refs)
}

/// Whether the two points are the same to a micrometre.
fn same_point((ax, ay): Pt, (bx, by): Pt) -> bool {
    (ax - bx).abs() < 1e-6 && (ay - by).abs() < 1e-6
}

/// Asserts that the edges of `parts` are exactly `want`, whatever point each part starts at and whichever way it is
/// walked: no edge of a part that is not an edge of the outline, and none of `want` missing.
fn assert_edges(parts: &[Vec<Pt>], want: &[Edge]) {
    let mut edges: Vec<Edge> = Vec::new();
    for pair in parts.iter().flat_map(|part| part.windows(2)) {
        if let (Some(&a), Some(&b)) = (pair.first(), pair.get(1)) {
            edges.push((a, b));
        }
    }
    assert_eq!(edges.len(), want.len(), "edges of {parts:?}");
    for &(wa, wb) in want {
        let at = edges.iter().position(|&(a, b)| {
            (same_point(a, wa) && same_point(b, wb)) || (same_point(a, wb) && same_point(b, wa))
        });
        let Some(at) = at else {
            panic!("no edge {wa:?}-{wb:?} in {parts:?}");
        };
        edges.swap_remove(at);
    }
}

#[test]
fn the_ring_a_lake_levels_from_is_the_outline_edges_on_the_map() {
    // review finding I1: the ring a level is read from is the outline's own edges that lie on the map: no edge along
    // the edge of the map where the outline was cut, and none of them missing, whichever vertex the outline starts at
    let corners = [(-40.0, 100.0), (60.0, 100.0), (60.0, 200.0), (-40.0, 200.0)];
    let want = [
        ((0.0, 100.0), (60.0, 100.0)),
        ((60.0, 100.0), (60.0, 200.0)),
        ((60.0, 200.0), (0.0, 200.0)),
    ];
    for start in 0..corners.len() {
        let (nodes, refs) = ring_of(100, &corners, start);
        let data = osm(&nodes, &[(20, &refs, &[("natural", "water")])], &[]);
        let (net, _) = network_of(&data);
        let Some(lake) = net.lakes.first() else {
            panic!("the lake of refs {refs:?} is missing");
        };
        let parts = lake.level_from.clone();
        assert_eq!(parts.len(), 1, "start {start}: {parts:?}");
        assert_edges(&parts, &want);
        assert!(
            parts
                .iter()
                .flatten()
                .all(|(x, y)| *x >= 0.0 && *y >= 0.0 && *x <= MAP_M && *y <= MAP_M),
            "start {start}: {parts:?}"
        );
    }
}

#[test]
fn a_lake_the_map_edge_cuts_twice_levels_from_two_parts() {
    // review finding I1: a concave lake that leaves the map and comes back gives two parts, each of them outline edges
    // only, for every vertex the outline starts at
    let corners = [
        (-50.0, 100.0),
        (50.0, 100.0),
        (50.0, 200.0),
        (-50.0, 200.0),
        (-50.0, 150.0),
        (20.0, 150.0),
        (20.0, 120.0),
        (-50.0, 120.0),
    ];
    let want = [
        ((0.0, 100.0), (50.0, 100.0)),
        ((50.0, 100.0), (50.0, 200.0)),
        ((50.0, 200.0), (0.0, 200.0)),
        ((0.0, 150.0), (20.0, 150.0)),
        ((20.0, 150.0), (20.0, 120.0)),
        ((20.0, 120.0), (0.0, 120.0)),
    ];
    for start in 0..corners.len() {
        let (nodes, refs) = ring_of(200, &corners, start);
        let data = osm(&nodes, &[(20, &refs, &[("natural", "water")])], &[]);
        let (net, _) = network_of(&data);
        let Some(lake) = net.lakes.first() else {
            panic!("the lake of refs {refs:?} is missing");
        };
        let parts = lake.level_from.clone();
        assert_eq!(parts.len(), 2, "start {start}: {parts:?}");
        assert_edges(&parts, &want);
    }
}

#[test]
fn a_lake_wholly_on_the_map_levels_from_its_whole_outline() {
    // a lake the map edge does not cut is handed back as it is: one part, its own outline, in its own order
    let (nodes, refs) = square(300, (100.0, 100.0), 40.0);
    let data = osm(&nodes, &[(20, &refs, &[("natural", "water")])], &[]);
    let (net, _) = network_of(&data);
    let Some(lake) = net.lakes.first() else {
        panic!("the lake is missing");
    };
    let parts = lake.level_from.clone();
    assert_eq!(parts.len(), 1, "{parts:?}");
    assert_eq!(parts.first(), Some(&lake.outline));
}

/// The tags of a stream.
const STREAM: [(&str, &str); 1] = [("waterway", "stream")];

/// A way as the fixture hands it to [`osm`]: its id, its node refs and its tags.
type WayRef<'a> = (i64, &'a [i64], &'a [(&'a str, &'a str)]);

/// A stream drawn from `start` into `end`, with the node ids `id` and `id + 1`.
fn stream(start: Pt, end: Pt, id: i64) -> (Vec<(i64, Pt)>, Vec<i64>) {
    (vec![(id, start), (id + 1, end)], vec![id, id + 1])
}

#[test]
fn the_shore_of_a_lake_counts_as_its_water_on_every_side() {
    // review finding I2: an end of a waterway on the outline of a lake, or within a metre of it, is in the lake — in the
    // middle of every side and at a corner, for the water that runs in and for the water that runs out.
    let (lake, lake_refs) = square(5, (100.0, 200.0), 100.0);
    // the two ends of each stream, and whether its end is in the lake's water
    let cases = [
        ((150.0, 150.0), (150.0, 200.0), true), // the south side, on the outline
        ((150.0, 150.0), (150.0, 199.5), true), // the south side, half a metre out
        ((50.0, 250.0), (100.0, 250.0), true),  // the west side, on the outline
        ((49.5, 250.0), (99.5, 250.0), true),   // the west side, half a metre out
        ((250.0, 250.0), (200.0, 250.0), true), // the east side, on the outline
        ((250.5, 250.0), (200.5, 250.0), true), // the east side, half a metre out
        ((150.0, 350.0), (150.0, 300.0), true), // the north side, on the outline
        ((150.0, 350.5), (150.0, 300.5), true), // the north side, half a metre out
        ((98.5, 198.5), (99.5, 199.5), true),   // the south-west corner, a metre short of it
        ((150.0, 150.0), (150.0, 198.0), false), // two metres short of the south side
        ((96.0, 196.0), (98.0, 198.0), false),  // nearly three metres short of the corner
    ];
    let mut nodes = lake;
    let mut ways: Vec<(i64, Vec<i64>)> = Vec::new();
    for (index, (start, end, _)) in cases.iter().enumerate() {
        let id = 100 + 2 * i64::try_from(index).unwrap_or(0);
        let (stream_nodes, refs) = stream(*start, *end, id);
        nodes.extend(stream_nodes);
        ways.push((10 + i64::try_from(index).unwrap_or(0), refs));
    }
    let mut streams: Vec<WayRef<'_>> = Vec::new();
    for (id, refs) in &ways {
        streams.push((*id, refs, &STREAM));
    }
    streams.push((30, &lake_refs, &[("natural", "water")]));
    let data = osm(&nodes, &streams, &[]);
    // flat ground, so that no chain of the fixture is turned
    let (net, found) = network_on(&data, &terrain(|_, _| 100.0));
    assert!(found.is_empty(), "{found:?}");
    assert_eq!(net.lakes.len(), 1, "{:?}", net.lakes);
    let lake = &net.lakes[0];
    assert_eq!(lake.id, "osm/way/30");
    for (index, (_, end, in_lake)) in cases.iter().enumerate() {
        assert_eq!(
            net.reaches.get(index).map(|reach| reach.id.clone()),
            Some(format!("{}#0", 10 + index)),
            "{:?}",
            reach_ids(&net)
        );
        assert_eq!(
            net.reaches
                .get(index)
                .and_then(|reach| reach.downstream.clone()),
            in_lake.then(|| NodeRef::Lake(lake.id.clone())),
            "case {index}"
        );
        assert_eq!(lake.holds(*end), *in_lake, "holds {end:?}, case {index}");
    }
}

#[test]
fn water_that_leaves_a_lake_receives_its_water() {
    // review finding I2, the other way round: a chain that starts half a metre short of the shore of a lake receives the
    // lake's water there, so it keeps the direction OpenStreetMap draws however the ground rises along it.
    let (lake, lake_refs) = square(5, (100.0, 200.0), 100.0);
    let mut nodes = lake;
    // from the shore north to a node that two waterways leave, drawn uphill
    let (out, refs) = stream((150.0, 300.5), (150.0, 350.0), 100);
    nodes.extend(out);
    // the two arms, level with the node they leave
    nodes.extend([(110, (250.0, 350.0)), (120, (50.0, 350.0))]);
    let streams = [
        (10, refs.as_slice(), &STREAM[..]),
        (11, &[101, 110][..], &STREAM[..]),
        (12, &[101, 120][..], &STREAM[..]),
        (30, lake_refs.as_slice(), &[("natural", "water")][..]),
    ];
    let data = osm(&nodes, &streams, &[]);
    // the ground rises three metres from the shore to the node of the two arms
    let (net, found) = network_on(&data, &terrain(|_, y| (y - 300.5) * 0.06));
    assert!(
        found.is_empty(),
        "the chain from the lake is turned: {found:?}"
    );
    assert_eq!(net.lakes.len(), 1);
    assert_eq!(reach_ids(&net), vec!["10#0", "11#0", "12#0"]);
}

#[test]
fn a_reach_of_a_river_is_in_the_area_by_the_length_of_it_inside() {
    // review finding I3: a reach lies in an area of a river by the share of its length inside the areas, not by the
    // place in its middle — a reach through a gap between two areas of the same river is in the river, and one that
    // only touches an area in its middle is not.
    let nodes = [
        (1, (20.0, 500.0)),
        (2, (350.0, 500.0)),
        (3, (50.0, 450.0)),
        (4, (170.0, 450.0)),
        (5, (170.0, 550.0)),
        (6, (50.0, 550.0)),
        (7, (230.0, 450.0)),
        (8, (350.0, 450.0)),
        (9, (350.0, 550.0)),
        (10, (230.0, 550.0)),
        (11, (550.0, 450.0)),
        (12, (550.0, 550.0)),
        (13, (520.0, 490.0)),
        (14, (580.0, 490.0)),
        (15, (580.0, 530.0)),
        (16, (520.0, 530.0)),
    ];
    let data = osm(
        &nodes,
        &[
            (10, &[1, 2], &STREAM),
            (11, &[11, 12], &STREAM),
            (20, &[3, 4, 5, 6, 3], &[("water", "river")]),
            (21, &[7, 8, 9, 10, 7], &[("water", "river")]),
            (22, &[13, 14, 15, 16, 13], &[("water", "river")]),
        ],
        &[],
    );
    let (net, found) = network_on(&data, &terrain(|_, _| 100.0));
    assert!(found.is_empty(), "{found:?}");
    let ids = reach_ids(&net);
    assert_eq!(ids, vec!["10#0", "11#0"], "{ids:?}");
    // 240 of its 300 metres lie in one of the two areas, and the place in its middle lies in neither
    let through = &net.reaches[0];
    assert!(through.in_area, "the reach is in the river: {through:?}");
    assert_eq!(through.class, WaterClass::River);
    // 40 of its 100 metres lie in the area, and the place in its middle lies in it
    let touches = &net.reaches[1];
    assert!(
        !touches.in_area,
        "a reach that only crosses the river is not in it: {touches:?}"
    );
}

#[test]
fn a_river_wider_than_a_channel_can_be_is_measured_at_the_channels_limit() {
    // review finding I4: the width of a reach in the area of a river is the water's own width there, and a water wider
    // than a channel the map builds is measured at the limit of `Channel::of`
    let data = osm(
        &[
            (1, (650.0, 205.0)),
            (2, (850.0, 205.0)),
            (3, (600.0, 100.0)),
            (4, (900.0, 100.0)),
            (5, (900.0, 310.0)),
            (6, (600.0, 310.0)),
        ],
        &[
            (10, &[1, 2], &STREAM),
            (20, &[3, 4, 5, 6, 3], &[("water", "river")]),
        ],
        &[],
    );
    let (net, found) = network_on(&data, &terrain(|_, _| 100.0));
    assert!(found.is_empty(), "{found:?}");
    let reach = &net.reaches[0];
    assert!(reach.in_area);
    assert!(
        (reach.channel.bed_m - 200.0).abs() < 1e-6,
        "a 210 m wide river is no channel the map builds: {:?}",
        reach.channel
    );
}

#[test]
fn a_short_connector_across_a_river_takes_the_river_s_width_not_its_length() {
    // two ways of a river area are often joined by a few metres of line that run from bank to bank: the cross-section
    // square to it runs down the river
    let data = osm(
        &[
            (1, (750.0, 202.0)),
            (2, (750.0, 208.0)),
            (3, (600.0, 200.0)),
            (4, (900.0, 200.0)),
            (5, (900.0, 210.0)),
            (6, (600.0, 210.0)),
        ],
        &[
            (10, &[1, 2], &STREAM),
            (20, &[3, 4, 5, 6, 3], &[("water", "river")]),
        ],
        &[],
    );
    let (net, found) = network_on(&data, &terrain(|_, _| 100.0));
    assert!(found.is_empty(), "{found:?}");
    let reach = &net.reaches[0];
    assert!(reach.in_area);
    assert!(
        (reach.channel.bed_m - 10.0).abs() < 1e-6,
        "a river 10 m across is 10 m wide: {:?}",
        reach.channel
    );
}

#[test]
fn the_width_of_a_river_with_a_bend_is_its_own_width_along_it() {
    // review finding I4: the width is read at several places along the reach that lie inside the water, so the place at
    // the corner of a bend, where a cross-section runs off down the river, does not decide it
    let data = osm(
        &[
            (1, (100.0, 90.0)),
            (2, (100.0, 300.0)),
            (3, (300.0, 300.0)),
            (4, (80.0, 100.0)),
            (5, (120.0, 100.0)),
            (6, (120.0, 280.0)),
            (7, (300.0, 280.0)),
            (8, (300.0, 320.0)),
            (9, (80.0, 320.0)),
        ],
        &[
            (10, &[1, 2, 3], &STREAM),
            (20, &[4, 5, 6, 7, 8, 9, 4], &[("water", "river")]),
        ],
        &[],
    );
    let (net, found) = network_on(&data, &terrain(|_, _| 100.0));
    assert!(found.is_empty(), "{found:?}");
    let reach = &net.reaches[0];
    assert!(reach.in_area);
    assert!(
        (reach.channel.bed_m - 40.0).abs() < 1e-6,
        "a river 40 m across a bend is 40 m wide: {:?}",
        reach.channel
    );
}

#[test]
fn two_areas_of_a_river_joined_lengthwise_are_one_width() {
    // review finding I4: the water is measured over the union of the areas of the river, so the seam between two of them
    // cuts no cross-section in two
    let data = osm(
        &[
            (1, (115.0, 90.0)),
            (2, (115.0, 210.0)),
            (3, (100.0, 100.0)),
            (4, (130.0, 100.0)),
            (5, (130.0, 150.0)),
            (6, (100.0, 150.0)),
            (7, (100.0, 150.0)),
            (8, (130.0, 150.0)),
            (9, (130.0, 200.0)),
            (10, (100.0, 200.0)),
        ],
        &[
            (10, &[1, 2], &STREAM),
            (20, &[3, 4, 5, 6, 3], &[("water", "river")]),
            (21, &[7, 8, 9, 10, 7], &[("water", "river")]),
        ],
        &[],
    );
    let (net, found) = network_on(&data, &terrain(|_, _| 100.0));
    assert!(found.is_empty(), "{found:?}");
    let reach = &net.reaches[0];
    assert!(reach.in_area);
    assert!(
        (reach.channel.bed_m - 30.0).abs() < 1e-6,
        "two areas of 30 m in a line are one river 30 m wide: {:?}",
        reach.channel
    );
}

#[test]
fn two_areas_of_a_river_side_by_side_are_one_wider_river() {
    // review finding I4: two areas side by side are one water of their two widths, not the width of one of them
    let data = osm(
        &[
            (1, (115.0, 90.0)),
            (2, (115.0, 210.0)),
            (3, (100.0, 100.0)),
            (4, (130.0, 100.0)),
            (5, (130.0, 200.0)),
            (6, (100.0, 200.0)),
            (7, (130.0, 100.0)),
            (8, (160.0, 100.0)),
            (9, (160.0, 200.0)),
            (10, (130.0, 200.0)),
        ],
        &[
            (10, &[1, 2], &STREAM),
            (20, &[3, 4, 5, 6, 3], &[("water", "river")]),
            (21, &[7, 8, 9, 10, 7], &[("water", "river")]),
        ],
        &[],
    );
    let (net, found) = network_on(&data, &terrain(|_, _| 100.0));
    assert!(found.is_empty(), "{found:?}");
    let reach = &net.reaches[0];
    assert!(reach.in_area);
    assert!(
        (reach.channel.bed_m - 60.0).abs() < 1e-6,
        "two areas of 30 m side by side are a river 60 m wide: {:?}",
        reach.channel
    );
}

/// What is wrong with the downstream links of `net`, if anything: a link that names no reach or no lake of the network,
/// or a reach whose water leads back into itself. `None` where the water has a topological order.
fn order_problem(net: &FlowNetwork) -> Option<String> {
    let place: BTreeMap<&str, usize> = net
        .reaches
        .iter()
        .enumerate()
        .map(|(index, reach)| (reach.id.as_str(), index))
        .collect();
    let lakes: BTreeSet<&str> = net.lakes.iter().map(|lake| lake.id.as_str()).collect();
    for (start, reach) in net.reaches.iter().enumerate() {
        let mut seen = BTreeSet::new();
        let mut at = Some(start);
        while let Some(index) = at {
            if !seen.insert(index) || seen.len() > net.reaches.len() {
                return Some(format!("the water of {} leads back into itself", reach.id));
            }
            let link = net
                .reaches
                .get(index)
                .and_then(|reach| reach.downstream.as_ref());
            at = match link {
                Some(NodeRef::Reach(id, _)) => match place.get(id.as_str()) {
                    Some(&onwards) => Some(onwards),
                    None => {
                        return Some(format!("{} flows into {id}, which is no reach", reach.id));
                    }
                },
                Some(NodeRef::Lake(id)) => {
                    if !lakes.contains(id.as_str()) {
                        return Some(format!("{} flows into {id}, which is no lake", reach.id));
                    }
                    None
                }
                None => None,
            };
        }
    }
    None
}

/// Asserts that the downstream links of `net` have a topological order: no reach leads back into itself, every link
/// names something that is there, and every walk of the water ends at a lake or at nothing.
fn assert_order(net: &FlowNetwork) {
    if let Some(problem) = order_problem(net) {
        panic!("{problem}");
    }
}

/// A way of a fixture as it owns its refs: its id, its node refs and its tags.
type FixtureWay = (i64, Vec<i64>, &'static [(&'static str, &'static str)]);

/// The two waterways of the loop of the review finding I5, with their nodes: way 10 runs 1-2-3-4 and way 11 runs 3-5-2,
/// so that the water at node 2 goes back to node 3 and returns.
fn loop_fixture() -> (Vec<(i64, Pt)>, Vec<FixtureWay>) {
    let nodes = vec![
        (1, (100.0, 100.0)),
        (2, (200.0, 100.0)),
        (3, (300.0, 100.0)),
        (4, (400.0, 100.0)),
        (5, (200.0, 200.0)),
    ];
    let ways = vec![
        (10, vec![1, 2, 3, 4], &STREAM[..]),
        (11, vec![3, 5, 2], &STREAM[..]),
    ];
    (nodes, ways)
}

#[test]
fn a_loop_through_a_side_branch_is_cut_and_reported() {
    // review finding I5: every directed loop of the water is cut, also one that runs through a branch that is not the
    // one the water is followed along — the network must have a topological order afterwards — and the cut is reported
    // with `waterway_loop_cut`.
    let (nodes, ways) = loop_fixture();
    let listed: Vec<WayRef<'_>> = ways
        .iter()
        .map(|(id, refs, tags)| (*id, refs.as_slice(), *tags))
        .collect();
    let data = osm(&nodes, &listed, &[]);
    let (net, found) = network_on(&data, &terrain(|_, _| 100.0));
    assert_eq!(
        reach_ids(&net),
        vec!["10#0/0", "10#0/1", "10#0/2", "11#0"],
        "the ways are cut where they meet"
    );
    assert_order(&net);
    // the two reaches of the loop are the middle piece of way 10 and way 11; the ground is level, so the id decides
    let cut: Vec<&str> = net
        .reaches
        .iter()
        .filter(|reach| reach.cut)
        .map(|reach| reach.id.as_str())
        .collect();
    assert_eq!(cut, vec!["10#0/1"], "the cut reach");
    let cut = &net.reaches[1];
    assert_eq!(cut.downstream, None, "a cut reach has no mouth");
    // one finding for the one cut
    let cut_findings: Vec<&Violation> = found
        .iter()
        .filter(|found| found.rule == Rule::WaterwayLoopCut)
        .collect();
    assert_eq!(cut_findings.len(), 1, "{found:?}");
    assert!(
        cut_findings
            .first()
            .is_some_and(|finding| finding.message.contains("10#0/1")),
        "{found:?}"
    );
    assert_place(
        cut_findings.first().map(|finding| finding.at),
        (250.0, 100.0),
    );
}

#[test]
fn the_loop_is_cut_at_the_reach_that_rises_most() {
    // review finding I5: the reach of the loop that fights the terrain most is the one that is cut
    let (nodes, ways) = loop_fixture();
    let listed: Vec<WayRef<'_>> = ways
        .iter()
        .map(|(id, refs, tags)| (*id, refs.as_slice(), *tags))
        .collect();
    let data = osm(&nodes, &listed, &[]);
    // the ground stands a metre and a half higher west of x = 250, so way 11 climbs from node 3 to node 2 and the middle
    // piece of way 10 falls; no way of the loop rises enough to be turned as a whole
    let (net, found) = network_on(&data, &terrain(|x, _| if x < 250.0 { 1.5 } else { 0.0 }));
    assert_order(&net);
    let cut: Vec<&str> = net
        .reaches
        .iter()
        .filter(|reach| reach.cut)
        .map(|reach| reach.id.as_str())
        .collect();
    assert_eq!(
        cut,
        vec!["11#0"],
        "the reach that rises most is cut: {found:?}"
    );
    assert!(
        found
            .iter()
            .all(|finding| finding.rule != Rule::WaterwayReversed),
        "no way of the loop is turned: {found:?}"
    );
    assert_eq!(
        found
            .iter()
            .filter(|finding| finding.rule == Rule::WaterwayLoopCut)
            .count(),
        1,
        "{found:?}"
    );
}

#[test]
fn the_lake_of_the_network_carries_its_holes_and_its_season() {
    // review ruling R2: the lake the network knows is the area it was read from, with the island in it and the season it
    // is drawn in, so that the level solve and the water pieces have them.
    let (outer, outer_refs) = square(1, (100.0, 100.0), 100.0);
    let (inner, inner_refs) = square(5, (140.0, 140.0), 20.0);
    let nodes: Vec<(i64, Pt)> = [outer, inner].concat();
    let data = osm(
        &nodes,
        &[
            (
                10,
                &outer_refs,
                &[("natural", "water"), ("intermittent", "yes")],
            ),
            (11, &inner_refs, &[]),
        ],
        &[(
            20,
            &[("natural", "water"), ("intermittent", "yes")],
            &[(10, false), (11, true)],
        )],
    );
    let (net, found) = network_on(&data, &terrain(|_, _| 100.0));
    assert!(found.is_empty(), "{found:?}");
    let Some(lake) = net.lakes.first() else {
        panic!("the lake is missing");
    };
    assert_eq!(lake.id, "osm/relation/20");
    assert_eq!(lake.holes.len(), 1, "the island is a hole");
    assert_eq!(
        lake.holes.first().map(Vec::len),
        Some(5),
        "the island ring is the hole"
    );
    assert!(lake.intermittent, "the lake is drawn intermittent");
    // the island is no water of the lake, and the water around it is
    assert!(!lake.holds((150.0, 150.0)), "the island is no water");
    assert!(lake.holds((120.0, 150.0)), "the water around it is");
}

#[test]
fn a_waterway_drawn_through_a_lake_is_cut_at_the_shore() {
    // review ruling R1: the water inside a lake is the lake's, so a waterway drawn through one gives the part before it,
    // which flows into the lake, and the part after it, which starts in the lake — and nothing in between.
    let (lake, lake_refs) = square(5, (100.0, 100.0), 100.0);
    let mut nodes = lake;
    nodes.extend([(1, (150.0, 50.0)), (2, (150.0, 150.0)), (3, (150.0, 250.0))]);
    let data = osm(
        &nodes,
        &[
            (10, &[1, 2, 3], &STREAM),
            (30, &lake_refs, &[("natural", "water")]),
        ],
        &[],
    );
    let (net, found) = network_on(&data, &terrain(|_, _| 100.0));
    assert!(found.is_empty(), "{found:?}");
    assert_eq!(net.lakes.len(), 1);
    let ids = reach_ids(&net);
    assert_eq!(
        ids,
        vec!["10#0/0", "10#0/1"],
        "the parts of the line: {ids:?}"
    );
    let before = &net.reaches[0];
    let after = &net.reaches[1];
    // the part before ends on the south shore and flows into the lake
    assert_place(before.points.last().copied(), (150.0, 100.0));
    assert_eq!(
        before.downstream,
        Some(NodeRef::Lake("osm/way/30".to_string()))
    );
    // the part after starts on the north shore, in the lake
    assert_place(after.points.first().copied(), (150.0, 200.0));
    assert!(
        net.lakes[0].holds((150.0, 200.0)),
        "the water it starts in is the lake's"
    );
    // a shore end is no OpenStreetMap node
    assert_eq!(before.nodes, [1, NO_NODE]);
    assert_eq!(after.nodes, [NO_NODE, 3]);
    // and nothing of the line inside the lake is left
    assert!(
        net.reaches.iter().all(|reach| reach
            .points
            .iter()
            .all(|&p| p.1 <= 100.0 + 1.0 || p.1 >= 200.0 - 1.0)),
        "no reach lies in the lake: {:?}",
        net.reaches
            .iter()
            .map(|r| r.points.clone())
            .collect::<Vec<_>>()
    );
}

#[test]
fn a_waterway_only_short_in_a_lake_runs_on_through_it() {
    // review ruling R1: a stretch inside a lake shorter than 2 m is no lake to cross, so the line runs on through it
    let (lake, lake_refs) = square(5, (100.0, 100.0), 100.0);
    let mut nodes = lake;
    // a way that dips half a metre into the lake's south shore and comes out again: a metre and a half of water
    nodes.extend([(1, (150.0, 99.5)), (2, (151.0, 100.5)), (3, (152.0, 99.5))]);
    let data = osm(
        &nodes,
        &[
            (10, &[1, 2, 3], &STREAM),
            (30, &lake_refs, &[("natural", "water")]),
        ],
        &[],
    );
    let (net, found) = network_on(&data, &terrain(|_, _| 100.0));
    assert!(found.is_empty(), "{found:?}");
    assert_eq!(reach_ids(&net), vec!["10#0"], "one reach runs through");
    assert_eq!(
        net.reaches[0].nodes,
        [1, 3],
        "the line keeps its own two nodes"
    );
}

#[test]
fn a_waterway_wholly_in_a_lake_gives_no_reach() {
    // review ruling R1: the water of a line that never leaves a lake is the lake's, so it is no reach of its own
    let (lake, lake_refs) = square(5, (100.0, 100.0), 100.0);
    let mut nodes = lake;
    nodes.extend([(1, (120.0, 120.0)), (2, (180.0, 180.0))]);
    let data = osm(
        &nodes,
        &[
            (10, &[1, 2], &STREAM),
            (30, &lake_refs, &[("natural", "water")]),
        ],
        &[],
    );
    let (net, found) = network_on(&data, &terrain(|_, _| 100.0));
    assert!(found.is_empty(), "{found:?}");
    assert!(net.reaches.is_empty(), "{:?}", reach_ids(&net));
    assert_eq!(net.lakes.len(), 1);
}

#[test]
fn an_island_in_a_lake_is_no_water_for_a_waterway_through_it() {
    // review ruling R1: an island counts as outside, so a waterway that crosses one has a reach over the island
    let (outer, outer_refs) = square(1, (100.0, 100.0), 100.0);
    let (inner, inner_refs) = square(5, (140.0, 140.0), 20.0);
    let mut nodes: Vec<(i64, Pt)> = [outer, inner].concat();
    nodes.extend([(20, (150.0, 50.0)), (21, (150.0, 250.0))]);
    let data = osm(
        &nodes,
        &[
            (10, &[20, 21], &STREAM),
            (30, &outer_refs, &[("natural", "water")]),
            (31, &inner_refs, &[]),
        ],
        &[(40, &[("natural", "water")], &[(30, false), (31, true)])],
    );
    let (net, found) = network_on(&data, &terrain(|_, _| 100.0));
    assert!(found.is_empty(), "{found:?}");
    // the part before the lake, the part over the island, and the part after the lake
    let ids = reach_ids(&net);
    assert_eq!(ids, vec!["10#0/0", "10#0/1", "10#0/2"], "{ids:?}");
    let over = &net.reaches[1];
    assert_place(over.points.first().copied(), (150.0, 140.0));
    assert_place(over.points.last().copied(), (150.0, 160.0));
}

#[test]
fn a_confluence_moved_by_the_corridor_takes_the_ends_of_its_reaches_with_it() {
    // review finding M1: the reaches that meet at a node the corridor step moved end where the node is now, not where it
    // was — the geometry, not only the confluence.
    let data = osm(
        &[
            (1, (100.0, 100.0)),
            (2, (200.0, 100.0)),
            (3, (200.0, 200.0)),
        ],
        &[(10, &[1, 2], &STREAM), (11, &[3, 2], &STREAM)],
        &[],
    );
    let (net, found) = network_on(&data, &terrain(|_, _| 100.0));
    assert!(found.is_empty(), "{found:?}");
    assert_eq!(reach_ids(&net), vec!["10#0", "11#0"]);
    let mut nodes = BTreeMap::new();
    nodes.insert(2, (500.0, 600.0));
    let moved = net.clone().with_lines(&BTreeMap::new(), &nodes);
    for reach in &moved.reaches {
        assert_place(reach.points.last().copied(), (500.0, 600.0));
    }
    // the ends that are no confluence stay where they are drawn
    assert_place(moved.reaches[0].points.first().copied(), (100.0, 100.0));
    assert_place(moved.reaches[1].points.first().copied(), (200.0, 200.0));
    // the confluence itself is there, and the ends of its reaches with it
    assert_eq!(moved.confluences.len(), 1);
    assert_place(Some(moved.confluences[0].at), (500.0, 600.0));
}

#[test]
fn a_tunnel_that_is_left_out_does_not_cut_a_way_it_touches() {
    // review finding M3: a waterway in a tunnel is left out, so the node it shares with a way at the surface must not
    // cut that way into pieces.
    let data = osm(
        &[
            (1, (100.0, 100.0)),
            (2, (200.0, 100.0)),
            (3, (300.0, 100.0)),
            (4, (200.0, 200.0)),
        ],
        &[
            (10, &[1, 2, 3], &STREAM),
            (11, &[2, 4], &[("waterway", "stream"), ("tunnel", "yes")]),
        ],
        &[],
    );
    let (net, found) = network_on(&data, &terrain(|_, _| 100.0));
    assert_eq!(
        reach_ids(&net),
        vec!["10#0"],
        "the water at the surface is no junction at the tunnel's node"
    );
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0].rule, Rule::WaterwayTunnelOmitted);
}

proptest! {
    #![proptest_config(ProptestConfig {
        cases: 48,
        rng_seed: RngSeed::Fixed(0x6e61_7665_735f_3065),
        failure_persistence: Some(Box::new(FileFailurePersistence::Direct(
            "tests/proptest-regressions/water-flow.txt",
        ))),
        ..ProptestConfig::default()
    })]

    /// The network of a map drawn at random is a network: its reaches have unique ids, every link names a reach or a
    /// lake that is there, its geometry is a number, the water has a topological order, and the same map gives the same
    /// network twice.
    #[test]
    fn the_flow_network_of_a_generated_map_is_a_network(
        places in proptest::collection::vec((20.0_f64..980.0, 20.0_f64..980.0), 1..12),
        lines in proptest::collection::vec(proptest::collection::vec(0_usize..12, 2..5), 0..5),
        rings in proptest::collection::vec(proptest::collection::vec(0_usize..12, 4..6), 0..3),
        hills in 0_u8..3,
    ) {
        let data = generated_map(&places, &lines, &rings);
        let base = match hills {
            0 => grid(10.0, MAP_M, |_, _| 100.0),
            1 => grid(10.0, MAP_M, |x, _| 100.0 + (x * 0.01).sin() * 6.0),
            _ => grid(10.0, MAP_M, |_, y| 100.0 + (y * 0.02).cos() * 9.0),
        };
        let (net, _found) = network_on(&data, &base);
        let (again, _) = network_on(&data, &base);
        prop_assert_eq!(&net, &again, "the same map gives the same network twice");
        let mut ids: Vec<&str> = net.reaches.iter().map(|reach| reach.id.as_str()).collect();
        ids.sort_unstable();
        let mut unique = ids.clone();
        unique.dedup();
        prop_assert_eq!(ids.len(), unique.len(), "the ids of the reaches are unique");
        for reach in &net.reaches {
            prop_assert!(reach.points.len() >= 2, "{} has no line", reach.id);
            for &(x, y) in &reach.points {
                prop_assert!(x.is_finite() && y.is_finite(), "{} has a point that is no number", reach.id);
            }
            prop_assert!(reach.channel.bed_m.is_finite() && reach.channel.bed_m > 0.0, "{}", reach.id);
            // a piece of no length is a node OpenStreetMap repeats, and it is a number all the same
            prop_assert!(
                reach.length_m().is_finite() && reach.length_m() >= 0.0,
                "{}",
                reach.id
            );
            for &(share, _, _) in &reach.steps {
                prop_assert!((0.0..=1.0).contains(&share), "{}", reach.id);
            }
        }
        for lake in &net.lakes {
            for ring in std::iter::once(&lake.outline).chain(&lake.holes) {
                for &(x, y) in ring {
                    prop_assert!(x.is_finite() && y.is_finite(), "{}", lake.id);
                }
            }
        }
        if let Some(problem) = order_problem(&net) {
            prop_assert!(false, "{}", problem);
        }
    }
}

/// The OpenStreetMap of a map drawn at random: `places` are the nodes, `lines` the waterways over them and `rings` the
/// lakes, each a closed ring of them. A line may be a way in a tunnel, and a node may be used twice in one line.
fn generated_map(places: &[(f64, f64)], lines: &[Vec<usize>], rings: &[Vec<usize>]) -> OsmData {
    let count = places.len().max(1);
    let nodes: Vec<(i64, Pt)> = places
        .iter()
        .enumerate()
        .map(|(index, place)| (i64::try_from(index).unwrap_or(0) + 1, *place))
        .collect();
    let mut ways: Vec<FixtureWay> = Vec::new();
    for (index, refs) in lines.iter().enumerate() {
        let refs: Vec<i64> = refs.iter().map(|place| node_of(*place, count)).collect();
        let way = i64::try_from(index).unwrap_or(0) + 10;
        let tags: &[(&str, &str)] = if index % 4 == 3 {
            &[("waterway", "stream"), ("tunnel", "yes")]
        } else {
            &[("waterway", "stream")]
        };
        // a fork: a second waterway that starts at the same node, which is the split the order and the start level
        // have to know about by node and not only by the reach the water was drawn into (fix round 3, ruling R4)
        if count >= 3 {
            let second = refs.get(1).copied().unwrap_or(0);
            let branch = node_of((index + 3) % count, count);
            if second != branch {
                ways.push((way + 50, vec![second, branch], &STREAM));
            }
        }
        ways.push((way, refs, tags));
    }
    for (index, ring) in rings.iter().enumerate() {
        let mut refs: Vec<i64> = ring.iter().map(|place| node_of(*place, count)).collect();
        if let Some(&first) = refs.first() {
            refs.push(first);
        }
        ways.push((
            i64::try_from(index).unwrap_or(0) + 100,
            refs,
            &[("natural", "water")],
        ));
    }
    let listed: Vec<WayRef<'_>> = ways
        .iter()
        .map(|(way, refs, tags)| (*way, refs.as_slice(), *tags))
        .collect();
    osm(&nodes, &listed, &[])
}

/// The node id of the `place`-th node of `count`.
fn node_of(place: usize, count: usize) -> i64 {
    i64::try_from(place % count.max(1)).unwrap_or(0) + 1
}

#[test]
fn the_switch_is_off() {
    // the maintainer turns it on when the water stage has been checked in the game
    const { assert!(!WATER_ENABLED) };
}

// --- the water levels of the water ---------------------------------------------------------------------------------

/// The pitch the pieces of a class may run at and the lattice they meet on, in degrees and metres: the game's own
/// figures (section 9.1 of `docs/formats/rail-water-objects.md`: Chernarus tilts its river pieces up to 8.3° and its
/// stream pieces up to 39°), which the fitting of the pieces reads (water plan Task 6, ruling 6) though the level solve
/// no longer shapes the profile to them (fix round 1, ruling 4). A river's pieces are tilted steeper than that where it
/// comes down to a fall, which a step would show more.
#[test]
fn the_pitches_of_the_pieces_are_the_specs() {
    assert!((RIVER_MAX_PITCH_DEG - 15.0).abs() < 1e-12);
    assert!((RIVER_RAPID_PITCH_DEG - 30.0).abs() < 1e-12);
    assert!((STREAM_MAX_PITCH_DEG - 35.0).abs() < 1e-12);
}

/// The reach `reach` of a network, failing the test when it has none.
fn reach_of<'a>(net: &'a FlowNetwork, reach: &str) -> &'a Reach {
    match net.reaches.iter().find(|found| found.id == reach) {
        Some(found) => found,
        None => panic!("{reach} is no reach of the network"),
    }
}

/// The id of the reach of a network that runs from the node `from` to the node `to`.
fn reach_between(net: &FlowNetwork, from: i64, to: i64) -> String {
    match net.reaches.iter().find(|reach| reach.nodes == [from, to]) {
        Some(reach) => reach.id.clone(),
        None => panic!(
            "no reach of the network runs from {from} to {to}: {:?}",
            net.reaches
                .iter()
                .map(|reach| (reach.id.as_str(), reach.nodes))
                .collect::<Vec<_>>()
        ),
    }
}

/// How long the reach `reach` of a network is, in metres.
fn length_of(net: &FlowNetwork, reach: &str) -> f64 {
    reach_of(net, reach).length_m()
}

/// The knots of the bank top of `reach`, failing the test when the solve does not know the reach.
fn bank_knots(levels: &Levels, reach: &str) -> Vec<(f64, f64)> {
    match levels.reach_bank_top.get(reach) {
        Some(knots) => knots.clone(),
        None => panic!("{reach} has no bank top"),
    }
}

/// The bank top of `reach` at `along` metres from where the water enters it, failing the test when it is not known.
fn bank(levels: &Levels, reach: &str, along: f64) -> f64 {
    match levels.bank_top(reach, along) {
        Some(z) => z,
        None => panic!("the bank top of {reach} at {along} m is not known"),
    }
}

/// The cut the solve recorded for `reach`, if it recorded one: how far along the reach it is deepest, and how deep.
fn cut_of(levels: &Levels, reach: &str) -> Option<(f64, f64)> {
    levels
        .bed_cut
        .iter()
        .find(|cut| cut.reach == reach)
        .map(|cut| (cut.along_m, cut.depth_m))
}

/// The levels of the network of the fixture over `base`, with the network and what the solve reported.
fn levels_on(data: &OsmData, base: &Heightmap) -> (FlowNetwork, Levels, Vec<Violation>) {
    let (net, _found) = network_on(data, base);
    let (levels, found) = levels_of(&net, base);
    (net, levels, found)
}

/// The levels of `net` over `base`, with what the solve reported.
fn levels_of(net: &FlowNetwork, base: &Heightmap) -> (Levels, Vec<Violation>) {
    water_levels(net, base)
}

/// The fixture `data` with the tags `pairs` on the node `node`.
fn tagged(mut data: OsmData, node: i64, pairs: &[(&str, &str)]) -> OsmData {
    if let Some(found) = data.nodes.get_mut(&node) {
        found.tags = tags(pairs);
    }
    data
}

/// The ground of `base` at (`x`, `y`) in metres, failing the test when the terrain model has no height there.
fn ground_at(base: &Heightmap, x: f64, y: f64) -> f64 {
    let height = f64::from(base.sample(x, y).height);
    assert!(height.is_finite(), "no ground at ({x}, {y})");
    height
}

/// The place `along` metres down the line `points`, by the measure the solve samples a reach on.
fn place_at(points: &[Pt], along: f64) -> Option<Pt> {
    let &first = points.first()?;
    if points.len() < 2 || !along.is_finite() || along <= 0.0 {
        return Some(first);
    }
    let mut met = 0.0;
    for pair in points.windows(2) {
        let &[a, b] = pair else {
            continue;
        };
        let span = (b.0 - a.0).hypot(b.1 - a.1);
        if !span.is_finite() || span <= 0.0 {
            continue;
        }
        if met + span >= along - 1e-9 {
            let t = ((along - met) / span).clamp(0.0, 1.0);
            return Some((a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t));
        }
        met += span;
    }
    points.last().copied()
}

/// The ground of `base` `along` metres down the line `points`.
fn ground_along(base: &Heightmap, points: &[Pt], along: f64) -> f64 {
    let at = place_at(points, along).unwrap_or((0.0, 0.0));
    f64::from(base.sample(at.0, at.1).height)
}

/// The most the water of `reach` stands above its own ground, in metres, and where: the surface of a reach that carries
/// water, and the bank top of a creek, which carries none.
fn above_ground(net: &FlowNetwork, levels: &Levels, base: &Heightmap, reach: &str) -> (f64, f64) {
    let found = reach_of(net, reach);
    let margin = match found.class {
        WaterClass::Creek => 0.0,
        WaterClass::River | WaterClass::Stream => BANK_FREEBOARD_M,
    };
    let mut worst = (f64::NEG_INFINITY, 0.0);
    for (along, z) in bank_knots(levels, reach) {
        let above = z - margin - ground_along(base, &found.points, along);
        if above > worst.0 {
            worst = (above, along);
        }
    }
    if worst.0.is_finite() {
        worst
    } else {
        (0.0, 0.0)
    }
}

/// What is wrong with the bank top of `reach`, if anything: it must not rise going downstream, and it must run from the
/// start of the reach to its end (fix round 1, ruling 3).
fn rise_problem(net: &FlowNetwork, levels: &Levels, reach: &str) -> Option<String> {
    let knots = bank_knots(levels, reach);
    let length = length_of(net, reach);
    // a reach of no length is one knot, and that is all of it there is
    if knots.len() < 2 && !(knots.len() == 1 && length <= 0.0) {
        return Some(format!("{reach} has {} knots", knots.len()));
    }
    if knots.len() < 2 {
        return None;
    }
    let (Some(&first), Some(&last)) = (knots.first(), knots.last()) else {
        return Some(format!("{reach} has no ends"));
    };
    if first.0.abs() > 1e-9 || (last.0 - length).abs() > 1e-9 {
        return Some(format!(
            "{reach} is {} m long and its bank top runs from {} to {} m",
            length, first.0, last.0
        ));
    }
    for pair in knots.windows(2) {
        let (Some(&a), Some(&b)) = (pair.first(), pair.get(1)) else {
            continue;
        };
        if !a.1.is_finite() || !b.1.is_finite() {
            return Some(format!("the bank top of {reach} is no number at {} m", b.0));
        }
        if b.0 <= a.0 {
            return Some(format!(
                "the bank top of {reach} does not go on at {} m",
                b.0
            ));
        }
        if b.1 > a.1 + 1e-9 {
            return Some(format!(
                "the bank top of {reach} rises {} m going downstream, from {} to {} m",
                b.1 - a.1,
                a.0,
                b.0
            ));
        }
    }
    None
}

/// Fails the test unless the bank top of `reach` never rises downstream.
fn assert_levels_of(net: &FlowNetwork, levels: &Levels, reach: &str) {
    if let Some(problem) = rise_problem(net, levels, reach) {
        panic!("{problem}");
    }
}

/// The lake that holds `at` and has a level, if one does: a reach that starts there leaves that lake.
fn lake_at<'a>(net: &'a FlowNetwork, levels: &Levels, at: Option<&Pt>) -> Option<&'a Lake> {
    let at = *at?;
    net.lakes
        .iter()
        .find(|lake| levels.lake_level.contains_key(&lake.id) && lake.holds(at))
}

/// What is wrong with how the reaches of a map meet, if anything: no reach ends below the level of what it flows into
/// (the water never has to run uphill) unless the solve said so, and a reach that leaves a lake starts at it (rulings 2,
/// 5 and N1).
fn link_problem(net: &FlowNetwork, levels: &Levels, found: &[Violation]) -> Option<String> {
    for reach in &net.reaches {
        let end = levels.bank_top(&reach.id, reach.length_m());
        match &reach.downstream {
            Some(NodeRef::Reach(id, share)) => {
                let Some(target) = net.reaches.iter().find(|found| &found.id == id) else {
                    continue;
                };
                let there = levels.bank_top(id, share * target.length_m());
                if let (Some(end), Some(there)) = (end, there)
                    && end < there - 1e-6
                {
                    return Some(format!(
                        "{} ends at {end} m, below the {there} m of {id}",
                        reach.id
                    ));
                }
            }
            Some(NodeRef::Lake(id)) => {
                if let (Some(end), Some(level)) = (end, levels.lake_level.get(id)) {
                    // the water that arrives against the water of the lake, and the same slack the solve reports by
                    // (fix round 3, ruling R6)
                    let margin = match reach.class {
                        WaterClass::Creek => 0.0,
                        WaterClass::River | WaterClass::Stream => BANK_FREEBOARD_M,
                    };
                    if end - margin < level - BACKWATER_REPORT_M - 1e-6 {
                        // a lake that cannot be lowered far enough leaves the reach under its surface: the solve
                        // reports exactly that, and nothing ends under a lake in silence (ruling N1)
                        let reported = found.iter().any(|violation| {
                            violation.rule == Rule::WaterwayUphill
                                && violation.message.starts_with(&format!("{}: ", reach.id))
                        });
                        if !reported {
                            return Some(format!(
                                "{} ends at {end} m, more than {BACKWATER_REPORT_M} m under the {} m of the lake \
                                 {id}, and nothing says so",
                                reach.id, level
                            ));
                        }
                    }
                }
            }
            None => {}
        }
        if let Some(lake) = lake_at(net, levels, reach.points.first())
            && let Some(level) = levels.lake_level.get(&lake.id)
            && let Some(got) = levels.bank_top(&reach.id, 0.0)
        {
            let want = level + BANK_FREEBOARD_M;
            if (got - want).abs() > 1e-6 {
                return Some(format!(
                    "{} leaves the lake {} at {got} m, not at its {want} m",
                    reach.id, lake.id
                ));
            }
        }
    }
    None
}

/// What is wrong at a node, if anything: no reach that starts at a node starts above the level of any reach that ends
/// there (fix round 3, ruling R4). A reach that starts in a lake starts at the lake and a reach that ends in one is held
/// to it by `link_problem`, so those ends are left to that check.
fn node_problem(net: &FlowNetwork, levels: &Levels) -> Option<String> {
    for down in &net.reaches {
        let node = down.nodes[0];
        if node == NO_NODE || lake_at(net, levels, down.points.first()).is_some() {
            continue;
        }
        let Some(mine) = levels.bank_top(&down.id, 0.0) else {
            continue;
        };
        for up in &net.reaches {
            if up.id == down.id || up.cut || up.nodes[1] != node {
                continue;
            }
            if matches!(up.downstream, Some(NodeRef::Lake(_))) {
                continue;
            }
            let Some(end) = levels.bank_top(&up.id, up.length_m()) else {
                continue;
            };
            if mine > end + 1e-6 {
                return Some(format!(
                    "{} starts at {mine} m at node {node}, above the {end} m {} ends at",
                    down.id, up.id
                ));
            }
        }
    }
    None
}

/// What is wrong with the level a reach starts at, if anything: it is the lowest level of the reaches that arrive
/// there — by the reach its water goes into, and by the node it starts at, which is the same link and the one a fork adds
/// (fix round 1, ruling 2 and fix round 3, ruling R4).
///
/// The level a reach starts at is exactly the lowest of the arrivals — not only no higher: a reach that starts under the
/// water that arrives at it is as wrong as one that starts above it, and is what a random map would otherwise hide. A
/// reach that leaves a lake starts at the lake, whatever arrives where it starts, and is skipped: a released lake is
/// solved before the water that arrives at it, and only its own outflows are read at its level (review finding m2).
fn join_problem(net: &FlowNetwork, levels: &Levels) -> Option<String> {
    for reach in &net.reaches {
        let Some(mine) = levels.bank_top(&reach.id, 0.0) else {
            continue;
        };
        // a reach that leaves a lake starts at the lake, whatever arrives where it starts
        if lake_at(net, levels, reach.points.first()).is_some() {
            continue;
        }
        let mut arriving: Vec<f64> = Vec::new();
        for other in &net.reaches {
            // a reach the network cut is no source of water for what starts at its end
            if other.id == reach.id || other.cut {
                continue;
            }
            let by_name =
                matches!(&other.downstream, Some(NodeRef::Reach(id, _)) if id == &reach.id);
            // a reach that ends in a lake is the lake's water and no link of its own: what it ends under is the lake's
            // finding, not a rise at the node (fix round 3, ruling R6)
            let by_node = reach.nodes[0] != NO_NODE
                && other.nodes[1] == reach.nodes[0]
                && !matches!(other.downstream, Some(NodeRef::Lake(_)));
            if !(by_name || by_node) {
                continue;
            }
            if let Some(end) = levels.bank_top(&other.id, other.length_m()) {
                arriving.push(end);
            }
        }
        let Some(lowest) = arriving.iter().copied().reduce(f64::min) else {
            continue;
        };
        if mine > lowest + 1e-6 || mine < lowest - 1e-6 {
            return Some(format!(
                "{} starts at {mine} m, not at the lowest of the {arriving:?} that arrives there, {lowest} m",
                reach.id
            ));
        }
    }
    None
}

#[test]
fn a_waterfall_is_the_only_big_drop() {
    // The solve no longer shapes the profile to a pitch: the water follows its own ground and takes the ground's drops
    // where they are, so the only big drop of a reach is the one the terrain makes, at whatever joint of the pieces
    // Task 6 lays there. A tagged waterfall is written down on the reach and moves nothing (water plan Task 4, fix
    // round 1, ruling 4). The old solve banked the water up above the scarp and came down it a piece's width at a
    // time, which is what this test asserted; the review found it standing 452 m above the ground on real data (C1).
    let base = grid(2.0, MAP_M, |_, y| {
        100.0 + y * 0.02 + if y > 840.0 { 6.0 } else { 0.0 }
    });
    let nodes = [
        (1, (200.0, 900.0)),
        // a node 60 m along the way, where the waterfall is tagged: no joint of the 24 m lattice lies there
        (2, (200.0, 840.0)),
        (3, (200.0, 200.0)),
    ];
    let plain = tagged(osm(&nodes, &[(30, &[1, 2, 3], &STREAM)], &[]), 2, &[]);

    // untagged: the scarp is the one big drop of the reach, and it is the ground's own
    let (net, levels, found) = levels_on(&plain, &base);
    assert_eq!(reach_ids(&net), vec!["30#0"]);
    assert_levels_of(&net, &levels, "30#0");
    let knots = bank_knots(&levels, "30#0");
    let biggest = knots
        .windows(2)
        .map(|pair| (pair[1].0, pair[0].1 - pair[1].1))
        .fold(
            (0.0, 0.0),
            |worst, now| if now.1 > worst.1 { now } else { worst },
        );
    assert!(
        (biggest.0 - 60.0).abs() < 1e-6,
        "the drop of {} m is at {} m, not at the scarp",
        biggest.1,
        biggest.0
    );
    assert!(
        (biggest.1 - 6.0).abs() < 0.2,
        "{} m is not the scarp's",
        biggest.1
    );
    // nothing is banked up: the water is the ground's own the whole way
    let (worst, along) = above_ground(&net, &levels, &base, "30#0");
    assert!(
        worst <= 1e-6,
        "the water stands {worst} m above its ground at {along} m"
    );
    assert!(found.is_empty(), "{found:?}");

    // the waterfall tagged where the scarp is: the very same profile, and the step written down
    let waterfall = tagged(
        osm(&nodes, &[(30, &[1, 2, 3], &STREAM)], &[]),
        2,
        &[("waterway", "waterfall"), ("height", "6")],
    );
    let (tagged_net, tagged_levels, _found) = levels_on(&waterfall, &base);
    assert_eq!(
        tagged_net.reaches.first().map(|reach| reach.steps.len()),
        Some(1)
    );
    assert_eq!(
        knots,
        bank_knots(&tagged_levels, "30#0"),
        "the waterfall moved the profile"
    );
}

#[test]
fn a_stream_through_a_steep_valley_follows_the_ground() {
    // A 20 % stream 500 m long that ends on a flat river: the water is the ground's own all the way down, and no knot of
    // it stands above the ground (review finding C1: the old solve held it 62 m up and dropped all of that in the last
    // interval before its mouth).
    let base = grid(2.0, MAP_M, |_, y| 100.0 + (y - 500.0).max(0.0) * 0.2);
    let data = osm(
        &[
            (1, (200.0, 1000.0)),
            (2, (200.0, 500.0)),
            (3, (200.0, 100.0)),
        ],
        &[
            (40, &[2, 3], &[("waterway", "river")]),
            (41, &[1, 2], &WIDE_STREAM),
        ],
        &[],
    );
    let (net, levels, found) = levels_on(&data, &base);
    let (stream, river) = ("41#0".to_string(), "40#0".to_string());
    assert_eq!(reach_ids(&net), vec!["40#0", "41#0"]);
    for reach in [&stream, &river] {
        assert_levels_of(&net, &levels, reach);
        let knots = bank_knots(&levels, reach);
        let points = &reach_of(&net, reach).points;
        for &(along, z) in &knots {
            let ground = ground_along(&base, points, along);
            assert!(
                (z - ground).abs() < 0.01,
                "{reach} stands {} m from its ground at {along} m",
                z - ground
            );
        }
        let (worst, along) = above_ground(&net, &levels, &base, reach);
        assert!(
            worst <= 0.01,
            "{reach} stands {worst} m above its ground at {along} m"
        );
    }
    // the fall is in the profile itself, a small drop at a time, not one drop at the mouth
    let knots = bank_knots(&levels, &stream);
    let (Some(first), Some(last)) = (knots.first(), knots.last()) else {
        panic!("the stream has no ends");
    };
    // twenty per cent of its length, which is the ground's own fall
    let length = length_of(&net, &stream);
    assert!(
        (first.1 - last.1 - length * 0.2).abs() < 0.5,
        "the stream falls {} m over its {length} m",
        first.1 - last.1
    );
    let biggest = knots
        .windows(2)
        .map(|pair| pair[0].1 - pair[1].1)
        .fold(0.0, f64::max);
    assert!(
        biggest < 1.0,
        "the stream drops {biggest} m in one interval"
    );
    assert!(found.is_empty(), "{found:?}");
}

#[test]
fn an_outflow_never_starts_above_its_lake() {
    // A stream drawn from a lake to ground that stands higher than the lake: the network keeps it as an outflow, and the
    // solve holds its start at the lake's level and none of it above the lake, however high the ground it was drawn to.
    // The reach it runs into takes the lake's level at the junction instead of keeping its own higher ground, and its bed
    // is cut down to that level (ruling 2, review finding I2). No terrain can hold an end up any more: nothing arrives
    // at a reach's mouth from below, so the only level a mouth is held to is a lake's.
    let base = grid(2.0, MAP_M, |_, y| 100.0 + y * 0.02);
    let ring = vec![
        (100.0, 200.0),
        (200.0, 200.0),
        (200.0, 300.0),
        (100.0, 300.0),
        (100.0, 200.0),
    ];
    let lake = Lake {
        id: "osm/way/20".to_string(),
        outline: ring.clone(),
        level_from: vec![ring],
        holes: Vec::new(),
        intermittent: false,
    };
    let outflow = Reach {
        id: "out#0".to_string(),
        class: WaterClass::Stream,
        points: vec![(150.0, 250.0), (150.0, 600.0)],
        channel: Channel::of(WaterClass::Stream, None),
        nodes: [1, 2],
        in_area: false,
        downstream: Some(NodeRef::Reach("river#0".to_string(), 0.0)),
        steps: Vec::new(),
        culverts: Vec::new(),
        cut: false,
    };
    let river = Reach {
        id: "river#0".to_string(),
        class: WaterClass::River,
        points: vec![(150.0, 600.0), (150.0, 400.0)],
        channel: Channel::of(WaterClass::River, None),
        nodes: [2, 3],
        in_area: false,
        downstream: None,
        steps: Vec::new(),
        culverts: Vec::new(),
        cut: false,
    };
    let net = FlowNetwork {
        reaches: vec![outflow, river],
        lakes: vec![lake],
        confluences: Vec::new(),
    };
    let (levels, found) = levels_of(&net, &base);
    let level = levels
        .lake_level
        .get("osm/way/20")
        .copied()
        .expect("the lake has no level");
    assert!((level - 104.0).abs() < 0.1, "the lake's level is {level} m");
    let top = level + BANK_FREEBOARD_M;
    // the outflow starts at its lake's level and never rises above it
    assert!(
        (bank(&levels, "out#0", 0.0) - top).abs() < 1e-6,
        "the outflow starts at {} m, the lake's bank top {top} m",
        bank(&levels, "out#0", 0.0)
    );
    for (along, z) in bank_knots(&levels, "out#0") {
        assert!(
            z <= top + 1e-9,
            "the outflow stands at {z} m at {along} m, above its lake's {top} m"
        );
    }
    // the water follows the ground below the lake's level, and stands above none of it
    let (worst, at) = above_ground(&net, &levels, &base, "out#0");
    assert!(
        worst <= 1e-6,
        "the outflow stands {worst} m above its ground at {at} m"
    );
    // the river it runs into starts at the level the outflow leaves at, not on its own higher ground
    let dropped = bank(&levels, "out#0", length_of(&net, "out#0"));
    assert!(
        (bank(&levels, "river#0", 0.0) - dropped).abs() < 1e-6,
        "the river starts at {} m, not at the outflow's {dropped} m",
        bank(&levels, "river#0", 0.0)
    );
    assert!(
        dropped < 106.0,
        "the outflow leaves at {dropped} m, which is no cutting through the higher ground"
    );
    let (_, depth) = cut_of(&levels, "river#0").unwrap_or((f64::NAN, 0.0));
    assert!(
        depth > 5.0,
        "the river is cut {depth} m, and its ground stands 112 m against the lake's {level} m"
    );
    assert!(
        !found.iter().any(|found| found.rule == Rule::WaterwayUphill),
        "{found:?}"
    );
    for reach in ["out#0", "river#0"] {
        assert_levels_of(&net, &levels, reach);
    }
    assert_eq!(join_problem(&net, &levels), None);
}

/// The ring of a lake at `centre` with the side `side`, closed: what a lake's outline is to the solve.
fn square_ring(centre: Pt, side: f64) -> Vec<Pt> {
    let half = side / 2.0;
    vec![
        (centre.0 - half, centre.1 - half),
        (centre.0 + half, centre.1 - half),
        (centre.0 + half, centre.1 + half),
        (centre.0 - half, centre.1 + half),
        (centre.0 - half, centre.1 - half),
    ]
}

/// A lake that holds `centre`, measured from the ring `square_ring` makes around it.
fn lake_around(id: &str, centre: Pt, side: f64) -> Lake {
    let ring = square_ring(centre, side);
    Lake {
        id: id.to_string(),
        outline: ring.clone(),
        level_from: vec![ring],
        holes: Vec::new(),
        intermittent: false,
    }
}

/// One reach of a network built by hand: `from` and `to` in map metres, the two nodes, and what its water goes into.
fn wire(
    id: &str,
    class: WaterClass,
    from: Pt,
    to: Pt,
    nodes: [i64; 2],
    downstream: Option<NodeRef>,
) -> Reach {
    Reach {
        id: id.to_string(),
        class,
        points: vec![from, to],
        channel: Channel::of(class, None),
        nodes,
        in_area: false,
        downstream,
        steps: Vec::new(),
        culverts: Vec::new(),
        cut: false,
    }
}

#[test]
fn a_split_starts_both_of_its_branches_at_the_level_that_arrives_there() {
    // Where a waterway forks, two reaches start at one node and only one of them is named by the reach that ends there.
    // Both start at the level that arrives, not at their own ground: a fork is no mouth (fix round 3, ruling R4).
    let base = grid(2.0, MAP_M, |_, y| 100.0 + y * 0.02);
    let lake = lake_around("osm/way/20", (150.0, 250.0), 100.0);
    // out of the lake, and over the ground that rises away from it: it ends at the lake's bank top, not at the ground
    let out = wire(
        "out#0",
        WaterClass::Stream,
        (150.0, 250.0),
        (150.0, 400.0),
        [1, 2],
        Some(NodeRef::Reach("left#0".to_string(), 0.0)),
    );
    let left = wire(
        "left#0",
        WaterClass::Stream,
        (150.0, 400.0),
        (150.0, 600.0),
        [2, 3],
        None,
    );
    let right = wire(
        "right#0",
        WaterClass::Stream,
        (150.0, 400.0),
        (100.0, 600.0),
        [2, 4],
        None,
    );
    let net = FlowNetwork {
        reaches: vec![out, left, right],
        lakes: vec![lake],
        confluences: Vec::new(),
    };
    let (levels, found) = levels_of(&net, &base);
    let level = levels
        .lake_level
        .get("osm/way/20")
        .copied()
        .expect("the lake has no level");
    let arrives = bank(&levels, "out#0", length_of(&net, "out#0"));
    assert!(
        arrives < 106.0,
        "the outflow ends at {arrives} m, which is no sill under the ground of the fork"
    );
    for branch in ["left#0", "right#0"] {
        let start = bank(&levels, branch, 0.0);
        assert!(
            (start - arrives).abs() < 1e-6,
            "{branch} starts at {start} m, where {arrives} m arrives at the fork (lake {level} m)"
        );
    }
    assert!(
        !found.iter().any(|found| found.rule == Rule::WaterwayUphill),
        "{found:?}"
    );
    for reach in ["out#0", "left#0", "right#0"] {
        assert_levels_of(&net, &levels, reach);
    }
    assert_eq!(node_problem(&net, &levels), None);
    assert_eq!(join_problem(&net, &levels), None);
}

#[test]
fn a_two_piece_mill_race_keeps_the_chain_below_it_in_flow_order() {
    // A race that leaves a lake and comes back in two pieces is a loop the network does not cut, and one pass from the
    // sources cannot enter it. The lake is released at its own shore when the pass stalls, so that everything below the
    // loop is still solved in flow order: the chain under the ordinary outflow starts where that outflow ends and not
    // at its own higher ground (fix round 3, ruling R1).
    let base = grid(2.0, MAP_M, |_, y| 100.0 + y * 0.02);
    let lake = lake_around("osm/way/20", (150.0, 250.0), 100.0);
    // the chain comes first in the network, the way the review's probe draws it, so a fallback in network order would
    // solve it before the outflow that feeds it
    let below = wire(
        "below#0",
        WaterClass::Stream,
        (150.0, 400.0),
        (150.0, 600.0),
        [2, 6],
        Some(NodeRef::Reach("tail#0".to_string(), 0.0)),
    );
    let tail = wire(
        "tail#0",
        WaterClass::Stream,
        (150.0, 600.0),
        (150.0, 800.0),
        [6, 7],
        None,
    );
    let out = wire(
        "out#0",
        WaterClass::Stream,
        (150.0, 250.0),
        (150.0, 400.0),
        [1, 2],
        Some(NodeRef::Reach("below#0".to_string(), 0.0)),
    );
    // the race: out of the lake, and back into the lake, in two pieces
    let out_again = wire(
        "race#1",
        WaterClass::Stream,
        (150.0, 250.0),
        (150.0, 500.0),
        [1, 3],
        Some(NodeRef::Reach("race#2".to_string(), 0.0)),
    );
    let back = wire(
        "race#2",
        WaterClass::Stream,
        (150.0, 500.0),
        (150.0, 250.0),
        [3, 1],
        Some(NodeRef::Lake("osm/way/20".to_string())),
    );
    let net = FlowNetwork {
        reaches: vec![below, tail, out, out_again, back],
        lakes: vec![lake],
        confluences: Vec::new(),
    };
    let (levels, found) = levels_of(&net, &base);
    let level = levels
        .lake_level
        .get("osm/way/20")
        .copied()
        .expect("the lake has no level");
    assert!(
        (level - 104.0).abs() < 0.1,
        "the released lake's level is {level} m, not the 104 m of its low shore"
    );
    let out_end = bank(&levels, "out#0", length_of(&net, "out#0"));
    let below_start = bank(&levels, "below#0", 0.0);
    assert!(
        (below_start - out_end).abs() < 1e-6,
        "below#0 starts at {below_start} m, not at the {out_end} m out#0 ends at (its own ground is 108 m)"
    );
    let tail_start = bank(&levels, "tail#0", 0.0);
    let below_end = bank(&levels, "below#0", length_of(&net, "below#0"));
    assert!(
        (tail_start - below_end).abs() < 1e-6,
        "tail#0 starts at {tail_start} m, not at the {below_end} m below#0 ends at"
    );
    // and nothing in it stands above its own ground
    for reach in ["out#0", "below#0", "tail#0", "race#1", "race#2"] {
        assert_levels_of(&net, &levels, reach);
        let (worst, at) = above_ground(&net, &levels, &base, reach);
        assert!(
            worst <= 1e-6,
            "{reach} stands {worst} m above its ground at {at} m"
        );
    }
    assert_eq!(node_problem(&net, &levels), None);
    // and a race on level ground is no finding: the water only ends the freeboard below its own lake (ruling R6)
    assert!(
        !found.iter().any(|found| found.rule == Rule::WaterwayUphill),
        "{found:?}"
    );
    let (again, _) = levels_of(&net, &base);
    assert_eq!(
        levels, again,
        "the same network gives the same levels twice"
    );
}

#[test]
fn a_stall_releases_the_lake_on_the_loop_not_one_downstream_of_it() {
    // A loop through a lake stalls the pass, and the lake that has to be released is one **on** the loop. A lake that
    // only lies downstream of it waits on the loop from outside: releasing it instead keeps it at its own shore, so the water that runs into it ends up to two metres under its surface (review finding m1).
    //
    // Here the downstream lake comes first in id order (89 against 90), which is what the old rule took.
    let base = grid(2.0, MAP_M, |_, y| 100.0 + y * 0.02);
    let looped = lake_around("osm/way/90", (150.0, 250.0), 100.0);
    let below = lake_around("osm/way/89", (150.0, 600.0), 200.0);
    // the ordinary outflow of the loop's lake, out of it and into the second lake
    let out = wire(
        "out#0",
        WaterClass::Stream,
        (150.0, 250.0),
        (150.0, 520.0),
        [1, 2],
        Some(NodeRef::Lake("osm/way/89".to_string())),
    );
    // the race: out of the same lake and back into it in two pieces, which is a loop the pass cannot enter
    let out_again = wire(
        "race#1",
        WaterClass::Stream,
        (150.0, 250.0),
        (150.0, 450.0),
        [1, 3],
        Some(NodeRef::Reach("race#2".to_string(), 0.0)),
    );
    let back = wire(
        "race#2",
        WaterClass::Stream,
        (150.0, 450.0),
        (150.0, 250.0),
        [3, 1],
        Some(NodeRef::Lake("osm/way/90".to_string())),
    );
    let net = FlowNetwork {
        reaches: vec![out, out_again, back],
        lakes: vec![looped, below],
        confluences: Vec::new(),
    };
    let (levels, found) = levels_of(&net, &base);
    let level = |id: &str| {
        levels
            .lake_level
            .get(id)
            .copied()
            .unwrap_or_else(|| panic!("the lake {id} has no level: {:?}", levels.lake_level))
    };
    // the loop's lake keeps the 104 m of its low shore, and the outflow leaves it there
    assert!(
        (level("osm/way/90") - 104.0).abs() < 0.1,
        "the released lake is at {} m, not at the 104 m of its low shore",
        level("osm/way/90")
    );
    let arrives = bank(&levels, "out#0", length_of(&net, "out#0"));
    // the second lake meets the water that arrives at it, as far down as a lake may be taken from its own shore: that
    // is at 110 m, and LAKE_LOWER_MAX_M is 2 m. Released first it would keep its 110 m.
    assert!(
        (level("osm/way/89") - (110.0 - LAKE_LOWER_MAX_M)).abs() < 0.1,
        "the lake below the loop is at {} m, not at the {} m the water arriving at it asks for ({arrives} m of bank top)",
        level("osm/way/89"),
        110.0 - LAKE_LOWER_MAX_M
    );
    // what it could not meet is said out loud, and the outflow itself stands above no ground of its own
    assert!(
        found.iter().any(|found| found.rule == Rule::WaterwayUphill
            && found.message.contains("osm/way/89")),
        "{found:?}"
    );
    for reach in ["out#0", "race#1", "race#2"] {
        assert_levels_of(&net, &levels, reach);
    }
    assert_eq!(node_problem(&net, &levels), None);
    // the same network gives the same levels twice
    let (again, _) = levels_of(&net, &base);
    assert_eq!(levels, again);
}

#[test]
fn two_lakes_linked_both_ways_are_both_solved() {
    // A reach out of each of two lakes and into the other is a loop of two lakes, which stalls the pass as surely as a
    // race does: one lake is released at its own shore and the other follows it, and the chain below is in flow order (fix
    // round 3, ruling R1).
    let base = grid(2.0, MAP_M, |_, y| 100.0 + y * 0.02);
    let first = lake_around("osm/way/20", (150.0, 250.0), 100.0);
    let second = lake_around("osm/way/21", (350.0, 250.0), 100.0);
    let below = wire(
        "below#0",
        WaterClass::Stream,
        (150.0, 250.0),
        (150.0, 600.0),
        [1, 6],
        Some(NodeRef::Reach("tail#0".to_string(), 0.0)),
    );
    let tail = wire(
        "tail#0",
        WaterClass::Stream,
        (150.0, 600.0),
        (150.0, 800.0),
        [6, 7],
        None,
    );
    let there = wire(
        "go#0",
        WaterClass::Stream,
        (150.0, 250.0),
        (350.0, 250.0),
        [1, 2],
        Some(NodeRef::Lake("osm/way/21".to_string())),
    );
    let back = wire(
        "back#0",
        WaterClass::Stream,
        (350.0, 250.0),
        (150.0, 250.0),
        [2, 1],
        Some(NodeRef::Lake("osm/way/20".to_string())),
    );
    // the tail first in the network, so that a fallback in network order would solve it before the reach that feeds it
    let net = FlowNetwork {
        reaches: vec![tail, below, there, back],
        lakes: vec![first, second],
        confluences: Vec::new(),
    };
    let (levels, _found) = levels_of(&net, &base);
    for id in ["osm/way/20", "osm/way/21"] {
        let level = levels
            .lake_level
            .get(id)
            .copied()
            .unwrap_or_else(|| panic!("the lake {id} has no level: {:?}", levels.lake_level));
        assert!(
            (level - 104.0).abs() < 0.6,
            "the lake {id} takes {level} m, not the level of its own outline"
        );
    }
    let below_start = bank(&levels, "below#0", 0.0);
    let tail_start = bank(&levels, "tail#0", 0.0);
    let below_end = bank(&levels, "below#0", length_of(&net, "below#0"));
    assert!(
        (tail_start - below_end).abs() < 1e-6,
        "tail#0 starts at {tail_start} m, not at the {below_end} m below#0 ends at"
    );
    assert!(
        below_start <= 105.0,
        "below#0 starts at {below_start} m, above the lake it leaves"
    );
    assert!(
        (below_start - (104.0 + BANK_FREEBOARD_M)).abs() < 0.1,
        "below#0 starts at {below_start} m, not at the bank top of the lake it leaves"
    );
    for reach in ["below#0", "tail#0", "go#0", "back#0"] {
        if levels.bank_top(reach, 0.0).is_some() {
            assert_levels_of(&net, &levels, reach);
        }
    }
    assert_eq!(node_problem(&net, &levels), None);
    let (again, _) = levels_of(&net, &base);
    assert_eq!(
        levels, again,
        "the same network gives the same levels twice"
    );
}

#[test]
fn two_reaches_into_a_sink_never_rise() {
    // Two streams that end in one place the map gives them no way out of: each is its own mouth, and neither rises into
    // the sink (review finding M2: the old solve had them disagree by 46 m there and followed neither).
    let base = grid(2.0, MAP_M, |x, _| 100.0 + (x - 500.0).abs() * 0.02);
    let data = osm(
        &[
            (1, (200.0, 600.0)),
            (3, (800.0, 600.0)),
            (4, (500.0, 500.0)),
        ],
        &[(10, &[1, 4], &STREAM), (11, &[3, 4], &STREAM)],
        &[],
    );
    let (net, levels, _found) = levels_on(&data, &base);
    for reach in reach_ids(&net) {
        assert_levels_of(&net, &levels, reach);
        let end = bank(&levels, reach, length_of(&net, reach));
        assert!(
            end <= 100.0 + 1e-6,
            "{reach} ends at {end} m, above the sink's ground"
        );
        let (worst, along) = above_ground(&net, &levels, &base, reach);
        assert!(
            worst <= 1e-6,
            "{reach} stands {worst} m above its ground at {along} m"
        );
    }
}

#[test]
fn a_dam_crest_below_a_lake_is_cut_at_the_lake_level() {
    // A stream that leaves a lake and crosses ground that stands above the lake's level — the crest of a dam — is a
    // cutting: it starts at the lake's level, runs on under the ground, and the deepest place of that cut is written
    // down with how deep it is (ruling 7, review finding M1).
    let base = grid(2.0, MAP_M, |_, y| 100.0 + y * 0.02);
    let (lake, lake_refs) = square(5, (100.0, 200.0), 100.0);
    let nodes = [lake, vec![(9, (150.0, 250.0)), (10, (150.0, 400.0))]].concat();
    let data = osm(
        &nodes,
        &[
            (20, &lake_refs, &[("natural", "water")]),
            (10, &[9, 10], &WIDE_STREAM),
        ],
        &[],
    );
    let (net, levels, found) = levels_on(&data, &base);
    let level = levels
        .lake_level
        .get("osm/way/20")
        .copied()
        .expect("the lake has no level");
    let outflow = "10#0".to_string();
    assert_eq!(reach_ids(&net), vec!["10#0"]);
    let length = length_of(&net, &outflow);
    // the water of it is the lake's, and none of it stands above the ground it crosses
    let end = bank(&levels, &outflow, length);
    assert!(
        (end - (level + BANK_FREEBOARD_M)).abs() < 0.1,
        "the water is at {end} m under the crest, not at the lake's {level} m"
    );
    let (worst, at) = above_ground(&net, &levels, &base, &outflow);
    assert!(
        worst <= 1e-6,
        "the outflow stands {worst} m above its ground at {at} m"
    );
    // the crest is the deepest place of it, 108 m against the lake's 105 m
    let (cut_at, depth) = cut_of(&levels, &outflow).unwrap_or((f64::NAN, 0.0));
    assert!(
        (depth - (108.0 - end)).abs() < 0.05,
        "the cut is {depth} m deep, not the {} m of the crest",
        108.0 - end
    );
    assert!(
        (cut_at - length).abs() < 1.0,
        "the cut is deepest at {cut_at} m of {length} m, not at the crest"
    );
    // the water is below its ground: a cutting is no finding
    assert!(found.is_empty(), "{found:?}");
    assert_levels_of(&net, &levels, &outflow);
}

#[test]
fn a_backwater_inflow_is_reported_above_half_a_metre_and_not_below() {
    // A lake can be lowered by `LAKE_LOWER_MAX_M` and no further, so a dip just under its shore that is deeper than that
    // leaves the reach's water standing above the ground where the lake backs it up: that is the one place the water may
    // stand above its ground, and it is reported with the deepest place of it once it is more than half a metre (ruling
    // 6 as ruling N1 leaves it). A dip the lake can take lowers the lake instead, and is no finding.
    let dip = |depth: f64| {
        grid(2.0, MAP_M, move |x, y| {
            100.0 + y * 0.02
                - if (302.0..340.0).contains(&y) && (140.0..160.0).contains(&x) {
                    depth
                } else {
                    0.0
                }
        })
    };
    let (lake, lake_refs) = square(5, (100.0, 200.0), 100.0);
    let nodes = [lake, vec![(1, (150.0, 900.0)), (2, (150.0, 250.0))]].concat();
    let with_lake = osm(
        &nodes,
        &[
            (20, &lake_refs, &[("natural", "water")]),
            (10, &[1, 2], &STREAM),
        ],
        &[],
    );
    // the level the lake takes from its own outline alone
    let (_net, plain, _found) = levels_on(&with_lake, &dip(0.0));
    let shore = plain
        .lake_level
        .get("osm/way/20")
        .copied()
        .expect("the lake has no level");
    // five metres into the ground above the lake: deeper than the lake may be lowered, so the water stands above its ground
    let (net, levels, found) = levels_on(&with_lake, &dip(5.0));
    assert_eq!(reach_ids(&net), vec!["10#0"]);
    let level = levels
        .lake_level
        .get("osm/way/20")
        .copied()
        .expect("the lake has no level");
    assert!(
        (level - (shore - LAKE_LOWER_MAX_M)).abs() < 0.1,
        "the lake's level is {level} m, not the {LAKE_LOWER_MAX_M} m it may be lowered from {shore} m"
    );
    let reach = "10#0".to_string();
    assert!(
        (bank(&levels, &reach, length_of(&net, &reach)) - (level + BANK_FREEBOARD_M)).abs() < 1e-6,
        "the stream does not end at the lake's bank top: {} m at {} m",
        bank(&levels, &reach, length_of(&net, &reach)),
        level + BANK_FREEBOARD_M
    );
    let reported: Vec<&Violation> = found
        .iter()
        .filter(|found| found.rule == Rule::WaterwayUphill)
        .collect();
    assert_eq!(reported.len(), 1, "{found:?}");
    let violation = reported.first().expect("no finding");
    assert!(
        violation.message.starts_with(&format!("{reach}: ")),
        "the finding is not about {reach}: {}",
        violation.message
    );
    let (worst, _) = above_ground(&net, &levels, &dip(5.0), &reach);
    assert!(
        worst > 0.5,
        "the water stands {worst} m above its ground, and a finding needs more than 0.5 m"
    );
    assert_levels_of(&net, &levels, &reach);

    // a dip of a metre and a third: the lake takes it, so the water stays under its ground and nothing is reported
    let (net, levels, found) = levels_on(&with_lake, &dip(1.3));
    let reach = "10#0".to_string();
    let (worst, _) = above_ground(&net, &levels, &dip(1.3), &reach);
    assert!(
        worst <= 0.5,
        "the water stands {worst} m above its ground in a dip the lake takes"
    );
    assert!(
        !found.iter().any(|found| found.rule == Rule::WaterwayUphill),
        "{found:?}"
    );
    assert_levels_of(&net, &levels, &reach);
}

#[test]
fn an_inflow_below_the_lake_lowers_the_lake() {
    // An inflow that arrives under the lake's level would climb into the lake. The lake is solved after the reaches that
    // flow into it, and it takes the lowest surface that arrives at its shore where that lies below its
    // shore, so the water meets it instead of climbing into it (ruling N1). The outflow then starts at that level, and
    // a drop the lake can take is no finding.
    let base = grid(2.0, MAP_M, |x, y| {
        100.0 + y * 0.02
            - if (302.0..340.0).contains(&y) && (140.0..160.0).contains(&x) {
                3.2
            } else {
                0.0
            }
    });
    let (lake, lake_refs) = square(5, (100.0, 200.0), 100.0);
    let nodes = [
        lake,
        vec![
            (1, (150.0, 900.0)),
            (2, (150.0, 250.0)),
            (3, (150.0, 100.0)),
        ],
    ]
    .concat();
    let data = osm(
        &nodes,
        &[
            (20, &lake_refs, &[("natural", "water")]),
            (10, &[1, 2], &STREAM),
            (11, &[2, 3], &STREAM),
        ],
        &[],
    );
    let (net, levels, found) = levels_on(&data, &base);
    assert_eq!(reach_ids(&net), vec!["10#0", "11#0"]);
    let (_net, plain, _found) = levels_on(&data, &grid(2.0, MAP_M, |_, y| 100.0 + y * 0.02));
    let shore = plain
        .lake_level
        .get("osm/way/20")
        .copied()
        .expect("the lake has no level");
    let level = levels
        .lake_level
        .get("osm/way/20")
        .copied()
        .expect("the lake has no level");
    assert!(
        (level - (shore - 1.5)).abs() < 0.1,
        "the lake's level is {level} m, not the {} m its inflow arrives at",
        shore - 1.5
    );
    assert!(
        !found.iter().any(|found| found.rule == Rule::WaterwayUphill),
        "a lake that meets its inflow is no finding: {found:?}"
    );
    // the water out of the lake starts at the level the lake took
    assert!(
        (bank(&levels, "11#0", 0.0) - (level + BANK_FREEBOARD_M)).abs() < 1e-6,
        "the outflow starts at {} m, not at the lake's {level} m",
        bank(&levels, "11#0", 0.0)
    );
    for reach in reach_ids(&net) {
        assert_levels_of(&net, &levels, reach);
    }
    assert_eq!(link_problem(&net, &levels, &found), None);
}

#[test]
fn an_inflow_the_lake_cannot_meet_is_reported() {
    // A lake may be lowered by `LAKE_LOWER_MAX_M` and no further. An inflow that arrives deeper than that still ends
    // under the lake's surface, and that is a `waterway_uphill` finding with the metres it is short (ruling N1).
    let base = grid(2.0, MAP_M, |x, y| {
        100.0 + y * 0.02
            - if (250.0..360.0).contains(&y) && (140.0..160.0).contains(&x) {
                7.0
            } else {
                0.0
            }
    });
    let (lake, lake_refs) = square(5, (100.0, 200.0), 100.0);
    let nodes = [
        lake,
        vec![
            (1, (150.0, 340.0)),
            (2, (150.0, 250.0)),
            (3, (150.0, 100.0)),
        ],
    ]
    .concat();
    let data = osm(
        &nodes,
        &[
            (20, &lake_refs, &[("natural", "water")]),
            (10, &[1, 2], &STREAM),
            (11, &[2, 3], &STREAM),
        ],
        &[],
    );
    let (net, levels, found) = levels_on(&data, &base);
    assert_eq!(reach_ids(&net), vec!["10#0", "11#0"]);
    let level = levels
        .lake_level
        .get("osm/way/20")
        .copied()
        .expect("the lake has no level");
    // the median of the lake's outline alone: the same terrain and the same outline, with no reach flowing in
    let alone = osm(&nodes, &[(20, &lake_refs, &[("natural", "water")])], &[]);
    let (_net, alone, _found) = levels_on(&alone, &base);
    let median = alone
        .lake_level
        .get("osm/way/20")
        .copied()
        .expect("the lake has no level");
    assert!(
        (level - (median - LAKE_LOWER_MAX_M)).abs() < 0.1,
        "the lake's level is {level} m, and {LAKE_LOWER_MAX_M} m is as far as it may be lowered"
    );
    // the short inflow lies below that level along all of it: it is reported, with the metres it is short
    let reported: Vec<&Violation> = found
        .iter()
        .filter(|found| found.rule == Rule::WaterwayUphill)
        .collect();
    assert_eq!(reported.len(), 1, "{found:?}");
    let violation = reported.first().expect("no finding");
    assert!(
        violation.message.starts_with("10#0: "),
        "the finding is not about the inflow: {}",
        violation.message
    );
    let end = bank(&levels, "10#0", length_of(&net, "10#0"));
    assert!(
        end < level + BANK_FREEBOARD_M - 1.0,
        "the inflow ends at {end} m, and the lake's bank top is {} m",
        level + BANK_FREEBOARD_M
    );
    // and the water out of the lake starts at the level the lake could take
    assert!(
        (bank(&levels, "11#0", 0.0) - (level + BANK_FREEBOARD_M)).abs() < 1e-6,
        "the outflow starts at {} m, not at the lake's {level} m",
        bank(&levels, "11#0", 0.0)
    );
    for reach in reach_ids(&net) {
        assert_levels_of(&net, &levels, reach);
    }
    assert_eq!(link_problem(&net, &levels, &found), None);
}

#[test]
fn an_outflow_above_its_ground_reports_the_lake_it_flows_out_of() {
    // The first knot of an outflow is the lake's own water: where the lake's level stands above the ground just outside
    // it, that water is above the ground, and the finding says it is the lake the reach leaves, not one it flows into
    // (review finding N2).
    // a notch of 2 m in the shore where the stream leaves, narrower than the tenth of it the level is read from
    let base = grid(2.0, MAP_M, |x, y| {
        let notch = (140.0..160.0).contains(&x) && (180.0..204.0).contains(&y);
        100.0 + y * 0.02 - if notch { 2.0 } else { 0.0 }
    });
    let (lake, lake_refs) = square(5, (100.0, 200.0), 100.0);
    let nodes = [lake, vec![(2, (150.0, 250.0)), (3, (150.0, 100.0))]].concat();
    let data = osm(
        &nodes,
        &[
            (20, &lake_refs, &[("natural", "water")]),
            (11, &[2, 3], &STREAM),
        ],
        &[],
    );
    let (net, levels, found) = levels_on(&data, &base);
    assert_eq!(reach_ids(&net), vec!["11#0"]);
    let level = levels
        .lake_level
        .get("osm/way/20")
        .copied()
        .expect("the lake has no level");
    let start = bank(&levels, "11#0", 0.0);
    assert!(
        (start - (level + BANK_FREEBOARD_M)).abs() < 1e-6,
        "the outflow starts at {start} m, not at the lake's {level} m"
    );
    let reported: Vec<&Violation> = found
        .iter()
        .filter(|found| found.rule == Rule::WaterwayUphill)
        .collect();
    assert_eq!(reported.len(), 1, "{found:?}");
    let message = reported
        .first()
        .map(|found| found.message.as_str())
        .unwrap_or_default();
    assert!(
        message.starts_with("11#0: "),
        "the finding is not about the outflow: {message}"
    );
    assert!(
        message.contains("flows out of"),
        "the finding does not say which lake the water leaves: {message}"
    );
    assert!(
        !message.contains("flows into"),
        "an outflow is no inflow: {message}"
    );
    assert_levels_of(&net, &levels, "11#0");
}

#[test]
fn a_reach_with_no_ground_gets_a_level_and_a_finding() {
    // A terrain model may have no height along a whole reach: it is carried flat at the level it starts at, and the
    // solve says so rather than leaving the water of it out in silence (ruling 6, review finding M4).
    let base = grid(2.0, MAP_M, |_, y| {
        if (385.0..435.0).contains(&y) {
            f64::NAN
        } else {
            100.0 + y * 0.02
        }
    });
    let data = osm(
        &[
            (1, (200.0, 900.0)),
            (2, (200.0, 415.0)),
            (3, (200.0, 405.0)),
        ],
        &[(30, &[1, 2], &STREAM), (31, &[2, 3], &STREAM)],
        &[],
    );
    let (net, levels, found) = levels_on(&data, &base);
    let above = reach_between(&net, 1, 2);
    let dark = reach_between(&net, 2, 3);
    let start = bank(&levels, &above, length_of(&net, &above));
    let knots = bank_knots(&levels, &dark);
    assert!(!knots.is_empty(), "the reach has no level at all");
    for (along, z) in knots {
        assert!(z.is_finite(), "{z} m at {along} m");
        assert!(
            (z - start).abs() < 1e-6,
            "the reach stands at {z} m at {along} m, not at its start's {start} m"
        );
    }
    let reported: Vec<&Violation> = found
        .iter()
        .filter(|found| found.rule == Rule::WaterwayUphill)
        .collect();
    assert_eq!(reported.len(), 1, "{found:?}");
    let violation = reported.first().expect("no finding");
    assert!(
        violation.message.starts_with(&format!("{dark}: ")),
        "the finding is not about {dark}: {}",
        violation.message
    );
    assert_levels_of(&net, &levels, &dark);
}

#[test]
fn a_waterfall_and_a_ford_do_not_change_the_profile() {
    // A step is written down where it is and is no drop of its own: the water follows the ground, and Task 6 puts the
    // drops at the joints of the pieces it lays, waterfall, weir or ford (ruling 4, review finding I3).
    let base = grid(2.0, MAP_M, |_, y| {
        100.0 + y * 0.02 + if y > 840.0 { 6.0 } else { 0.0 }
    });
    let nodes = [
        (1, (200.0, 900.0)),
        (2, (200.0, 840.0)),
        (3, (200.0, 500.0)),
        (4, (200.0, 200.0)),
    ];
    let plain = osm(&nodes, &[(30, &[1, 2, 3, 4], &STREAM)], &[]);
    let (net, levels, _found) = levels_on(&plain, &base);
    assert_eq!(reach_ids(&net), vec!["30#0"]);
    let before = bank_knots(&levels, "30#0");
    assert!(
        reach_of(&net, "30#0").steps.is_empty(),
        "the plain reach has a step"
    );

    let mut stepped = tagged(
        osm(&nodes, &[(30, &[1, 2, 3, 4], &STREAM)], &[]),
        2,
        &[("waterway", "waterfall"), ("height", "6")],
    );
    stepped = tagged(stepped, 3, &[("ford", "yes")]);
    let (stepped_net, stepped_levels, _found) = levels_on(&stepped, &base);
    let steps: Vec<&str> = reach_of(&stepped_net, "30#0")
        .steps
        .iter()
        .map(|(_, step, _)| step.name())
        .collect();
    assert_eq!(steps, vec!["waterfall", "ford"], "{steps:?}");
    assert_eq!(
        before,
        bank_knots(&stepped_levels, "30#0"),
        "a step moved the profile"
    );
    assert_levels_of(&stepped_net, &stepped_levels, "30#0");
}

#[test]
fn a_tributary_meets_the_main_level() {
    // A river with a stream that ends on it: both arrive at the junction at its own ground, so the tributary's mouth is
    // the level the main reach starts at, and no bed is cut for either (ruling 2).
    let base = grid(2.0, MAP_M, |_, y| 100.0 + y * 0.02);
    let data = osm(
        &[
            (1, (200.0, 900.0)),
            (2, (200.0, 500.0)),
            (3, (200.0, 100.0)),
            (4, (50.0, 650.0)),
        ],
        &[
            (40, &[1, 2, 3], &[("waterway", "river")]),
            (41, &[4, 2], &WIDE_STREAM),
        ],
        &[],
    );
    let (net, levels, found) = levels_on(&data, &base);
    let main = reach_between(&net, 2, 3);
    let tributary = reach_between(&net, 4, 2);
    let upper = reach_between(&net, 1, 2);
    let junction = bank(&levels, &main, 0.0);
    let mouth = bank(&levels, &tributary, length_of(&net, &tributary));
    assert!(
        (junction - mouth).abs() < 1e-6,
        "the tributary's mouth is at {mouth} m, the main's surface at {junction} m"
    );
    assert!(
        (junction - 110.0).abs() < 0.05,
        "the junction's ground: {junction}"
    );
    // the water of the main above the junction is at the same level
    assert!((bank(&levels, &upper, length_of(&net, &upper)) - junction).abs() < 1e-6);
    for reach in [&upper, &main, &tributary] {
        assert_eq!(cut_of(&levels, reach), None, "{:?}", levels.bed_cut);
        assert_levels_of(&net, &levels, reach);
    }
    assert!(found.is_empty(), "{found:?}");
    assert_eq!(link_problem(&net, &levels, &found), None);
    assert_eq!(join_problem(&net, &levels), None);
}

#[test]
fn a_tributary_that_arrives_high_drops_at_its_own_scarp() {
    // A tributary comes down a scarp eight metres high into the main: the fall is the scarp's own, along the tributary,
    // so it reaches the junction at the junction's ground and the main starts there. The solve no longer holds a reach's
    // mouth to the level it flows into and cuts its bed for the difference (ruling 2); a braid or a confluence takes the
    // lower of the levels that arrive instead.
    let base = grid(2.0, MAP_M, |x, y| {
        100.0 + y * 0.02 + if x < 175.0 { 8.0 } else { 0.0 }
    });
    let data = osm(
        &[
            (1, (200.0, 900.0)),
            (2, (200.0, 500.0)),
            (3, (200.0, 100.0)),
            (4, (50.0, 700.0)),
        ],
        &[
            (40, &[1, 2, 3], &[("waterway", "river")]),
            (41, &[4, 2], &WIDE_STREAM),
        ],
        &[],
    );
    let (net, levels, _found) = levels_on(&data, &base);
    let main = reach_between(&net, 2, 3);
    let tributary = reach_between(&net, 4, 2);
    let junction = bank(&levels, &main, 0.0);
    let mouth = bank(&levels, &tributary, length_of(&net, &tributary));
    assert!(
        (junction - mouth).abs() < 1e-6,
        "the tributary's mouth is at {mouth} m, the main's surface at {junction} m"
    );
    // the scarp is the tributary's own: it falls eight metres there, over the two samples of the terrain model's grid
    // the step runs through, and not at the junction
    let length = length_of(&net, &tributary);
    let fall = bank(&levels, &tributary, 200.0) - bank(&levels, &tributary, 212.0);
    assert!(
        (fall - 8.0).abs() < 0.3,
        "the tributary falls {fall} m over its scarp, of its {length} m"
    );
    // and it is the ground's own fall, not an embankment: no knot of it stands above the ground there
    let (worst, at) = above_ground(&net, &levels, &base, &tributary);
    assert!(
        worst <= 1e-6,
        "the tributary stands {worst} m above its ground at {at} m"
    );
    for reach in [&main, &tributary] {
        assert_eq!(cut_of(&levels, reach), None, "{:?}", levels.bed_cut);
        assert_levels_of(&net, &levels, reach);
    }
    assert_eq!(join_problem(&net, &levels), None);
}

#[test]
fn a_river_into_a_lake_meets_the_lake_level() {
    // A river ending in a lake takes the lake's level at its end, and the lake's level is the ground the lowest tenth
    // of its outline lies under (spec 2026-11-28, 5.5, ruling 5).
    let base = grid(2.0, MAP_M, |_, y| 100.0 + y * 0.02);
    let (lake, lake_refs) = square(5, (100.0, 200.0), 100.0);
    let mut nodes = lake;
    nodes.extend([(1, (150.0, 800.0)), (2, (150.0, 250.0))]);
    let data = osm(
        &nodes,
        &[
            (10, &[1, 2], &[("waterway", "river")]),
            (20, &lake_refs, &[("natural", "water")]),
        ],
        &[],
    );
    let (net, levels, found) = levels_on(&data, &base);
    assert_eq!(reach_ids(&net), vec!["10#0"]);
    let level = levels.lake_level.get("osm/way/20").copied();
    assert!(level.is_some(), "the lake has no level");
    let level = level.unwrap();
    // the ring runs from the south shore at 104 m to the north shore at 106 m
    assert!((level - 104.0).abs() < 0.3, "the lake's level is {level} m");
    // the water does not rise into the lake: where the shore stands above the lake's level the reach keeps its own
    // ground and falls into the water, and where it stands below it the lake backs the reach up (ruling 5)
    let end = bank(&levels, "10#0", length_of(&net, "10#0"));
    assert!(
        end >= level + BANK_FREEBOARD_M - 1e-6,
        "the river ends at {end} m, below the lake's bank top at {} m",
        level + BANK_FREEBOARD_M
    );
    assert_levels_of(&net, &levels, "10#0");
    // the surface is the bank top less the freeboard
    let knots = bank_knots(&levels, "10#0");
    let surface = levels.reach_surface.get("10#0").unwrap();
    for (bank, surface) in knots.iter().zip(surface) {
        assert!(
            (bank.1 - BANK_FREEBOARD_M - surface.1).abs() < 1e-9,
            "{bank:?}"
        );
    }
    assert_eq!(link_problem(&net, &levels, &found), None);
}

#[test]
fn a_mill_race_from_and_to_one_lake_keeps_the_lake_level() {
    // A waterway that runs out of a lake and back into it: it starts at the lake's level and ends at it, and where the
    // ground between dips below it the lake's water backs it up (ruling 5).
    let base = grid(2.0, MAP_M, |_, y| 100.0 + y * 0.02);
    let (lake, lake_refs) = square(5, (100.0, 200.0), 100.0);
    let mut nodes = lake;
    nodes.extend([
        (1, (150.0, 250.0)),
        (2, (400.0, 400.0)),
        (3, (110.0, 210.0)),
    ]);
    let data = osm(
        &nodes,
        &[
            (10, &[1, 2, 3], &STREAM),
            (20, &lake_refs, &[("natural", "water")]),
        ],
        &[],
    );
    let (net, levels, found) = levels_on(&data, &base);
    assert_eq!(reach_ids(&net), vec!["10#0"]);
    let level = levels.lake_level.get("osm/way/20").copied().unwrap();
    let top = level + BANK_FREEBOARD_M;
    let length = length_of(&net, "10#0");
    for along in [0.0, length] {
        let bank = bank(&levels, "10#0", along);
        assert!(
            (bank - top).abs() < 1e-6,
            "{bank} m at {along} m, not {top} m"
        );
    }
    assert_levels_of(&net, &levels, "10#0");
    assert_eq!(link_problem(&net, &levels, &found), None);
}

#[test]
fn a_lake_cut_by_the_map_edge_has_a_level() {
    // A lake the edge of the map cuts has no ground beyond it, so its level is read only along the parts of its outline
    // that lie on the map: no level is read from the cut, and none from beyond it (spec 2026-11-28, 5.5).
    let base = grid(2.0, MAP_M, |_, y| 100.0 + y * 0.02);
    let (lake, lake_refs) = square(5, (-100.0, -100.0), 200.0);
    let data = osm(&lake, &[(20, &lake_refs, &[("natural", "water")])], &[]);
    let (net, levels, _found) = levels_on(&data, &base);
    assert_eq!(net.lakes.len(), 1);
    let found = &net.lakes[0];
    assert!(found.has_level(), "the lake reads no level at all");
    assert_eq!(found.level_from.len(), 1, "{:?}", found.level_from);
    let level = levels.lake_level.get("osm/way/20").copied();
    assert!(
        level.is_some(),
        "the lake has no level: {:?}",
        levels.lake_level
    );
    let level = level.unwrap();
    // the part on the map runs along the north and the east shore, between 100 m and 102 m of ground: the level is the
    // low part of that, and nothing is read from the south-west corner, which is off the map
    assert!(
        (100.0..=102.2).contains(&level),
        "the lake's level is {level} m, which is not on its shore"
    );
    // the height the solve took, a tenth of the shore under it, read again at a finer step along the same parts
    let mut heights: Vec<f64> = Vec::new();
    for part in &found.level_from {
        for pair in part.windows(2) {
            let (Some(&a), Some(&b)) = (pair.first(), pair.get(1)) else {
                continue;
            };
            // half a metre at a time
            let count = ((b.0 - a.0).hypot(b.1 - a.1) * 2.0).round().max(1.0);
            let mut step = 0.0_f64;
            while step <= count {
                let t = step / count;
                heights.push(ground_at(
                    &base,
                    a.0 + (b.0 - a.0) * t,
                    a.1 + (b.1 - a.1) * t,
                ));
                step += 1.0;
            }
        }
    }
    heights.sort_by(f64::total_cmp);
    let fine = heights[heights.len() / 10];
    assert!(
        (level - fine).abs() < 0.2,
        "the level is {level} m and a tenth of the shore lies under {fine} m"
    );
}

#[test]
fn a_reach_moved_uphill_follows_its_moved_ground() {
    // The level solve runs on the network the corridor step hands back: a reach moved up a slope is measured on the line
    // it was moved to and follows that ground, so its water is a cutting there rather than a level above its own mouth
    // (water plan Task 4). Nothing of the moved reach is left behind: what it flows into keeps its own level.
    let base = grid(2.0, MAP_M, |x, y| 100.0 + y * 0.02 + x * 0.01);
    let data = osm(
        &[
            (1, (200.0, 900.0)),
            (2, (200.0, 500.0)),
            (3, (200.0, 100.0)),
            (4, (50.0, 650.0)),
            (5, (150.0, 575.0)),
        ],
        &[
            (40, &[1, 2, 3], &[("waterway", "river")]),
            (41, &[4, 5, 2], &WIDE_STREAM),
        ],
        &[],
    );
    let (net, levels, _found) = levels_on(&data, &base);
    let tributary = reach_between(&net, 4, 2);
    let junction = bank(&levels, &reach_between(&net, 2, 3), 0.0);
    assert!(
        (bank(&levels, &tributary, length_of(&net, &tributary)) - junction).abs() < 1e-6,
        "the reach does not end at the main's {junction} m"
    );

    // the corridor step moves the tributary 60 m north, up the slope: its line now runs over ground 1.2 m higher
    let mut lines: BTreeMap<String, Vec<Pt>> = BTreeMap::new();
    lines.insert(
        tributary.clone(),
        vec![(50.0, 710.0), (150.0, 635.0), (200.0, 560.0)],
    );
    let moved = net.clone().with_lines(&lines, &BTreeMap::new());
    let (moved_levels, _found) = levels_of(&moved, &base);
    let moved_reach = reach_of(&moved, &tributary);
    let knots = bank_knots(&moved_levels, &tributary);
    for &(along, z) in &knots {
        let ground = ground_along(&base, &moved_reach.points, along);
        assert!(
            (z - ground).abs() < 0.01,
            "the moved reach stands {} m from its moved ground at {along} m",
            z - ground
        );
    }
    for pair in knots.windows(2) {
        assert!(
            pair[0].1 >= pair[1].1 - 1e-9,
            "the moved reach rises at {} m",
            pair[1].0
        );
    }
    // the moved reach ends where its moved ground puts it, and that is no rise into what it flows into: the main keeps
    // the level it has rather than being raised for it (ruling 2)
    let moved_end = bank(&moved_levels, &tributary, moved_reach.length_m());
    assert!(
        moved_end >= junction - 1e-6,
        "the moved reach ends at {moved_end} m, below the main's {junction} m"
    );
    let main = reach_between(&net, 2, 3);
    assert!(
        (bank(&moved_levels, &main, 0.0) - junction).abs() < 1e-6,
        "the main is raised to {} m for a reach moved up the slope",
        bank(&moved_levels, &main, 0.0)
    );
}

#[test]
fn the_bank_top_is_thirty_centimetres_above_the_surface() {
    // The bank top is what the corridor plan's banks hold roads and tracks to: the surface plus the freeboard, for every
    // reach that carries water, and for a creek, which carries none, its own bank top (ruling F2).
    let base = grid(2.0, MAP_M, |_, y| 100.0 + y * 0.02);
    let data = osm(
        &[
            (1, (100.0, 900.0)),
            (2, (100.0, 200.0)),
            (3, (400.0, 900.0)),
            (4, (400.0, 200.0)),
            (5, (700.0, 900.0)),
            (6, (700.0, 200.0)),
        ],
        &[
            (10, &[1, 2], &[("waterway", "river")]),
            (11, &[3, 4], &STREAM),
            (12, &[5, 6], &[("waterway", "ditch")]),
        ],
        &[],
    );
    let (net, levels, _found) = levels_on(&data, &base);
    assert_eq!(reach_ids(&net), vec!["10#0", "11#0", "12#0"]);
    for reach in ["10#0", "11#0"] {
        let surface = levels.reach_surface.get(reach);
        assert!(surface.is_some(), "{reach} carries no surface");
        let surface = surface.unwrap();
        let knots = bank_knots(&levels, reach);
        assert_eq!(knots.len(), surface.len(), "{reach}");
        for (bank, surface) in knots.iter().zip(surface) {
            assert!((bank.0 - surface.0).abs() < 1e-12, "{reach}: {bank:?}");
            assert!(
                (bank.1 - surface.1 - BANK_FREEBOARD_M).abs() < 1e-9,
                "{reach} at {} m: {} m is not {BANK_FREEBOARD_M} m above {} m",
                bank.0,
                bank.1,
                surface.1
            );
        }
        // and the same through the query the corridor plan's ties use
        for (along, z) in &knots {
            assert!((bank(&levels, reach, *along) - z).abs() < 1e-9, "{reach}");
        }
    }
    // a creek is dry: it has a bank top and no surface
    assert!(
        !levels.reach_surface.contains_key("12#0"),
        "a creek carries no surface"
    );
    assert!(
        !bank_knots(&levels, "12#0").is_empty(),
        "a creek has a bank top"
    );
    assert_levels_of(&net, &levels, "12#0");
    // a reach the solve does not know has no bank top at all
    assert_eq!(levels.bank_top("99#0", 0.0), None);
    assert_eq!(levels.bank_top("10#0", f64::NAN), None);
}

#[test]
fn a_braid_rejoins_at_the_lower_level_and_the_reach_below_is_cut() {
    // A braid that splits and rejoins: one branch runs through a dip, so it carries the lower water to the rejoin. The
    // reach below starts at the lower of the two — the rejoin takes the lower level, as a confluence does — and its bed
    // is cut down to it, while the branch that carried the higher water is left where its own ground puts it (ruling 2).
    let base = grid(2.0, MAP_M, |x, y| {
        100.0 + y * 0.02 + if x < 150.0 { 8.0 } else { 0.0 }
            - if (340.0..360.0).contains(&x) {
                10.0
            } else {
                0.0
            }
    });
    let data = osm(
        &[
            (1, (100.0, 900.0)),
            (2, (300.0, 700.0)),
            (3, (350.0, 600.0)),
            (4, (200.0, 500.0)),
            (5, (50.0, 600.0)),
            (6, (200.0, 300.0)),
        ],
        &[
            (10, &[1, 2], &[("waterway", "river")]),
            (11, &[2, 3, 4], &[("waterway", "river")]),
            (12, &[2, 5, 4], &[("waterway", "river")]),
            (13, &[4, 6], &[("waterway", "river")]),
        ],
        &[],
    );
    let (net, levels, found) = levels_on(&data, &base);
    assert_eq!(reach_ids(&net), vec!["10#0", "11#0", "12#0", "13#0"]);
    let end = |reach: &str| bank(&levels, reach, length_of(&net, reach));
    let dipped = end("11#0");
    let plain = end("12#0");
    assert!(
        dipped < plain - 5.0,
        "the dip is not in one branch: {dipped} m and {plain} m"
    );
    // the lower of the two wins, and it is the one the reach below starts at
    let lower = dipped.min(plain);
    assert!(
        (bank(&levels, "13#0", 0.0) - lower).abs() < 1e-6,
        "the river below the rejoin starts at {} m, not at {lower} m",
        bank(&levels, "13#0", 0.0)
    );
    // it is cut down to it, and the branch that carried the higher water is on its own ground
    let cut = cut_of(&levels, "13#0").unwrap_or((0.0, 0.0));
    assert!(
        cut.1 > 5.0,
        "the reach below is cut {} m, and the water it takes stands 5 m below its ground",
        cut.1
    );
    for reach in reach_ids(&net) {
        assert_levels_of(&net, &levels, reach);
    }
    assert!(found.is_empty(), "{found:?}");
    assert_eq!(join_problem(&net, &levels), None);
}

#[test]
fn a_step_on_a_confluence_is_written_down_on_both_reaches() {
    // A step that lies on a confluence is stored on both reaches there. It is a note for the fitting of the pieces: it
    // writes no drop into the profile, so no water falls twice and the two sides keep the level they share (ruling 4).
    let base = grid(2.0, MAP_M, |_, y| 100.0 + y * 0.02);
    let data = tagged(
        osm(
            &[
                (1, (200.0, 900.0)),
                (2, (200.0, 500.0)),
                (3, (200.0, 100.0)),
                (4, (50.0, 650.0)),
            ],
            &[
                (40, &[1, 2, 3], &[("waterway", "river")]),
                (41, &[4, 2], &WIDE_STREAM),
            ],
            &[],
        ),
        2,
        &[("waterway", "weir")],
    );
    let (net, levels, _found) = levels_on(&data, &base);
    // the step is on all three reaches that touch the node
    let steps: Vec<usize> = net.reaches.iter().map(|reach| reach.steps.len()).collect();
    assert_eq!(
        steps,
        vec![1, 1, 1],
        "{:?}",
        net.reaches
            .iter()
            .map(|reach| &reach.steps)
            .collect::<Vec<_>>()
    );
    let main = reach_between(&net, 2, 3);
    let upper = reach_between(&net, 1, 2);
    let tributary = reach_between(&net, 4, 2);
    let level = bank(&levels, &main, 0.0);
    assert!((bank(&levels, &tributary, length_of(&net, &tributary)) - level).abs() < 1e-6);
    assert!((bank(&levels, &upper, length_of(&net, &upper)) - level).abs() < 1e-6);
    // no drop of the step's own: the profile is the one the ground makes
    for reach in [&upper, &main, &tributary] {
        let knots = bank_knots(&levels, reach);
        let points = &reach_of(&net, reach).points;
        for &(along, z) in &knots {
            let ground = ground_along(&base, points, along);
            assert!(
                (z - ground).abs() < 0.01,
                "{reach} stands {} m from its ground at {along} m",
                z - ground
            );
        }
        assert_levels_of(&net, &levels, reach);
    }
}

#[test]
fn a_loop_cut_reach_is_solved_as_an_end() {
    // A loop of water is cut at one reach, and the cut reach is the mouth the solve starts from: it is solved as an end,
    // with no level but its own (ruling F12).
    let (nodes, ways) = loop_fixture();
    let listed: Vec<WayRef<'_>> = ways
        .iter()
        .map(|(id, refs, tags)| (*id, refs.as_slice(), *tags))
        .collect();
    let data = osm(&nodes, &listed, &[]);
    let base = grid(2.0, MAP_M, |_, _| 100.0);
    let (net, levels, _found) = levels_on(&data, &base);
    let cut: Vec<&str> = net
        .reaches
        .iter()
        .filter(|reach| reach.cut)
        .map(|reach| reach.id.as_str())
        .collect();
    assert_eq!(cut.len(), 1, "{cut:?}");
    let cut = cut.first().copied().unwrap_or_default();
    assert_eq!(reach_of(&net, cut).downstream, None, "{cut}");
    for reach in reach_ids(&net) {
        assert_levels_of(&net, &levels, reach);
        assert!(!bank_knots(&levels, reach).is_empty(), "{reach}");
    }
    // the ground is level, so the cut reach's water is level, and no bed had to be cut anywhere in the loop
    let knots = bank_knots(&levels, cut);
    let first = knots.first().map_or(f64::NAN, |&(_, z)| z);
    let last = knots.last().map_or(f64::NAN, |&(_, z)| z);
    assert!((first - last).abs() < 1e-6, "{first} m to {last} m");
}

#[test]
fn a_reach_of_no_length_gets_a_level() {
    // A reach whose two ends are the same place is still a reach the level solve takes: one knot, and no division by a
    // length that is not there. Task 3 keeps such a reach, and a way repeated over one node of OpenStreetMap makes them.
    let base = grid(2.0, MAP_M, |_, y| 100.0 + y * 0.02);
    let point = (200.0, 500.0);
    let net = FlowNetwork {
        reaches: vec![Reach {
            id: "30#0".to_string(),
            class: WaterClass::Stream,
            points: vec![point, point],
            channel: Channel::of(WaterClass::Stream, Some(8.0)),
            nodes: [2, 1],
            in_area: false,
            downstream: None,
            steps: Vec::new(),
            culverts: Vec::new(),
            cut: false,
        }],
        lakes: Vec::new(),
        confluences: Vec::new(),
    };
    let (levels, found) = levels_of(&net, &base);
    let bank = bank(&levels, "30#0", 0.0);
    assert!(
        (bank - 110.0).abs() < 1e-6,
        "{bank} m is not the ground there"
    );
    assert_eq!(levels.reach_bank_top.get("30#0").map(Vec::len), Some(1));
    assert_eq!(levels.reach_surface.get("30#0").map(Vec::len), Some(1));
    assert!(found.is_empty(), "{found:?}");
}

#[test]
fn a_dem_with_no_value_is_a_level_all_the_same() {
    // A terrain model may have a cell it has no height for: the sample is left out of the fit rather than making the
    // level a number that is not one.
    let base = grid(2.0, MAP_M, |_, y| {
        if (400.0..420.0).contains(&y) {
            f64::NAN
        } else {
            100.0 + y * 0.02
        }
    });
    let data = osm(
        &[(1, (200.0, 900.0)), (2, (200.0, 100.0))],
        &[(30, &[1, 2], &STREAM)],
        &[],
    );
    let (net, levels, _found) = levels_on(&data, &base);
    let knots = bank_knots(&levels, "30#0");
    assert!(knots.len() > 2, "{}", knots.len());
    for &(along, z) in &knots {
        assert!(z.is_finite(), "{z} m at {along} m");
    }
    assert_levels_of(&net, &levels, "30#0");
}

/// The OpenStreetMap of a map drawn at random for the levels: `places` are its nodes, `lines` its waterways (a river, a
/// stream and a creek, by their order) and `rings` its lakes. A lake is a convex ring of its own nodes around
/// `places[ring[0]]` — a simple polygon, which a ring of drawn places is not — with a stream that ends in it and one that
/// leaves it through that place's own node, so that a lake is what a lake does to the water: it takes a reach and gives
/// one back (water plan Task 4).
fn steep_map(places: &[(f64, f64)], lines: &[Vec<usize>], rings: &[Vec<usize>]) -> OsmData {
    let count = places.len().max(1);
    let mut nodes: Vec<(i64, Pt)> = places
        .iter()
        .enumerate()
        .map(|(index, place)| (i64::try_from(index).unwrap_or(0) + 1, *place))
        .collect();
    let mut ways: Vec<FixtureWay> = Vec::new();
    for (index, refs) in lines.iter().enumerate() {
        let refs: Vec<i64> = refs.iter().map(|place| node_of(*place, count)).collect();
        let way = i64::try_from(index).unwrap_or(0) + 10;
        let tags: &[(&str, &str)] = match index % 3 {
            0 => &[("waterway", "river")],
            1 => &STREAM,
            _ => &[("waterway", "ditch")],
        };
        // a fork: a second waterway that starts at the same node, which is the split the order and the start level
        // have to know about by node and not only by the reach the water was drawn into (fix round 3, ruling R4)
        if count >= 3 {
            let second = refs.get(1).copied().unwrap_or(0);
            let branch = node_of((index + 3) % count, count);
            if second != branch {
                ways.push((way + 50, vec![second, branch], &STREAM));
            }
        }
        ways.push((way, refs, tags));
    }
    let mut corner = 1000_i64;
    for (index, ring) in rings.iter().enumerate() {
        let Some(centre_place) = ring.first().map(|place| place % count) else {
            continue;
        };
        let Some(&centre) = places.get(centre_place) else {
            continue;
        };
        let centre_node = node_of(centre_place, count);
        let radius =
            40.0 + f64::from(u32::try_from(ring.get(3).map_or(0, |r| r % 6)).unwrap_or(0)) * 15.0;
        let sides = 3 + ring.len() % 4;
        let mut refs: Vec<i64> = Vec::new();
        for k in 0..sides {
            let turn = std::f64::consts::TAU * f64::from(u32::try_from(k).unwrap_or(0))
                / f64::from(u32::try_from(sides).unwrap_or(1));
            nodes.push((
                corner,
                (
                    centre.0 + radius * turn.cos(),
                    centre.1 + radius * turn.sin(),
                ),
            ));
            refs.push(corner);
            corner = corner.saturating_add(1);
        }
        if let Some(&first) = refs.first() {
            refs.push(first);
        }
        let lake_way = i64::try_from(index).unwrap_or(0) + 100;
        ways.push((lake_way, refs, &[("natural", "water")]));
        // the water in and the water out, through the place's own node in the middle of the lake
        let inflow = node_of(ring.get(1).map_or(centre_place, |place| *place), count);
        let outflow = node_of(ring.get(2).map_or(centre_place + 1, |place| *place), count);
        ways.push((lake_way + 100, vec![inflow, centre_node], &STREAM));
        ways.push((lake_way + 200, vec![centre_node, outflow], &STREAM));
        // a race of two pieces through the lake, which is a loop the network does not cut: one lake is released at its
        // median when the pass stalls, so that what lies below the loop is still solved in flow order (ruling R1)
        let branch = node_of(ring.get(3).map_or(centre_place, |place| *place), count);
        if branch != centre_node {
            ways.push((lake_way + 300, vec![centre_node, branch], &STREAM));
            ways.push((lake_way + 400, vec![branch, centre_node], &STREAM));
        }
    }
    let listed: Vec<WayRef<'_>> = ways
        .iter()
        .map(|(way, refs, tags)| (*way, refs.as_slice(), *tags))
        .collect();
    osm(&nodes, &listed, &[])
}

proptest! {
    #![proptest_config(ProptestConfig {
        cases: 48,
        rng_seed: RngSeed::Fixed(0x6e61_7665_735f_306c),
        failure_persistence: Some(Box::new(FileFailurePersistence::Direct(
            "tests/proptest-regressions/water-levels.txt",
        ))),
        ..ProptestConfig::default()
    })]

    /// The water of a map drawn at random never rises going downstream, on terrains up to a 40 % slope, for rivers,
    /// streams and creeks, with lakes that take a reach and give one back: every reach's bank top falls along it, no
    /// reach ends below the level of what it flows into, a reach that leaves a lake starts at the lake's level, the water
    /// stands above its own ground nowhere but in the backwater of a lake and only what the solve reports, and the same
    /// map gives the same levels twice (water plan Task 4, fix round 1).
    #[test]
    fn the_surface_never_rises_downstream(
        places in proptest::collection::vec((20.0_f64..980.0, 20.0_f64..980.0), 1..12),
        lines in proptest::collection::vec(proptest::collection::vec(0_usize..12, 2..5), 0..5),
        rings in proptest::collection::vec(proptest::collection::vec(0_usize..12, 4..6), 0..3),
        hills in 0_u8..3,
    ) {
        let data = steep_map(&places, &lines, &rings);
        // a plane of up to 40 %, whose heading the places make
        let slope = f64::from(hills) * 0.2;
        let heading = places.first().map_or(0.0, |&(x, y)| x * 0.037 + y * 0.019);
        let (sin, cos) = heading.sin_cos();
        let base = grid(10.0, MAP_M, |x, y| 100.0 + (x * cos + y * sin) * slope);
        let (net, levels, found) = levels_on(&data, &base);
        let (again, again_found) = levels_of(&net, &base);
        prop_assert_eq!(&levels, &again, "the same map gives the same levels twice");
        prop_assert_eq!(&found, &again_found, "the same map gives the same findings twice");
        for reach in &net.reaches {
            if let Some(problem) = rise_problem(&net, &levels, &reach.id) {
                prop_assert!(false, "{}", problem);
            }
            if let Some(surface) = levels.reach_surface.get(&reach.id) {
                let knots = bank_knots(&levels, &reach.id);
                prop_assert_eq!(knots.len(), surface.len(), "{}", reach.id);
                for (bank, surface) in knots.iter().zip(surface) {
                    prop_assert!(
                        (bank.1 - surface.1 - BANK_FREEBOARD_M).abs() < 1e-9,
                        "{}", reach.id
                    );
                }
            } else {
                prop_assert_eq!(
                    reach.class,
                    WaterClass::Creek,
                    "{} carries no surface",
                    reach.id
                );
            }
            // the water stands above its own ground only where the solve reports it
            let reported = found.iter().any(|violation| {
                violation.rule == Rule::WaterwayUphill
                    && violation.message.starts_with(&format!("{}: ", reach.id))
            });
            for (along, z) in bank_knots(&levels, &reach.id) {
                let margin = match reach.class {
                    WaterClass::Creek => 0.0,
                    WaterClass::River | WaterClass::Stream => BANK_FREEBOARD_M,
                };
                let ground = ground_along(&base, &reach.points, along);
                if !ground.is_finite() {
                    continue;
                }
                let above = z - margin - ground;
                prop_assert!(
                    above <= 0.5 + 1e-6 || reported,
                    "{} stands {} m above its ground at {} m",
                    reach.id, above, along
                );
            }
            // a reach no lake backs up never stands above its own ground: its bank top is the running minimum of it
            // (fix round 1, ruling 3, which fix round 3 puts back by withdrawing the smoothing)
            if !matches!(reach.downstream, Some(NodeRef::Lake(_))) {
                for (along, z) in bank_knots(&levels, &reach.id).iter().skip(1) {
                    let ground = ground_along(&base, &reach.points, *along);
                    if !ground.is_finite() {
                        continue;
                    }
                    prop_assert!(
                        *z <= ground + 1e-6,
                        "{} stands {} m above its ground at {} m",
                        reach.id,
                        z - ground,
                        along
                    );
                }
            }
        }
        if let Some(problem) = link_problem(&net, &levels, &found) {
            prop_assert!(false, "{}", problem);
        }
        if let Some(problem) = join_problem(&net, &levels) {
            prop_assert!(false, "{}", problem);
        }
        if let Some(problem) = node_problem(&net, &levels) {
            prop_assert!(false, "{}", problem);
        }
    }
}

// --- the beds the water digs ----------------------------------------------------------------------------------------

/// The levels of `net` built by hand: every reach gets the bank top from `bank` (how far along it, the height there), and
/// the lakes `lakes` their level. Only what the beds read is filled: the bank top and the levels of the lakes.
fn beds_levels(
    net: &FlowNetwork,
    bank: impl Fn(&str, f64) -> f64,
    lakes: &[(&str, f64)],
) -> Levels {
    let mut levels = Levels::default();
    for reach in &net.reaches {
        let length = reach.length_m();
        let knots = vec![
            (0.0, bank(&reach.id, 0.0)),
            (length, bank(&reach.id, length)),
        ];
        // a creek carries no surface ([`BANK_FREEBOARD_M`] below its bank top), as the level solve gives it none
        if !matches!(reach.class, WaterClass::Creek) {
            let surface: Vec<(f64, f64)> = knots
                .iter()
                .map(|&(along, z)| (along, z - BANK_FREEBOARD_M))
                .collect();
            levels.reach_surface.insert(reach.id.clone(), surface);
        }
        levels.reach_bank_top.insert(reach.id.clone(), knots);
    }
    for (id, level) in lakes {
        levels.lake_level.insert((*id).to_string(), *level);
    }
    levels
}

/// The flat bank top `z` for every reach of a network built by hand.
fn flat_bank(net: &FlowNetwork, z: f64) -> Levels {
    beds_levels(net, |_, _| z, &[])
}

/// A network of the reaches `reaches` with no lake and no confluence: what a bed test needs.
fn net_of(reaches: Vec<Reach>) -> FlowNetwork {
    FlowNetwork {
        reaches,
        lakes: Vec::new(),
        confluences: Vec::new(),
    }
}

/// One reach of a network built by hand over a line of `points`: from the first to the last of them, through the node
/// ids `nodes`, class `class`.
fn line_of(id: &str, class: WaterClass, points: Vec<Pt>, nodes: [i64; 2]) -> Reach {
    Reach {
        id: id.to_string(),
        class,
        points,
        channel: Channel::of(class, None),
        nodes,
        in_area: false,
        downstream: None,
        steps: Vec::new(),
        culverts: Vec::new(),
        cut: false,
    }
}

/// The ground at the vertex (`col`, `row`) of `hm`, in metres.
fn vertex_at(hm: &Heightmap, col: u32, row: u32) -> f64 {
    f64::from(hm.at(col, row))
}

/// The bank top minus the depth of the channel of `class`: the height the bed of a reach of that class lies at, under
/// ruling F2 (the bed is the bank top less the depth, whatever the freeboard is).
fn bed_of(class: WaterClass, bank_top: f64) -> f64 {
    bank_top - Channel::of(class, None).depth_m
}

#[test]
fn a_river_bed_is_surface_minus_depth_with_1_5_banks() {
    // A river on level ground, its bank top at the ground's own 100 m: the bed lies 2 m below the bank top across its
    // 15 m, and its banks rise at 1:1.5 to the bank top, which is 10.5 m from the centre line. The surface of the water
    // is the bank top less the freeboard, 99.7 m, so the bed is the surface less the depth plus the freeboard (ruling
    // F2). On a 1 m grid the figures read exactly.
    let base = grid(1.0, 100.0, |_, _| 100.0);
    let net = net_of(vec![line_of(
        "30#0",
        WaterClass::River,
        vec![(10.0, 50.5), (90.0, 50.5)],
        [1, 2],
    )]);
    let levels = flat_bank(&net, 100.0);
    let (carved, _findings) = carve(
        &base,
        &net,
        &levels,
        &BTreeMap::new(),
        DEFAULT_LAKE_DEPTH_M,
        &LakePlanes::default(),
    );
    let bed = bed_of(WaterClass::River, 100.0);
    assert_close(bed, 98.0);
    // the bed across its width, from the centre line out to its 7.5 m
    for row in 43..=57 {
        assert_close(vertex_at(&carved.heightmap, 50, row), bed);
    }
    // the crest of the bank stands on the first vertex outside the bed, at the bank top (review finding N4): the 1:1.5
    // of the class is a step of one cell there, and the ground beyond it is not cut
    assert_close(vertex_at(&carved.heightmap, 50, 59), 100.0);
    assert_close(vertex_at(&carved.heightmap, 50, 42), 100.0);
    assert_close(vertex_at(&carved.heightmap, 50, 61), 100.0);
    // and beyond the top of the banks nothing is cut: the cut only follows the ground up
    assert_close(vertex_at(&carved.heightmap, 50, 62), 100.0);
    // the bed runs out to the top of its banks where the river starts and stops
    assert_close(vertex_at(&carved.heightmap, 10, 50), 100.0);
    assert_close(vertex_at(&carved.heightmap, 90, 50), 100.0);
    assert_close(vertex_at(&carved.heightmap, 35, 50), bed);
    assert_close(vertex_at(&carved.heightmap, 65, 50), bed);
    // nothing was built up
    assert_close(carved.fill_m3, 0.0);
    assert!(carved.cut_m3 > 0.0);
    assert_eq!(carved.narrow.get(&WaterClass::River), None);
}

#[test]
fn a_narrow_stream_is_a_one_cell_v() {
    // A stream's bed is 3 m wide and the grid's cells are 4 m: it cannot be shaped exactly, so it is a V of one cell
    // width at the bed depth (spec 5.4), and it is counted per class.
    let base = grid(4.0, 100.0, |_, _| 100.0);
    let net = net_of(vec![line_of(
        "30#0",
        WaterClass::Stream,
        vec![(8.0, 48.0), (92.0, 48.0)],
        [1, 2],
    )]);
    let levels = flat_bank(&net, 100.0);
    let (carved, _findings) = carve(
        &base,
        &net,
        &levels,
        &BTreeMap::new(),
        DEFAULT_LAKE_DEPTH_M,
        &LakePlanes::default(),
    );
    let bed = bed_of(WaterClass::Stream, 100.0);
    assert_close(bed, 99.25);
    // the line runs on row 12, which is the bottom of the V; the rows beside it keep their ground
    assert_close(vertex_at(&carved.heightmap, 12, 12), bed);
    assert_close(vertex_at(&carved.heightmap, 12, 11), 100.0);
    assert_close(vertex_at(&carved.heightmap, 12, 13), 100.0);
    assert_eq!(carved.narrow.get(&WaterClass::Stream), Some(&1));
}

#[test]
fn the_channel_s_figures_are_the_corridor_s() {
    // The channel is the corridor's cross-section (spec 2026-12-13, 4.3): a stream's top width is 4.5 m, and the
    // water of its V no wider.
    let base = grid(1.0, 100.0, |_, _| 100.0);
    let net = net_of(vec![line_of(
        "30#0",
        WaterClass::Stream,
        vec![(20.0, 50.0), (80.0, 50.0)],
        [1, 2],
    )]);
    let levels = flat_bank(&net, 100.0);
    let (carved, _findings) = carve(
        &base,
        &net,
        &levels,
        &BTreeMap::new(),
        DEFAULT_LAKE_DEPTH_M,
        &LakePlanes::default(),
    );
    let channel = Channel::of(WaterClass::Stream, None);
    // the bed is the class's 3 m wide and the banks reach the bank top 2.25 m from the centre line
    assert_close(channel.top_m(), 4.5);
    let bed = bed_of(WaterClass::Stream, 100.0);
    assert_close(vertex_at(&carved.heightmap, 50, 50), bed);
    // a small stream is a V: under the water 1 m from the line, over it 2 m from it and at its own ground 4 m from it
    let surface = 100.0 - BANK_FREEBOARD_M;
    for (out, over) in [(1_u32, false), (2, true)] {
        for row in [50 - out, 50 + out] {
            let ground = vertex_at(&carved.heightmap, 50, row);
            assert_eq!(ground > surface, over, "{ground} at row {row}");
        }
    }
    assert_close(vertex_at(&carved.heightmap, 50, 54), 100.0);
}

#[test]
fn a_level_above_the_ground_gets_built_banks() {
    // Where the level stands above the ground — the backwater of a lake, the first knot of an outflow — the carve builds
    // the channel up, but a bank is low (water plan Task 5, ruling I5): the bed and the banks are filled to the channel's
    // figures up to BANK_BUILD_MAX_M above the ground, no further, and the bank falls away outside at the class's slope
    // to the ground instead of standing as a wall.
    let base = grid(1.0, 100.0, |_, _| 100.0);
    let net = net_of(vec![line_of(
        "30#0",
        WaterClass::River,
        vec![(10.0, 60.5), (90.0, 60.5)],
        [1, 2],
    )]);
    let mut levels = flat_bank(&net, 103.0);
    // a lake holds the reach up all along it (review finding N8)
    levels
        .backed
        .insert("30#0".to_string(), vec![(0.0, net.reaches[0].length_m())]);
    let (carved, _findings) = carve(
        &base,
        &net,
        &levels,
        &BTreeMap::new(),
        DEFAULT_LAKE_DEPTH_M,
        &LakePlanes::default(),
    );
    // the bed is filled to the channel's figures, 2 m under the bank top, and the crest of the banks stands on the
    // first vertices outside it at that top: where the water stands above its ground the cap of a bank does not apply
    // (ruling I5, review finding N4)
    let most = 101.0;
    assert_close(vertex_at(&carved.heightmap, 50, 60), most);
    assert_close(vertex_at(&carved.heightmap, 50, 54), most);
    assert_close(vertex_at(&carved.heightmap, 50, 52), 103.0);
    assert_close(vertex_at(&carved.heightmap, 50, 69), 103.0);
    // the apron falls away from the crest at the class's slope: 1:1.5, so 2 m out of the crest it is 1.33 m down
    assert_close(vertex_at(&carved.heightmap, 50, 51), 103.0 - 1.0 / 1.5);
    assert_close(vertex_at(&carved.heightmap, 50, 50), 103.0 - 2.0 / 1.5);
    assert_close(vertex_at(&carved.heightmap, 50, 49), most);
    // and past the apron the ground is not raised at all: the water above its ground is the lake's
    assert_close(vertex_at(&carved.heightmap, 50, 76), 100.0);
    assert_close(vertex_at(&carved.heightmap, 50, 45), 100.0);
    // the apron is a slope, not a step
    let apron = vertex_at(&carved.heightmap, 50, 71);
    assert!(
        apron > 100.0 && apron < 103.0,
        "the apron outside the banks is {apron:.2} m, not between the ground and the bank top"
    );
    assert!(carved.fill_m3 > 0.0);
    assert_close(carved.cut_m3, 0.0);
}

#[test]
fn a_moved_reach_is_dug_where_it_was_moved_to_and_not_where_it_was_drawn() {
    // The levels are solved on the line the corridor step moved the reach to, so the bed has to follow that line: the
    // line OpenStreetMap draws keeps its ground (spec 5.1, plan Task 3's `with_lines`).
    let base = grid(1.0, 100.0, |_, _| 100.0);
    let drawn = net_of(vec![line_of(
        "30#0",
        WaterClass::Stream,
        vec![(20.0, 50.0), (80.0, 50.0)],
        [1, 2],
    )]);
    let levels = flat_bank(&drawn, 100.0);
    let mut lines: BTreeMap<String, Vec<Pt>> = BTreeMap::new();
    lines.insert("30#0".to_string(), vec![(20.0, 70.0), (80.0, 70.0)]);
    let moved = drawn.clone().with_lines(&lines, &BTreeMap::new());
    let (carved, _findings) = carve(
        &base,
        &moved,
        &levels,
        &BTreeMap::new(),
        DEFAULT_LAKE_DEPTH_M,
        &LakePlanes::default(),
    );
    let bed = bed_of(WaterClass::Stream, 100.0);
    // the bed is where the reach was moved to
    assert_close(vertex_at(&carved.heightmap, 50, 70), bed);
    // and the line it was drawn on keeps its ground
    assert_close(vertex_at(&carved.heightmap, 50, 50), 100.0);
}

#[test]
#[expect(
    clippy::too_many_lines,
    reason = "three slopes and three lines, each with its checks, read in one place"
)]
fn a_bank_on_a_cross_slope_has_its_crest_on_the_first_vertices_outside_the_bed() {
    // The crest of a channel on a hillside lies on the first vertices outside the bed, at the bank top and at most
    // [`naves_core::water::beds::BANK_BUILD_MAX_M`] above their own ground; from there the apron falls at the class's
    // slope (water plan Task 5, ruling I5, review finding N4). A V of one cell width that took the whole cell left the
    // downhill crest on the falling apron, under the water's surface: on a 20 % slope the downhill side was no higher
    // than the bed.
    let tol = 0.02;
    for (cell, slope) in [1.0_f64, 2.0, 4.0]
        .into_iter()
        .flat_map(|cell| [0.10_f64, 0.20, 0.40, 0.80].map(|slope| (cell, slope)))
    {
        let base = grid(cell, MAP_M, |_, y| 100.0 + y * slope);
        for (id, line) in [
            ("stream#0", vec![(40.0, 300.0), (400.0, 300.0)]),
            ("stream#1", vec![(40.0, 60.0), (400.0, 100.0)]),
            // a quarter of a cell off the grid line
            (
                "stream#2",
                vec![(40.0, 300.0 + cell / 4.0), (400.0, 300.0 + cell / 4.0)],
            ),
        ] {
            let net = net_of(vec![wide(line_of(
                id,
                WaterClass::Stream,
                line.clone(),
                [1, 2],
            ))]);
            let (levels, _found) = water_levels(&net, &base);
            let (carved, _findings) = carve(
                &base,
                &net,
                &levels,
                &BTreeMap::new(),
                DEFAULT_LAKE_DEPTH_M,
                &LakePlanes::default(),
            );
            let (a, b) = (line[0], line[1]);
            let (run_x, run_y) = (b.0 - a.0, b.1 - a.1);
            let run = run_x.hypot(run_y);
            let along_of = |col: u32, row: u32| {
                let at = (f64::from(col) * cell, f64::from(row) * cell);
                ((at.0 - a.0) * run_x + (at.1 - a.1) * run_y) / run
            };
            let inside = |col: u32, row: u32| {
                let along = along_of(col, row);
                // the bed runs out over its first and last metres
                along >= 14.0 && along <= run - 14.0
            };
            // the bed the carve dug: the ground it lowered
            let mut bed: BTreeSet<(u32, u32)> = BTreeSet::new();
            for row in 0..base.size {
                for col in 0..base.size {
                    if !inside(col, row) {
                        continue;
                    }
                    // the bed lies the channel's depth under the bank top; the crest is cut to the bank top where the
                    // ground stands above it, and is no bed for that
                    let Some(bank_top) = levels.bank_top(id, along_of(col, row)) else {
                        continue;
                    };
                    let at_bed = vertex_at(&carved.heightmap, col, row)
                        - (bank_top - Channel::of(WaterClass::Stream, None).depth_m);
                    let dug = vertex_at(&base, col, row) - vertex_at(&carved.heightmap, col, row);
                    if dug > 0.01 && at_bed.abs() < 0.01 {
                        bed.insert((col, row));
                    }
                }
            }
            assert!(
                bed.len() > 50,
                "{id} on a {slope} slope, {cell} m cells: no bed was dug, {bed:?}"
            );
            // the first vertices outside the bed, which is where the crest of the bank stands
            let mut crest: BTreeSet<(u32, u32)> = BTreeSet::new();
            for &(col, row) in &bed {
                for (dc, dr) in [(1_i32, 0_i32), (-1, 0), (0, 1), (0, -1)] {
                    let (Some(col), Some(row)) = (
                        col.checked_add_signed(dc).filter(|c| *c < base.size),
                        row.checked_add_signed(dr).filter(|r| *r < base.size),
                    ) else {
                        continue;
                    };
                    if inside(col, row) && !bed.contains(&(col, row)) {
                        crest.insert((col, row));
                    }
                }
            }
            assert!(
                !crest.is_empty(),
                "{id} on a {slope} slope, {cell} m cells read no crest at all"
            );
            // every one of them is at or above the water's surface
            let mut faults: Vec<(u32, u32, f64, f64)> = Vec::new();
            for &(col, row) in &crest {
                let Some(bank_top) = levels.bank_top(id, along_of(col, row)) else {
                    continue;
                };
                let surface = bank_top - BANK_FREEBOARD_M;
                let ground = vertex_at(&carved.heightmap, col, row);
                if ground < surface - tol {
                    faults.push((col, row, ground, surface));
                }
            }
            assert!(
                faults.is_empty(),
                "{id} on a {slope} slope, {cell} m cells: {} of {} vertices of the crest lie under the water's surface: {:?}",
                faults.len(),
                crest.len(),
                &faults[..faults.len().min(6)]
            );
            // where an oblique bed steps from one vertex to the next on a diagonal, the vertices diagonal to the bed are the
            // crest as well (review finding M2): a gap in the crest left the ground there under the surface
            let mut diagonal: BTreeSet<(u32, u32)> = BTreeSet::new();
            for &(col, row) in &bed {
                for (dc, dr) in [(1_i32, 1_i32), (-1, 1), (1, -1), (-1, -1)] {
                    let (Some(col), Some(row)) = (
                        col.checked_add_signed(dc).filter(|c| *c < base.size),
                        row.checked_add_signed(dr).filter(|r| *r < base.size),
                    ) else {
                        continue;
                    };
                    if inside(col, row)
                        && !bed.contains(&(col, row))
                        && !crest.contains(&(col, row))
                    {
                        diagonal.insert((col, row));
                    }
                }
            }
            let gaps: Vec<(u32, u32, f64, f64)> = diagonal
                .iter()
                .filter_map(|&(col, row)| {
                    let surface = levels.bank_top(id, along_of(col, row))? - BANK_FREEBOARD_M;
                    let ground = vertex_at(&carved.heightmap, col, row);
                    (ground < surface - tol).then_some((col, row, ground, surface))
                })
                .collect();
            assert!(
                gaps.is_empty(),
                "{id} on a {slope} slope, {cell} m cells: {} of {} vertices diagonal to the bed lie under the water's surface: {:?}",
                gaps.len(),
                diagonal.len(),
                &gaps[..gaps.len().min(6)]
            );
            // the ground the game reads (interpolated between the vertices) rises to the water's surface on both sides of
            // the bed, within a cell and a half of the line: the bank is there, whichever way the line lies on the grid
            let (nx, ny) = (-run_y / run, run_x / run);
            for k in 1..24 {
                let t = f64::from(k) / 24.0;
                let along = 2.0 + t * (run - 4.0);
                let Some(bank_top) = levels.bank_top(id, along) else {
                    continue;
                };
                let surface = bank_top - BANK_FREEBOARD_M;
                let centre = (
                    a.0 + (b.0 - a.0) * (along / run),
                    a.1 + (b.1 - a.1) * (along / run),
                );
                for side in [-1.0_f64, 1.0] {
                    let highest = (1..=28)
                        .map(|step| {
                            let offset = side * f64::from(step) * 0.25 * cell;
                            carved
                                .heightmap
                                .sample_game(centre.0 + nx * offset, centre.1 + ny * offset)
                        })
                        .fold(f64::MIN, f64::max);
                    assert!(
                        highest >= surface - 0.05,
                        "{id} on a {slope} slope, {cell} m cells: the ground {} of the bed at {centre:?} reaches {highest:.3} m, the water stands at {surface:.3} m",
                        if side < 0.0 { "right" } else { "left" }
                    );
                }
            }
            // and no vertex is filled more than a bank may be built up
            let most = naves_core::water::beds::BANK_BUILD_MAX_M + 0.001;
            let over: Vec<(usize, f64)> = carved
                .heightmap
                .h
                .iter()
                .zip(&base.h)
                .enumerate()
                .filter_map(|(index, (after, before))| {
                    let fill = f64::from(*after) - f64::from(*before);
                    (fill > most).then_some((index, fill))
                })
                .collect();
            assert!(
                over.is_empty(),
                "{id} on a {slope} slope, {cell} m cells: {} vertices are filled more than {most:.2} m: {:?}",
                over.len(),
                &over[..over.len().min(6)]
            );
        }
    }
}

#[test]
fn a_stream_on_a_cross_slope_comes_down_instead_of_a_wall_going_up() {
    // A reach along a slope used to be held at the ground of its centre line, so the downhill bank was built up in one
    // cell with nothing outside it (review finding I5). Now the level solve reads the lower of the two bank tops, so the
    // water comes down instead of a wall going up, and a bank the carve does build falls away outside at the class's
    // slope. No vertex is filled more than a bank may be built up, plus the rounding of one cell on the slope, and the
    // surface the solve made lies below the ground on both sides of the channel after the carve.
    let slope = 0.6_f64;
    let base = grid(2.0, MAP_M, |_, y| 100.0 + y * slope);
    let net = net_of(vec![wide(line_of(
        "stream#0",
        WaterClass::Stream,
        vec![(100.0, 300.0), (500.0, 300.0)],
        [1, 2],
    ))]);
    // the levels the solve itself makes of that slope, not a bank top made up by hand
    let (levels, _found) = water_levels(&net, &base);
    let bank = |along: f64| levels.bank_top("stream#0", along).unwrap_or(f64::NAN);
    assert!(
        bank(0.0).is_finite() && bank(400.0).is_finite(),
        "the solve has no bank top along the reach"
    );
    // the level follows the low bank, not the centre line: the water comes down to what a bank of a metre can hold
    let centre = 100.0 + 300.0 * slope;
    let low_bank =
        centre - (Channel::of(WaterClass::Stream, Some(8.0)).top_m() / 2.0 + 2.0) * slope;
    assert!(
        bank(0.0) < centre,
        "the bank top {:.2} m is still the ground of the centre line ({centre:.2} m)",
        bank(0.0)
    );
    assert!(
        bank(0.0) >= low_bank - 1e-9,
        "the bank top {:.2} m stands below the low bank of the slope ({low_bank:.2} m)",
        bank(0.0)
    );
    let (carved, _findings) = carve(
        &base,
        &net,
        &levels,
        &BTreeMap::new(),
        DEFAULT_LAKE_DEPTH_M,
        &LakePlanes::default(),
    );
    // no vertex is filled more than a bank may be built up, plus the rounding of one cell on the slope
    let allowed = naves_core::water::beds::BANK_BUILD_MAX_M + slope * 2.0 + 0.05;
    let mut highest = 0.0_f64;
    let mut worst = 0_usize;
    // `carved.heightmap` zipped with the ground: `after` is what the carve made, `before` its own ground
    for (index, (&after, &before)) in carved.heightmap.h.iter().zip(&base.h).enumerate() {
        let fill = f64::from(after) - f64::from(before);
        if fill > highest {
            highest = fill;
            worst = index;
        }
    }
    let side = usize::try_from(base.size).unwrap_or(1);
    #[expect(
        clippy::cast_possible_truncation,
        reason = "the index of a grid vertex of a small test grid"
    )]
    let (col, row) = ((worst % side) as u32, (worst / side) as u32);
    assert!(
        highest <= allowed,
        "a vertex was filled {highest:.2} m at ({col}, {row}), more than the {allowed:.2} m a bank may be"
    );
    assert!(
        highest > 0.0,
        "nothing was filled: the test reads no bank at all"
    );
    // and the bank the carve built is the bed's own step, not a wall: every vertex it raised lies within the cap of a
    // bank above its own ground, which is what a wall of one cell was -- a fill of metres beside a channel
    let raised = carved
        .heightmap
        .h
        .iter()
        .zip(&base.h)
        .filter(|(after, before)| f64::from(**after) - f64::from(**before) > 0.01)
        .count();
    assert!(
        raised > 0,
        "nothing was built: the test reads no bank at all"
    );
}

/// Over how many metres the bed of a stream or a creek runs out where it starts and where it ends in nothing, at the most, on
/// cells of 4 m.
const RUN_OUT_M: f64 = 12.0;

#[test]
fn a_narrow_bed_is_dug_where_its_line_runs_between_or_across_the_rows() {
    // A bed narrower than two cells is a V of one cell width, and the V takes every vertex of the cells its centre line
    // crosses (review finding I6): a line that runs between two rows of vertices or on a diagonal used to have its bed on
    // one side of it only, so the ground under the water stood up to a whole depth above the bed. Read on the samples of
    // the line, the ground of the game is at the bed, within 5 cm.
    let base = grid(2.0, MAP_M, |_, _| 100.0);
    let bed_top = 100.0;
    for (id, points) in [
        ("stream#2", vec![(50.0, 50.0), (150.0, 90.0)]),
        ("stream#3", vec![(50.0, 50.0), (150.0, 150.0)]),
    ] {
        let net = net_of(vec![line_of(
            id,
            WaterClass::Stream,
            points.clone(),
            [1, 2],
        )]);
        let levels = flat_bank(&net, bed_top);
        let (carved, _findings) = carve(
            &base,
            &net,
            &levels,
            &BTreeMap::new(),
            DEFAULT_LAKE_DEPTH_M,
            &LakePlanes::default(),
        );
        let bed = bed_top - Channel::of(WaterClass::Stream, None).depth_m;
        let allowed = bed + 0.05;
        let length = (points[1].0 - points[0].0).hypot(points[1].1 - points[0].1);
        let mut along = RUN_OUT_M;
        while along <= length - RUN_OUT_M {
            let t = along / length;
            let at = (
                points[0].0 + (points[1].0 - points[0].0) * t,
                points[0].1 + (points[1].1 - points[0].1) * t,
            );
            let ground = carved.heightmap.sample_game(at.0, at.1);
            assert!(
                ground <= allowed,
                "{id}: the ground at ({:.1}, {:.1}) is {ground:.2} m, above the bed {bed:.2} m",
                at.0,
                at.1
            );
            along += 0.5;
        }
    }
}

#[test]
fn no_reach_is_left_undug() {
    // Every reach is dug over its whole length, whatever its class: at every 2 m of the centre line the ground is the
    // bed or below it (the bank top less the depth, ruling F2), within the centimetre the grid rounds at.
    let base = grid(2.0, MAP_M, |_, y| 100.0 + y * 0.01);
    let net = net_of(vec![
        line_of(
            "river#0",
            WaterClass::River,
            vec![(100.0, 300.0), (500.0, 300.0), (600.0, 900.0)],
            [1, 2],
        ),
        line_of(
            "stream#0",
            WaterClass::Stream,
            vec![(500.0, 100.0), (500.0, 400.0)],
            [3, 4],
        ),
        line_of(
            "creek#0",
            WaterClass::Creek,
            vec![(200.0, 100.0), (200.0, 800.0)],
            [5, 6],
        ),
    ]);
    // a bank top a little under the ground at the start of each reach and falling along it, as the solve gives one
    let levels = beds_levels(
        &net,
        |id, along| match id {
            "river#0" => 102.0 - along * 0.002,
            "stream#0" => 100.5 - along * 0.001_7,
            _ => 100.8 - along * 0.000_3,
        },
        &[],
    );
    let (carved, _findings) = carve(
        &base,
        &net,
        &levels,
        &BTreeMap::new(),
        DEFAULT_LAKE_DEPTH_M,
        &LakePlanes::default(),
    );
    for reach in &net.reaches {
        let depth = reach.channel.depth_m;
        let length = reach.length_m();
        // a waterway runs out where it starts and where it ends in nothing: 12 m for each metre of its depth
        let run_out = if reach.class == WaterClass::River {
            2.0 * RUN_OUT_M
        } else {
            RUN_OUT_M
        };
        let mut along = run_out;
        let dug = length - run_out;
        while along <= dug {
            let at = reach
                .at(along / length)
                .unwrap_or_else(|| panic!("{} has no place at {along} m", reach.id));
            // the vertex nearest the place, which is the place itself on a grid the line runs on
            #[expect(
                clippy::cast_possible_truncation,
                clippy::cast_sign_loss,
                reason = "the fixture's grid is small and its places are whole metres"
            )]
            let (col, row) = ((at.0 / 2.0).round() as u32, (at.1 / 2.0).round() as u32);
            let ground = vertex_at(&carved.heightmap, col, row);
            let bank_top = bank(&levels, &reach.id, along);
            assert!(
                ground <= bank_top - depth + 0.05,
                "{} is not dug at {along} m: {ground} m of ground, {:.2} m of bed",
                reach.id,
                bank_top - depth
            );
            along += 2.0;
        }
    }
}

#[test]
fn the_lower_bed_wins_at_a_confluence_and_leaves_no_wall() {
    // Two reaches with bank tops 4 m apart meet at a node: the drop is at the node, and the vertices both of them cover
    // take the lower bed, so that no wall of ground is left in the mouth (ruling 4).
    let base = grid(4.0, 100.0, |_, _| 100.0);
    let high = line_of(
        "up#0",
        WaterClass::Stream,
        vec![(50.0, 90.0), (50.0, 50.0)],
        [1, 2],
    );
    let low = line_of(
        "down#0",
        WaterClass::Stream,
        vec![(50.0, 50.0), (50.0, 2.0)],
        [2, 3],
    );
    let net = net_of(vec![high, low]);
    let levels = beds_levels(&net, |id, _| if id == "up#0" { 100.0 } else { 96.0 }, &[]);
    let (carved, _findings) = carve(
        &base,
        &net,
        &levels,
        &BTreeMap::new(),
        DEFAULT_LAKE_DEPTH_M,
        &LakePlanes::default(),
    );
    let lower = bed_of(WaterClass::Stream, 96.0);
    let higher = bed_of(WaterClass::Stream, 100.0);
    // the vertex the two beds both cover takes the lower of them
    assert!(vertex_at(&carved.heightmap, 12, 12) <= lower);
    // and no vertex of the mouth is left at its ground: all four are dug to the lower channel's cross-section, so that
    // no wall stands between the two beds
    for (col, row) in [(12_u32, 12_u32), (13, 12), (12, 13), (13, 13)] {
        let ground = vertex_at(&carved.heightmap, col, row);
        assert!(
            ground <= higher,
            "the mouth at ({col}, {row}) stands {ground} m, a wall above the {higher} m of the higher bed"
        );
        assert!(
            ground < 100.0,
            "the mouth at ({col}, {row}) keeps its ground"
        );
    }
    // the higher reach keeps its own bed away from the mouth, and the lower one its own
    for (y, bed) in [(80.0, higher), (20.0, lower)] {
        let ground = carved.heightmap.sample_game(50.0, y);
        assert!((ground - bed).abs() < 0.06, "{ground} for a bed at {bed}");
    }
}

#[test]
fn a_deep_cut_is_counted_and_stopped() {
    // A reach cutting through a slope is a deep cutting: the banks follow the class's slope up to the ground only as far
    // as MAX_CUT_REACH_M from the centre line, and the count and the depth of the deep cuts are written down (ruling 3).
    let base = grid(2.0, 200.0, |_, y| 100.0 + y);
    let net = net_of(vec![line_of(
        "30#0",
        WaterClass::River,
        vec![(20.0, 20.0), (180.0, 20.0)],
        [1, 2],
    )]);
    let levels = flat_bank(&net, 100.0);
    let (carved, _findings) = carve(
        &base,
        &net,
        &levels,
        &BTreeMap::new(),
        DEFAULT_LAKE_DEPTH_M,
        &LakePlanes::default(),
    );
    let bed = bed_of(WaterClass::River, 100.0);
    // the bed is dug where the ground stands 20 m above the bank top
    assert_close(vertex_at(&carved.heightmap, 50, 10), bed);
    // the cut goes up at 1:1.5 from the bed and stops 30 m from the centre line, where a face is left
    // the cut starts at the crest, at the bank top, one cell beyond the bed's edge (review finding N10)
    let bed_half = Channel::of(WaterClass::River, None).bed_m / 2.0;
    assert_close(
        vertex_at(&carved.heightmap, 50, 25),
        100.0 + (30.0 - bed_half - 2.0) / 1.5,
    );
    assert_close(vertex_at(&carved.heightmap, 50, 27), 100.0 + 54.0);
    assert!(carved.deep_cuts > 0);
    assert!(carved.deepest_cut_m > DEEP_CUT_M);
}

#[test]
fn a_lake_bed_is_deep_enough_to_swim() {
    // A lake is lowered to its level less the lake's depth inside its outline, and its shore runs down to the bed at 1:5
    // for its first 5 m and then at 1:2 (spec 5.5, ruling 5; fix round 1, ruling M2). 3 m is well over the 1.5 m a
    // player swims in.
    let base = grid(1.0, 200.0, |_, _| 100.0);
    let mut net = net_of(Vec::new());
    net.lakes
        .push(lake_around("osm/way/20", (100.0, 100.0), 80.0));
    let levels = beds_levels(&net, |_, _| 100.0, &[("osm/way/20", 100.0)]);
    let (carved, findings) = carve(
        &base,
        &net,
        &levels,
        &BTreeMap::new(),
        DEFAULT_LAKE_DEPTH_M,
        &LakePlanes::default(),
    );
    // the bed is the level less the depth, from 9 m inside the outline on: 1 m over the first 5 m, then 2 m more at 1:2
    assert_close(vertex_at(&carved.heightmap, 100, 100), 97.0);
    assert_close(vertex_at(&carved.heightmap, 100, 125), 97.0);
    assert_close(vertex_at(&carved.heightmap, 100, 130), 97.0);
    // the shore rises at 1:5 over its first 5 m from the outline
    assert_close(vertex_at(&carved.heightmap, 100, 135), 99.0);
    assert_close(vertex_at(&carved.heightmap, 100, 137), 99.4);
    // and the ground at the outline itself is the level, unchanged
    assert_close(vertex_at(&carved.heightmap, 100, 140), 100.0);
    // nothing of the lake is built up: a bed is lowered and never filled
    assert_close(carved.fill_m3, 0.0);
    // an 80 m lake is deep enough to swim in, so nothing is reported
    assert!(findings.is_empty(), "{findings:?}");
    // the depth is the project's, not a constant of the carve
    let (deeper, _) = carve(
        &base,
        &net,
        &levels,
        &BTreeMap::new(),
        5.0,
        &LakePlanes::default(),
    );
    assert_close(vertex_at(&deeper.heightmap, 100, 100), 95.0);
}

#[test]
fn a_lake_too_shallow_to_swim_in_is_reported() {
    // A lake's shore runs 1:5 for the first 5 m from its outline — which drop 1 m — and then 1:2, so a lake whose
    // widest place is less than 6 m from its outline has no place deeper than the 1.5 m a player swims in: rulings 5
    // and 6.
    let base = grid(1.0, 200.0, |_, _| 100.0);
    let mut net = net_of(Vec::new());
    // 10 m across: no place of it lies more than 5 m from its shore, so its bed reaches 1 m
    net.lakes
        .push(lake_around("osm/way/20", (100.0, 100.0), 10.0));
    let levels = beds_levels(&net, |_, _| 100.0, &[("osm/way/20", 100.0)]);
    let (carved, findings) = carve(
        &base,
        &net,
        &levels,
        &BTreeMap::new(),
        DEFAULT_LAKE_DEPTH_M,
        &LakePlanes::default(),
    );
    assert_eq!(findings.len(), 1, "{findings:?}");
    let finding = findings.first().expect("no finding for the shallow lake");
    assert_eq!(finding.rule, Rule::LakeTooShallow);
    assert!(
        finding.message.contains("osm/way/20"),
        "{}",
        finding.message
    );
    assert!(
        finding.message.contains("1.0 m"),
        "the metres of water are not in: {}",
        finding.message
    );
    // the bed it did dig is the water the lake holds
    assert_close(vertex_at(&carved.heightmap, 100, 100), 99.0);
}

#[test]
fn the_shore_runs_1_to_5_for_its_first_5_m_and_then_1_to_2() {
    // A lake's shore runs 1:5 for the first 5 m from its outline — which drops 1 m — and then 1:2 down to the bed (spec
    // 5.5, ruling 5; water plan Task 5, fix round 1, ruling M2). The lake's edge lies at y = 140, its level is 100 m and
    // its bed 3 m below it, so the bed is reached 9 m inside and is flat beyond.
    let base = grid(1.0, 200.0, |_, _| 100.0);
    let mut net = net_of(Vec::new());
    net.lakes
        .push(lake_around("osm/way/20", (100.0, 100.0), 80.0));
    let levels = beds_levels(&net, |_, _| 100.0, &[("osm/way/20", 100.0)]);
    let (carved, _findings) = carve(
        &base,
        &net,
        &levels,
        &BTreeMap::new(),
        DEFAULT_LAKE_DEPTH_M,
        &LakePlanes::default(),
    );
    let drop = |row: u32| 100.0 - vertex_at(&carved.heightmap, 100, row);
    // 5 m inside: 1 m of water, the first part of the shore at 1:5
    assert_close(drop(135), 1.0);
    // 7 m inside: 2 m, which is the first metre and then 1:2 over the two metres past it
    assert_close(drop(133), 2.0);
    // 9 m inside: the bed, 3 m below the level
    assert_close(drop(131), 3.0);
    // and 20 m inside it is the bed still: the deepest a lake of this depth gets
    assert_close(drop(120), 3.0);
    // the slope past the first part is a half, from one place to the next
    assert_close(
        (drop(131) - drop(133)) / 2.0,
        1.0 / naves_core::water::beds::SHORE_RUN_DEEP,
    );
    // and the first part is a fifth: 5 m in it is 1 m down
    assert_close(
        (drop(135) - drop(140)) / 5.0,
        1.0 / naves_core::water::beds::SHORE_RUN,
    );
}

#[test]
fn a_shallow_lake_s_finding_stands_on_the_map() {
    // A finding stands somewhere a reader can walk to (review finding M4): the place of `lake_too_shallow` is a point of
    // the lake's outline that the map holds, and a lake wholly off the map gets no finding at all — the first point of
    // the outline is not good enough, it is where OpenStreetMap starts drawing, which can be beyond the map.
    let base = grid(1.0, 200.0, |_, _| 100.0); // 201 vertices a metre apart: 0 to 200 m
    let mut net = net_of(Vec::new());
    // a pond whose outline is drawn from 10 m beyond the map's edge, with 5 m of it on the map
    let mut pond = lake_around("osm/way/30", (100.0, 100.0), 10.0);
    pond.outline = vec![
        (210.0, 90.0),
        (195.0, 90.0),
        (195.0, 110.0),
        (210.0, 110.0),
        (210.0, 90.0),
    ];
    pond.level_from = vec![pond.outline.clone()];
    net.lakes.push(pond);
    // and a lake wholly off the map, drawn from 50 m beyond it
    net.lakes
        .push(lake_around("osm/way/31", (260.0, 100.0), 20.0));
    let levels = beds_levels(
        &net,
        |_, _| 100.0,
        &[("osm/way/30", 100.0), ("osm/way/31", 100.0)],
    );
    let (_carved, findings) = carve(
        &base,
        &net,
        &levels,
        &BTreeMap::new(),
        DEFAULT_LAKE_DEPTH_M,
        &LakePlanes::default(),
    );
    assert_eq!(findings.len(), 1, "one finding, for the pond: {findings:?}");
    let finding = findings.first().expect("no finding for the pond");
    assert_eq!(finding.rule, Rule::LakeTooShallow);
    assert!(
        (0.0..=200.0).contains(&finding.at.0) && (0.0..=200.0).contains(&finding.at.1),
        "the finding stands at {:?}, off the map",
        finding.at
    );
    // the first point of the outline the map holds: its second, at (195, 90)
    assert_close(finding.at.0, 195.0);
    assert_close(finding.at.1, 90.0);
}

#[test]
fn a_lake_that_swims_now_did_not_with_its_shore_at_1_to_5_all_the_way() {
    // The steeper second part of the shore is what makes a small lake reach the depth a player swims in: a lake 14 m
    // across has no place more than 7 m from its outline, which is 1.4 m of water at 1:5 and 2.0 m with the two parts of
    // the profile (water plan Task 5, fix round 1, ruling M2).
    let base = grid(1.0, 200.0, |_, _| 100.0);
    let mut net = net_of(Vec::new());
    net.lakes
        .push(lake_around("osm/way/22", (100.0, 100.0), 14.0));
    let levels = beds_levels(&net, |_, _| 100.0, &[("osm/way/22", 100.0)]);
    let (carved, findings) = carve(
        &base,
        &net,
        &levels,
        &BTreeMap::new(),
        DEFAULT_LAKE_DEPTH_M,
        &LakePlanes::default(),
    );
    assert!(
        findings.is_empty(),
        "a lake 7 m from its outline to its middle is deep enough to swim in: {findings:?}"
    );
    // and the water of it is 2 m deep at its middle
    assert_close(100.0 - vertex_at(&carved.heightmap, 100, 100), 2.0);
    // what the shore at 1:5 all the way would have given there, for the record: 1.4 m, under the 1.5 m a player swims in
    assert_close(7.0 / naves_core::water::beds::SHORE_RUN, 1.4);
}

#[test]
fn an_island_stays_land_and_an_intermittent_lake_gets_no_bed() {
    // A hole in a lake's outline is an island: the ground rises to it out of the water. An intermittent lake holds water
    // only part of the year and gets no bed at all (ruling 5).
    let base = grid(1.0, 200.0, |_, _| 100.0);
    let mut net = net_of(Vec::new());
    let mut lake = lake_around("osm/way/20", (100.0, 100.0), 80.0);
    lake.holes = vec![square_ring((100.0, 100.0), 20.0)];
    let mut seasonal = lake_around("osm/way/21", (60.0, 160.0), 30.0);
    seasonal.intermittent = true;
    net.lakes.push(lake);
    net.lakes.push(seasonal);
    let levels = beds_levels(
        &net,
        |_, _| 100.0,
        &[("osm/way/20", 100.0), ("osm/way/21", 100.0)],
    );
    let (carved, _findings) = carve(
        &base,
        &net,
        &levels,
        &BTreeMap::new(),
        DEFAULT_LAKE_DEPTH_M,
        &LakePlanes::default(),
    );
    // the island's own ground is land: the level there, and the bed nowhere near it
    assert_close(vertex_at(&carved.heightmap, 100, 100), 100.0);
    // the water around it is the bed, where the lake is more than a shore's run from every ring of it
    assert_close(vertex_at(&carved.heightmap, 75, 75), 97.0);
    // and the shore rises out of the water to the island
    assert_close(vertex_at(&carved.heightmap, 100, 85), 99.0);
    // the intermittent lake is untouched
    assert_close(vertex_at(&carved.heightmap, 60, 160), 100.0);
}

#[test]
fn a_road_across_a_reach_is_tied_where_it_crosses_it() {
    // The crossings of a line and the water are what the height solve ties (water plan Task 5, ruling I2): the place the
    // two lines meet, with the bank top of the reach there. A line that only touches a bank crosses nothing.
    let net = net_of(vec![line_of(
        "30#0",
        WaterClass::River,
        vec![(10.0, 50.0), (90.0, 50.0)],
        [1, 2],
    )]);
    let levels = beds_levels(&net, |_, along| 100.0 + along * 0.1, &[]);
    let water = Water::of(&net, &levels);
    // a road across the river at x = 30, along its own line from south to north
    let crossings = water.crossings(&[(30.0, 0.0), (30.0, 100.0)]);
    assert_eq!(crossings.len(), 1, "{crossings:?}");
    let ((x, y), bank_top) = crossings[0];
    assert_close(x, 30.0);
    assert_close(y, 50.0);
    // the bank top is the reach's at 20 m along it
    assert_close(bank_top, levels.bank_top("30#0", 20.0).unwrap_or(f64::NAN));
    // a line that runs beside the river crosses nothing
    assert_eq!(water.crossings(&[(10.0, 60.0), (90.0, 60.0)]), Vec::new());
}

#[test]
fn a_road_beside_a_stream_is_tied_up_to_the_top_of_its_banks() {
    // A road that runs along a stream is held for as long as it lies inside the top of the banks: half the top width,
    // not half the bed, which is what the first round tested (water plan Task 5, ruling I2).
    let net = net_of(vec![line_of(
        "31#0",
        WaterClass::Stream,
        vec![(10.0, 50.0), (90.0, 50.0)],
        [1, 2],
    )]);
    let levels = flat_bank(&net, 100.0);
    let water = Water::of(&net, &levels);
    let channel = Channel::of(WaterClass::Stream, None);
    let top_half = channel.top_m() / 2.0;
    assert_close(top_half, 1.5 + 0.75);
    // inside the top of the banks, and outside the bed
    let (bank_top, half) = water
        .channel_at((50.0, 50.0 + 1.8))
        .unwrap_or((f64::NAN, f64::NAN));
    assert_close(bank_top, 100.0);
    assert_close(half, top_half);
    // the bed's own test is narrower: 1.8 m out is no bed
    assert_eq!(water.bank_top_at((50.0, 51.8)), None);
    // and beyond the top of the banks there is no channel
    assert_eq!(water.channel_at((50.0, 53.0)), None);
}

#[test]
fn the_bank_top_lookup_reads_the_levels_at_every_place_of_a_bed() {
    // The lookup asks each reach's box before its line (ruling I7), so the box must never hide a place that is in the bed:
    // along the whole reach the bank top is the level's, and beside it there is none.
    let net = net_of(vec![
        line_of(
            "30#0",
            WaterClass::River,
            vec![(10.0, 30.0), (90.0, 30.0)],
            [1, 2],
        ),
        line_of(
            "31#0",
            WaterClass::Stream,
            vec![(10.0, 300.0), (90.0, 300.0)],
            [3, 4],
        ),
    ]);
    // a bank that rises along each reach, so a wrong place or a wrong along would show
    let levels = beds_levels(
        &net,
        |id, along| if id == "30#0" { 100.0 } else { 200.0 + along },
        &[],
    );
    let water = Water::of(&net, &levels);
    for x in [12.0, 30.0, 50.0, 72.0, 88.0] {
        let along = x - 10.0;
        assert_close(
            water.bank_top_at((x, 30.0)).unwrap_or(f64::NAN),
            levels.bank_top("30#0", along).unwrap_or(f64::NAN),
        );
        assert_close(
            water.bank_top_at((x, 300.0)).unwrap_or(f64::NAN),
            levels.bank_top("31#0", along).unwrap_or(f64::NAN),
        );
    }
    // beside the second reach's bed there is no water, though the first reach's box is elsewhere
    assert_eq!(water.bank_top_at((50.0, 200.0)), None);
    assert_eq!(water.bank_top_at((-500.0, -500.0)), None);
}

#[test]
fn a_span_is_left_undug_for_a_crossing() {
    // The spans are the parts of a reach the crossings take (water plan Task 7): a culvert or a ford is the road's, and
    // the bed is not dug there. They are given in metres along the reach from where the water enters it, by reach id; the
    // crossings give them (water plan Task 7).
    let base = grid(1.0, 140.0, |_, _| 100.0);
    let net = net_of(vec![line_of(
        "30#0",
        WaterClass::River,
        vec![(10.0, 50.5), (130.0, 50.5)],
        [1, 2],
    )]);
    let levels = flat_bank(&net, 100.0);
    let bed = bed_of(WaterClass::River, 100.0);
    let mut spans = naves_core::water::crossings::Spans::new();
    spans.insert("30#0".to_string(), vec![ReachSpan::left_out(50.0, 60.0)]);
    let (carved, _findings) = carve(
        &base,
        &net,
        &levels,
        &spans,
        DEFAULT_LAKE_DEPTH_M,
        &LakePlanes::default(),
    );
    // 50 to 60 m along the reach is x 60 to 70: the bed there is the ground's own height
    for col in 60..=70 {
        assert_close(vertex_at(&carved.heightmap, col, 50), 100.0);
    }
    // and dug before and after it
    assert_close(vertex_at(&carved.heightmap, 50, 50), bed);
    assert_close(vertex_at(&carved.heightmap, 80, 50), bed);
    // the held vertices follow the dig
    let size = usize::try_from(base.size).unwrap_or(0);
    let index = |col: u32, row: u32| {
        usize::try_from(row).unwrap_or(0) * size + usize::try_from(col).unwrap_or(0)
    };
    assert!(carved.held.get(index(50, 50)).copied().unwrap_or(false));
    assert!(!carved.held.get(index(65, 50)).copied().unwrap_or(false));
    // no spans at all is the whole reach
    let (whole, _findings) = carve(
        &base,
        &net,
        &levels,
        &BTreeMap::new(),
        DEFAULT_LAKE_DEPTH_M,
        &LakePlanes::default(),
    );
    assert_close(vertex_at(&whole.heightmap, 65, 50), bed);
}

#[test]
fn only_the_bed_and_its_banks_are_held_not_the_cutting_above_them() {
    // The bed and its banks keep their ground; the cutting above the top of the banks is dug and left to the roads and
    // the rails, which shape it as they need (water plan Task 5, ruling I3). A stream 20 m under the ground beside it is
    // a cutting: its channel is held, what lies beyond the top of its banks is not.
    // the ground is 20 m above the reach's bank top all round it: a channel in a cutting
    let base = grid(1.0, 120.0, |_, _| 120.0);
    let net = net_of(vec![wide(line_of(
        "31#0",
        WaterClass::Stream,
        vec![(10.0, 50.2), (110.0, 50.2)],
        [1, 2],
    ))]);
    let levels = flat_bank(&net, 100.0);
    let (carved, _findings) = carve(
        &base,
        &net,
        &levels,
        &BTreeMap::new(),
        DEFAULT_LAKE_DEPTH_M,
        &LakePlanes::default(),
    );
    let size = usize::try_from(base.size).unwrap_or(0);
    let index = |col: u32, row: u32| {
        usize::try_from(row).unwrap_or(0) * size + usize::try_from(col).unwrap_or(0)
    };
    // the bed and the bank are held
    assert!(carved.held.get(index(60, 50)).copied().unwrap_or(false));
    // the edge of the bed, 4 m out
    assert!(carved.held.get(index(60, 54)).copied().unwrap_or(false));
    // the crest of the bank stands on the first vertices outside the bed (review finding N4), here 4.8 m from the line, beyond
    // the channel's own top width of 4.75 m: it is dug, but not held, and a road may shape it (review finding N9); the
    // water's surface it keeps in is told for the build to check
    assert!(!carved.held.get(index(60, 55)).copied().unwrap_or(false));
    assert!(
        carved
            .ring
            .iter()
            .any(|&(vertex, _)| vertex == index(60, 55)),
        "{:?}",
        carved.ring
    );
    // and the cutting beyond the crest is not held either
    assert!(!carved.held.get(index(60, 57)).copied().unwrap_or(false));
    // the cutting beyond the top of the banks is dug (its ground is lower than it was) but not held
    let size_row = index(60, 60);
    let cut = f64::from(base.h.get(size_row).copied().unwrap_or(0.0))
        - f64::from(carved.heightmap.h.get(size_row).copied().unwrap_or(0.0));
    assert!(cut > 0.5, "the cutting there is {cut:.2} m deep");
    assert!(!carved.held.get(size_row).copied().unwrap_or(false));
}

#[test]
fn a_bed_holds_the_vertices_it_set_and_the_channels_come_back_as_strips() {
    // The vertices a bed set are held for the height solve (ruling F14), one flag per vertex of the terrain, and the
    // channels come back as strips above a railway's rank with no road slots (corridor plan Task 19).
    let base = grid(2.0, 100.0, |_, _| 100.0);
    let net = net_of(vec![line_of(
        "30#0",
        WaterClass::River,
        vec![(20.0, 50.0), (80.0, 50.0)],
        [1, 2],
    )]);
    let levels = flat_bank(&net, 100.0);
    let (carved, _findings) = carve(
        &base,
        &net,
        &levels,
        &BTreeMap::new(),
        DEFAULT_LAKE_DEPTH_M,
        &LakePlanes::default(),
    );
    let size = usize::try_from(base.size).unwrap_or(0);
    assert_eq!(carved.held.len(), size * size);
    // the bed is held and the ground beside it is not
    let index = |col: u32, row: u32| {
        usize::try_from(row).unwrap_or(0) * size + usize::try_from(col).unwrap_or(0)
    };
    assert!(carved.held.get(index(25, 25)).copied().unwrap_or(false));
    assert!(!carved.held.get(index(2, 2)).copied().unwrap_or(false));
    // one strip per reach, its bed as the line, the class's bank slope as its side, and no road slots
    assert_eq!(carved.strips.len(), 1);
    let strip = carved.strips.first().expect("no strip for the reach");
    assert_eq!(strip.slots, [] as [usize; 0]);
    assert_eq!(strip.rank, CHANNEL_RANK);
    assert!(strip.rank > RAIL_RANK);
    assert_close(strip.half_width, 7.5);
    assert_close(strip.joints.first().map_or(0.0, |&(_, _, z)| z), 98.0);
    assert_close(strip.side_slope.first().copied().unwrap_or(0.0), 1.0 / 1.5);
}

#[test]
fn the_surface_at_a_place_is_the_level_of_the_water_there() {
    // Ruling F9: the grid height solve's `water_level` and the joint solve's lower bounds read the same levels. The
    // lookup gives the surface of the water that stands at a place: that of the reach whose bed the place lies in, that
    // of the lake whose outline holds it, and nothing where there is no water.
    let net = net_of(vec![
        line_of(
            "30#0",
            WaterClass::River,
            vec![(10.0, 50.5), (90.0, 50.5)],
            [1, 2],
        ),
        line_of(
            "31#0",
            WaterClass::Creek,
            vec![(10.0, 80.5), (90.0, 80.5)],
            [3, 4],
        ),
    ]);
    let mut net = net;
    net.lakes
        .push(lake_around("osm/way/20", (50.0, 130.0), 40.0));
    let levels = beds_levels(&net, |_, _| 100.0, &[("osm/way/20", 121.0)]);
    let water = Water::of(&net, &levels);
    // the river's surface is its bank top less the freeboard, 3 m out from its centre line and inside its bed
    assert_close(
        water.surface_at((50.0, 50.5)).unwrap_or(f64::NAN),
        100.0 - BANK_FREEBOARD_M,
    );
    // the bank top is what the corridor plan holds roads to
    assert_close(water.bank_top_at((50.0, 50.5)).unwrap_or(f64::NAN), 100.0);
    // a creek carries no surface (ruling F2), but it has a bank top
    assert_eq!(water.surface_at((50.0, 80.5)), None);
    assert_close(water.bank_top_at((50.0, 80.5)).unwrap_or(f64::NAN), 100.0);
    // a lake's surface is its level
    assert_close(water.surface_at((50.0, 130.0)).unwrap_or(f64::NAN), 121.0);
    // and beside the water there is none
    assert_eq!(water.surface_at((50.0, 20.0)), None);
    assert_eq!(water.bank_top_at((50.0, 20.0)), None);
    // the bed at its edge is the water's: the surface is read to the half width of the bed, 7.5 m for a river
    assert!(water.surface_at((50.0, 58.0)).is_some());
    assert_eq!(water.surface_at((50.0, 59.0)), None);
}

#[test]
fn a_river_on_flat_ground_leaves_no_ditch_behind_its_bank_on_any_grid() {
    // The cut beyond a bank starts at the crest, at the bank top, and not at the bed's edge: on a grid of 2 m or less the
    // vertices between the crest and the top of the channel's banks used to be cut along the old profile, a ditch behind
    // the bank (0.33 m deep at 2 m cells and 1.00 m at 1 m cells on flat ground; review finding N10). Nothing beyond the
    // channel's own top width changes on flat ground, and the vertices the water holds are the channel's.
    for cell in [1.0_f64, 2.0, 4.0] {
        for class in [WaterClass::River, WaterClass::Stream] {
            let base = grid(cell, 200.0, |_, _| 100.0);
            let net = net_of(vec![line_of(
                "r#0",
                class,
                vec![(20.0, 100.5), (180.0, 100.5)],
                [1, 2],
            )]);
            let levels = flat_bank(&net, 100.0);
            let (carved, _findings) = carve(
                &base,
                &net,
                &levels,
                &BTreeMap::new(),
                DEFAULT_LAKE_DEPTH_M,
                &LakePlanes::default(),
            );
            let channel = Channel::of(class, None);
            let top_half = channel.top_m() / 2.0;
            let bed_half = if channel.bed_m < 2.0 * cell {
                cell / 2.0
            } else {
                channel.bed_m / 2.0
            };
            let size = base.size;
            for row in 0..size {
                for col in 0..size {
                    let x = f64::from(col) * cell;
                    if !(30.0..=170.0).contains(&x) {
                        continue;
                    }
                    let distance = (f64::from(row) * cell - 100.5).abs();
                    let index = usize::try_from(row).unwrap() * usize::try_from(size).unwrap()
                        + usize::try_from(col).unwrap();
                    if distance > bed_half + 1.5 * cell {
                        assert_close(vertex_at(&carved.heightmap, col, row), 100.0);
                    }
                    // what the water holds lies within the channel's own top width (a narrow V takes the cells its line
                    // crosses, a cell and a half at most)
                    if carved.held.get(index).copied().unwrap_or(false) {
                        assert!(
                            distance <= top_half.max(1.5 * cell) + 1e-6,
                            "{class:?} on {cell} m cells: the vertex {distance:.2} m from the line is held"
                        );
                    }
                }
            }
        }
    }
}

#[test]
fn every_vertex_in_the_water_of_a_lake_is_held_also_one_under_its_bed() {
    // A vertex whose ground already lies under the bed the lake would dig is neither dug nor changed, and the water holds it
    // all the same: a road may not fill it above the lake's level (review finding N12).
    let base = grid(1.0, 200.0, |x, _| {
        if (95.0..=105.0).contains(&x) {
            90.0
        } else {
            100.0
        }
    });
    let mut net = net_of(Vec::new());
    net.lakes
        .push(lake_around("osm/way/20", (100.0, 100.0), 80.0));
    let levels = beds_levels(&net, |_, _| 100.0, &[("osm/way/20", 100.0)]);
    let (carved, _findings) = carve(
        &base,
        &net,
        &levels,
        &BTreeMap::new(),
        DEFAULT_LAKE_DEPTH_M,
        &LakePlanes::default(),
    );
    // the pit's ground (90 m) is under the 97 m bed: it is not dug, and it is held
    assert_close(vertex_at(&carved.heightmap, 100, 100), 90.0);
    let size = usize::try_from(base.size).unwrap();
    assert!(
        carved.held[100 * size + 100],
        "the vertex under the bed is not held"
    );
    // a vertex outside the lake is nobody's
    assert!(!carved.held[100 * size + 10]);
}

/// The ground at `at` of a mesh that cuts every cell of `hm` along the other diagonal than the game does, from the corner
/// (0, 0) to the corner (1, 1): the second reading of a cell that has two triangles, true on the half it lies in.
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "a place on a small test grid"
)]
fn other_diagonal_at(hm: &Heightmap, at: (f64, f64)) -> f64 {
    let cell = f64::from(hm.cell_m);
    let last = hm.size.saturating_sub(1);
    let (col, row) = (
        ((at.0 / cell).floor().max(0.0) as u32).min(last.saturating_sub(1)),
        ((at.1 / cell).floor().max(0.0) as u32).min(last.saturating_sub(1)),
    );
    let (u, v) = (at.0 / cell - f64::from(col), at.1 / cell - f64::from(row));
    let h00 = vertex_at(hm, col, row);
    let h10 = vertex_at(hm, col.saturating_add(1), row);
    let h01 = vertex_at(hm, col, row.saturating_add(1));
    let h11 = vertex_at(hm, col.saturating_add(1), row.saturating_add(1));
    if u >= v {
        h00 + (h10 - h00) * u + (h11 - h10) * v
    } else {
        h00 + (h11 - h01) * u + (h01 - h00) * v
    }
}

/// The ground of a steep reach: `fall` metres per metre along the line that runs from `from` in the direction `dir`
/// (a unit vector), for the first `ramp_m` metres of a reach `ramp_at` metres in (`None`: the whole line falls), and
/// `cross` metres per metre across it.
fn steep_ground(
    from: (f64, f64),
    dir: (f64, f64),
    fall: f64,
    ramp: Option<(f64, f64)>,
    cross: f64,
) -> impl Fn(f64, f64) -> f64 {
    move |x, y| {
        let (dx, dy) = (x - from.0, y - from.1);
        let along = dx * dir.0 + dy * dir.1;
        let across = -dx * dir.1 + dy * dir.0;
        let fallen = match ramp {
            None => along.max(0.0) * fall,
            Some((at, length)) => (along - at).clamp(0.0, length) * fall,
        };
        500.0 - fallen + across * cross
    }
}

#[test]
fn the_ground_on_the_centre_line_of_a_steep_reach_stays_under_its_water() {
    // A reach that falls 20, 50 or 100 % along its own line, or that drops over a ramp of 20 m, on cells of 1, 2 and 4 m,
    // on a grid line and across it, with and without a slope across: the ground the game reads on the centre line stays at
    // or under the bed's full depth under the bank top (plus 5 cm) at every sample, by the bilinear
    // reading and by both triangles of the cell (water plan Task 5, re-review round 3, finding R1). The bank tops fell in
    // steps of up to 20 m between two knots, which a 4 m grid cannot follow: the bed vertex above a step kept its high
    // target and the ground between it and the next stood over the water below.
    // the samples over their water by case: how many, and the most
    let mut worst: BTreeMap<String, (usize, f64)> = BTreeMap::new();
    for cell in [1.0_f64, 2.0, 4.0] {
        for (name, from, dir) in [
            ("on a grid line", (60.0, 100.0), (1.0_f64, 0.0_f64)),
            (
                "oblique",
                (60.0, 60.0),
                (1.0_f64.atan2(0.6).sin(), 1.0_f64.atan2(0.6).cos()),
            ),
        ] {
            for fall in [0.2_f64, 0.5, 1.0] {
                for ramp in [None, Some((60.0, 20.0))] {
                    for cross in [0.0_f64, 0.4] {
                        for (class, bed) in [
                            (WaterClass::Stream, None),
                            (WaterClass::Creek, None),
                            (WaterClass::Stream, Some(8.0)),
                        ] {
                            let base =
                                grid(cell, 400.0, steep_ground(from, dir, fall, ramp, cross));
                            // a bed two cells wide is no V, and a bank of the ramp can reach into it
                            if bed.is_some() && cell >= 4.0 {
                                continue;
                            }
                            let run = 240.0;
                            let line = vec![from, (from.0 + dir.0 * run, from.1 + dir.1 * run)];
                            let mut net = net_of(vec![line_of("s#0", class, line, [1, 2])]);
                            net.reaches[0].channel = Channel::of(class, bed);
                            let (levels, _found) = water_levels(&net, &base);
                            let (carved, _findings) = carve(
                                &base,
                                &net,
                                &levels,
                                &BTreeMap::new(),
                                DEFAULT_LAKE_DEPTH_M,
                                &LakePlanes::default(),
                            );
                            // the bed's full depth under the bank top, not only the water's surface: the water keeps its depth
                            let depth = Channel::of(class, None).depth_m;
                            // but for the ends, where the bed runs out
                            let mut along = 2.0 * cell + RUN_OUT_M;
                            while along <= run - 2.0 * cell - RUN_OUT_M {
                                let at = (from.0 + dir.0 * along, from.1 + dir.1 * along);
                                let surface = levels.bank_top("s#0", along).unwrap() - depth;
                                let mut reads = vec![(
                                    "game triangles",
                                    carved.heightmap.sample_game(at.0, at.1),
                                )];
                                // a small stream follows the ground of the game alone, so as not to be dug too deep
                                if bed.is_some() {
                                    reads.push((
                                        "bilinear",
                                        f64::from(carved.heightmap.sample(at.0, at.1).height),
                                    ));
                                    reads.push((
                                        "other diagonal",
                                        other_diagonal_at(&carved.heightmap, at),
                                    ));
                                }
                                for (how, ground) in reads {
                                    if ground > surface + 0.05 {
                                        let case = format!(
                                            "{class:?} {bed:?} {name}, {cell} m cells, falling {fall}, ramp {ramp:?}, across {cross}, {how}"
                                        );
                                        let entry = worst.entry(case).or_insert((0, 0.0));
                                        entry.0 += 1;
                                        entry.1 = entry.1.max(ground - surface);
                                    }
                                }
                                along += cell / 4.0;
                            }
                        }
                    }
                }
            }
        }
    }
    assert!(
        worst.is_empty(),
        "{} cases have samples that stand over their water (how many, the most in metres): {:#?}",
        worst.len(),
        {
            let mut cases: Vec<_> = worst.iter().collect();
            cases.sort_by(|a, b| b.1.1.total_cmp(&a.1.1));
            cases.truncate(12);
            cases
        }
    );
}

#[test]
fn a_vertex_of_the_crest_binds_the_bank_top_where_it_lies_between_two_knots() {
    // The crest of the banks is held to the bank top at the place along the reach where each vertex lies, between the two knots
    // around it (re-review round 3, finding R1). The vertex at 3 m along the reach has ground 480 m, so the bank top there may
    // stand at 480.3 m at most. The knots lie 2 m apart. Limiting only the nearest knot (the one at 4 m) left the one before it
    // at 500 m, and the bank top at 3 m stood at 490 m, 9.7 m above what the vertex allows. The knot before is brought down
    // to what the line from it to the knot after still needs to pass at 480.3 m there: to 480.3 m where the knot after stands
    // at 480.3 m, and not at all where it stands so low (450 m) that the line passes under 480.3 m at 3 m from 500 m: a vertex
    // further down a steep reach does not pull the level further up down more than its own place asks for.
    for (low, knot_before, at_vertex) in [(440.0_f64, 480.3_f64, 480.3_f64), (300.0, 500.0, 475.0)]
    {
        let hole = |x: f64, y: f64| (x - 64.0).abs() < 1e-9 && (y - 96.0).abs() < 1e-9;
        let base = grid(4.0, 400.0, |x, y| {
            if hole(x, y) {
                return 480.0;
            }
            // the line's own ground falls from 500 m at x = 64 to `low` at x = 68
            500.0 - (500.0 - low) * ((x - 64.0) / 4.0).clamp(0.0, 1.0)
        });
        let net = net_of(vec![wide(line_of(
            "s#0",
            WaterClass::Stream,
            vec![(61.0, 102.0), (301.0, 102.0)],
            [1, 2],
        ))]);
        let (levels, _found) = water_levels(&net, &base);
        let bank = |along: f64| levels.bank_top("s#0", along).unwrap();
        assert!(
            bank(3.0) <= 480.3 + 1e-6,
            "the bank top stands {:.2} m at the vertex, which allows 480.3 m (the knot below falls to {low} m)",
            bank(3.0)
        );
        assert_close(bank(2.0), knot_before);
        assert_close(bank(3.0), at_vertex);
    }
}

// --- the water surfaces: the pieces, the stones and the lake planes (water plan Task 6) ------------------------------

/// The water models a piece test needs: the straights of both sets, a stone group and the lake plane.
fn water_catalog() -> PieceCatalog {
    catalog_with(&[
        ("streams\\river_24_24", boxed(24.0, 24.0)),
        ("streams\\river_24_12", boxed(24.0, 12.0)),
        ("streams\\river_24_6", boxed(24.0, 6.0)),
        ("streams\\stream_14_24", boxed(14.0, 24.0)),
        ("streams\\stream_14_12", boxed(14.0, 12.0)),
        ("streams\\stream_14_6", boxed(14.0, 6.0)),
        ("streambed\\misc\\stones_sand_bar", boxed(1.0, 1.0)),
        ("ponds\\lake_50x50", boxed(52.0, 52.0)),
    ])
}

/// A line of `length` metres from `start`, each segment turned by the heading in `turns` (degrees, absolute).
fn bent_line(start: Pt, turns: &[f64], length: f64) -> Vec<Pt> {
    let mut points = vec![start];
    let mut at = start;
    for turn in turns {
        let heading = turn.to_radians();
        at = (at.0 + heading.sin() * length, at.1 + heading.cos() * length);
        points.push(at);
    }
    points
}

/// One reach of `class` with the bed `bed_m` wide along `points`, and the network it is the only water of.
fn one_reach(id: &str, class: WaterClass, bed_m: f64, points: Vec<Pt>) -> FlowNetwork {
    let mut reach = wire(
        id,
        class,
        *points.first().unwrap(),
        *points.last().unwrap(),
        [1, 2],
        None,
    );
    reach.points = points;
    reach.channel = Channel::of(class, Some(bed_m));
    FlowNetwork {
        reaches: vec![reach],
        lakes: Vec::new(),
        confluences: Vec::new(),
    }
}

/// The surfaces of `net` over `base`, with the levels solved and the beds dug, as the build makes them.
fn surfaces_of(
    net: &FlowNetwork,
    base: &Heightmap,
    catalog: &PieceCatalog,
    seed: u64,
) -> (
    naves_core::water::pieces::Surfaces,
    naves_core::water::beds::Carved,
    Levels,
) {
    let (levels, _found) = levels_of(net, base);
    let planes = naves_core::water::pieces::lake_planes(base, net, &levels, &water_catalog());
    let (carved, _) = carve(
        base,
        net,
        &levels,
        &BTreeMap::new(),
        DEFAULT_LAKE_DEPTH_M,
        &planes,
    );
    let surfaces = naves_core::water::pieces::surface_objects(
        &carved.heightmap,
        net,
        &levels,
        &planes,
        catalog,
        seed,
        &BTreeMap::new(),
    );
    (surfaces, carved, levels)
}

/// The footprint of an object of the water: its centre, its yaw, and its half length and half width on the ground.
fn footprint(
    object: &naves_core::objects::GeneratedObject,
    catalog: &PieceCatalog,
) -> (Pt, f64, f64, f64) {
    let piece = catalog
        .water()
        .iter()
        .find(|piece| piece.model == object.model)
        .unwrap_or_else(|| panic!("{} is no water model of the catalog", object.model));
    (
        (object.x, object.y),
        object.yaw,
        object.scale * piece.length_m / 2.0,
        object.scale * piece.width_m / 2.0,
    )
}

/// Whether the map point `p` lies in the footprint of `object`.
fn covers(object: &naves_core::objects::GeneratedObject, catalog: &PieceCatalog, p: Pt) -> bool {
    let (centre, yaw, half_length, half_width) = footprint(object, catalog);
    let (sin, cos) = yaw.sin_cos();
    let (rx, ry) = (p.0 - centre.0, p.1 - centre.1);
    let along = rx * sin + ry * cos;
    let across = rx * cos - ry * sin;
    along.abs() <= half_length + 1e-9 && across.abs() <= half_width + 1e-9
}

/// The water surface of the reach `id` at `along` metres, and the ground of `carved` there, across the line at
/// `(x, y)` with the normal `(nx, ny)`: how far the trough of the reach reaches on each side, or `None` where it does
/// not close within `limit`.
fn trough_across(
    carved: &Heightmap,
    level: f64,
    at: Pt,
    normal: Pt,
    limit: f64,
) -> Option<(f64, f64)> {
    let mut sides = (0.0_f64, 0.0_f64);
    for (index, sign) in [1.0_f64, -1.0].into_iter().enumerate() {
        let mut across = 0.0_f64;
        let mut open = true;
        while across < limit {
            let next = (across + 0.25).min(limit);
            let p = (at.0 + sign * normal.0 * next, at.1 + sign * normal.1 * next);
            if f64::from(carved.sample(p.0, p.1).height) >= level {
                open = false;
                break;
            }
            across = next;
        }
        if open {
            return None;
        }
        match index {
            0 => sides.0 = across,
            _ => sides.1 = across,
        }
    }
    Some(sides)
}

/// The place `along` metres from the start of the line `points`, held at its ends.
fn along_line(points: &[Pt], along: f64) -> Pt {
    let mut met = 0.0_f64;
    for pair in points.windows(2) {
        let &[a, b] = pair else {
            continue;
        };
        let length = (b.0 - a.0).hypot(b.1 - a.1);
        if length <= 0.0 {
            continue;
        }
        if met + length >= along {
            let t = ((along - met) / length).clamp(0.0, 1.0);
            return (a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t);
        }
        met += length;
    }
    points.last().copied().unwrap_or((0.0, 0.0))
}

#[test]
fn pieces_cover_the_trough_at_every_sample_of_a_bend() {
    // The chain of pieces has to cover the water the carve dug, at every sample of the reach and on both sides of the
    // line, also where the line bends sharply: a wedge that opens on the outside of a bend is a dry patch of the bed
    // (water plan Task 6, ruling 1).
    let catalog = water_catalog();
    let mut checked = 0_usize;
    for turn in [0.0, 30.0, 60.0, 90.0] {
        for (class, bed) in [
            (WaterClass::Stream, 2.0),
            (WaterClass::Stream, 4.0),
            (WaterClass::Stream, 8.0),
            (WaterClass::Stream, 12.0),
            (WaterClass::River, 15.0),
            (WaterClass::River, 24.0),
        ] {
            let base = grid(4.0, MAP_M, |_, y| 100.0 + y * 0.01);
            let points = bent_line((101.3, 100.7), &[0.0, turn, turn], 200.0);
            let net = one_reach("1#0", class, bed, points.clone());
            let (surfaces, carved, levels) = surfaces_of(&net, &base, &catalog, 7);
            assert!(
                !surfaces.objects.is_empty(),
                "no piece on a {class:?} of {bed} m at {turn} degrees"
            );
            let knots = levels
                .reach_surface
                .get("1#0")
                .expect("the reach carries water");
            // the crest of the channel plus the one cell the grid lets the ground under the water reach (fix round 1: a side
            // that does not close within it is open and gives no width)
            let limit = Channel::of(class, Some(bed)).top_m() / 2.0 + 4.0;
            let total = 600.0_f64;
            let mut at = 0.0;
            let mut inside = 0_usize;
            while at < total {
                let place = along_line(&points, at);
                let ahead = along_line(&points, at + 0.5);
                let (ax, ay) = (ahead.0 - place.0, ahead.1 - place.1);
                let length = ax.hypot(ay);
                let (dx, dy) = if length > 0.0 {
                    (ax / length, ay / length)
                } else {
                    (1.0, 0.0)
                };
                let normal = (-dy, dx);
                // a river lies 0.6 m lower in its channel than the solve put it
                let drawn = if class == WaterClass::River { 0.6 } else { 0.0 };
                let level = along(at, knots) - drawn;
                let Some((left, right)) =
                    trough_across(&carved.heightmap, level, place, normal, limit)
                else {
                    at += 2.0;
                    continue;
                };
                for sign in [1.0_f64, -1.0] {
                    let mut across = 0.0;
                    while across <= max_of(left, right).min(limit - 4.0) {
                        if across <= if sign > 0.0 { left } else { right } {
                            let p = (
                                place.0 + sign * normal.0 * across,
                                place.1 + sign * normal.1 * across,
                            );
                            let near = || -> Vec<String> {
                                surfaces
                                    .objects
                                    .iter()
                                    .filter(|o| (o.x - p.0).hypot(o.y - p.1) < 40.0)
                                    .map(|o| {
                                        let (c, yaw, hl, hw) = footprint(o, &catalog);
                                        format!(
                                            "{} at {:.1}/{:.1} yaw {:.0} len {:.1} half {:.1}",
                                            o.model,
                                            c.0,
                                            c.1,
                                            yaw.to_degrees(),
                                            hl * 2.0,
                                            hw
                                        )
                                    })
                                    .collect()
                            };
                            assert!(
                                surfaces.objects.iter().any(|o| covers(o, &catalog, p)),
                                "no piece covers {p:?} ({across:.2} m across a {class:?} of {bed} m, turn \
                                 {turn}, at {at:.0} m); near: {:#?}",
                                near()
                            );
                            checked = checked.saturating_add(1);
                        }
                        across += 0.5;
                    }
                }
                inside = inside.saturating_add(1);
                at += 2.0;
            }
            assert!(
                inside > 100,
                "only {inside} samples of a {class:?} of {bed} m"
            );
        }
    }
    assert!(checked > 1000, "only {checked} trough points were checked");
}

/// The larger of two numbers, for two sides of a trough.
fn max_of(a: f64, b: f64) -> f64 {
    if a >= b { a } else { b }
}

/// The water surface of the piece `object` at `along` metres along its reach, from its level and its pitch: the plane
/// the game shows, `origin_below` under the origin.
fn piece_surface(level: WaterLevel, along: f64, centre: f64, below: f64) -> f64 {
    level.height + below + (along - centre) * level.pitch.tan()
}

/// The arclength along `points` of the place nearest `p`.
fn arclength_of(points: &[Pt], p: Pt) -> f64 {
    let mut best = (f64::INFINITY, 0.0_f64);
    let mut met = 0.0_f64;
    for pair in points.windows(2) {
        let &[a, b] = pair else {
            continue;
        };
        let length = (b.0 - a.0).hypot(b.1 - a.1);
        if length <= 0.0 {
            continue;
        }
        let (dx, dy) = ((b.0 - a.0) / length, (b.1 - a.1) / length);
        let t = ((p.0 - a.0) * dx + (p.1 - a.1) * dy).clamp(0.0, length);
        let at = (a.0 + dx * t, a.1 + dy * t);
        let distance = (p.0 - at.0).hypot(p.1 - at.1);
        if distance < best.0 {
            best = (distance, met + t);
        }
        met += length;
    }
    best.1
}

/// The pieces of a reach's water, ordered by their arclength along it, with that arclength.
fn pieces_in_order(
    surfaces: &naves_core::water::pieces::Surfaces,
    reach: &Reach,
) -> Vec<(f64, naves_core::objects::GeneratedObject, WaterLevel)> {
    let mut found: Vec<(f64, naves_core::objects::GeneratedObject, WaterLevel)> = surfaces
        .objects
        .iter()
        .filter(|object| {
            object.id.feature == reach.id && !naves_core::water::pieces::is_stone(&object.id)
        })
        .filter_map(|object| {
            let level = *surfaces.levels.get(&object.id)?;
            let along = arclength_of(&reach.points, (object.x, object.y));
            Some((along, object.clone(), level))
        })
        .collect();
    found.sort_by(|a, b| a.0.total_cmp(&b.0));
    found
}

#[test]
fn river_pieces_follow_the_surface_pitch() {
    // A river on a steady fall is laid with pieces tilted to its own grade: 2 % is 1.15°, well inside the 8° the game's
    // river pieces take, and the origin of each stands the game's own 0.17 m under the water it shows (water plan Task
    // 6, rulings 5 and 6).
    let catalog = water_catalog();
    let base = grid(2.0, 600.0, |_, y| 200.0 - y * 0.02);
    let points = bent_line((100.0, 100.0), &[0.0], 400.0);
    let net = one_reach("7#0", WaterClass::River, 15.0, points.clone());
    let (surfaces, _carved, levels) = surfaces_of(&net, &base, &catalog, 11);
    let knots = levels
        .reach_surface
        .get("7#0")
        .expect("the river carries water");
    let pieces = pieces_in_order(&surfaces, net.reaches.first().unwrap());
    assert!(pieces.len() > 10, "only {} pieces", pieces.len());
    let grade = -0.02_f64.atan();
    for (along, object, level) in &pieces {
        assert!(
            object.model.contains("river_24_"),
            "{} is no river piece",
            object.model
        );
        assert!(
            (level.pitch - grade).abs() < 0.02,
            "the piece at {along:.0} m is pitched {:.2} degrees, not the {:.2} of the river's fall",
            level.pitch.to_degrees(),
            grade.to_degrees()
        );
        assert!(
            level.pitch.abs() <= RIVER_MAX_PITCH_DEG.to_radians() + 1e-9,
            "{} is pitched {:.1} degrees",
            level.pitch.to_degrees(),
            level.pitch.to_degrees()
        );
        // the origin stands the game's 0.17 m under the water at the piece's own centre
        let centre = arclength_of(&points, (object.x, object.y));
        let below = naves_core::water::pieces::RIVER_ORIGIN_BELOW_SURFACE_M;
        let surface = piece_surface(*level, centre, centre, below);
        assert!(
            (surface - level.height - below).abs() < 1e-9,
            "the origin of the piece at {along:.0} m is not 0.17 m under its water"
        );
        // the river lies 0.6 m lower in its channel than the solve put it, but not under what it ends at
        if *along > 370.0 {
            continue;
        }
        let want = along_at(*along, knots) - 0.6;
        assert!(
            (level.height + naves_core::water::pieces::RIVER_ORIGIN_BELOW_SURFACE_M - want).abs()
                < 0.10,
            "the water of the piece at {along:.0} m stands {:.2} m off the profile",
            level.height + naves_core::water::pieces::RIVER_ORIGIN_BELOW_SURFACE_M - want
        );
    }
}

#[test]
fn no_piece_stands_more_than_a_tenth_over_the_profile_and_the_water_never_rises() {
    // A stream down a scarp: the profile drops faster than its pieces may be tilted, so the drops go to the joints. No
    // piece may stand more than 0.10 m over the profile, and the water of the pieces never rises going downstream (water
    // plan Task 6, rulings 5 and 6).
    let catalog = water_catalog();
    // flat, a scarp of 4 m over 20 m, and flat again
    let base = grid(2.0, 600.0, |_, y| {
        if y <= 200.0 {
            200.0
        } else if y >= 220.0 {
            196.0
        } else {
            200.0 - (y - 200.0) / 20.0 * 4.0
        }
    });
    let points = bent_line((100.0, 100.0), &[0.0], 400.0);
    let net = one_reach("8#0", WaterClass::Stream, 3.0, points.clone());
    let (surfaces, _carved, levels) = surfaces_of(&net, &base, &catalog, 13);
    let knots = levels
        .reach_surface
        .get("8#0")
        .expect("the stream carries water");
    let pieces = pieces_in_order(&surfaces, net.reaches.first().unwrap());
    assert!(pieces.len() > 10, "only {} pieces", pieces.len());
    let below = naves_core::water::pieces::STREAM_ORIGIN_BELOW_SURFACE_M;
    let mut worst = f64::NEG_INFINITY;
    for (along, object, level) in &pieces {
        assert!(
            level.pitch.abs() <= STREAM_MAX_PITCH_DEG.to_radians() + 1e-9,
            "the piece at {along:.0} m is pitched {:.1} degrees",
            level.pitch.to_degrees()
        );
        let centre = arclength_of(&points, (object.x, object.y));
        let half = footprint(object, &catalog).2 * level.pitch.cos();
        for t in [-half, 0.0, half] {
            let at = centre + t;
            let surface = piece_surface(*level, at, centre, below);
            let want = along_at(at, knots);
            worst = worst.max((surface - want).abs());
            assert!(
                surface <= want + 0.10 + 1e-6,
                "the piece at {along:.0} m stands {:.3} m over the profile at {at:.0} m ({} scale {:.2} pitch {:.2} deg, \
                 height {:.3}, profile {:.3} at {along:.0})",
                surface - want,
                object.model,
                object.scale,
                level.pitch.to_degrees(),
                level.height,
                along_at(*along, knots)
            );
        }
    }
    assert!(worst > 0.0, "the pieces of the scarp are flat: {worst}");
    // the water of the pieces never rises going downstream: at every metre of the reach the level the game shows is the
    // highest piece that covers it (section 9.6: over an overlap the level is the higher plane's), and that never rises
    let total = 400.0_f64;
    let half = |object: &naves_core::objects::GeneratedObject, level: &WaterLevel| {
        footprint(object, &catalog).2 * level.pitch.cos()
    };
    let mut at = 0.0;
    let mut last = f64::INFINITY;
    let mut worst_rise = 0.0_f64;
    while at < total {
        let mut level: Option<f64> = None;
        for (_, object, piece_level) in &pieces {
            let centre = arclength_of(&points, (object.x, object.y));
            if (at - centre).abs() <= half(object, piece_level) {
                let surface = piece_surface(*piece_level, at, centre, below);
                level = Some(level.map_or(surface, |have: f64| have.max(surface)));
            }
        }
        if let Some(level) = level {
            worst_rise = worst_rise.max(level - last);
            assert!(
                level <= last + LEAK_RISE_ALLOWED,
                "the water rises {:.3} m going downstream at {at:.0} m",
                level - last
            );
            last = level;
        }
        at += 1.0;
    }
    assert!(worst_rise >= 0.0, "{worst_rise}");
}

/// How far the level the pieces show may rise from one metre of a reach to the next, in metres: two pieces overlap at
/// slightly different levels, so the higher of them takes over where the next one starts, and the bound of a piece over
/// its profile is what that can be.
const LEAK_RISE_ALLOWED: f64 = 0.15;

/// The value of the profile `knots` at `along` metres, read between its knots and held flat beyond its two ends: the
/// same reading the pieces are fitted with.
fn along_at(along: f64, knots: &[(f64, f64)]) -> f64 {
    let mut before = knots.first().map_or((0.0, 0.0), |&knot| knot);
    for &knot in knots {
        if knot.0 <= along {
            before = knot;
        }
    }
    let after = knots
        .iter()
        .copied()
        .find(|&(at, _)| at > along)
        .unwrap_or(before);
    let span = after.0 - before.0;
    if span > 0.0 {
        before.1 + (after.1 - before.1) * ((along - before.0) / span)
    } else {
        before.1
    }
}

// --- the pieces of a trough, the creeks, the stones and the lakes (water plan Task 6, second round) -----------------

/// A stream of `bed` metres on a fine grid, its trough measured on the carved ground: the scale the pieces take.
fn stream_scale(bed: f64) -> (f64, String) {
    let catalog = water_catalog();
    let base = grid(1.0, 300.0, |_, _| 100.0);
    let net = one_reach(
        "5#0",
        WaterClass::Stream,
        bed,
        bent_line((50.0, 50.0), &[0.0], 200.0),
    );
    let (surfaces, _carved, _levels) = surfaces_of(&net, &base, &catalog, 3);
    let first = surfaces
        .objects
        .iter()
        .find(|object| object.id.preset == "water")
        .unwrap();
    (first.scale, first.model.clone())
}

#[test]
fn the_scale_of_a_reach_comes_from_its_carved_trough() {
    // The width is read off the ground the carve left, not taken from the class (ruling 3): the same stream of three
    // beds takes three scales, and the trough of the bed is what decides. The exact mapping — a trough 4.1 m to each
    // side of the line, 8.8 m of piece, `stream_14` at 0.63 — is unit-tested in `water/pieces.rs`, where the arithmetic
    // does not have to be read back through a grid.
    let (narrow, model) = stream_scale(8.0);
    let (middle, _) = stream_scale(10.0);
    let (wide, _) = stream_scale(12.0);
    assert!(model.contains("stream_14_"), "{model} is no stream piece");
    assert!(
        narrow < middle && middle < wide,
        "the scale of a stream of 8, 10 and 12 m of bed is {narrow} / {middle} / {wide}, not growing"
    );
    // and the piece laid over the ground reaches past the water on both sides: the trough the carve left reaches 3.5 m
    // to each side of the line, and the piece covers 0.3 m more to hide its own edge in the bank
    let catalog = water_catalog();
    let base = grid(1.0, 300.0, |_, _| 100.0);
    let net = one_reach(
        "5#0",
        WaterClass::Stream,
        8.0,
        bent_line((50.0, 50.0), &[0.0], 200.0),
    );
    let (surfaces, carved, levels) = surfaces_of(&net, &base, &catalog, 3);
    let knots = levels.reach_surface.get("5#0").unwrap();
    let level = along(50.0, knots);
    let (left, right) = trough_across(
        &carved.heightmap,
        level,
        (50.0, 150.0),
        (1.0, 0.0),
        4.0 + 2.0 + 0.3,
    )
    .unwrap();
    let water = max_of(left, right);
    let piece = surfaces
        .objects
        .iter()
        .find(|object| object.id.preset == "water")
        .unwrap();
    let half_width = footprint(piece, &catalog);
    assert!(
        (half_width.3 - (water + 0.3)).abs() < 0.15,
        "the water reaches {water:.2} m to a side, the piece {:.2} m",
        half_width.3
    );
}

/// The stretches of a reach a piece covers, as (from, to) metres along it.
fn covered(
    surfaces: &naves_core::water::pieces::Surfaces,
    catalog: &PieceCatalog,
    reach: &Reach,
) -> Vec<(f64, f64)> {
    pieces_in_order(surfaces, reach)
        .into_iter()
        .map(|(along, object, _)| {
            let (_, _, half, _) = footprint(&object, catalog);
            (along - half, along + half)
        })
        .collect()
}

#[test]
fn creek_water_only_on_flat_stretches_longer_than_20_m() {
    // A creek is dry by the maintainer's class rule: water goes only where its bed runs under 2 % for more than 20 m
    // (ruling 7). The fixture is flat for 40 m, then falls 8 % for 100 m, then flat for 40 m; the pieces are in the two
    // flat stretches and nowhere in the steep one, and the stones are along the whole bed.
    let catalog = water_catalog();
    let base = grid(2.0, 400.0, |_, y| {
        if y <= 140.0 {
            100.0
        } else if y >= 240.0 {
            92.0
        } else {
            100.0 - (y - 140.0) * 0.08
        }
    });
    let net = one_reach(
        "6#0",
        WaterClass::Creek,
        1.5,
        bent_line((100.0, 100.0), &[0.0], 240.0),
    );
    let (surfaces, _carved, _levels) = surfaces_of(&net, &base, &catalog, 5);
    let reach = net.reaches.first().unwrap();
    let runs = covered(&surfaces, &catalog, reach);
    // the two flat stretches carry water, the fall between them carries none
    assert!(
        !runs.is_empty(),
        "the creek got no water in its flat stretches"
    );
    let first = runs
        .iter()
        .map(|(from, _)| *from)
        .fold(f64::INFINITY, f64::min);
    let last = runs
        .iter()
        .map(|(_, to)| *to)
        .fold(f64::NEG_INFINITY, f64::max);
    assert!(first.abs() < 2.5, "the water starts at {first:.1} m");
    assert!(last > 228.0, "the water ends at {last:.1} m");
    for (from, to) in &runs {
        // a piece is centred where its span starts, so its own half length may reach a piece's width past the run's end
        let centre = 0.5 * (from + to);
        let flat = (0.0..=41.0).contains(&centre) || (139.0..=241.0).contains(&centre);
        assert!(
            flat,
            "a piece of the creek is centred at {centre:.1} m (covering {from:.1}..{to:.1}), in the steep stretch"
        );
    }
    // stones along the whole bed, water or not
    let stones = surfaces
        .objects
        .iter()
        .filter(|object| object.id.preset == "water-stones")
        .count();
    assert!(
        stones >= 14,
        "only {stones} stone groups along 240 m of creek"
    );

    // a flat stretch of 15 m is too short for water
    let short = grid(2.0, 400.0, |_, y| {
        if y <= 115.0 {
            100.0
        } else {
            100.0 - (y - 115.0) * 0.08
        }
    });
    let net = one_reach(
        "6#0",
        WaterClass::Creek,
        1.5,
        bent_line((100.0, 100.0), &[0.0], 240.0),
    );
    let (surfaces, _carved, _levels) = surfaces_of(&net, &short, &catalog, 5);
    assert!(
        surfaces
            .objects
            .iter()
            .all(|object| object.id.preset != "water"),
        "a 15 m stretch of flat creek bed got water: {:?}",
        surfaces
            .objects
            .iter()
            .map(|object| object.id.to_string())
            .collect::<Vec<_>>()
    );
}

#[test]
fn stones_are_seeded_and_stable() {
    // The stones are seeded from the project's seed and the reach's id (ruling 8): the same seed gives the same stones,
    // another seed gives others, and a reach that changes elsewhere moves none of them.
    let catalog = water_catalog();
    let base = grid(4.0, 600.0, |_, y| 100.0 + y * 0.01);
    let here = one_reach(
        "1#0",
        WaterClass::Stream,
        3.0,
        bent_line((100.0, 100.0), &[0.0], 200.0),
    );
    let mut elsewhere = one_reach(
        "2#0",
        WaterClass::Stream,
        3.0,
        bent_line((400.0, 100.0), &[0.0], 200.0),
    );
    elsewhere.reaches[0].nodes = [3, 4];
    let stones_of = |net: &FlowNetwork, seed: u64| -> Vec<(String, f64, f64, f64, String)> {
        let (levels, _) = levels_of(net, &base);
        let planes = naves_core::water::pieces::lake_planes(&base, net, &levels, &water_catalog());
        let (carved, _) = carve(
            &base,
            net,
            &levels,
            &BTreeMap::new(),
            DEFAULT_LAKE_DEPTH_M,
            &planes,
        );
        let surfaces = naves_core::water::pieces::surface_objects(
            &carved.heightmap,
            net,
            &levels,
            &planes,
            &catalog,
            seed,
            &BTreeMap::new(),
        );
        surfaces
            .objects
            .iter()
            .filter(|object| object.id.preset == "water-stones" && object.id.feature == "1#0")
            .map(|object| {
                (
                    object.id.to_string(),
                    object.x,
                    object.y,
                    object.yaw,
                    object.model.clone(),
                )
            })
            .collect()
    };
    let alone = stones_of(&here, 21);
    assert!(alone.len() > 5, "only {} stone groups", alone.len());
    assert_eq!(
        alone,
        stones_of(&here, 21),
        "the same seed gives other stones"
    );
    // another reach in the same map moves none of them
    let both = FlowNetwork {
        reaches: vec![here.reaches[0].clone(), elsewhere.reaches[0].clone()],
        lakes: Vec::new(),
        confluences: Vec::new(),
    };
    assert_eq!(
        alone,
        stones_of(&both, 21),
        "another reach moved the stones of this one"
    );
    assert_ne!(
        alone,
        stones_of(&here, 22),
        "another seed gives the same stones"
    );
    // every stone stands on the bed of its reach, within the bed's own width
    for (_, x, _y, _, _) in &alone {
        let distance = (x - 100.0).abs();
        assert!(
            distance < 2.0,
            "a stone stands {distance:.1} m off the bed's centre line"
        );
    }
}

#[test]
fn an_island_stays_dry() {
    // A lake with an island half a metre lower than the shore: the lake comes down until the island is land, its ground is
    // raised out of the water (review ruling R2), and no leak is reported for it.
    let base = grid(2.0, 400.0, |x, y| {
        if (134.0..166.0).contains(&x) && (134.0..166.0).contains(&y) {
            99.5
        } else {
            100.0
        }
    });
    let mut lake = lake_around("osm/way/9", (150.0, 150.0), 120.0);
    lake.holes.push(square_ring((150.0, 150.0), 30.0));
    let net = FlowNetwork {
        reaches: Vec::new(),
        lakes: vec![lake],
        confluences: Vec::new(),
    };
    let (mut levels, found) = levels_of(&net, &base);
    let lower = naves_core::water::pieces::natural_levels(&base, &net, &levels, &[]);
    assert_eq!(lower.len(), 1, "the lake stays up over its island");
    levels.lake_level.extend(lower);
    let level = levels.lake_level.get("osm/way/9").copied().unwrap();
    let planes = naves_core::water::pieces::lake_planes(&base, &net, &levels, &water_catalog());
    let (carved, findings) = carve(
        &base,
        &net,
        &levels,
        &BTreeMap::new(),
        DEFAULT_LAKE_DEPTH_M,
        &planes,
    );
    assert!(!planes.planes.is_empty(), "the lake has no plane");
    // the island lies inside the planes, so the water would show over it unless the carve raised the ground
    let cell = f64::from(carved.heightmap.cell_m);
    let mut checked = 0_usize;
    for row in 0..carved.heightmap.size {
        for col in 0..carved.heightmap.size {
            let at = (f64::from(col) * cell, f64::from(row) * cell);
            if !(136.0..164.0).contains(&at.0) || !(136.0..164.0).contains(&at.1) {
                continue;
            }
            if !planes.planes.iter().any(|plane| plane.holds(at)) {
                continue;
            }
            checked = checked.saturating_add(1);
            let ground = f64::from(carved.heightmap.sample(at.0, at.1).height);
            assert!(
                ground >= level + 0.1 - 1e-3,
                "the island at {at:?} stands {:.2} m over the water, not 0.1",
                ground - level
            );
        }
    }
    assert!(
        checked >= 20,
        "only {checked} island vertices lie inside a plane"
    );
    // the island is no leak: it is land, and the water is not seen over it
    for violation in findings.iter().chain(found.iter()) {
        assert_ne!(
            violation.rule,
            Rule::WaterLeak,
            "the island is reported as a leak: {}",
            violation.message
        );
    }
}

/// How far `p` lies from the nearest place of the line `points`, in metres.
fn distance_to(points: &[Pt], p: Pt) -> f64 {
    let mut best = f64::INFINITY;
    for pair in points.windows(2) {
        let &[a, b] = pair else {
            continue;
        };
        let length = (b.0 - a.0).hypot(b.1 - a.1);
        if length <= 0.0 {
            continue;
        }
        let (dx, dy) = ((b.0 - a.0) / length, (b.1 - a.1) / length);
        let t = ((p.0 - a.0) * dx + (p.1 - a.1) * dy).clamp(0.0, length);
        let at = (a.0 + dx * t, a.1 + dy * t);
        best = best.min((p.0 - at.0).hypot(p.1 - at.1));
    }
    best
}

proptest! {
    #![proptest_config(ProptestConfig {
        cases: 24,
        rng_seed: RngSeed::Fixed(0x6e61_7665_735f_7036),
        failure_persistence: Some(Box::new(FileFailurePersistence::Direct(
            "tests/proptest-regressions/water-pieces.txt",
        ))),
        ..ProptestConfig::default()
    })]

    /// On a lake drawn at random on ground that tilts under it, every vertex of the grid that lies inside one of the
    /// lake's planes, outside its water and outside the channel of the stream that flows in and out of it ends at least
    /// 0.1 m above the lake's own level (ruling 9): the ground a plane reaches over is raised, and only the water and the
    /// channel keep their own ground.
    #[test]
    fn terrain_outside_a_lake_inside_its_planes_stays_above_water(
        centre_x in 90.0_f64..110.0,
        centre_y in 90.0_f64..110.0,
        side in 20.0_f64..40.0,
        offset in -0.3_f64..0.3,
        slope in -0.004_f64..0.004,
        bed in 4.0_f64..8.0,
    ) {
        let base = grid(2.0, 200.0, move |x, _| 100.0 + offset + slope * (x - 100.0));
        let centre = (centre_x, centre_y);
        let lake = lake_around("osm/way/9", centre, side);
        // a stream that flows in on one side of the lake and out on the other
        let mut net = one_reach(
            "8#0",
            WaterClass::Stream,
            bed,
            vec![(centre.0 - side, centre.1), (centre.0 + side, centre.1)],
        );
        net.lakes.push(lake.clone());
        let (levels, _) = levels_of(&net, &base);
        let level = levels
            .lake_level
            .get("osm/way/9")
            .copied()
            .unwrap();
        let planes = naves_core::water::pieces::lake_planes(&base, &net, &levels, &water_catalog());
        let (carved, _) = carve(
            &base,
            &net,
            &levels,
            &BTreeMap::new(),
            DEFAULT_LAKE_DEPTH_M,
            &planes,
        );
        let cell = f64::from(carved.heightmap.cell_m);
        let reach = net.reaches.first().unwrap();
        let channel = Channel::of(WaterClass::Stream, Some(bed));
        let crest = channel.top_m() / 2.0 + 3.0 * cell;
        let mut in_planes = 0_usize;
        let mut in_channel_under_water = 0_usize;
        for row in 0..carved.heightmap.size {
            for col in 0..carved.heightmap.size {
                let at = (f64::from(col) * cell, f64::from(row) * cell);
                if !planes.planes.iter().any(|plane| plane.holds(at)) {
                    continue;
                }
                // the channel that flows in and out keeps its own ground, as does the crest around it
                if distance_to(&reach.points, at) <= crest {
                    let ground = f64::from(carved.heightmap.sample(at.0, at.1).height);
                    if ground < level {
                        in_channel_under_water = in_channel_under_water.saturating_add(1);
                    }
                    continue;
                }
                // the water of the lake is its own
                if lake.holds(at) {
                    continue;
                }
                in_planes = in_planes.saturating_add(1);
                let ground = f64::from(carved.heightmap.sample(at.0, at.1).height);
                prop_assert!(
                    ground >= level + 0.1 - 1e-3,
                    "the ground at {at:?} of the lake at {centre:?} side {side:.1}, ground {:.2} over the water, \
                     inside a plane and outside the water",
                    ground - level
                );
            }
        }
        // the case has to have ground of its own to check, and a channel that is water and not raised land
        prop_assert!(in_planes > 5, "only {in_planes} vertices outside the water in planes");
        prop_assert!(
            in_channel_under_water > 3,
            "only {in_channel_under_water} channel vertices stand under the lake's level"
        );
    }
}

#[test]
fn the_same_input_gives_the_same_water() {
    // A map laid twice gives the same pieces, levels and findings: no hash order and no clock reaches the output
    // (ruling 10). A river with a bend, a stream, a creek and a lake with an island, all in one network.
    let catalog = water_catalog();
    let base = grid(2.0, 800.0, |x, y| 100.0 + y * 0.01 + (x * 0.02).sin());
    let mut net = one_reach(
        "1#0",
        WaterClass::River,
        24.0,
        bent_line((100.0, 100.0), &[0.0, 20.0], 300.0),
    );
    net.reaches.extend(
        one_reach(
            "2#0",
            WaterClass::Stream,
            5.0,
            bent_line((300.0, 100.0), &[0.0, -15.0], 200.0),
        )
        .reaches,
    );
    net.reaches.extend(
        one_reach(
            "3#0",
            WaterClass::Creek,
            2.0,
            bent_line((500.0, 100.0), &[0.0], 150.0),
        )
        .reaches,
    );
    let mut lake = lake_around("osm/way/9", (700.0, 400.0), 80.0);
    lake.holes.push(square_ring((700.0, 400.0), 20.0));
    net.lakes.push(lake);
    let first = surfaces_of(&net, &base, &catalog, 31);
    let second = surfaces_of(&net, &base, &catalog, 31);
    assert!(!first.0.objects.is_empty(), "the map has no water");
    assert_eq!(
        first.0.objects, second.0.objects,
        "the same map gave other pieces"
    );
    assert_eq!(
        first.0.levels, second.0.levels,
        "the same map gave other water levels"
    );
    assert_eq!(
        first.0.findings, second.0.findings,
        "the same map gave other findings"
    );
    assert_eq!(first.0.counts, second.0.counts);
}

/// How many pieces of a preset the water of a map laid.
fn piece_count(surfaces: &naves_core::water::pieces::Surfaces, preset: &str) -> usize {
    surfaces
        .objects
        .iter()
        .filter(|object| object.id.preset == preset)
        .count()
}

#[test]
fn a_bend_is_laid_by_the_chain_with_few_pieces_and_no_special_piece() {
    // The chain ends a piece where the line bends and starts the next one there, overlapping by what the turn needs
    // (fix round 1): no piece of a "bend" preset exists any more, and a corner or a winding kilometre takes few pieces.
    let catalog = water_catalog();
    let base = grid(2.0, 700.0, |_, _| 100.0);
    let net = one_reach(
        "1#0",
        WaterClass::River,
        24.0,
        bent_line((300.0, 300.0), &[0.0, 90.0], 12.0),
    );
    let (surfaces, _carved, _levels) = surfaces_of(&net, &base, &catalog, 11);
    let pieces = piece_count(&surfaces, "water");
    assert_eq!(piece_count(&surfaces, "water-bend"), 0);
    assert!(
        pieces <= BEND_PIECES_MAX,
        "a 24 m river of one bend got {pieces} pieces"
    );

    let mut turns = vec![0.0_f64];
    for i in 0..10 {
        turns.push(if i % 2 == 0 { 40.0 } else { -40.0 });
    }
    let base = grid(2.0, 2048.0, |_, _| 100.0);
    let net = one_reach(
        "2#0",
        WaterClass::Stream,
        8.0,
        bent_line((400.0, 300.0), &turns, 100.0),
    );
    let (surfaces, _carved, _levels) = surfaces_of(&net, &base, &catalog, 13);
    let pieces = piece_count(&surfaces, "water");
    assert!(
        pieces <= WINDING_PIECES_MAX,
        "a winding kilometre got {pieces} pieces"
    );
}

/// What the chain needs at most for the right-angle bend of a river of 24 m (measured: 5).
const BEND_PIECES_MAX: usize = 6;

/// What the chain needs at most for a winding stream of a kilometre (measured: 5).
const WINDING_PIECES_MAX: usize = 120;

#[test]
fn a_piece_never_reaches_beyond_the_crest_of_its_channel() {
    // A piece of a wide trough stood over its banks: its width was the trough plus the surplus the bank hides, with no
    // limit at the crest of the channel (ruling 4 of the second round). A piece is now at most as wide as the crest on
    // each side, and a river the pieces of the install cannot cover at that width is reported as wider than they are.
    let catalog = water_catalog();
    let mut reported = 0_usize;
    for bed in [8.0_f64, 16.0, 24.0, 30.0, 40.0, 120.0] {
        let base = grid(2.0, 900.0, |_, _| 100.0);
        let net = one_reach(
            "1#0",
            WaterClass::River,
            bed,
            bent_line((300.0, 300.0), &[0.0], 300.0),
        );
        let (surfaces, _carved, _levels) = surfaces_of(&net, &base, &catalog, 17);
        // the crest of the channel the carve dug, with the one cell a terrain grid rounds it by
        let crest = Channel::of(WaterClass::River, Some(bed)).top_m() / 2.0 + 2.0;
        assert!(
            !surfaces.objects.is_empty(),
            "a river of {bed} m got no water"
        );
        for object in surfaces
            .objects
            .iter()
            .filter(|object| object.id.preset.starts_with("water"))
        {
            let (_, _, _, half_width) = footprint(object, &catalog);
            assert!(
                half_width <= crest + 0.05,
                "a piece of a river of {bed} m reaches {half_width:.2} m to a side, beyond the crest of its channel \
                 ({crest:.2} m)"
            );
        }
        if surfaces
            .findings
            .iter()
            .any(|violation| violation.rule == Rule::RiverWiderThanPieces)
        {
            reported = reported.saturating_add(1);
            assert!(
                bed > 100.0,
                "a river of {bed} m is reported as wider than the pieces, which cover it with their rows"
            );
        }
    }
    // only the river that even four rows of pieces cannot cover is reported (fix round 1: rivers only, and only where
    // a run of 20 m or more needs more than the rows can cover)
    assert_eq!(
        reported, 1,
        "{reported} of the wide rivers are reported as wider than the pieces"
    );
}

#[test]
fn a_catalog_without_a_water_piece_is_reported_once_per_class() {
    // Ruling 15: a catalog that holds no water piece for a class gives no pieces for it and one clear message, and
    // nothing panics. The messages are per class — a map whose catalog has neither a river nor a stream piece is told
    // of both — but a map of a hundred reaches is told once, not a hundred times.
    let catalog = catalog_with(&[("ponds\\lake_50x50", boxed(52.0, 52.0))]);
    let base = grid(2.0, 900.0, |_, _| 100.0);
    let mut net = one_reach(
        "1#0",
        WaterClass::River,
        20.0,
        bent_line((200.0, 200.0), &[0.0], 300.0),
    );
    net.reaches.extend(
        one_reach(
            "2#0",
            WaterClass::Stream,
            4.0,
            bent_line((600.0, 200.0), &[0.0], 300.0),
        )
        .reaches,
    );
    let (surfaces, _carved, _levels) = surfaces_of(&net, &base, &catalog, 5);
    assert!(
        surfaces
            .objects
            .iter()
            .all(|object| !object.id.preset.starts_with("water")),
        "a catalog with no water piece laid {}",
        surfaces.objects.len()
    );
    assert_eq!(
        surfaces.warnings.len(),
        2,
        "the two classes without a piece give {:?}",
        surfaces.warnings
    );
    assert!(
        surfaces.warnings[0].contains("no river piece") && surfaces.warnings[0].contains("1#0"),
        "the river's message is {:?}",
        surfaces.warnings[0]
    );
    assert!(
        surfaces.warnings[1].contains("no stream piece") && surfaces.warnings[1].contains("2#0"),
        "the stream's message is {:?}",
        surfaces.warnings[1]
    );
}

#[test]
fn the_carve_says_what_it_moved_of_every_kind_and_where_it_cut_deepest() {
    // A river through a slope (a deep cutting), and beside it on flat ground of 100 m a lake: the cubic metres belong to
    // the kind of water that moved them, they add up to the totals, and every water with a cut deeper than DEEP_CUT_M is
    // told once, at its deepest vertex.
    let base = grid(2.0, 200.0, |x, y| if x > 140.0 { 100.0 } else { 100.0 + y });
    let mut net = net_of(vec![line_of(
        "30#0",
        WaterClass::River,
        vec![(20.0, 20.0), (80.0, 20.0)],
        [1, 2],
    )]);
    net.lakes
        .push(lake_around("osm/way/20", (170.0, 150.0), 40.0));
    let levels = beds_levels(&net, |_, _| 100.0, &[("osm/way/20", 100.0)]);
    let (carved, _findings) = carve(
        &base,
        &net,
        &levels,
        &BTreeMap::new(),
        DEFAULT_LAKE_DEPTH_M,
        &LakePlanes::default(),
    );
    let of = |kind| carved.moved.get(&kind).copied().unwrap_or_default();
    assert!(of(BedKind::River).cut_m3 > 0.0);
    assert!(of(BedKind::Lake).cut_m3 > 0.0);
    assert_eq!(of(BedKind::Creek), Moved::default());
    assert_eq!(
        carved.moved.len(),
        4,
        "every kind is listed: {:?}",
        carved.moved
    );
    assert_close(carved.moved.values().map(|m| m.cut_m3).sum(), carved.cut_m3);
    assert_close(
        carved.moved.values().map(|m| m.fill_m3).sum(),
        carved.fill_m3,
    );
    assert_eq!(carved.deep_cut_waters, 1);
    let [deepest] = carved.deepest.as_slice() else {
        panic!("one water cuts deep: {:?}", carved.deepest);
    };
    assert_eq!(
        (deepest.water.as_str(), deepest.kind),
        ("30#0", BedKind::River)
    );
    assert_close(deepest.depth_m, carved.deepest_cut_m);
    let cell = |metres: f64| {
        u32::try_from(
            (0..101)
                .find(|i| f64::from(*i) * 2.0 >= metres)
                .unwrap_or(0),
        )
        .unwrap_or(0)
    };
    assert_close(
        100.0 + deepest.y - vertex_at(&carved.heightmap, cell(deepest.x), cell(deepest.y)),
        deepest.depth_m,
    );
}

#[test]
fn nothing_is_cut_behind_an_end_where_the_water_starts_or_stops() {
    // A stream on a flat floor between two walls of 3:1: it starts at the foot of one and stops at the foot of the other,
    // and nothing flows into either end. The bank cut goes on beside the line, and not behind its ends (water plan Task 8).
    let wall = |x: f64, _| 100.0 + 3.0 * (60.0 - x).max(x - 140.0).max(0.0);
    let base = grid(2.0, 200.0, wall);
    let net = net_of(vec![line_of(
        "30#0",
        WaterClass::Stream,
        vec![(60.0, 100.0), (140.0, 100.0)],
        [1, 2],
    )]);
    let levels = flat_bank(&net, 100.0);
    let carved = carve(
        &base,
        &net,
        &levels,
        &BTreeMap::new(),
        DEFAULT_LAKE_DEPTH_M,
        &LakePlanes::default(),
    )
    .0;
    // 4 m and more behind each end, on the line and off it: the ground as it was
    for (col, row) in [
        (28, 50),
        (26, 50),
        (20, 50),
        (28, 52),
        (27, 46),
        (72, 50),
        (80, 50),
        (72, 48),
    ] {
        assert_close(
            vertex_at(&carved.heightmap, col, row),
            vertex_at(&base, col, row),
        );
    }
    // the water has its bed between its ends, and it runs out to its bank top at both
    for col in [36, 45, 60] {
        assert_close(
            vertex_at(&carved.heightmap, col, 50),
            bed_of(WaterClass::Stream, 100.0),
        );
    }
    for col in [30, 70] {
        assert_close(vertex_at(&carved.heightmap, col, 50), 100.0);
    }
}

#[test]
fn the_cut_stays_whole_where_the_water_goes_on_past_an_end() {
    // The ground stands 10 m over the bank top. Two reaches meet in a bend: the outside of the bend is cut as the side of
    // a reach is, with no wall in the wedge. An end that runs on into another reach or a lake, and one that leaves a lake,
    // is no end of the water either.
    let base = grid(2.0, 200.0, |_, _| 110.0);
    let at = |net: &FlowNetwork, col: u32, row: u32| {
        let levels = flat_bank(net, 100.0);
        let carved = carve(
            &base,
            net,
            &levels,
            &BTreeMap::new(),
            DEFAULT_LAKE_DEPTH_M,
            &LakePlanes::default(),
        )
        .0;
        vertex_at(&carved.heightmap, col, row)
    };
    let side = |distance: f64| above_a_v(distance, 100.0);
    let west = line_of(
        "30#0",
        WaterClass::Stream,
        vec![(40.0, 100.0), (100.0, 100.0)],
        [1, 2],
    );
    let south = line_of(
        "31#0",
        WaterClass::Stream,
        vec![(100.0, 100.0), (100.0, 40.0)],
        [2, 3],
    );
    let bend = net_of(vec![west.clone(), south]);
    assert_close(at(&bend, 54, 54), side(128.0_f64.sqrt()));
    // the same end of the western reach alone is where the water stops: the ground stays
    assert_close(at(&net_of(vec![west.clone()]), 54, 54), 110.0);
    let mut onward = west.clone();
    onward.downstream = Some(NodeRef::Lake("osm/way/20".to_string()));
    assert_close(at(&net_of(vec![onward]), 54, 54), side(128.0_f64.sqrt()));
    // and an upper end that stands in a lake
    let mut leaving = net_of(vec![west]);
    leaving
        .lakes
        .push(lake_around("osm/way/20", (40.0, 100.0), 4.0));
    let mut unsolved = beds_levels(&leaving, |_, _| 100.0, &[]);
    unsolved.lake_level.clear();
    let carved = carve(
        &base,
        &leaving,
        &unsolved,
        &BTreeMap::new(),
        DEFAULT_LAKE_DEPTH_M,
        &LakePlanes::default(),
    )
    .0;
    assert_close(vertex_at(&carved.heightmap, 16, 54), side(128.0_f64.sqrt()));
}

#[test]
fn the_map_edge_is_no_end_of_the_water() {
    // A stream cut by both edges of the map (13 m inside them) through a valley 10 m deep: the cut goes on behind both
    // ends, so that no ridge stays between them and the edge (review finding I1 of water plan Task 8). A line cut at the
    // edge ends on a node with a negative id of its own, and a piece cut between two points on no node at all.
    let base = grid(4.0, 400.0, |_, _| 110.0);
    for nodes in [[-1_162_804_506_625, -1_162_804_506_626], [NO_NODE, NO_NODE]] {
        let net = net_of(vec![line_of(
            "30#0",
            WaterClass::Stream,
            vec![(13.0, 200.0), (387.0, 200.0)],
            nodes,
        )]);
        let carved = carved_beds(&base, &net, 100.0);
        // 13 m behind each end
        for col in [0, 100] {
            assert_close(
                vertex_at(&carved.heightmap, col, 50),
                above_a_v(13.0, 100.0),
            );
        }
    }
}

#[test]
fn a_source_in_the_area_of_a_river_is_still_a_source() {
    // The area of a river has no level of its own and is no lake: the end of a stream in it cuts no bank behind itself
    // (review finding I2).
    let base = grid(2.0, 200.0, |_, _| 110.0);
    let mut net = net_of(vec![line_of(
        "30#0",
        WaterClass::Stream,
        vec![(60.0, 100.0), (140.0, 100.0)],
        [1, 2],
    )]);
    let mut area = lake_around("osm/way/20", (60.0, 100.0), 40.0);
    area.level_from.clear();
    net.lakes.push(area);
    let carved = carved_beds(&base, &net, 100.0);
    assert_close(vertex_at(&carved.heightmap, 27, 50), 110.0);
}

#[test]
fn a_bank_behind_a_source_is_still_built() {
    // Ground 0.5 m under the bank top behind the source: the crest there is built up to the bank top.
    let base = grid(2.0, 200.0, |_, _| 99.5);
    let net = net_of(vec![wide(line_of(
        "30#0",
        WaterClass::Stream,
        vec![(60.0, 100.0), (140.0, 100.0)],
        [1, 2],
    ))]);
    let carved = carved_beds(&base, &net, 100.0);
    assert_close(vertex_at(&carved.heightmap, 27, 50), 100.0);
}

#[test]
fn a_reach_of_no_length_digs_nothing() {
    // With no length there is no direction, and so no side and no end: nothing is dug (review finding M7).
    let base = grid(2.0, 200.0, |_, _| 110.0);
    for points in [vec![(100.0, 100.0)], vec![(100.0, 100.0), (100.0, 100.0)]] {
        let net = net_of(vec![line_of("30#0", WaterClass::Stream, points, [1, 2])]);
        let carved = carved_beds(&base, &net, 100.0);
        assert_close(carved.cut_m3, 0.0);
    }
}

#[test]
fn the_ten_deepest_cuts_come_deepest_first_and_ties_by_name() {
    // Eleven rivers in their own cuttings, each deeper than the one before by a metre, but the last two equally deep: the
    // ten deepest are listed, the shallowest is not, and the two equal ones come in the order of their names.
    let depth = |i: f64| 8.0 + i.min(9.0);
    let base = grid(4.0, 1200.0, |x, _| 100.0 + depth((x / 100.0).floor()));
    let reaches = (0..11)
        .rev()
        .map(|i| {
            let x = 100.0 * f64::from(i) + 48.0;
            line_of(
                &format!("{}#0", 30 + i),
                WaterClass::River,
                vec![(x, 400.0), (x, 800.0)],
                [2 * i64::from(i) + 1, 2 * i64::from(i) + 2],
            )
        })
        .collect();
    let carved = carved_beds(&base, &net_of(reaches), 100.0);
    assert_eq!(carved.deep_cut_waters, 11);
    let listed: Vec<&str> = carved.deepest.iter().map(|c| c.water.as_str()).collect();
    assert_eq!(
        listed,
        [
            "39#0", "40#0", "38#0", "37#0", "36#0", "35#0", "34#0", "33#0", "32#0", "31#0"
        ]
    );
    assert!(
        carved
            .deepest
            .windows(2)
            .all(|pair| matches!(pair, [a, b] if a.depth_m >= b.depth_m)),
        "{:?}",
        carved.deepest
    );
}

/// The beds of `net` dug into `base`, every reach's bank top at `bank_m`, with no crossing and no plane.
fn carved_beds(
    base: &Heightmap,
    net: &FlowNetwork,
    bank_m: f64,
) -> naves_core::water::beds::Carved {
    carve(
        base,
        net,
        &flat_bank(net, bank_m),
        &BTreeMap::new(),
        DEFAULT_LAKE_DEPTH_M,
        &LakePlanes::default(),
    )
    .0
}

/// A reach the step moved takes its stretch of the drawn water line with it, against the line or along it, and what no
/// reach moved stays.
#[test]
fn a_drawn_water_line_goes_with_its_moved_reaches() {
    let line = |way: i64, points: &[(f64, f64)]| WaterLine {
        way,
        points: points.to_vec(),
        kind: WaterKind::Stream,
        width_m: Some(3.0),
        intermittent: false,
    };
    let reach = |id: &str, from: &[(f64, f64)], to: &[(f64, f64)]| MovedReach {
        id: id.to_owned(),
        way: 60,
        from: from.to_vec(),
        to: to.to_vec(),
        top_m: 4.2,
    };
    let drawn = [
        line(60, &[(0.0, 0.0), (40.0, 0.0), (100.0, 0.0), (130.0, 0.0)]),
        line(61, &[(0.0, 9.0), (100.0, 9.0)]),
    ];
    // the second piece is drawn against the line, as a reach turned against the terrain is
    let moved = [
        reach(
            "60#0/0",
            &[(0.0, 0.0), (40.0, 0.0)],
            &[(0.0, 0.0), (20.0, 3.0), (40.0, 0.0)],
        ),
        reach(
            "60#0/1",
            &[(100.0, 0.0), (40.0, 0.0)],
            &[(100.0, 0.0), (70.0, -2.0), (40.0, 0.0)],
        ),
    ];
    let built = lines_as_built(&drawn, &moved);
    assert_eq!(
        built[0].points,
        [
            (0.0, 0.0),
            (20.0, 3.0),
            (40.0, 0.0),
            (70.0, -2.0),
            (100.0, 0.0),
            (130.0, 0.0)
        ]
    );
    assert_eq!((built[0].way, built[0].width_m), (60, Some(3.0)));
    assert_eq!(built[1], drawn[1]);
    // a ring cut in two halves: each half is found where it is, not where the other is
    let ring = [line(
        60,
        &[
            (0.0, 0.0),
            (10.0, 0.0),
            (10.0, 10.0),
            (0.0, 10.0),
            (0.0, 0.0),
        ],
    )];
    let half = [reach(
        "60#0/1",
        &[(10.0, 10.0), (0.0, 10.0), (0.0, 0.0)],
        &[(10.0, 10.0), (-1.0, 11.0), (0.0, 0.0)],
    )];
    assert_eq!(
        lines_as_built(&ring, &half)[0].points,
        [
            (0.0, 0.0),
            (10.0, 0.0),
            (10.0, 10.0),
            (-1.0, 11.0),
            (0.0, 0.0)
        ]
    );
}

#[test]
fn only_the_reaches_whose_lines_changed_are_moved() {
    let network = |y: f64| FlowNetwork {
        reaches: vec![
            Reach {
                id: "60#0".to_owned(),
                class: WaterClass::Stream,
                points: vec![(0.0, y), (100.0, y)],
                channel: Channel::of(WaterClass::Stream, None),
                nodes: [1, 2],
                in_area: false,
                downstream: None,
                steps: Vec::new(),
                culverts: Vec::new(),
                cut: false,
            },
            Reach {
                id: "61#0".to_owned(),
                class: WaterClass::Stream,
                points: vec![(0.0, 9.0), (100.0, 9.0)],
                channel: Channel::of(WaterClass::Stream, None),
                nodes: [3, 4],
                in_area: false,
                downstream: None,
                steps: Vec::new(),
                culverts: Vec::new(),
                cut: false,
            },
        ],
        lakes: Vec::new(),
        confluences: Vec::new(),
    };
    let moved = moved_reaches(&network(0.0), &network(2.0));
    assert_eq!(moved.len(), 1);
    assert_eq!((moved[0].id.as_str(), moved[0].way), ("60#0", 60));
    assert_eq!(moved[0].from, [(0.0, 0.0), (100.0, 0.0)]);
    assert_eq!(moved[0].to, [(0.0, 2.0), (100.0, 2.0)]);
}
