// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The surroundings as built, and the exclusion mask that is made from them.

#![expect(
    clippy::unwrap_used,
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    clippy::indexing_slicing,
    clippy::panic,
    reason = "test helper code; failing loudly is the point"
)]

use std::collections::{BTreeMap, BTreeSet};

use naves_core::catalog::Family;
use naves_core::features::{Feature, FeatureKind, Oneway, Source};
use naves_core::fill::Form;
use naves_core::heightmap::Heightmap;
use naves_core::heightmap::MapGeo;
use naves_core::lot::{LotArea, LotKind, Placement};
use naves_core::objects::{Override, PinnedEdit};
use naves_core::osm::{LandPolygon, OsmLand};
use naves_core::power::LineClass;
use naves_core::power::edits::apply_power_edits;
use naves_core::power::lines::power_lines;
use naves_core::power::poles::{Arm, Pole, PoleGround, PowerNet, Span, place_poles};
use naves_core::project::{Project, Scale};
use naves_core::roadfit::Pose;
use naves_core::roadnet::build_graph;
use naves_core::roadplace::{PlacedKind, PlacedNetwork, PlacedRoad, Slot};
use naves_core::surface::SurfaceClass;
use naves_core::surface::SurfaceGrid;
use naves_core::surround::{
    BuiltLine, Earthwork, ExclusionMask, FOLLOW_REAL_M, Followed, Followers, GROUND_FROM_M,
    KeepKind, KeptShape, LineKind, Outline, Surroundings, YOUNG_ONLY_FROM_M, area_surroundings,
    earthwork_ground, follow_line, follow_point, keep_free_m, osm_surroundings, path_surroundings,
    paths_as_built, power_surroundings, rail_bed_surroundings, rail_lines, road_surroundings,
    water_surroundings,
};
use naves_core::water::network::FlowNetwork;
use naves_core::water::wet::WaterSheet;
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
            unclassified: false,
            small_street: false,
            look: naves_core::catalog::RoadLook::Own,
            service: false,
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
        // the 2 m in front of an entrance: nothing of the shape itself, and nothing beyond it
        (KeepKind::Entrance, 0.01, 0.01),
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
fn the_ground_in_front_of_an_entrance_is_kept_free() {
    // the 2 m in front of a door of the house of a farm: a tree and a bush keep out of it, and nothing needs to be
    // kept beyond it
    let front = KeepKind::Entrance;
    let s = Surroundings {
        lines: Vec::new(),
        kept: vec![KeptShape {
            kind: front,
            outline: Outline::Ring {
                outer: square(10.0, 10.0, 2.0),
                holes: Vec::new(),
            },
            trees_m: keep_free_m(front, Form::Tree),
            bushes_m: keep_free_m(front, Form::Bush),
            way: None,
            crown_air_m: None,
        }],
    };
    let mask = ExclusionMask::new(&s, MAP);
    for form in [Form::Tree, Form::Bush] {
        assert!(
            mask.blocked((11.0, 11.0), form),
            "{form:?} inside the front"
        );
        assert!(
            !mask.blocked((12.1, 11.0), form),
            "{form:?} 0.1 m beside the front"
        );
    }
}

/// A painted path from `points`: a driveway of a lot when `street`, a footpath otherwise.
fn path_feature(way: i64, street: bool, points: &[(f64, f64)]) -> Feature {
    Feature {
        id: format!("osm/way/{way}/0"),
        way_id: way,
        source: Source::Osm,
        kind: FeatureKind::Path {
            width_m: 3.0,
            street,
            trackbed: false,
            paving: None,
        },
        points: points.to_vec(),
        nodes: (0..points.len())
            .map(|i| way * 100 + i64::try_from(i).unwrap())
            .collect(),
    }
}

/// The line of the strips that keep the paths free, as `(x, y)` points.
fn path_lines(s: &Surroundings) -> Vec<Vec<(f64, f64)>> {
    kinds_of(s, KeepKind::Path)
        .iter()
        .map(|shape| match &shape.outline {
            Outline::Strip { line, .. } => line.clone(),
            Outline::Ring { .. } => panic!("a path is a strip"),
        })
        .collect()
}

/// The `built` runs of the line of the feature `id`.
fn built_of(s: &Surroundings, id: &str) -> Vec<Vec<(f64, f64)>> {
    let line = s.lines.iter().find(|l| l.id == id);
    assert!(line.is_some(), "no line for {id}");
    line.unwrap().built.clone()
}

#[test]
fn the_paths_after_a_cut_are_the_paths_of_the_features_now() {
    // what `road_surroundings` leaves: a strip and a line per path
    let planned = vec![
        // a wall of a house crosses it at 40 m
        path_feature(201, true, &[(0.0, 0.0), (100.0, 0.0)]),
        // its road end stands in a house: it goes
        path_feature(202, true, &[(0.0, 200.0), (10.0, 200.0)]),
        // a footpath, which no cut touches
        path_feature(203, false, &[(0.0, 300.0), (100.0, 300.0)]),
    ];
    let mut s = path_surroundings(&planned);
    for feature in &planned {
        let FeatureKind::Path { width_m, .. } = feature.kind else {
            panic!("a path")
        };
        s.lines.push(BuiltLine {
            id: feature.id.clone(),
            kind: LineKind::Path,
            original: feature.points.clone(),
            built: vec![feature.points.clone()],
            half_width_m: width_m / 2.0,
            unpaved: false,
            main: false,
        });
    }
    let walls = [
        [(40.0, -5.0), (60.0, -5.0), (60.0, 5.0), (40.0, 5.0)],
        [(-5.0, 195.0), (5.0, 195.0), (5.0, 205.0), (-5.0, 205.0)],
    ];
    let outlines: Vec<&[(f64, f64)]> = walls.iter().map(<[(f64, f64); 4]>::as_slice).collect();
    let mut features = planned;
    let cuts = naves_core::buildings::network::cut_at_walls(&mut features, &outlines, &[]);
    assert_eq!((cuts.cut, cuts.gone), (1, 1), "one cut, one gone");

    paths_as_built(&mut s, &features);

    // the strips are those of the two paths that are left, at the courses they have now
    assert_eq!(
        path_lines(&s),
        [
            vec![(0.0, 0.0), (40.0, 0.0)],
            vec![(0.0, 300.0), (100.0, 300.0)],
        ]
    );
    // the line of the cut driveway follows it, the one of the driveway that went has nothing built, and the course of
    // OpenStreetMap stays in both for the forest to close over
    assert_eq!(
        built_of(&s, "osm/way/201/0"),
        [vec![(0.0, 0.0), (40.0, 0.0)]]
    );
    assert_eq!(built_of(&s, "osm/way/202/0"), Vec::<Vec<(f64, f64)>>::new());
    assert_eq!(
        built_of(&s, "osm/way/203/0"),
        [vec![(0.0, 300.0), (100.0, 300.0)]]
    );
    let originals: Vec<&Vec<(f64, f64)>> = s.lines.iter().map(|l| &l.original).collect();
    assert_eq!(
        originals,
        [
            &vec![(0.0, 0.0), (100.0, 0.0)],
            &vec![(0.0, 200.0), (10.0, 200.0)],
            &vec![(0.0, 300.0), (100.0, 300.0)],
        ]
    );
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
fn only_motorways_and_the_like_are_main_roads() {
    let families = [
        Family::Asf1,
        Family::Asf2,
        Family::Asf3,
        Family::City,
        Family::Grav,
        Family::Mud,
    ];
    let features: Vec<_> = families
        .iter()
        .zip(1..)
        .map(|(&family, n)| {
            let y = f64::from(n) * 100.0;
            road_feature(i64::from(n), family, false, &[(0.0, y), (100.0, y)])
        })
        .collect();
    let graph = build_graph(&features);
    let s = road_surroundings(&graph, &PlacedNetwork::default(), &features, None);
    let main: Vec<bool> = s.lines.iter().map(|l| l.main).collect();
    assert_eq!(main, [true, true, false, false, false, false]);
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
                trackbed: false,
                paving: None,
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
            way: None,
            crown_air_m: None,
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

// ---- roadside features follow the line (design 9.2 rule 3) ----

fn strip_shape(line: &[(f64, f64)], half_m: f64) -> KeptShape {
    KeptShape {
        kind: KeepKind::Road,
        outline: Outline::Strip {
            line: line.to_vec(),
            half_m,
        },
        trees_m: keep_free_m(KeepKind::Road, Form::Tree),
        bushes_m: keep_free_m(KeepKind::Road, Form::Bush),
        way: None,
        crown_air_m: None,
    }
}

/// A road OSM draws at y = 100 and the build put at `built_y` (`None`: nothing built).
fn road_world(built_y: Option<f64>) -> (Surroundings, ExclusionMask) {
    let built: Vec<Vec<(f64, f64)>> = built_y
        .map(|y| vec![vec![(0.0, y), (200.0, y)]])
        .unwrap_or_default();
    let mut s = Surroundings::default();
    s.lines.push(BuiltLine {
        id: "w1".to_string(),
        kind: LineKind::Road,
        original: vec![(0.0, 100.0), (200.0, 100.0)],
        built: built.clone(),
        half_width_m: 3.5,
        unpaved: false,
        main: false,
    });
    for run in &built {
        s.kept.push(strip_shape(run, 3.5));
    }
    let mask = ExclusionMask::new(&s, 400.0);
    (s, mask)
}

fn hedge(y: f64) -> Vec<(f64, f64)> {
    (0..=40).map(|i| (f64::from(i) * 5.0, y)).collect()
}

#[test]
fn a_hedge_beside_a_moved_road_follows_it_on_its_side() {
    let (s, mask) = road_world(Some(120.0));
    for (y, sign) in [(102.0, 1.0), (98.0, -1.0)] {
        let followed = follow_line(&hedge(y), Form::Bush, &Followers::new(&s), &mask, 1.0);
        assert_eq!(followed.runs.len(), 1, "the run is unbroken");
        assert!(followed.dropped_m.abs() < 1e-9);
        assert!(followed.moved_m > 100.0);
        for p in &followed.runs[0] {
            let off = (p.1 - 120.0) * sign;
            assert!(off >= 3.5 + 1.5 - 1e-9, "{p:?} is {off} m from the centre");
        }
    }
}

#[test]
fn a_tree_too_close_to_a_real_width_road_is_pushed_to_its_edge() {
    let mut s = Surroundings::default();
    s.lines.push(BuiltLine {
        id: "w1".to_string(),
        kind: LineKind::Road,
        original: vec![(0.0, 100.0), (200.0, 100.0)],
        built: vec![vec![(0.0, 100.0), (200.0, 100.0)]],
        half_width_m: 3.5,
        unpaved: false,
        main: false,
    });
    s.kept
        .push(strip_shape(&[(0.0, 100.0), (200.0, 100.0)], 3.5));
    let mask = ExclusionMask::new(&s, 400.0);
    // half width 3.5 + keep 3 + gap 0.5
    match follow_point((50.0, 101.0), Form::Tree, &Followers::new(&s), &mask, 1.0) {
        Followed::Moved(p) => {
            assert!(
                (p.0 - 50.0).abs() < 1e-9 && (p.1 - 107.0).abs() < 1e-9,
                "{p:?}"
            );
        }
        other => panic!("{other:?}"),
    }
    // a tree that is far enough stays
    assert_eq!(
        follow_point((50.0, 110.0), Form::Tree, &Followers::new(&s), &mask, 1.0),
        Followed::Stays
    );
}

#[test]
fn a_feature_far_from_any_line_stays() {
    let (s, mask) = road_world(Some(120.0));
    let at = (50.0, 100.0 + FOLLOW_REAL_M + 1.0);
    assert_eq!(
        follow_point(at, Form::Tree, &Followers::new(&s), &mask, 1.0),
        Followed::Stays
    );
    // the follow distance is real metres times the horizontal scale
    assert!(matches!(
        follow_point(at, Form::Tree, &Followers::new(&s), &mask, 1.1),
        Followed::Moved(_)
    ));
    let far = follow_line(&hedge(160.0), Form::Bush, &Followers::new(&s), &mask, 1.0);
    assert_eq!(far.runs.len(), 1);
    assert!(far.runs[0].iter().all(|p| (p.1 - 160.0).abs() < 1e-9));
    assert!(far.moved_m.abs() < 1e-9);
}

#[test]
fn a_feature_beside_a_dropped_road_stays() {
    let (s, mask) = road_world(None);
    assert_eq!(
        follow_point((50.0, 102.0), Form::Tree, &Followers::new(&s), &mask, 1.0),
        Followed::Stays
    );
    let line = follow_line(&hedge(102.0), Form::Bush, &Followers::new(&s), &mask, 1.0);
    assert_eq!(line.runs.len(), 1);
    assert!(line.runs[0].iter().all(|p| (p.1 - 102.0).abs() < 1e-9));
    // a road that was built more than the search distance away is a road that left
    let (s, mask) = road_world(Some(100.0 + 40.0));
    assert_eq!(
        follow_point((50.0, 102.0), Form::Tree, &Followers::new(&s), &mask, 1.0),
        Followed::Stays
    );
}

#[test]
fn a_hedge_that_ends_at_a_road_is_not_bent_along_it() {
    let (s, mask) = road_world(Some(100.0));
    let across: Vec<(f64, f64)> = vec![(100.0, 140.0), (100.0, 101.0)];
    let followed = follow_line(&across, Form::Bush, &Followers::new(&s), &mask, 1.0);
    assert!(followed.moved_m.abs() < 1e-9);
    assert_eq!(followed.runs.len(), 1);
    for p in &followed.runs[0] {
        assert!((p.0 - 100.0).abs() < 1e-9, "{p:?} was bent");
        assert!(p.1 >= 100.0 + 3.5 + 1.0 - 1e-9, "{p:?} is on the road");
    }
    assert!(followed.dropped_m > 0.0, "the part on the road is cut");
}

#[test]
fn a_follower_with_no_free_place_is_dropped_and_counted() {
    let (mut s, _) = road_world(Some(100.0));
    s.kept.push(KeptShape {
        kind: KeepKind::Building,
        outline: Outline::Ring {
            outer: square(40.0, 104.0, 30.0),
            holes: Vec::new(),
        },
        trees_m: 3.0,
        bushes_m: 1.0,
        way: None,
        crown_air_m: None,
    });
    let mask = ExclusionMask::new(&s, 400.0);
    assert_eq!(
        follow_point((50.0, 101.0), Form::Tree, &Followers::new(&s), &mask, 1.0),
        Followed::Dropped
    );
    let line = follow_line(
        &[(45.0, 101.0), (55.0, 101.0)],
        Form::Tree,
        &Followers::new(&s),
        &mask,
        1.0,
    );
    assert_eq!(line.runs.len(), 0);
    assert!((line.dropped_m - 10.0).abs() < 1e-9, "{}", line.dropped_m);
    assert!(line.dropped_m >= 9.0, "{}", line.dropped_m);
}

// ---- earthwork ----

fn flat(size: u32, cell: f32, f: impl Fn(u32, u32) -> f32) -> Heightmap {
    let mut h = Vec::new();
    for row in 0..size {
        for col in 0..size {
            h.push(f(col, row));
        }
    }
    Heightmap {
        size,
        cell_m: cell,
        h,
    }
}

#[test]
fn earthwork_is_the_height_difference() {
    let base = flat(5, 10.0, |_, _| 10.0);
    let shaped = flat(5, 10.0, |c, r| match (c, r) {
        (1, 1) => 13.0,
        (3, 3) => f32::NAN,
        (4, 0) => 7.0,
        _ => 10.0,
    });
    let earth = Earthwork::new(&base, &shaped);
    assert!((earth.moved_m((10.0, 10.0)) - 3.0).abs() < 1e-6);
    assert!(
        (earth.moved_m((12.0, 14.0)) - 3.0).abs() < 1e-6,
        "the cell it lies in"
    );
    assert!(
        (earth.moved_m((40.0, 0.0)) - 3.0).abs() < 1e-6,
        "lowered counts too"
    );
    assert!(earth.moved_m((30.0, 30.0)).abs() < 1e-9, "NaN is no move");
    assert!(earth.moved_m((f64::NAN, 3.0)).abs() < 1e-9);
    assert!(earth.moved_m((-50.0, 1e9)).is_finite());
    const { assert!(YOUNG_ONLY_FROM_M > GROUND_FROM_M) };
}

/// 9 vertices of 10 m (a map of 90 m, 36 surface cells of 2.5 m): the columns 0 and 1 are cut by 20 m, the
/// columns 5 to 8 are filled by 1 m.
fn cut_and_fill() -> (Heightmap, Heightmap) {
    let base = flat(9, 10.0, |_, _| 50.0);
    let shaped = flat(9, 10.0, |c, _| match c {
        0 | 1 => 30.0,
        5..=8 => 51.0,
        _ => 50.0,
    });
    (base, shaped)
}

fn grid_of(class: SurfaceClass) -> SurfaceGrid {
    SurfaceGrid::from_fn(36, 2.5, |_, _| class)
}

#[test]
fn a_steep_cut_in_a_meadow_is_rock_and_a_flat_fill_is_grass() {
    let (base, shaped) = cut_and_fill();
    let earth = Earthwork::new(&base, &shaped);
    let mut grid = grid_of(SurfaceClass::Meadow);
    let edited = grid.cell_index(30, 18).unwrap();
    grid.mark_edited(edited);
    let changed = earthwork_ground(&mut grid, &earth, &shaped);
    assert_eq!(grid.at(15.0, 45.0), SurfaceClass::Rock, "the cut face");
    assert_eq!(
        grid.at(5.0, 45.0),
        SurfaceClass::Grass,
        "the flat floor of the cut"
    );
    assert_eq!(grid.at(66.0, 45.0), SurfaceClass::Grass, "the fill");
    assert_eq!(
        grid.at(30.0, 45.0),
        SurfaceClass::Meadow,
        "untouched ground"
    );
    assert_eq!(
        grid.class_of(edited),
        Some(SurfaceClass::Meadow),
        "an edited cell"
    );
    let meadow = (0..36 * 36)
        .filter(|i| grid.class_of(*i) == Some(SurfaceClass::Meadow))
        .count();
    assert_eq!(changed, 36 * 36 - meadow);
    // a second run changes nothing
    assert_eq!(earthwork_ground(&mut grid, &earth, &shaped), 0);
    for class in [
        SurfaceClass::Farmland,
        SurfaceClass::Orchard,
        SurfaceClass::Settlement,
    ] {
        let mut g = grid_of(class);
        earthwork_ground(&mut g, &earth, &shaped);
        assert_eq!(g.at(5.0, 45.0), SurfaceClass::Grass);
    }
}

#[test]
fn forest_floor_on_earthwork_stays() {
    // only the flat fill (columns 5 to 8 raised by 1 m) and a flat cut
    let base = flat(9, 10.0, |_, _| 50.0);
    let shaped = flat(9, 10.0, |c, _| if c >= 5 { 51.0 } else { 50.0 });
    let earth = Earthwork::new(&base, &shaped);
    for class in [
        SurfaceClass::ForestConifer,
        SurfaceClass::ForestDeciduous,
        SurfaceClass::Tarmac,
        SurfaceClass::WaterBed,
        SurfaceClass::Snow,
    ] {
        let mut grid = grid_of(class);
        assert_eq!(earthwork_ground(&mut grid, &earth, &shaped), 0);
        assert_eq!(grid, grid_of(class));
    }
}

#[test]
fn steep_earthwork_is_rock_whatever_the_class_but_not_tarmac_or_water() {
    let (base, shaped) = cut_and_fill();
    let earth = Earthwork::new(&base, &shaped);
    for class in [
        SurfaceClass::ForestConifer,
        SurfaceClass::ForestDeciduous,
        SurfaceClass::Snow,
        SurfaceClass::Soil,
    ] {
        let mut grid = grid_of(class);
        assert!(earthwork_ground(&mut grid, &earth, &shaped) > 0);
        assert_eq!(grid.at(15.0, 45.0), SurfaceClass::Rock, "{class:?}");
        assert_eq!(grid.at(5.0, 45.0), class, "flat cut floor keeps {class:?}");
    }
    for class in [SurfaceClass::Tarmac, SurfaceClass::WaterBed] {
        let mut grid = grid_of(class);
        assert_eq!(earthwork_ground(&mut grid, &earth, &shaped), 0);
    }
    let mut grid = grid_of(SurfaceClass::ForestConifer);
    let edited = grid.cell_index(6, 18).unwrap();
    grid.mark_edited(edited);
    earthwork_ground(&mut grid, &earth, &shaped);
    assert_eq!(grid.class_of(edited), Some(SurfaceClass::ForestConifer));
}

// ---- round 1 of the review ----

#[test]
fn an_l_shaped_hedge_is_cut_where_it_turns_away_from_the_road() {
    let (s, mask) = road_world(Some(120.0));
    // along the road at y = 102, then away from it (north) at x = 200 across the built road
    let mut line = hedge(102.0);
    line.extend((1..=20).map(|i| (200.0, 102.0 + f64::from(i) * 2.0)));
    let followed = follow_line(&line, Form::Bush, &Followers::new(&s), &mask, 1.0);
    for run in &followed.runs {
        for w in run.windows(2) {
            let step = (w[1].0 - w[0].0).hypot(w[1].1 - w[0].1);
            assert!(step <= 4.0 + 1e-9, "{w:?} jumps {step} m");
            // no segment crosses the strip of the built road
            let (lo, hi) = (w[0].1.min(w[1].1), w[0].1.max(w[1].1));
            assert!(!(lo < 116.5 && hi > 123.5), "{w:?} crosses the road");
        }
    }
    assert!(followed.runs.len() >= 2);
}

#[test]
fn a_hedge_longer_than_the_road_is_cut_where_the_road_ends() {
    let (s, mask) = road_world(Some(120.0));
    // runs on past the end of the road at x = 200 (the road is 200 m long)
    let line: Vec<(f64, f64)> = (0..=60).map(|i| (f64::from(i) * 5.0, 102.0)).collect();
    let followed = follow_line(&line, Form::Bush, &Followers::new(&s), &mask, 1.0);
    for run in &followed.runs {
        for w in run.windows(2) {
            let step = (w[1].0 - w[0].0).hypot(w[1].1 - w[0].1);
            assert!(step > 0.01, "duplicate point {w:?}");
            assert!(step <= 4.0 + 1e-9, "{w:?} jumps {step} m");
        }
    }
    assert!(followed.runs.len() >= 2, "moved part and the part beyond");
}

#[test]
fn the_lengths_add_up() {
    let (s, mask) = road_world(Some(120.0));
    let f = Followers::new(&s);
    let followed = follow_line(&[(10.0, 102.0), (20.0, 102.0)], Form::Bush, &f, &mask, 1.0);
    assert!(
        (followed.moved_m - 10.0).abs() < 1e-9,
        "{}",
        followed.moved_m
    );
    assert!(followed.dropped_m.abs() < 1e-9);
}

#[test]
fn a_built_line_that_runs_the_other_way_keeps_the_side() {
    let mut s = Surroundings::default();
    s.lines.push(BuiltLine {
        id: "w1".to_string(),
        kind: LineKind::Road,
        original: vec![(0.0, 100.0), (200.0, 100.0)],
        built: vec![vec![(200.0, 120.0), (0.0, 120.0)]],
        half_width_m: 3.5,
        unpaved: false,
        main: false,
    });
    s.kept
        .push(strip_shape(&[(0.0, 120.0), (200.0, 120.0)], 3.5));
    let mask = ExclusionMask::new(&s, 400.0);
    let f = Followers::new(&s);
    for (y, side) in [(102.0, 1.0), (98.0, -1.0)] {
        match follow_point((50.0, y), Form::Bush, &f, &mask, 1.0) {
            Followed::Moved(p) => assert!((p.1 - 120.0) * side >= 5.0 - 1e-9, "{p:?}"),
            other => panic!("{other:?}"),
        }
    }
}

#[test]
fn rails_and_waterways_are_followed_with_their_own_strips() {
    for (kind, keep, tree_keep) in [
        (LineKind::Rail, KeepKind::RailBed, 4.0),
        (LineKind::Water, KeepKind::WaterBank, 2.0),
    ] {
        let mut s = Surroundings::default();
        s.lines.push(BuiltLine {
            id: "l".to_string(),
            kind,
            original: vec![(0.0, 100.0), (200.0, 100.0)],
            built: vec![vec![(0.0, 110.0), (200.0, 110.0)]],
            half_width_m: 2.0,
            unpaved: false,
            main: false,
        });
        s.kept.push(KeptShape {
            kind: keep,
            outline: Outline::Strip {
                line: vec![(0.0, 110.0), (200.0, 110.0)],
                half_m: 2.0,
            },
            trees_m: keep_free_m(keep, Form::Tree),
            bushes_m: keep_free_m(keep, Form::Bush),
            way: None,
            crown_air_m: None,
        });
        let mask = ExclusionMask::new(&s, 400.0);
        match follow_point((50.0, 101.0), Form::Tree, &Followers::new(&s), &mask, 1.0) {
            Followed::Moved(p) => assert!(
                (p.1 - (110.0 + 2.0 + tree_keep + 0.5)).abs() < 1e-9,
                "{kind:?} {p:?}"
            ),
            other => panic!("{other:?}"),
        }
    }
    // a footpath is not followed
    let mut s = Surroundings::default();
    s.lines.push(BuiltLine {
        id: "p".to_string(),
        kind: LineKind::Path,
        original: vec![(0.0, 100.0), (200.0, 100.0)],
        built: vec![vec![(0.0, 110.0), (200.0, 110.0)]],
        half_width_m: 1.0,
        unpaved: false,
        main: false,
    });
    let mask = ExclusionMask::new(&s, 400.0);
    assert_eq!(
        follow_point((50.0, 101.0), Form::Tree, &Followers::new(&s), &mask, 1.0),
        Followed::Stays
    );
}

#[test]
fn followers_find_their_line_fast() {
    let mut state = 0x1234_5678_9abc_def0_u64;
    let mut next = move || {
        state = state
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        (state >> 11) as f64 / (1_u64 << 53) as f64
    };
    let size = 4000.0;
    let mut s = Surroundings::default();
    for i in 0..5000 {
        let (x, y) = (next() * size, next() * size);
        let (dx, dy) = (next() * 200.0 - 100.0, next() * 200.0 - 100.0);
        s.lines.push(BuiltLine {
            id: format!("w{i}"),
            kind: LineKind::Road,
            original: vec![(x, y), (x + dx, y + dy)],
            built: vec![vec![(x + 3.0, y + 3.0), (x + dx + 3.0, y + dy + 3.0)]],
            half_width_m: 3.5,
            unpaved: false,
            main: false,
        });
    }
    let mask = ExclusionMask::new(&s, size);
    let f = Followers::new(&s);
    let start = std::time::Instant::now();
    let mut moved = 0;
    for _ in 0..50_000 {
        let at = (next() * size, next() * size);
        if matches!(
            follow_point(at, Form::Tree, &f, &mask, 1.0),
            Followed::Moved(_)
        ) {
            moved += 1;
        }
    }
    assert!(moved > 0);
    assert!(start.elapsed().as_secs() < 10, "{:?}", start.elapsed());
}

/// Adds nodes at map positions with the given ids to `data`.
fn add_nodes(data: &mut OsmData, geo: &MapGeo, nodes: &[(i64, (f64, f64))]) {
    for &(id, (x, y)) in nodes {
        let (lat, lon) = geo.to_geo(x, y).unwrap();
        data.nodes.insert(
            id,
            Node {
                id,
                lat,
                lon,
                tags: BTreeMap::new(),
            },
        );
    }
}

fn open_way(id: i64, nodes: &[i64]) -> Way {
    Way {
        id,
        nodes: nodes.to_vec(),
        tags: BTreeMap::new(),
    }
}

#[test]
fn a_multipolygon_of_open_members_is_joined_into_a_ring() {
    use naves_formats::osm::{Member, MemberType, Relation};
    let (geo, scale) = frame(1.0);
    let mut data = OsmData::default();
    add_nodes(
        &mut data,
        &geo,
        &[
            (1, (100.0, 100.0)),
            (2, (200.0, 100.0)),
            (3, (200.0, 200.0)),
            (4, (100.0, 200.0)),
        ],
    );
    // the ring is cut in two at the nodes 1 and 3; the second half runs the other way round
    data.ways.insert(20, open_way(20, &[1, 2, 3]));
    data.ways.insert(21, open_way(21, &[1, 4, 3]));
    data.relations.insert(
        30,
        Relation {
            id: 30,
            members: [20, 21]
                .map(|id| Member {
                    kind: MemberType::Way,
                    id,
                    role: "outer".to_owned(),
                })
                .to_vec(),
            tags: tags(&[("type", "multipolygon"), ("building", "yes")]),
        },
    );
    let s = osm_surroundings(&data, &OsmLand::default(), &geo, &scale, false);
    assert_eq!(kinds_of(&s, KeepKind::Building).len(), 1, "one building");
    let mask = ExclusionMask::new(&s, MAP);
    assert!(mask.blocked((150.0, 150.0), Form::Tree), "inside the ring");
    assert!(!mask.blocked((300.0, 150.0), Form::Tree), "outside it");
}

#[test]
fn members_that_do_not_close_make_no_ring() {
    use naves_formats::osm::{Member, MemberType, Relation};
    let (geo, scale) = frame(1.0);
    let mut data = OsmData::default();
    add_nodes(
        &mut data,
        &geo,
        &[
            (1, (100.0, 100.0)),
            (2, (200.0, 100.0)),
            (3, (200.0, 200.0)),
        ],
    );
    data.ways.insert(20, open_way(20, &[1, 2, 3]));
    data.relations.insert(
        30,
        Relation {
            id: 30,
            members: vec![Member {
                kind: MemberType::Way,
                id: 20,
                role: "outer".to_owned(),
            }],
            tags: tags(&[("type", "multipolygon"), ("building", "yes")]),
        },
    );
    let s = osm_surroundings(&data, &OsmLand::default(), &geo, &scale, false);
    assert_eq!(kinds_of(&s, KeepKind::Building).len(), 0);
}

fn rail_strip(y: f64, half: f64, rank: u8) -> naves_core::profile::RoadStrip {
    naves_core::profile::RoadStrip {
        slots: vec![0],
        joints: vec![(0.0, y, 10.0), (200.0, y, 10.0)],
        bridge: Vec::new(),
        junction: Vec::new(),
        side_slope: Vec::new(),
        half_width: half,
        rank,
    }
}

#[test]
fn the_bed_of_a_railway_keeps_trees_and_bushes_off() {
    let single = naves_core::profile::RoadStrip {
        joints: vec![(0.0, 300.0, 10.0)],
        ..rail_strip(300.0, 2.5, 3)
    };
    let s = rail_bed_surroundings(&[rail_strip(100.0, 2.5, 3), single], &[], &[]);
    assert_eq!(s.kept.len(), 1);
    assert_eq!(s.kept[0].kind, KeepKind::RailBed);
    let mask = ExclusionMask::new(&s, 500.0);
    // on the bed, and within the 4 m a tree keeps from it
    assert!(mask.blocked((100.0, 101.0), Form::Tree));
    assert!(mask.blocked((100.0, 105.0), Form::Tree));
    assert!(!mask.blocked((100.0, 110.0), Form::Tree));
    assert!(!mask.blocked((100.0, 300.0), Form::Bush));
}

#[test]
fn the_deck_of_a_rail_bridge_and_a_bed_without_track_are_kept_free_and_an_abandoned_line_is_a_path()
{
    let deck = rail_strip(100.0, 2.5, 3);
    let lines = [(vec![(0.0, 200.0), (200.0, 200.0)], 2.5)];
    // the bed of an abandoned line (the rank of a path) is none of the bed's: it is kept as every path is
    let abandoned = rail_strip(400.0, 2.5, naves_core::railbed::PATH_RANK);
    let s = rail_bed_surroundings(std::slice::from_ref(&abandoned), &[deck], &lines);
    let kinds: Vec<KeepKind> = s.kept.iter().map(|k| k.kind).collect();
    assert_eq!(kinds, vec![KeepKind::Deck, KeepKind::RailBed]);
    let mask = ExclusionMask::new(&s, 500.0);
    // a deck keeps 2 m of trees and bushes from its edge, as a road bridge does
    assert!(mask.blocked((100.0, 104.0), Form::Tree));
    assert!(!mask.blocked((100.0, 105.0), Form::Tree));
    assert!(mask.blocked((100.0, 104.0), Form::Bush));
    // the bed of a line with no track
    assert!(mask.blocked((100.0, 205.0), Form::Tree));
    assert!(!mask.blocked((100.0, 210.0), Form::Tree));
    // the abandoned line gets nothing from here
    assert!(!mask.blocked((100.0, 400.0), Form::Tree));
}

fn rail_feature(way: i64, points: &[(f64, f64)], trackbed_only: bool, tunnel: bool) -> Feature {
    Feature {
        id: format!("osm/way/{way}/0"),
        way_id: way,
        source: Source::Osm,
        kind: FeatureKind::Rail {
            set: Family::Rail,
            trackbed_only,
            bridge: false,
            tunnel,
            service: None,
            layer: 0,
            tracks: 1,
        },
        points: points.to_vec(),
        nodes: (0..points.len())
            .map(|i| way * 100 + i64::try_from(i).unwrap())
            .collect(),
    }
}

#[test]
fn a_railway_is_a_built_line_of_the_pieces_laid_on_it() {
    use naves_core::roadnet::Rails;
    let features = [
        rail_feature(7, &[(0.0, 100.0), (200.0, 100.0)], false, false),
        // an abandoned line is a path, a tunnel has no track at the surface
        rail_feature(8, &[(0.0, 300.0), (200.0, 300.0)], true, false),
        rail_feature(9, &[(0.0, 400.0), (200.0, 400.0)], false, true),
    ];
    // the track was moved 10 m north of the line of OpenStreetMap; the pieces of way 8 and 9 are none (no track there)
    let chains = vec![vec![
        placed("7:1-2", 0, PlacedKind::Piece, (0.0, 110.0), (100.0, 110.0)),
        placed(
            "7:1-2",
            1,
            PlacedKind::Piece,
            (100.0, 110.0),
            (200.0, 110.0),
        ),
    ]];
    let lines = rail_lines(&chains, &Rails::default(), &features, &|_| 2.5);
    assert_eq!(lines.len(), 1, "{lines:?}");
    let line = &lines[0];
    assert_eq!(line.kind, LineKind::Rail);
    assert_eq!(line.id, "osm/way/7/0");
    assert_eq!(line.original, features[0].points);
    assert_eq!(
        line.built,
        vec![vec![(0.0, 110.0), (100.0, 110.0), (200.0, 110.0)]]
    );
    assert!((line.half_width_m - 2.5).abs() < 1e-12);
    // what follows it keeps off the bed of the line as built, on the side where the old line was
    let mut s = Surroundings::default();
    s.lines.extend(lines);
    s.merge(rail_bed_surroundings(
        &[rail_strip(110.0, 2.5, 3)],
        &[],
        &[],
    ));
    let mask = ExclusionMask::new(&s, 400.0);
    match follow_point((50.0, 108.0), Form::Tree, &Followers::new(&s), &mask, 1.0) {
        Followed::Moved(p) => assert!(p.1 >= 110.0 + 2.5 + 4.0 - 1e-9, "{p:?}"),
        other => panic!("{other:?}"),
    }
}

// --- the strip of a built power line (power line design 5.7) ----------------------------------------------------

/// A power way of a scene: its id, its `power` value and its points.
type PowerWay<'a> = (i64, &'a str, &'a [(f64, f64)]);

/// A scene of power ways on a flat map, their surroundings from OpenStreetMap and their poles and spans.
struct PowerScene {
    data: OsmData,
    geo: MapGeo,
    scale: Scale,
}

impl PowerScene {
    fn new(ways: &[PowerWay<'_>]) -> PowerScene {
        let (geo, scale) = frame(1.0);
        let mut data = OsmData::default();
        for &(id, kind, points) in ways {
            add_way(&mut data, &geo, id, points, &[("power", kind)]);
        }
        PowerScene { data, geo, scale }
    }

    /// Makes the first node of way `b` the last node of way `a`.
    fn join(&mut self, a: i64, b: i64) {
        let last = *self.data.ways[&a].nodes.last().unwrap();
        self.data.ways.get_mut(&b).unwrap().nodes[0] = last;
    }

    fn osm(&self) -> Surroundings {
        osm_surroundings(
            &self.data,
            &OsmLand::default(),
            &self.geo,
            &self.scale,
            false,
        )
    }

    fn net(&self, built: &Surroundings) -> PowerNet {
        let size = self.geo.map_size_m();
        let heightmap = Heightmap {
            size: 64,
            cell_m: (size / 63.0) as f32,
            h: vec![100.0; 64 * 64],
        };
        place_poles(
            &power_lines(&self.data, &self.geo),
            &PoleGround {
                surroundings: built,
                heightmap: &heightmap,
                map_size_m: size,
                scale_h: 1.0,
            },
        )
    }
}

fn line_of(shape: &KeptShape) -> &[(f64, f64)] {
    match &shape.outline {
        Outline::Strip { line, .. } => line,
        Outline::Ring { .. } => &[],
    }
}

/// The strips of the small lines: the built ones (with crown air) and the OpenStreetMap ones.
fn strips_of(around: &Surroundings, built: bool) -> Vec<&KeptShape> {
    kinds_of(around, KeepKind::MinorPowerLine)
        .into_iter()
        .filter(|k| k.crown_air_m.is_some() == built)
        .collect()
}

/// The points of the x axis that the strips cover, sampled every metre: `(x, built, osm)`.
fn covered(around: &Surroundings, x0: f64, x1: f64) -> Vec<(f64, usize, usize)> {
    let count = |built: bool, x: f64| {
        strips_of(around, built)
            .iter()
            .flat_map(|k| line_of(k).windows(2))
            .filter(|w| {
                let (a, b) = (w[0].0.min(w[1].0), w[0].0.max(w[1].0));
                a < x && x <= b
            })
            .count()
    };
    let mut out = Vec::new();
    let mut x = x0 + 0.5;
    while x < x1 {
        out.push((x, count(true, x), count(false, x)));
        x += 1.0;
    }
    out
}

fn points_near(a: (f64, f64), b: (f64, f64)) -> bool {
    (a.0 - b.0).hypot(a.1 - b.1) < 0.01
}

#[test]
fn a_line_not_built_at_the_edge_keeps_its_strip() {
    let size = frame(1.0).0.map_size_m();
    let mut scene = PowerScene::new(&[
        (
            10,
            "minor_line",
            &[(size - 120.0, 500.0), (size - 2.7, 500.0)],
        ),
        (
            20,
            "minor_line",
            &[(size - 2.7, 500.0), (size - 2.7, 600.0)],
        ),
        (
            30,
            "minor_line",
            &[(size - 2.7, 500.0), (size + 50.0, 500.0)],
        ),
        (
            40,
            "minor_line",
            &[(size - 2.7, 900.0), (size + 50.0, 900.0)],
        ),
    ]);
    scene.join(10, 20);
    scene.join(10, 30);
    let osm = scene.osm();
    let net = scene.net(&osm);
    let mut around = osm.clone();
    power_surroundings(&mut around, &net);
    let built: BTreeSet<_> = strips_of(&around, true).iter().map(|k| k.way).collect();
    assert_eq!(built, BTreeSet::from([Some(10), Some(20)]));
    for way in [30, 40] {
        let of = |a: &Surroundings| -> Vec<KeptShape> {
            strips_of(a, false)
                .into_iter()
                .filter(|k| k.way == Some(way))
                .cloned()
                .collect()
        };
        assert_ne!(of(&osm).len(), 0, "way {way}");
        assert_eq!(of(&around), of(&osm), "way {way}");
    }
}

#[test]
fn the_strip_follows_the_poles() {
    let scene = PowerScene::new(&[
        (10, "minor_line", &[(100.0, 500.0), (340.0, 500.0)]),
        (20, "line", &[(100.0, 900.0), (340.0, 900.0)]),
    ]);
    let osm = scene.osm();
    // a house on the place of the second pole: it moves off the line
    let mut blocked = osm.clone();
    blocked.kept.push(KeptShape {
        kind: KeepKind::Building,
        outline: Outline::Ring {
            outer: square(176.0, 497.0, 8.0),
            holes: Vec::new(),
        },
        trees_m: 0.0,
        bushes_m: 0.0,
        way: None,
        crown_air_m: None,
    });
    let net = scene.net(&blocked);
    assert!(net.poles.iter().any(|p| p.moved), "{net:#?}");
    let mut around = osm.clone();
    power_surroundings(&mut around, &net);

    let strips = strips_of(&around, true);
    assert_eq!(strips.len(), 1, "{strips:#?}");
    let strip = strips[0];
    assert_eq!(
        (strip.way, strip.trees_m, strip.bushes_m, strip.crown_air_m),
        (Some(10), 4.0, 0.0, Some(2.5))
    );
    assert!(matches!(strip.outline, Outline::Strip { half_m, .. } if half_m == 0.0));
    let line = line_of(strip);
    let small: Vec<&Pole> = net
        .poles
        .iter()
        .filter(|p| p.class == LineClass::Minor)
        .collect();
    assert_eq!(line.len(), small.len());
    for pole in &small {
        assert!(line.iter().any(|&p| points_near(p, pole.at)), "{pole:?}");
    }
    assert!(
        strips_of(&around, false).is_empty(),
        "the OSM strip is gone"
    );
    // the line of high voltage has its towers: its strip runs along them
    let high = kinds_of(&around, KeepKind::PowerLine);
    assert_eq!(high.len(), 1, "{high:#?}");
    assert_eq!(line_of(high[0]).len(), net.poles.len() - small.len());
    // bushes keep 1 m from a pole and stay elsewhere in the strip
    let mask = ExclusionMask::new(&around, MAP);
    for pole in &small {
        assert!(mask.blocked((pole.at.0, pole.at.1 + 0.9), Form::Bush));
        assert!(mask.blocked((pole.at.0, pole.at.1 + 0.9), Form::Tree));
        assert!(!mask.blocked((pole.at.0 + 0.8, pole.at.1 + 0.8), Form::Bush));
    }
}

#[test]
fn a_built_line_of_high_voltage_keeps_15_m() {
    let scene = PowerScene::new(&[(20, "line", &[(100.0, 900.0), (200.0, 900.0)])]);
    let pole = |x: f64| Pole {
        id: naves_core::objects::ObjectId {
            preset: "power".into(),
            feature: format!("x/{x}"),
            slot: 0,
        },
        at: (x, 901.0),
        yaw: 0.0,
        model: String::new(),
        class: LineClass::High,
        foot_m: 0.0,
        added: false,
        moved: false,
        joint: false,
    };
    let net = PowerNet {
        poles: vec![pole(100.0), pole(200.0)],
        spans: vec![Span {
            from: (0, Arm::Main),
            to: (1, Arm::Main),
            class: LineClass::High,
            way: 20,
            wired: true,
        }],
        ..PowerNet::default()
    };
    let mut around = scene.osm();
    power_surroundings(&mut around, &net);
    let strips = kinds_of(&around, KeepKind::PowerLine);
    assert_eq!(strips.len(), 1, "{strips:#?}");
    assert_eq!(
        (strips[0].way, strips[0].trees_m, strips[0].crown_air_m),
        (Some(20), 15.0, None)
    );
    assert_eq!(line_of(strips[0]), [(100.0, 901.0), (200.0, 901.0)]);
}

#[test]
fn a_stretch_without_wires_keeps_its_strip() {
    let scene = PowerScene::new(&[(10, "minor_line", &[(100.0, 500.0), (340.0, 500.0)])]);
    let osm = scene.osm();
    let mut net = scene.net(&osm);
    assert_eq!(net.spans.len(), 3, "{net:#?}");
    net.spans[1].wired = false;
    let mut around = osm.clone();
    power_surroundings(&mut around, &net);
    assert_eq!(strips_of(&around, true).len(), 2);
    let gap = strips_of(&around, false);
    assert_eq!(gap.len(), 1, "{gap:#?}");
    assert_eq!((gap[0].way, gap[0].trees_m), (Some(10), 4.0));
    for (x, built, plain) in covered(&around, 100.0, 340.0) {
        let want = if (180.0..260.0).contains(&x) {
            (0, 1)
        } else {
            (1, 0)
        };
        assert_eq!((built, plain), want, "at {x}");
    }
}

#[test]
fn a_line_that_is_not_built_keeps_its_strip_as_it_was() {
    let scene = PowerScene::new(&[
        (10, "minor_line", &[(100.0, 500.0), (340.0, 500.0)]),
        (11, "minor_line", &[(100.0, 700.0), (300.0, 700.0)]),
    ]);
    let osm = scene.osm();
    // a house over the whole second line: none of its poles finds a place
    let mut blocked = osm.clone();
    blocked.kept.push(KeptShape {
        kind: KeepKind::Building,
        outline: Outline::Ring {
            outer: vec![(20.0, 640.0), (400.0, 640.0), (400.0, 760.0), (20.0, 760.0)],
            holes: Vec::new(),
        },
        trees_m: 0.0,
        bushes_m: 0.0,
        way: None,
        crown_air_m: None,
    });
    let net = scene.net(&blocked);
    assert!(net.poles.iter().all(|p| p.at.1 < 600.0), "{net:#?}");
    let mut around = osm.clone();
    power_surroundings(&mut around, &net);
    let plain = strips_of(&around, false);
    assert_eq!(plain.len(), 1);
    assert!(osm.kept.contains(plain[0]), "{plain:#?}");
    assert_eq!(strips_of(&around, true).len(), 1);

    // and without any pole nothing changes at all
    let mut same = osm.clone();
    power_surroundings(&mut same, &PowerNet::default());
    assert_eq!(same, osm);
}

#[test]
fn a_line_of_two_ways_loses_both_old_strips() {
    let mut scene = PowerScene::new(&[
        (10, "minor_line", &[(100.0, 500.0), (150.0, 500.0)]),
        (11, "minor_line", &[(150.0, 500.0), (340.0, 500.0)]),
    ]);
    scene.join(10, 11);
    let osm = scene.osm();
    let net = scene.net(&osm);
    let mut around = osm.clone();
    power_surroundings(&mut around, &net);
    assert!(strips_of(&around, false).is_empty(), "{around:#?}");
    for (x, built, _) in covered(&around, 100.0, 340.0) {
        assert_eq!(built, 1, "at {x}");
    }

    // the span that runs over both ways has no wires: what is left is named by the way each part came from
    let mut cut = net.clone();
    let over = cut
        .spans
        .iter()
        .position(|s| {
            let x = [cut.poles[s.from.0].at.0, cut.poles[s.to.0].at.0];
            x[0].min(x[1]) < 150.0 && x[0].max(x[1]) > 150.0
        })
        .unwrap();
    cut.spans[over].wired = false;
    let mut around = osm.clone();
    power_surroundings(&mut around, &cut);
    let mut ways: Vec<_> = strips_of(&around, false).iter().map(|k| k.way).collect();
    ways.sort_unstable();
    assert_eq!(ways, [Some(10), Some(11)]);
    for (x, built, plain) in covered(&around, 100.0, 340.0) {
        assert_eq!(built + plain, 1, "at {x}");
    }
}

#[test]
fn a_way_drawn_twice_leaves_no_second_strip() {
    let line: &[(f64, f64)] = &[(100.0, 500.0), (340.0, 500.0)];
    let mut scene = PowerScene::new(&[(10, "minor_line", line), (11, "minor_line", line)]);
    let nodes = scene.data.ways[&10].nodes.clone();
    scene.data.ways.get_mut(&11).unwrap().nodes = nodes;
    let osm = scene.osm();
    let net = scene.net(&osm);
    let mut around = osm.clone();
    power_surroundings(&mut around, &net);
    assert!(strips_of(&around, false).is_empty(), "{around:#?}");
    assert_eq!(strips_of(&around, true).len(), 1);
}

#[test]
fn a_crown_keeps_its_air() {
    let around = Surroundings {
        lines: Vec::new(),
        kept: vec![KeptShape {
            kind: KeepKind::MinorPowerLine,
            outline: Outline::Strip {
                line: vec![(100.0, 500.0), (900.0, 500.0)],
                half_m: 0.0,
            },
            trees_m: 4.0,
            bushes_m: 0.0,
            way: Some(1),
            crown_air_m: Some(2.5),
        }],
    };
    let mask = ExclusionMask::new(&around, MAP);
    assert!(mask.crown_blocked((500.0, 509.2), 6.8));
    assert!(!mask.crown_blocked((500.0, 509.4), 6.8));
    assert!(!mask.crown_blocked((500.0, 504.0), 1.0));
    assert!(mask.crown_blocked((500.0, 503.4), 1.0));
    // a radius that is not finite counts as 0, one above 9.5 m as 9.5 m
    for bad in [f64::NAN, f64::INFINITY, -3.0] {
        assert!(mask.crown_blocked((500.0, 502.4), bad), "{bad}");
        assert!(!mask.crown_blocked((500.0, 502.6), bad), "{bad}");
    }
    assert!(mask.crown_blocked((500.0, 511.9), 100.0));
    assert!(!mask.crown_blocked((500.0, 512.1), 100.0));
    assert!(!mask.crown_blocked((f64::NAN, 500.0), 5.0));
    // off the map, and across a bucket border
    assert!(!mask.crown_blocked((-1.0e9, -1.0e9), 9.0));
    let edge = Surroundings {
        lines: Vec::new(),
        kept: vec![KeptShape {
            outline: Outline::Strip {
                line: vec![(1.0, -5.0), (900.0, -5.0)],
                half_m: 0.0,
            },
            ..around.kept[0].clone()
        }],
    };
    let mask = ExclusionMask::new(&edge, MAP);
    assert!(mask.crown_blocked((500.0, 3.0), 6.0));
    assert!(mask.crown_blocked((500.0, -10.0), 6.0));
    // no crown rule without the air
    let mut plain = around.clone();
    plain.kept[0].crown_air_m = None;
    assert!(!ExclusionMask::new(&plain, MAP).crown_blocked((500.0, 500.0), 9.0));
}

/// A heightmap for the edits of a scene.
fn flat_of(scene: &PowerScene) -> Heightmap {
    Heightmap {
        size: 64,
        cell_m: (scene.geo.map_size_m() / 63.0) as f32,
        h: vec![100.0; 64 * 64],
    }
}

/// The index of the pole that stands at `at`.
fn pole_at(net: &PowerNet, at: (f64, f64)) -> usize {
    net.poles
        .iter()
        .position(|p| (p.at.0 - at.0).hypot(p.at.1 - at.1) < 0.6)
        .unwrap_or_else(|| panic!("no pole at {at:?}: {:#?}", net.poles))
}

fn edit(scene: &PowerScene, net: &mut PowerNet, pole: usize, to: Option<(f64, f64)>) {
    let p = &net.poles[pole];
    let edit = PinnedEdit {
        id: p.id.clone(),
        generated_model: p.model.clone(),
        generated_at: p.at,
        generated_yaw: p.yaw,
        edit: to.map_or(Override::Deleted, |(x, y)| Override::Moved {
            x,
            y,
            yaw: p.yaw,
        }),
    };
    apply_power_edits(net, &[edit], &flat_of(scene));
}

fn strips_after(scene: &PowerScene, net: &PowerNet) -> Surroundings {
    let mut around = scene.osm();
    power_surroundings(&mut around, net);
    around
}

fn off_line(line: &[(f64, f64)], p: (f64, f64)) -> f64 {
    line.windows(2)
        .map(|w| {
            let (a, b) = (w[0], w[1]);
            let (dx, dy) = (b.0 - a.0, b.1 - a.1);
            let l2 = dx * dx + dy * dy;
            let t = if l2 > 0.0 {
                (((p.0 - a.0) * dx + (p.1 - a.1) * dy) / l2).clamp(0.0, 1.0)
            } else {
                0.0
            };
            (p.0 - a.0 - t * dx).hypot(p.1 - a.1 - t * dy)
        })
        .fold(f64::INFINITY, f64::min)
}

/// Whether a strip, built or not as asked, passes `p`.
fn strip_near(around: &Surroundings, built: bool, p: (f64, f64)) -> bool {
    strips_of(around, built)
        .iter()
        .any(|k| off_line(line_of(k), p) < 0.6)
}

fn built_ways(around: &Surroundings) -> Vec<Option<i64>> {
    let mut ways: Vec<_> = strips_of(around, true).iter().map(|k| k.way).collect();
    ways.sort_unstable();
    ways.dedup();
    ways
}

#[test]
fn every_way_of_a_joined_line_keeps_its_name() {
    let mut scene = PowerScene::new(&[
        (10, "minor_line", &[(100.0, 500.0), (210.0, 500.0)]),
        (11, "minor_line", &[(210.0, 500.0), (290.0, 500.0)]),
        (12, "minor_line", &[(290.0, 500.0), (460.0, 500.0)]),
    ]);
    scene.join(10, 11);
    scene.join(11, 12);
    let net = scene.net(&scene.osm());
    let around = strips_after(&scene, &net);
    assert_eq!(built_ways(&around), [Some(10), Some(11), Some(12)]);
    assert!(strips_of(&around, false).is_empty(), "{around:#?}");
    for (x, built, _) in covered(&around, 100.0, 460.0) {
        assert_eq!(built, 1, "at {x}");
    }
    for k in strips_of(&around, true) {
        let (from, to) = match k.way {
            Some(10) => (100.0, 210.0),
            Some(11) => (210.0, 290.0),
            _ => (290.0, 460.0),
        };
        assert!(
            line_of(k)
                .iter()
                .all(|p| p.0 > from - 0.6 && p.0 < to + 0.6),
            "{k:#?}"
        );
    }
}

#[test]
fn a_moved_joint_pole_leaves_no_old_strip_beside_the_wires() {
    let mut scene = PowerScene::new(&[
        (10, "minor_line", &[(100.0, 500.0), (200.0, 500.0)]),
        (11, "minor_line", &[(200.0, 500.0), (300.0, 500.0)]),
        (12, "minor_line", &[(200.0, 500.0), (200.0, 420.0)]),
    ]);
    scene.join(10, 11);
    scene.join(10, 12);
    let mut net = scene.net(&scene.osm());
    let joint = pole_at(&net, (200.0, 500.0));
    edit(&scene, &mut net, joint, Some((207.0, 500.0)));
    let around = strips_after(&scene, &net);
    assert!(strips_of(&around, false).is_empty(), "{around:#?}");
}

#[test]
fn a_way_drawn_twice_keeps_only_the_hole() {
    let line: &[(f64, f64)] = &[(100.0, 500.0), (340.0, 500.0)];
    let mut scene = PowerScene::new(&[(10, "minor_line", line), (11, "minor_line", line)]);
    let nodes = scene.data.ways[&10].nodes.clone();
    scene.data.ways.get_mut(&11).unwrap().nodes = nodes;
    let mut net = scene.net(&scene.osm());
    assert_eq!(net.spans.len(), 3, "{net:#?}");
    net.spans[1].wired = false;
    let around = strips_after(&scene, &net);
    for (x, built, plain) in covered(&around, 100.0, 340.0) {
        assert_eq!(built + plain, 1, "at {x}: {around:#?}");
    }
}

#[test]
fn a_way_that_doubles_another_in_part_keeps_only_its_own_stretch() {
    let mut scene = PowerScene::new(&[(
        10,
        "minor_line",
        &[(100.0, 500.0), (180.0, 500.0), (340.0, 500.0)],
    )]);
    // way 11 runs along the first 80 m of way 10 and then goes its own way
    let shared = scene.data.ways[&10].nodes[..2].to_vec();
    add_way(
        &mut scene.data,
        &scene.geo,
        11,
        &[(180.0, 500.0), (180.0, 580.0)],
        &[("power", "minor_line")],
    );
    let tail = scene.data.ways[&11].nodes[1];
    scene.data.ways.get_mut(&11).unwrap().nodes = vec![shared[0], shared[1], tail];
    let mut net = scene.net(&scene.osm());
    for span in &mut net.spans {
        if net.poles[span.from.0].at.1 > 501.0 || net.poles[span.to.0].at.1 > 501.0 {
            span.wired = false;
        }
    }
    let around = strips_after(&scene, &net);
    for (x, built, plain) in covered(&around, 100.0, 340.0) {
        assert_eq!(built + plain, 1, "at {x}: {around:#?}");
    }
    // its own stretch has no wires and keeps the strip
    for y in [501.0, 540.0, 579.0] {
        assert!(strip_near(&around, false, (180.0, y)), "{y}: {around:#?}");
    }
}

#[test]
fn a_joint_of_four_lines_leaves_no_stubs() {
    let mut scene = PowerScene::new(&[
        (10, "minor_line", &[(100.0, 500.0), (200.0, 500.0)]),
        (11, "minor_line", &[(200.0, 500.0), (300.0, 500.0)]),
        (12, "minor_line", &[(200.0, 500.0), (200.0, 420.0)]),
        (13, "minor_line", &[(200.0, 500.0), (200.0, 580.0)]),
    ]);
    for other in [11, 12, 13] {
        scene.join(10, other);
    }
    let net = scene.net(&scene.osm());
    let around = strips_after(&scene, &net);
    assert!(strips_of(&around, false).is_empty(), "{around:#?}");
    assert_eq!(built_ways(&around).len(), 4);
}

#[test]
fn a_moved_end_pole_leaves_the_strip_it_stood_on() {
    let scene = PowerScene::new(&[(10, "minor_line", &[(100.0, 500.0), (340.0, 500.0)])]);
    let mut net = scene.net(&scene.osm());
    let end = pole_at(&net, (100.0, 500.0));
    edit(&scene, &mut net, end, Some((112.0, 500.0)));
    let around = strips_after(&scene, &net);
    for (x, built, plain) in covered(&around, 100.0, 340.0) {
        assert_eq!(
            (built, plain),
            if x < 112.0 { (0, 1) } else { (1, 0) },
            "{x}"
        );
    }
}

#[test]
fn a_deleted_and_a_moved_pole_take_the_strip_along() {
    let scene = PowerScene::new(&[(10, "minor_line", &[(100.0, 500.0), (220.0, 500.0)])]);
    let mut net = scene.net(&scene.osm());
    assert_eq!(net.poles.len(), 3, "{net:#?}");
    let pole = pole_at(&net, (160.0, 500.0));
    edit(&scene, &mut net, pole, None);
    let pole = pole_at(&net, (220.0, 500.0));
    edit(&scene, &mut net, pole, Some((220.0, 530.0)));
    let around = strips_after(&scene, &net);
    assert!(strips_of(&around, false).is_empty(), "{around:#?}");
    assert_eq!(line_of(strips_of(&around, true)[0]).len(), 2, "{around:#?}");
    for p in [(100.0, 500.0), (220.0, 530.0)] {
        assert!(strip_near(&around, true, p), "{p:?}: {around:#?}");
    }
}

#[test]
fn a_ring_and_a_branch_are_covered_whole() {
    let mut scene = PowerScene::new(&[
        (
            10,
            "minor_line",
            &[
                (500.0, 500.0),
                (560.0, 500.0),
                (560.0, 560.0),
                (500.0, 560.0),
                (500.0, 500.0),
            ],
        ),
        (20, "minor_line", &[(700.0, 500.0), (800.0, 500.0)]),
        (21, "minor_line", &[(800.0, 500.0), (900.0, 500.0)]),
        (22, "minor_line", &[(800.0, 500.0), (800.0, 600.0)]),
    ]);
    scene.join(20, 21);
    scene.join(20, 22);
    let net = scene.net(&scene.osm());
    let around = strips_after(&scene, &net);
    assert!(strips_of(&around, false).is_empty(), "{around:#?}");
    for p in [
        (530.0, 500.0),
        (560.0, 530.0),
        (530.0, 560.0),
        (500.0, 530.0),
    ] {
        assert!(strip_near(&around, true, p), "{p:?}");
    }
    for p in [(750.0, 500.0), (850.0, 500.0), (800.0, 550.0)] {
        assert!(strip_near(&around, true, p), "{p:?}");
    }
}

#[test]
fn a_line_that_leaves_the_map_is_covered_to_its_edge() {
    let scene = PowerScene::new(&[(10, "minor_line", &[(100.0, 500.0), (-200.0, 500.0)])]);
    let net = scene.net(&scene.osm());
    let around = strips_after(&scene, &net);
    assert!(strips_of(&around, false).is_empty(), "{around:#?}");
    for x in [1.5, 50.0, 99.0] {
        assert!(strip_near(&around, true, (x, 500.0)), "{x}: {around:#?}");
    }
}

#[test]
fn a_line_of_high_voltage_built_in_part_keeps_the_other_way() {
    let mut scene = PowerScene::new(&[
        (20, "line", &[(100.0, 900.0), (200.0, 900.0)]),
        (21, "line", &[(200.0, 900.0), (300.0, 900.0)]),
    ]);
    scene.join(20, 21);
    let osm = scene.osm();
    let mut net = scene.net(&osm);
    assert_eq!(net.courses.len(), 1, "{net:#?}");
    let pole = |x: f64| Pole {
        id: naves_core::objects::ObjectId {
            preset: "power".into(),
            feature: format!("x/{x}"),
            slot: 0,
        },
        at: (x, 900.0),
        yaw: 0.0,
        model: String::new(),
        class: LineClass::High,
        foot_m: 0.0,
        added: false,
        moved: false,
        joint: false,
    };
    net.poles = vec![pole(100.0), pole(200.0)];
    net.spans = vec![Span {
        from: (0, Arm::Main),
        to: (1, Arm::Main),
        class: LineClass::High,
        way: net.courses[0].way,
        wired: true,
    }];
    let around = strips_after(&scene, &net);
    let strips = kinds_of(&around, KeepKind::PowerLine);
    assert_eq!(strips.len(), 2, "{strips:#?}");
    // the unbuilt way keeps its strip as it was, the built one follows the towers
    assert!(osm.kept.contains(strips[0]), "{strips:#?}");
    assert_eq!(strips[0].way, Some(21));
    assert_eq!(strips[1].way, Some(20));
    assert_eq!(line_of(strips[1]), [(100.0, 900.0), (200.0, 900.0)]);
}

/// A T: ways 10 and 11 along y = 500, meeting at (200, 500), and way 12 as the stem down from there.
fn tee(end: (f64, f64)) -> PowerScene {
    let mut scene = PowerScene::new(&[
        (10, "minor_line", &[(100.0, 500.0), (200.0, 500.0)]),
        (11, "minor_line", &[(200.0, 500.0), end]),
        (12, "minor_line", &[(200.0, 500.0), (200.0, 420.0)]),
    ]);
    scene.join(10, 11);
    scene.join(10, 12);
    scene
}

#[test]
fn a_joint_pole_moved_off_its_node_leaves_no_old_strip() {
    for (end, to) in [
        ((300.0, 500.0), (207.0, 503.0)),
        ((300.0, 500.0), (220.0, 505.0)),
        ((300.0, 500.0), (195.0, 495.0)),
        ((300.0, 500.0), (200.0, 490.0)),
        ((300.0, 540.0), (215.0, 500.0)),
    ] {
        let scene = tee(end);
        let mut net = scene.net(&scene.osm());
        let joint = pole_at(&net, (200.0, 500.0));
        edit(&scene, &mut net, joint, Some(to));
        let around = strips_after(&scene, &net);
        let left = strips_of(&around, false);
        assert!(left.is_empty(), "{to:?}: {left:#?}");
    }
}

#[test]
fn a_joint_pole_that_a_house_moved_leaves_no_old_strip() {
    // a house of 8 m on the joint, and a long one along the line, which sends the pole down the stem
    for house in [
        square(196.0, 496.0, 8.0),
        vec![
            (188.0, 498.0),
            (212.0, 498.0),
            (212.0, 503.0),
            (188.0, 503.0),
        ],
    ] {
        let scene = tee((300.0, 500.0));
        let mut blocked = scene.osm();
        blocked.kept.push(KeptShape {
            kind: KeepKind::Building,
            outline: Outline::Ring {
                outer: house,
                holes: Vec::new(),
            },
            trees_m: 0.0,
            bushes_m: 0.0,
            way: None,
            crown_air_m: None,
        });
        let net = scene.net(&blocked);
        assert!(net.poles.iter().any(|p| p.joint && p.moved), "{net:#?}");
        let around = strips_after(&scene, &net);
        let left = strips_of(&around, false);
        assert!(left.is_empty(), "{left:#?}");
    }
}

#[test]
fn an_unwired_span_at_a_moved_joint_keeps_its_strip() {
    let scene = tee((300.0, 500.0));
    let mut net = scene.net(&scene.osm());
    let joint = pole_at(&net, (200.0, 500.0));
    edit(&scene, &mut net, joint, Some((210.0, 503.0)));
    for span in &mut net.spans {
        if span.way == 11 {
            span.wired = false;
        }
    }
    let around = strips_after(&scene, &net);
    for x in [200.5, 205.0, 215.0, 299.0] {
        assert!(strip_near(&around, false, (x, 500.0)), "{x}: {around:#?}");
    }
}

#[test]
fn a_line_crossing_a_built_one_keeps_its_strip_as_it_was() {
    let scene = PowerScene::new(&[
        (10, "minor_line", &[(100.0, 500.0), (340.0, 500.0)]),
        (11, "minor_line", &[(100.0, 480.0), (340.0, 520.0)]),
    ]);
    let osm = scene.osm();
    let mut net = scene.net(&osm);
    for span in &mut net.spans {
        if span.way == 11 {
            span.wired = false;
        }
    }
    let around = strips_after(&scene, &net);
    let plain = strips_of(&around, false);
    assert_eq!(plain.len(), 1, "{plain:#?}");
    assert!(osm.kept.contains(plain[0]), "{plain:#?}");
}

#[test]
fn a_road_line_says_whether_it_is_unpaved() {
    use naves_core::lot::Paving;
    let cases = [
        (Family::Grav, None, true),
        (Family::Mud, None, true),
        (Family::Asf3, None, false),
        (Family::City, None, false),
        (Family::Grav, Some(Paving::Paved), false),
        (Family::Mud, Some(Paving::Paved), false),
        (Family::Asf2, Some(Paving::Unpaved), true),
    ];
    let mut features: Vec<Feature> = cases
        .iter()
        .zip(1_u16..)
        .map(|(&(family, tag, _), way)| {
            let y = f64::from(way) * 50.0;
            let mut f = road_feature(i64::from(way), family, false, &[(0.0, y), (100.0, y)]);
            if let FeatureKind::Road { paving, .. } = &mut f.kind {
                *paving = tag;
            }
            f
        })
        .collect();
    let mut path = road_feature(100, Family::Mud, false, &[(0.0, 900.0), (100.0, 900.0)]);
    path.kind = FeatureKind::Path {
        width_m: 1.0,
        street: false,
        trackbed: false,
        paving: None,
    };
    features.push(path);
    let graph = build_graph(&features);
    let s = road_surroundings(&graph, &PlacedNetwork::default(), &features, None);
    let unpaved = |way: i64| {
        let id = format!("osm/way/{way}/0");
        s.lines.iter().find(|l| l.id == id).unwrap().unpaved
    };
    for (&(family, tag, want), way) in cases.iter().zip(1_i64..) {
        assert_eq!(unpaved(way), want, "{family:?} {tag:?}");
    }
    assert!(!unpaved(100), "a footpath is never an unpaved road");
}

/// Ground that falls from 10 m in the west to 0 in the middle and rises to 10 m again in the east.
fn valley() -> Heightmap {
    let size = 129_u32;
    let h = (0..size * size)
        .map(|i| (f64::from(i % size) * 4.0 - 256.0).abs() as f32 / 25.6)
        .collect();
    Heightmap {
        size,
        cell_m: 4.0,
        h,
    }
}

#[test]
fn a_sheet_of_water_keeps_free_what_is_water_and_not_what_lies_in_the_bank() {
    // 120 m wide and 1 m deep in the middle: the ground covers more than half of it
    let sheet = WaterSheet {
        water: "1#0".to_owned(),
        centre: (256.0, 256.0),
        along: (0.0, 1.0),
        half_length_m: 20.0,
        half_width_m: 60.0,
        surface_m: 1.0,
        slope: 0.0,
        bank: 0.0,
    };
    let none = FlowNetwork {
        reaches: Vec::new(),
        lakes: Vec::new(),
        confluences: Vec::new(),
    };
    let s = water_surroundings(&none, &[sheet], &valley());
    assert!(!s.kept.is_empty() && s.lines.is_empty());
    assert!(s.kept.iter().all(|k| k.kind == KeepKind::WaterBank));
    let mask = ExclusionMask::new(&s, 512.0);
    // the shore is 25.6 m from the middle, with the wet edge 28.2 m
    for side in [-1.0, 1.0] {
        for (off, wet) in [(0.0, true), (25.0, true), (34.0, false), (55.0, false)] {
            assert_eq!(
                mask.blocked((256.0 + side * off, 256.0), Form::Tree),
                wet,
                "{off} m to side {side}"
            );
        }
        // a bush stands nearer to the water than a tree
        assert!(!mask.blocked((256.0 + side * 29.2, 256.0), Form::Bush));
        assert!(mask.blocked((256.0 + side * 29.2, 256.0), Form::Tree));
    }
    // and beyond its ends
    assert!(mask.blocked((256.0, 275.0), Form::Bush));
    assert!(!mask.blocked((256.0, 279.0), Form::Tree));
}

#[test]
fn a_sheet_of_no_sense_keeps_nothing_free() {
    let none = FlowNetwork {
        reaches: Vec::new(),
        lakes: Vec::new(),
        confluences: Vec::new(),
    };
    for (length, width, surface) in [
        (f64::NAN, 5.0, 1.0),
        (5.0, f64::INFINITY, 1.0),
        (0.0, 5.0, 1.0),
        (5.0, 5.0, f64::NAN),
        (-5.0, 5.0, 1.0),
    ] {
        let sheet = WaterSheet {
            water: "1#0".to_owned(),
            centre: (256.0, 256.0),
            along: (0.0, 1.0),
            half_length_m: length,
            half_width_m: width,
            surface_m: surface,
            slope: 0.0,
            bank: 0.0,
        };
        assert_eq!(
            water_surroundings(&none, &[sheet], &valley()),
            Surroundings::default()
        );
    }
}

#[test]
fn the_buildings_of_openstreetmap_can_be_forgotten_and_the_rest_stays() {
    let (geo, scale) = frame(1.0);
    let mut data = OsmData::default();
    add_nodes(
        &mut data,
        &geo,
        &[
            (1, (100.0, 100.0)),
            (2, (200.0, 100.0)),
            (3, (200.0, 200.0)),
            (4, (100.0, 200.0)),
            (11, (100.0, 400.0)),
            (12, (900.0, 400.0)),
            (13, (900.0, 940.0)),
        ],
    );
    // a house, a road beside it and a river
    let mut house = open_way(20, &[1, 2, 3, 4, 1]);
    house.tags = tags(&[("building", "yes")]);
    let mut road = open_way(21, &[11, 12]);
    road.tags = tags(&[("power", "minor_line")]);
    let mut river = open_way(22, &[12, 13]);
    river.tags = tags(&[("waterway", "river")]);
    data.ways.insert(20, house);
    data.ways.insert(21, road);
    data.ways.insert(22, river);

    let mut s = osm_surroundings(&data, &OsmLand::default(), &geo, &scale, false);
    let before = s.kept.clone();
    let houses = kinds_of(&s, KeepKind::Building).len();
    assert_eq!(houses, 1, "one house");
    // the power line keeps a strip free beside it
    assert!(s.kept.len() > houses, "{:?}", s.kept);

    s.drop_kind(KeepKind::Building);
    assert_eq!(kinds_of(&s, KeepKind::Building).len(), 0);
    // nothing else went, and nothing else changed
    let rest: Vec<KeptShape> = before
        .into_iter()
        .filter(|shape| shape.kind != KeepKind::Building)
        .collect();
    assert_eq!(s.kept, rest);
    assert_eq!(
        s.lines.len(),
        osm_surroundings(&data, &OsmLand::default(), &geo, &scale, false)
            .lines
            .len()
    );
    // the ground inside the house is no longer kept free of trees
    let mask = ExclusionMask::new(&s, MAP);
    assert!(!mask.blocked((150.0, 150.0), Form::Tree));
}
