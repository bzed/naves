// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The surroundings as built, and the exclusion mask that is made from them.

#![expect(
    clippy::unwrap_used,
    clippy::cast_precision_loss,
    reason = "test helper code; failing loudly is the point"
)]

use std::collections::BTreeMap;

use naves_core::catalog::Family;
use naves_core::features::{Feature, FeatureKind, Oneway, Source};
use naves_core::fill::Form;
use naves_core::heightmap::MapGeo;
use naves_core::lot::{LotArea, LotKind, Placement};
use naves_core::osm::{LandPolygon, OsmLand};
use naves_core::project::{Project, Scale};
use naves_core::roadfit::Pose;
use naves_core::roadnet::build_graph;
use naves_core::roadplace::{PlacedKind, PlacedNetwork, PlacedRoad, Slot};
use naves_core::surface::SurfaceClass;
use naves_core::surround::{
    BuiltLine, ExclusionMask, KeepKind, LineKind, Outline, Surroundings, area_surroundings,
    keep_free_m, osm_surroundings, road_surroundings,
};
use naves_formats::osm::{Node, OsmData, Way};

const MAP: f64 = 2000.0;

fn frame(horizontal: f64) -> (MapGeo, Scale) {
    let mut p = Project::new("S", 47.601, 12.985, MAP);
    p.scale.horizontal = horizontal;
    let geo = MapGeo::new(&p).unwrap();
    (geo, p.scale)
}

fn road_feature(way: i64, family: Family, tunnel: bool, points: &[(f64, f64)]) -> Feature {
    Feature {
        id: format!("osm/way/{way}/0"),
        way_id: way,
        source: Source::Osm,
        kind: FeatureKind::Road {
            family,
            drivable: true,
            bridge: false,
            tunnel,
            roundabout: false,
            layer: 0,
            use_sidepath: false,
            oneway: Oneway::No,
            paving: None,
            held: false,
            plan: false,
            earthwork: true,
            link: false,
        },
        points: points.to_vec(),
        nodes: (0..points.len())
            .map(|i| way * 100 + i64::try_from(i).unwrap())
            .collect(),
    }
}

fn pose(x: f64, y: f64) -> Pose {
    Pose { x, y, heading: 0.0 }
}

fn placed(
    stretch: &str,
    index: u32,
    kind: PlacedKind,
    from: (f64, f64),
    to: (f64, f64),
) -> PlacedRoad {
    PlacedRoad {
        slot: Slot {
            stretch: stretch.to_string(),
            index,
        },
        kind,
        family: Family::Asf3,
        drivable: true,
        model: "m".to_string(),
        origin: pose(from.0, from.1),
        start: pose(from.0, from.1),
        end: pose(to.0, to.1),
        width: 7.0,
        scale: 1.0,
        abreast: 1,
    }
}

fn kinds_of(s: &Surroundings, kind: KeepKind) -> Vec<&naves_core::surround::KeptShape> {
    s.kept.iter().filter(|k| k.kind == kind).collect()
}

fn tags(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
    pairs
        .iter()
        .map(|(k, v)| ((*k).to_string(), (*v).to_string()))
        .collect()
}

/// Adds a way through map positions to `data`, with its nodes (ids from `1000 * id`).
fn add_way(
    data: &mut OsmData,
    geo: &MapGeo,
    id: i64,
    points: &[(f64, f64)],
    pairs: &[(&str, &str)],
) {
    let mut ids = Vec::new();
    for (i, &(x, y)) in points.iter().enumerate() {
        // a closed way ends at its first node
        let at = if i > 0 && points.first() == Some(&(x, y)) {
            0
        } else {
            i
        };
        let node = id * 1000 + i64::try_from(at).unwrap();
        let (lat, lon) = geo.to_geo(x, y).unwrap();
        data.nodes.insert(
            node,
            Node {
                id: node,
                lat,
                lon,
                tags: BTreeMap::new(),
            },
        );
        ids.push(node);
    }
    data.ways.insert(
        id,
        Way {
            id,
            nodes: ids,
            tags: tags(pairs),
        },
    );
}

fn square(x: f64, y: f64, side: f64) -> Vec<(f64, f64)> {
    vec![
        (x, y),
        (x + side, y),
        (x + side, y + side),
        (x, y + side),
        (x, y),
    ]
}

#[test]
fn keep_free_m_is_the_table() {
    let rows = [
        (KeepKind::Road, 3.0, 1.0),
        (KeepKind::Path, 1.0, 0.5),
        (KeepKind::RailBed, 4.0, 4.0),
        (KeepKind::WaterBank, 2.0, 0.5),
        (KeepKind::Lot, 1.0, 1.0),
        (KeepKind::Building, 3.0, 1.0),
        (KeepKind::Deck, 2.0, 2.0),
        (KeepKind::PlacedModel, 2.0, 1.0),
        (KeepKind::PowerLine, 15.0, 0.0),
        (KeepKind::MinorPowerLine, 4.0, 0.0),
        (KeepKind::Aerialway, 10.0, 0.0),
        (KeepKind::Piste, 15.0, 15.0),
        (KeepKind::Cutline, 4.0, 0.0),
        (KeepKind::Aeroway, 10.0, 10.0),
    ];
    for (kind, trees, bushes) in rows {
        assert!(
            (keep_free_m(kind, Form::Tree) - trees).abs() < 1e-12,
            "{kind:?} trees"
        );
        assert!(
            (keep_free_m(kind, Form::Bush) - bushes).abs() < 1e-12,
            "{kind:?} bushes"
        );
    }
}

#[test]
fn a_placed_piece_keeps_its_strip_free() {
    let features = [road_feature(
        1,
        Family::Asf3,
        false,
        &[(0.0, 0.0), (100.0, 0.0)],
    )];
    let graph = build_graph(&features);
    let id = graph.stretches[0].id.clone();
    let net = PlacedNetwork {
        roads: vec![placed(&id, 0, PlacedKind::Piece, (0.0, 0.0), (50.0, 0.0))],
        ..PlacedNetwork::default()
    };
    let s = road_surroundings(&graph, &net, &features, None);
    let roads = kinds_of(&s, KeepKind::Road);
    // the placed piece only: the stretch has something placed, so its own line keeps nothing
    assert_eq!(roads.len(), 1);
    let Outline::Strip { line, half_m } = &roads[0].outline else {
        panic!("a strip");
    };
    assert_eq!(line, &vec![(0.0, 0.0), (50.0, 0.0)]);
    assert!((half_m - 3.5).abs() < 1e-12);
    assert!((roads[0].trees_m - 3.0).abs() < 1e-12 && (roads[0].bushes_m - 1.0).abs() < 1e-12);

    let mask = ExclusionMask::new(&s, MAP);
    // 5 m from the middle is 1.5 m from the edge: a tree needs 3, a bush 1
    assert!(mask.blocked((25.0, 5.0), Form::Tree));
    assert!(!mask.blocked((25.0, 5.0), Form::Bush));
    assert!(mask.blocked((25.0, 4.4), Form::Bush));
    assert!(!mask.blocked((25.0, 7.0), Form::Tree));
    // the unplaced rest of the OSM line keeps nothing
    assert!(!mask.blocked((80.0, 0.0), Form::Tree));
    let (kind, distance) = mask.nearest((25.0, 5.0), 10.0).unwrap();
    assert_eq!(kind, KeepKind::Road);
    assert!((distance - 1.5).abs() < 1e-9);
    assert!(mask.nearest((25.0, 50.0), 10.0).is_none());
    let (_, inside) = mask.nearest((25.0, 1.0), 10.0).unwrap();
    assert!(inside < 0.0);
}

#[test]
fn a_dropped_line_and_a_tunnel_keep_nothing_free() {
    let tunnel = road_feature(2, Family::Asf3, true, &[(0.0, 100.0), (100.0, 100.0)]);
    let dropped = road_feature(3, Family::Asf3, false, &[(0.0, 200.0), (100.0, 200.0)]);
    let graph = build_graph(std::slice::from_ref(&tunnel));
    assert!(graph.stretches[0].tunnel);
    let features = [tunnel, dropped];
    let s = road_surroundings(&graph, &PlacedNetwork::default(), &features, None);
    assert_eq!(kinds_of(&s, KeepKind::Road).len(), 0);
    assert_eq!(s.lines.len(), 2);
    assert!(
        s.lines
            .iter()
            .all(|l| l.built.is_empty() && l.kind == LineKind::Road)
    );
    let mask = ExclusionMask::new(&s, MAP);
    assert!(!mask.blocked((50.0, 100.0), Form::Tree));
    assert!(!mask.blocked((50.0, 200.0), Form::Bush));
}

#[test]
fn a_deck_keeps_trees_from_under_the_bridge() {
    let deck = vec![(0.0, 0.0), (20.0, 0.0), (20.0, 6.0), (0.0, 6.0)];
    let s = area_surroundings(&[], &[deck], &[]);
    let mask = ExclusionMask::new(&s, MAP);
    assert!(mask.blocked((10.0, 3.0), Form::Tree));
    assert!(mask.blocked((10.0, 3.0), Form::Bush));
    assert!(mask.blocked((10.0, 7.5), Form::Tree));
    assert!(mask.blocked((10.0, 7.5), Form::Bush));
    assert!(!mask.blocked((10.0, 9.0), Form::Tree));
    assert!(!mask.blocked((10.0, 9.0), Form::Bush));
}

#[test]
fn bushes_grow_under_a_power_line_and_trees_do_not() {
    let (geo, scale) = frame(1.0);
    let mut data = OsmData::default();
    add_way(
        &mut data,
        &geo,
        10,
        &[(100.0, 500.0), (300.0, 500.0)],
        &[("power", "line")],
    );
    add_way(
        &mut data,
        &geo,
        11,
        &[(100.0, 800.0), (300.0, 800.0)],
        &[("power", "minor_line")],
    );
    let s = osm_surroundings(&data, &OsmLand::default(), &geo, &scale, false);
    let mask = ExclusionMask::new(&s, MAP);
    assert!(mask.blocked((200.0, 510.0), Form::Tree));
    assert!(!mask.blocked((200.0, 520.0), Form::Tree));
    assert!(!mask.blocked((200.0, 500.0), Form::Bush));
    assert!(mask.blocked((200.0, 803.0), Form::Tree));
    assert!(!mask.blocked((200.0, 806.0), Form::Tree));
    assert_eq!(kinds_of(&s, KeepKind::PowerLine).len(), 1);
    assert_eq!(kinds_of(&s, KeepKind::MinorPowerLine).len(), 1);
}

#[test]
fn a_built_line_pairs_the_osm_line_with_its_pieces() {
    let features = [
        road_feature(1, Family::Asf3, false, &[(0.0, 0.0), (100.0, 0.0)]),
        road_feature(2, Family::Asf3, false, &[(50.0, -50.0), (50.0, 50.0)]),
    ];
    let graph = build_graph(&features);
    let way1 = graph
        .stretches
        .iter()
        .find(|s| s.id.starts_with("1:"))
        .unwrap()
        .id
        .clone();
    let way2 = graph
        .stretches
        .iter()
        .find(|s| s.id.starts_with("2:"))
        .unwrap()
        .id
        .clone();
    let net = PlacedNetwork {
        roads: vec![
            placed(&way1, 0, PlacedKind::Piece, (0.0, 0.0), (25.0, 1.0)),
            placed(&way1, 1, PlacedKind::Piece, (25.0, 1.0), (45.0, 0.0)),
            placed(
                &format!("{way1}|{way2}"),
                0,
                PlacedKind::Junction,
                (45.0, 0.0),
                (55.0, 0.0),
            ),
            placed(&way1, 2, PlacedKind::Piece, (70.0, 0.0), (100.0, 0.0)),
            placed(&way2, 0, PlacedKind::Piece, (50.0, -50.0), (50.0, -10.0)),
        ],
        ..PlacedNetwork::default()
    };
    let s = road_surroundings(&graph, &net, &features, None);
    let line = |id: &str| -> &BuiltLine { s.lines.iter().find(|l| l.id == id).unwrap() };
    let one = line("osm/way/1/0");
    assert_eq!(one.kind, LineKind::Road);
    assert_eq!(one.original, features[0].points);
    assert!((one.half_width_m - 3.5).abs() < 1e-12);
    // the first pieces and the junction join into one run; the gap starts a second
    assert_eq!(
        one.built,
        vec![
            vec![(0.0, 0.0), (25.0, 1.0), (45.0, 0.0), (55.0, 0.0)],
            vec![(70.0, 0.0), (100.0, 0.0)],
        ]
    );
    // the junction runs along way 1: the side way keeps its own course and width
    let two = line("osm/way/2/0");
    assert_eq!(two.built, vec![vec![(50.0, -50.0), (50.0, -10.0)]]);
    assert!((two.half_width_m - 3.5).abs() < 1e-12);
}

/// Two collinear ways that meet at a plain joint are one stretch, named by the lower way.
fn two_ways_one_stretch() -> [Feature; 2] {
    let mut a = road_feature(5, Family::Asf3, false, &[(0.0, 0.0), (50.0, 0.0)]);
    let mut b = road_feature(6, Family::Asf3, false, &[(50.0, 0.0), (100.0, 0.0)]);
    a.nodes = vec![1, 2];
    b.nodes = vec![2, 3];
    [a, b]
}

#[test]
fn a_way_merged_into_a_stretch_gets_its_own_pieces() {
    let features = two_ways_one_stretch();
    let graph = build_graph(&features);
    assert_eq!(graph.stretches.len(), 1);
    let id = graph.stretches[0].id.clone();
    let net = PlacedNetwork {
        roads: vec![
            placed(&id, 0, PlacedKind::Piece, (0.0, 0.0), (50.0, 0.0)),
            placed(&id, 1, PlacedKind::Piece, (50.0, 0.0), (100.0, 0.0)),
        ],
        ..PlacedNetwork::default()
    };
    let s = road_surroundings(&graph, &net, &features, None);
    let line = |id: &str| s.lines.iter().find(|l| l.id == id).unwrap();
    assert_eq!(
        line("osm/way/5/0").built,
        vec![vec![(0.0, 0.0), (50.0, 0.0)]]
    );
    assert_eq!(
        line("osm/way/6/0").built,
        vec![vec![(50.0, 0.0), (100.0, 0.0)]]
    );
}

#[test]
fn an_unplaced_stretch_of_two_ways_is_split_between_them() {
    let features = two_ways_one_stretch();
    let graph = build_graph(&features);
    let s = road_surroundings(&graph, &PlacedNetwork::default(), &features, None);
    let line = |id: &str| s.lines.iter().find(|l| l.id == id).unwrap();
    assert_eq!(
        line("osm/way/5/0").built,
        vec![vec![(0.0, 0.0), (50.0, 0.0)]]
    );
    assert_eq!(
        line("osm/way/6/0").built,
        vec![vec![(50.0, 0.0), (100.0, 0.0)]]
    );
}

#[test]
fn an_unplaced_stretch_keeps_its_own_line() {
    let features = [
        road_feature(
            3,
            Family::Grav,
            false,
            &[(0.0, 0.0), (60.0, 0.0), (100.0, 30.0)],
        ),
        Feature {
            id: "osm/way/4/0".to_string(),
            way_id: 4,
            source: Source::Osm,
            kind: FeatureKind::Path {
                width_m: 1.5,
                street: false,
            },
            points: vec![(0.0, 300.0), (100.0, 300.0)],
            nodes: vec![1, 2],
        },
    ];
    let graph = build_graph(&features);
    let s = road_surroundings(&graph, &PlacedNetwork::default(), &features, None);
    let roads = kinds_of(&s, KeepKind::Road);
    assert_eq!(roads.len(), 1);
    let Outline::Strip { line, half_m } = &roads[0].outline else {
        panic!("a strip");
    };
    assert_eq!(line, &features[0].points);
    assert!((half_m - Family::Grav.width_m() / 2.0).abs() < 1e-12);
    let paths = kinds_of(&s, KeepKind::Path);
    assert_eq!(paths.len(), 1);
    assert!(
        matches!(&paths[0].outline, Outline::Strip { half_m, .. } if (half_m - 0.75).abs() < 1e-12)
    );
    let road_line = s.lines.iter().find(|l| l.id == "osm/way/3/0").unwrap();
    assert_eq!(road_line.built, vec![features[0].points.clone()]);
    let path_line = s.lines.iter().find(|l| l.id == "osm/way/4/0").unwrap();
    assert_eq!(path_line.kind, LineKind::Path);
    assert_eq!(path_line.built, vec![features[1].points.clone()]);
}

fn lot(outer: Vec<(f64, f64)>) -> LotArea {
    LotArea {
        id: "osm/way/9".to_string(),
        kind: LotKind::CarPark,
        placement: Placement::Ground,
        outer,
        holes: Vec::new(),
        area_m2: 0.0,
        surface_tag: None,
        holes_dropped: 0,
    }
}

#[test]
fn buildings_lakes_lots_and_placed_models_are_kept_free() {
    let (geo, scale) = frame(1.0);
    let mut data = OsmData::default();
    add_way(
        &mut data,
        &geo,
        20,
        &square(100.0, 100.0, 20.0),
        &[("building", "yes")],
    );
    let ring: Vec<(f64, f64)> = square(500.0, 500.0, 100.0)
        .iter()
        .map(|&(x, y)| geo.to_geo(x, y).unwrap())
        .collect();
    let land = OsmLand {
        polygons: vec![LandPolygon {
            class: SurfaceClass::WaterBed,
            priority: 3,
            outer: ring,
            holes: Vec::new(),
        }],
        ..OsmLand::default()
    };
    let mut s = osm_surroundings(&data, &land, &geo, &scale, true);
    s.merge(area_surroundings(
        &[lot(square(1000.0, 1000.0, 30.0))],
        &[],
        &[square(1500.0, 1500.0, 5.0)],
    ));
    assert_eq!(kinds_of(&s, KeepKind::Building).len(), 1);
    assert_eq!(kinds_of(&s, KeepKind::WaterBank).len(), 1);
    assert_eq!(kinds_of(&s, KeepKind::Lot).len(), 1);
    assert_eq!(kinds_of(&s, KeepKind::PlacedModel).len(), 1);
    let mask = ExclusionMask::new(&s, MAP);
    // building: 3 m for trees, 1 m for bushes
    assert!(mask.blocked((110.0, 98.0), Form::Tree));
    assert!(!mask.blocked((110.0, 98.0), Form::Bush));
    assert!(!mask.blocked((110.0, 95.0), Form::Tree));
    // a lake is kept free all through, not only at its outline
    assert!(mask.blocked((550.0, 550.0), Form::Tree));
    assert!(mask.blocked((550.0, 550.0), Form::Bush));
    assert!(mask.blocked((550.0, 498.5), Form::Tree));
    assert!(!mask.blocked((550.0, 497.0), Form::Tree));
    // lot: 1 m
    assert!(mask.blocked((1015.0, 1015.0), Form::Bush));
    assert!(mask.blocked((1015.0, 999.5), Form::Tree));
    assert!(!mask.blocked((1015.0, 998.0), Form::Tree));
    // placed model: 2 m trees, 1 m bushes
    assert!(mask.blocked((1502.0, 1498.5), Form::Tree));
    assert!(!mask.blocked((1502.0, 1498.5), Form::Bush));
}

#[test]
fn waterway_lines_have_nominal_widths_until_the_water_stage() {
    let (geo, scale) = frame(0.5);
    let mut data = OsmData::default();
    let lines = [
        (30, "river", Some("10")),
        (31, "river", None),
        (32, "canal", None),
        (33, "stream", None),
        (34, "ditch", None),
        (35, "drain", None),
    ];
    for (i, (id, kind, width)) in lines.iter().enumerate() {
        let y = 100.0 + 100.0 * i as f64;
        let mut pairs = vec![("waterway", *kind)];
        if let Some(w) = width {
            pairs.push(("width", *w));
        }
        add_way(&mut data, &geo, *id, &[(100.0, y), (300.0, y)], &pairs);
    }
    let s = osm_surroundings(&data, &OsmLand::default(), &geo, &scale, true);
    let halves: Vec<f64> = kinds_of(&s, KeepKind::WaterBank)
        .iter()
        .map(|k| match &k.outline {
            Outline::Strip { half_m, .. } => *half_m,
            Outline::Ring { .. } => f64::NAN,
        })
        .collect();
    let expected = [2.5, 3.0, 3.0, 1.0, 0.5, 0.5];
    assert_eq!(halves.len(), expected.len());
    for (got, want) in halves.iter().zip(expected) {
        assert!((got - want).abs() < 1e-9, "{halves:?}");
    }
    assert_eq!(s.lines.len(), 6);
    assert!(
        s.lines
            .iter()
            .all(|l| l.kind == LineKind::Water && l.built == vec![l.original.clone()])
    );
    let river = s.lines.iter().find(|l| l.id == "osm/way/30").unwrap();
    assert!((river.half_width_m - 2.5).abs() < 1e-9);
    // once the water stage supplies banks, the lines are no longer added
    let without = osm_surroundings(&data, &OsmLand::default(), &geo, &scale, false);
    assert!(without.lines.is_empty() && without.kept.is_empty());
}

#[test]
fn cutlines_aeroways_pistes_and_aerialways_are_kept_free() {
    let (geo, scale) = frame(0.5);
    let mut data = OsmData::default();
    add_way(
        &mut data,
        &geo,
        40,
        &[(100.0, 100.0), (300.0, 100.0)],
        &[("man_made", "cutline")],
    );
    add_way(
        &mut data,
        &geo,
        41,
        &[(100.0, 300.0), (300.0, 300.0)],
        &[("man_made", "cutline"), ("width", "20")],
    );
    add_way(
        &mut data,
        &geo,
        42,
        &[(100.0, 500.0), (300.0, 500.0)],
        &[("aeroway", "runway")],
    );
    add_way(
        &mut data,
        &geo,
        43,
        &square(100.0, 700.0, 40.0),
        &[("aeroway", "apron")],
    );
    add_way(
        &mut data,
        &geo,
        44,
        &[(100.0, 900.0), (300.0, 900.0)],
        &[("piste:type", "downhill")],
    );
    add_way(
        &mut data,
        &geo,
        45,
        &[(100.0, 1100.0), (300.0, 1100.0)],
        &[("aerialway", "gondola")],
    );
    let s = osm_surroundings(&data, &OsmLand::default(), &geo, &scale, false);
    let cut = kinds_of(&s, KeepKind::Cutline);
    assert_eq!(cut.len(), 2);
    // default 4 m; a 20 m wide cutline on a half scale map keeps 5 m
    assert!((cut[0].trees_m - 4.0).abs() < 1e-9);
    assert!((cut[1].trees_m - 5.0).abs() < 1e-9);
    assert_eq!(kinds_of(&s, KeepKind::Aeroway).len(), 2);
    assert_eq!(kinds_of(&s, KeepKind::Piste).len(), 1);
    assert_eq!(kinds_of(&s, KeepKind::Aerialway).len(), 1);
    let mask = ExclusionMask::new(&s, MAP);
    assert!(mask.blocked((200.0, 103.0), Form::Tree));
    assert!(!mask.blocked((200.0, 105.0), Form::Tree));
    assert!(mask.blocked((200.0, 304.0), Form::Tree));
    assert!(!mask.blocked((200.0, 306.0), Form::Tree));
    assert!(mask.blocked((200.0, 912.0), Form::Bush));
    assert!(mask.blocked((200.0, 1108.0), Form::Tree));
    assert!(!mask.blocked((200.0, 1108.0), Form::Bush));
    assert!(mask.blocked((120.0, 745.0), Form::Bush));
}

#[test]
fn the_mask_answers_a_million_points_in_a_second() {
    let mut state = 0x9e37_79b9_7f4a_7c15_u64;
    let mut next = move || {
        state = state
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        (state >> 11) as f64 / (1_u64 << 53) as f64
    };
    let size = 10_000.0;
    let mut s = Surroundings::default();
    for i in 0..10_000 {
        let (x, y) = (next() * size, next() * size);
        let (dx, dy) = (next() * 60.0 - 30.0, next() * 60.0 - 30.0);
        let outline = if i % 3 == 0 {
            Outline::Ring {
                outer: vec![(x, y), (x + 10.0, y), (x + 10.0, y + 10.0), (x, y + 10.0)],
                holes: Vec::new(),
            }
        } else {
            Outline::Strip {
                line: vec![(x, y), (x + dx, y + dy)],
                half_m: 3.0,
            }
        };
        let kind = if i % 3 == 0 {
            KeepKind::Building
        } else {
            KeepKind::Road
        };
        s.kept.push(naves_core::surround::KeptShape {
            kind,
            outline,
            trees_m: keep_free_m(kind, Form::Tree),
            bushes_m: keep_free_m(kind, Form::Bush),
        });
    }
    let mask = ExclusionMask::new(&s, size);
    let points: Vec<(f64, f64)> = (0..1_000_000)
        .map(|_| (next() * size, next() * size))
        .collect();
    let started = std::time::Instant::now();
    let blocked = points
        .iter()
        .filter(|&&p| mask.blocked(p, Form::Tree))
        .count();
    let took = started.elapsed();
    let limit = if cfg!(debug_assertions) { 10.0 } else { 1.0 };
    assert!(blocked > 0 && blocked < 1_000_000);
    assert!(took.as_secs_f64() < limit, "a million points took {took:?}");
}

#[test]
fn a_junction_between_two_ways_of_a_through_road_is_split_between_them() {
    let mut a = road_feature(1, Family::Asf3, false, &[(0.0, 0.0), (50.0, 0.0)]);
    let mut b = road_feature(2, Family::Asf3, false, &[(50.0, 0.0), (100.0, 0.0)]);
    let mut side = road_feature(3, Family::Asf3, false, &[(50.0, 0.0), (50.0, 50.0)]);
    a.nodes = vec![1, 2];
    b.nodes = vec![2, 3];
    side.nodes = vec![2, 4];
    let features = [a, b, side];
    let graph = build_graph(&features);
    let id = |way: &str| {
        graph
            .stretches
            .iter()
            .find(|s| s.id.starts_with(way))
            .unwrap()
            .id
            .clone()
    };
    let (one, two, three) = (id("1:"), id("2:"), id("3:"));
    let net = PlacedNetwork {
        roads: vec![
            placed(&one, 0, PlacedKind::Piece, (0.0, 0.0), (45.0, 0.0)),
            placed(
                &format!("{one}|{two}|{three}"),
                0,
                PlacedKind::Junction,
                (45.0, 0.0),
                (55.0, 0.0),
            ),
            placed(&two, 0, PlacedKind::Piece, (55.0, 0.0), (100.0, 0.0)),
        ],
        ..PlacedNetwork::default()
    };
    let s = road_surroundings(&graph, &net, &features, None);
    let line = |id: &str| s.lines.iter().find(|l| l.id == id).unwrap();
    assert_eq!(
        line("osm/way/1/0").built,
        vec![vec![(0.0, 0.0), (45.0, 0.0), (50.0, 0.0)]]
    );
    assert_eq!(
        line("osm/way/2/0").built,
        vec![vec![(50.0, 0.0), (55.0, 0.0), (100.0, 0.0)]]
    );
    // the side way has nothing placed: its own line, without the junction
    assert_eq!(
        line("osm/way/3/0").built,
        vec![vec![(50.0, 0.0), (50.0, 50.0)]]
    );
}
