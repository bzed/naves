// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! An OSM bridge goes through the generation as a bridge object of the model that fits it, unscaled, and
//! every OSM bridge says what it was built from.

#![cfg(unix)]
#![expect(
    clippy::unwrap_used,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::type_complexity,
    reason = "test helper code; failing loudly is the point, and the protobuf helpers are one-off"
)]

mod kept;

use std::io::Cursor;
use std::path::{Path, PathBuf};

use naves_core::bridgekind::{
    BridgeFit, BridgeKind, BridgeLine, BridgeWater, choose, fit_bridges_with_water,
};
use naves_core::catalog::testing::synthetic_catalog;
use naves_core::catalog::{Family, PieceCatalog};
use naves_core::edits::{By, Earthwork, ElementId, NewBridge, ObjectEdits};
use naves_core::features::{Feature, FeatureKind, Source, WaterKind, WaterLine};
use naves_core::heightmap::Heightmap;
use naves_core::objects::{PlacedObject, piece_transform};
use naves_core::project::Project;
use naves_core::roadnet::{RoadGraph, build_graph};
use naves_export::build::build_with;
use naves_export::generate::{Placed, Stages, place_once_with, read_source};
use naves_export::testing::FakeEnv;
use tiff::encoder::{TiffEncoder, colortype};
use tiff::tags::Tag;

/// A protobuf varint.
fn varint(mut v: u64, out: &mut Vec<u8>) {
    while v >= 0x80 {
        out.push((v & 0x7f) as u8 | 0x80);
        v >>= 7;
    }
    out.push(v as u8);
}

fn zigzag(v: i64) -> u64 {
    ((v << 1) ^ (v >> 63)) as u64
}

/// A length-delimited field.
fn bytes_field(field: u64, data: &[u8], out: &mut Vec<u8>) {
    varint(field << 3 | 2, out);
    varint(data.len() as u64, out);
    out.extend_from_slice(data);
}

fn varint_field(field: u64, v: u64, out: &mut Vec<u8>) {
    varint(field << 3, out);
    varint(v, out);
}

fn packed(values: impl IntoIterator<Item = u64>) -> Vec<u8> {
    let mut out = Vec::new();
    for v in values {
        varint(v, &mut out);
    }
    out
}

/// One file block: its length-prefixed header and an uncompressed blob.
fn block(kind: &str, body: &[u8], file: &mut Vec<u8>) {
    let mut blob = Vec::new();
    bytes_field(1, body, &mut blob);
    let mut header = Vec::new();
    bytes_field(1, kind.as_bytes(), &mut header);
    varint_field(3, blob.len() as u64, &mut header);
    file.extend_from_slice(&u32::try_from(header.len()).unwrap().to_be_bytes());
    file.extend_from_slice(&header);
    file.extend_from_slice(&blob);
}

/// A minimal OSM PBF: nodes (id, lat, lon in degrees) and ways (id, node ids, tags).
fn pbf(nodes: &[(i64, f64, f64)], ways: &[(i64, Vec<i64>, Vec<(&str, &str)>)]) -> Vec<u8> {
    let mut file = Vec::new();
    let mut header = Vec::new();
    bytes_field(4, b"OsmSchema-V0.6", &mut header);
    block("OSMHeader", &header, &mut file);

    let mut strings: Vec<String> = vec![String::new()];
    let table = |s: &str, strings: &mut Vec<String>| -> u64 {
        if let Some(i) = strings.iter().position(|x| x == s) {
            i as u64
        } else {
            strings.push(s.to_string());
            (strings.len() - 1) as u64
        }
    };
    let mut group = Vec::new();
    for &(id, lat, lon) in nodes {
        let mut node = Vec::new();
        varint_field(1, zigzag(id), &mut node);
        varint_field(8, zigzag((lat * 1e7).round() as i64), &mut node);
        varint_field(9, zigzag((lon * 1e7).round() as i64), &mut node);
        bytes_field(1, &node, &mut group);
    }
    for (id, refs, tags) in ways {
        let mut way = Vec::new();
        varint_field(1, *id as u64, &mut way);
        let keys: Vec<u64> = tags.iter().map(|(k, _)| table(k, &mut strings)).collect();
        let vals: Vec<u64> = tags.iter().map(|(_, v)| table(v, &mut strings)).collect();
        bytes_field(2, &packed(keys), &mut way);
        bytes_field(3, &packed(vals), &mut way);
        let mut last = 0;
        let deltas: Vec<u64> = refs
            .iter()
            .map(|&r| {
                let d = zigzag(r - last);
                last = r;
                d
            })
            .collect();
        bytes_field(8, &packed(deltas), &mut way);
        bytes_field(3, &way, &mut group);
    }
    let mut table_msg = Vec::new();
    for s in &strings {
        bytes_field(1, s.as_bytes(), &mut table_msg);
    }
    let mut primitive = Vec::new();
    bytes_field(1, &table_msg, &mut primitive);
    bytes_field(2, &group, &mut primitive);
    block("OSMData", &primitive, &mut file);
    file
}

/// A gravel track east to west with a bridge of 30 m (15 m on the map at half scale): the plain wooden deck.
fn track_with_a_wooden_bridge(dir: &Path) -> (std::path::PathBuf, Project, FakeEnv) {
    track_with_a_bridge(dir, false)
}

/// The same, with a second gravel track crossing under the bridge's middle where `road_below`.
fn track_with_a_bridge(dir: &Path, road_below: bool) -> (std::path::PathBuf, Project, FakeEnv) {
    let env = FakeEnv::new(&dir.join("fake")).unwrap();
    let proj = dir.join("proj");
    std::fs::create_dir_all(proj.join("dem")).unwrap();
    std::fs::create_dir_all(proj.join("osm")).unwrap();
    let fixture =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/dem/koenigssee.tif");
    std::fs::copy(fixture, proj.join("dem/koenigssee.tif")).unwrap();

    // a gravel track (6 m) east to west through the middle with a bridge of 30 m (15 m on the map at half
    // scale): it gets the plain wooden deck (19.7 m), laid as it is (bridges were scaled to the road's width
    // before)
    let lat = 47.55;
    // a river under the middle of the bridge (no culvert): water keeps a bridge whatever its
    // height (see `crate::bridgekind::LEVEL_MAX_M`), which is what a fixture on real ground needs to get a part
    let mut nodes = vec![
        (1, lat, 12.9715),
        (2, lat, 12.9745),
        (3, lat, 12.9749),
        (4, lat, 12.9776),
        (7, lat - 0.0008, 12.9747),
        (8, lat + 0.0008, 12.9747),
    ];
    let track = vec![("highway", "track"), ("tracktype", "grade2")];
    let mut bridge_tags = track.clone();
    bridge_tags.push(("bridge", "yes"));
    let mut ways = vec![
        (10, vec![1, 2], track.clone()),
        (11, vec![2, 3], bridge_tags),
        (12, vec![3, 4], track.clone()),
        (14, vec![7, 8], vec![("waterway", "river")]),
    ];
    if road_below {
        // the road under the bridge lies in the bed of the river (it is what gives the bridge something below): it is
        // made a road with a surface, because the corridor step cuts a minor road that cannot be got out of a channel out
        // of the map (spec 5.5), and a road the bridge reports under it is what this fixture is for
        nodes.extend([(5, lat - 0.0008, 12.9745), (6, lat + 0.0008, 12.9745)]);
        let mut under = track.clone();
        under.push(("surface", "asphalt"));
        ways.push((13, vec![5, 6], under));
    }
    std::fs::write(proj.join("osm/bridge.osm.pbf"), pbf(&nodes, &ways)).unwrap();

    let mut p = Project::new("Test", 47.55, 12.975, 1500.0);
    p.grid.terrain_size = 256;
    p.grid.land_size = 32;
    p.sources.dem = vec!["dem/koenigssee.tif".into()];
    p.sources.osm = vec!["osm/bridge.osm.pbf".into()];
    p.save(&proj).unwrap();
    naves_export::osm_import::import(&proj, &p, false).unwrap();
    (proj, p, env)
}

#[test]
fn bridges_panels_and_pieces_keep_their_positions_in_the_world() {
    let mut kinds = std::collections::BTreeSet::new();
    for below in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let (proj, p, env) = track_with_a_bridge(dir.path(), below);
        let generated = generate(&proj, &p, &env.tools(), &|_| {}).unwrap();
        build_with(&proj, &env.tools(), Stages::NO_PLANTS, &|_| {}).unwrap();
        kinds.extend(kept::assert_kept(&proj, &generated, |_| true));
    }
    for kind in ["\\bridges\\", "\\panels\\", "\\parts\\"] {
        assert!(
            kinds.iter().any(|m| m.contains(kind)),
            "no {kind}: {kinds:?}"
        );
    }
}

#[test]
fn an_osm_bridge_reaches_the_object_transform_unscaled() {
    let dir = tempfile::tempdir().unwrap();
    let (proj, p, env) = track_with_a_wooden_bridge(dir.path());
    let generated = generate(&proj, &p, &env.tools(), &|_| {}).unwrap();
    let bridges: Vec<usize> = generated
        .objects
        .iter()
        .enumerate()
        .filter(|(_, o)| o.model.contains("bridge"))
        .map(|(i, _)| i)
        .collect();
    assert_eq!(bridges.len(), 1, "{:?}", generated.warnings);
    let i = bridges[0];
    let object = &generated.objects[i];
    assert!((object.scale - 1.0).abs() < 1e-9, "{}", object.scale);

    let transform = piece_transform(object, generated.heights[i]);
    // the matrix is the rotation times the scale: its columns have the length of the scale
    for column in 0..3 {
        let length = (0..3)
            .map(|row| f64::from(transform[row * 3 + column]).powi(2))
            .sum::<f64>()
            .sqrt();
        assert!((length - 1.0).abs() < 1e-5, "column {column}: {length}");
    }
    assert!((f64::from(transform[4]) - 1.0).abs() < 1e-6);

    assert!(object.model.contains("bridge_wood2"), "{}", object.model);
    // the height is the deck level less the model's deck height; the deck follows the ground at the bridge's ends
    let deck = synthetic_catalog()
        .bridges()
        .iter()
        .find(|b| b.model == object.model)
        .unwrap()
        .deck_height;
    let ground = f64::from(generated.heightmap.sample(object.x, object.y).height);
    let height = f64::from(generated.heights[i]);
    // the ground under the middle of the deck is cut to the deck's ceiling (the deck's thickness and a metre of
    // air below it); it is not above the deck, and not further below than that
    let clearance = height + deck - ground;
    assert!(
        (0.0..4.0).contains(&clearance),
        "height {height}, deck {deck}, ground {ground}"
    );
    assert!(
        (f64::from(transform[10]) - height).abs() < 1e-6,
        "the transform carries the height"
    );
}

#[test]
fn a_bridge_between_two_junctions_without_room_is_an_embankment() {
    let dir = tempfile::tempdir().unwrap();
    let env = FakeEnv::new(&dir.path().join("fake")).unwrap();
    let proj = dir.path().join("proj");
    std::fs::create_dir_all(proj.join("dem")).unwrap();
    std::fs::create_dir_all(proj.join("osm")).unwrap();
    let fixture =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/dem/koenigssee.tif");
    std::fs::copy(fixture, proj.join("dem/koenigssee.tif")).unwrap();

    // the same track, with a side road at each end of a 7.5 m bridge (3.8 m on the map): no stretch continues
    // it, so there is no room to grow
    let lat = 47.55;
    let nodes = [
        (1, lat, 12.9715),
        (2, lat, 12.9745),
        (3, lat, 12.9746),
        (4, lat, 12.9776),
        (5, lat + 0.0015, 12.9745),
        (6, lat + 0.0015, 12.9746),
    ];
    let track = vec![("highway", "track"), ("tracktype", "grade2")];
    let mut bridge_tags = track.clone();
    bridge_tags.push(("bridge", "yes"));
    let ways = [
        (10, vec![1, 2], track.clone()),
        (11, vec![2, 3], bridge_tags),
        (12, vec![3, 4], track.clone()),
        (13, vec![2, 5], track.clone()),
        (14, vec![3, 6], track),
    ];
    std::fs::write(proj.join("osm/bridge.osm.pbf"), pbf(&nodes, &ways)).unwrap();

    let mut p = Project::new("Test", 47.55, 12.975, 1500.0);
    p.grid.terrain_size = 256;
    p.grid.land_size = 32;
    p.sources.dem = vec!["dem/koenigssee.tif".into()];
    p.sources.osm = vec!["osm/bridge.osm.pbf".into()];
    p.save(&proj).unwrap();
    naves_export::osm_import::import(&proj, &p, false).unwrap();

    let generated = generate(&proj, &p, &env.tools(), &|_| {}).unwrap();
    assert_eq!(generated.bridges.len(), 1, "{:?}", generated.bridges);
    let fit = &generated.bridges[0];
    assert_eq!(fit.stretches, vec!["11:2-3".to_string()]);
    // no model fits the 3.8 m bridge and nothing passes underneath it: plain road on an embankment, which the dips
    // stage fills the ground up to. Nothing was tried, so nothing is reported as having failed
    assert_eq!(fit.kind, BridgeKind::Embankment, "{fit:?}");
    assert!(fit.fallback.is_empty(), "{fit:?}");
    assert!((fit.part_length - 0.0).abs() < 1e-9);
    assert_eq!(fit.grown, (0.0, 0.0));
    // the objects are the road's own: no bridge model and no panel is laid
    let catalog = synthetic_catalog();
    let panel = &catalog.panels()[0].model;
    assert!(!generated.objects.is_empty(), "the road's pieces are laid");
    for object in &generated.objects {
        assert!(!object.model.contains("bridge"), "{}", object.model);
        assert!(&object.model != panel, "{}", object.model);
    }
}

#[test]
fn the_archive_of_the_sakhal_bridges_is_on_the_p_drive_for_binarize_and_removed_again() {
    let dir = tempfile::tempdir().unwrap();
    let (proj, _, env) = track_with_a_wooden_bridge(dir.path());
    let out = build(&proj, &env.tools(), &|_| {}).unwrap();
    let log = std::fs::read_to_string(proj.join("build/logs/binarize.log")).unwrap();
    assert!(log.contains("sakhal models on P: yes"), "{log}");
    assert!(log.contains("road models on P: yes"), "{log}");
    // game files are not kept
    assert!(!proj.join("build/staging/P/dz").exists());
    assert!(out.mod_dir.is_dir());
}

#[test]
fn the_report_and_the_summary_say_what_every_bridge_was_built_from() {
    let dir = tempfile::tempdir().unwrap();
    let (proj, _, env) = track_with_a_wooden_bridge(dir.path());
    let out = build(&proj, &env.tools(), &|_| {}).unwrap();
    assert_eq!(out.bridges.len(), 1, "{:?}", out.bridges);
    assert!(
        out.bridges[0].contains("bridge_wood2 x 1"),
        "{:?}",
        out.bridges
    );
    let report: serde_json::Value =
        serde_json::from_slice(&std::fs::read(proj.join("build/report.json")).unwrap()).unwrap();
    let bridges = report["bridges"].as_array().unwrap();
    assert_eq!(bridges.len(), 1);
    assert_eq!(bridges[0]["built_from"], "bridge_wood2 x 1");
    assert_eq!(bridges[0]["kind"]["type"], "model");
    assert_eq!(bridges[0]["kind"]["count"], 1);
    assert_eq!(bridges[0]["stretches"][0], "11:2-3");
    // the bridge is reported under its own stretch id, and says that its road is no embankment
    assert_eq!(bridges[0]["stretch"], "11:2-3");
    assert_eq!(bridges[0]["on_embankment"], false);
    // the only fallback is why the bridge over its stream is no culvert
    let fallback = bridges[0]["fallback"].as_array().unwrap();
    assert_eq!(fallback.len(), 1, "{fallback:?}");
    assert!(
        fallback[0].as_str().unwrap().starts_with("no culvert: "),
        "{fallback:?}"
    );
    assert!(bridges[0]["part_start_m"].is_number());
    assert!(bridges[0]["slid_m"].is_number());
    assert_eq!(bridges[0]["below"].as_array().unwrap().len(), 0);
    assert_eq!(bridges[0]["lead"].as_array().unwrap().len(), 2);
}

#[test]
fn a_road_below_a_bridge_is_in_the_report_with_what_it_needs_and_what_is_missing() {
    let dir = tempfile::tempdir().unwrap();
    let (proj, _, env) = track_with_a_bridge(dir.path(), true);
    build(&proj, &env.tools(), &|_| {}).unwrap();
    let report: serde_json::Value =
        serde_json::from_slice(&std::fs::read(proj.join("build/report.json")).unwrap()).unwrap();
    let below = report["bridges"][0]["below"].as_array().unwrap();
    assert_eq!(below.len(), 1, "{report}");
    let entry = &below[0];
    assert!(
        entry["lower"].as_str().unwrap().starts_with("13:"),
        "{entry}"
    );
    assert!(entry["x"].is_number() && entry["y"].is_number());
    assert!(entry["station_m"].as_f64().unwrap() > 0.0);
    let needs = entry["needs_m"].as_array().unwrap();
    assert_eq!(needs.len(), 2);
    assert!(needs[0].as_f64().unwrap() < needs[1].as_f64().unwrap());
    assert!(entry["missing_m"].is_number());
    assert!(entry["placed"].is_boolean());
}

#[test]
fn a_panel_grid_and_a_fallback_are_told_in_the_summary() {
    use naves_core::bridgekind::{BridgeFit, Fallback, Lead, RoomEnd};
    use naves_core::catalog::Family;
    let fit = BridgeFit {
        added: false,
        stretches: vec!["1:1-2".into(), "2:2-3".into()],
        stretch: "1:1-2".into(),
        at: (10.4, 20.6),
        family: Family::Grav,
        length: 9.0,
        own_turn_deg: 0.0,
        kind: BridgeKind::Panels {
            count: 3,
            abreast: 2,
            scale: 0.9833,
        },
        part_length: 9.0,
        grown: (0.0, 0.0),
        part_start: 0.0,
        lead: (Lead::Unbuilt, Lead::Unbuilt),
        turn_deg: (0.0, 0.0),
        room: (0.0, 0.0),
        room_end: (RoomEnd::Junction, RoomEnd::Junction),
        fallback: vec![Fallback::ModelNoRoom {
            model: "dz\\structures_sakhal\\roads\\bridges\\bridge_wood2.p3d".into(),
        }],
        slid: 1.5,
        below: vec![naves_core::bridgefit::BelowFit {
            lower: "9:7-8".into(),
            at: (10.0, 20.0),
            station: 4.0,
            interval: (-2.0, 10.0),
            missing: 2.5,
            placed: true,
        }],
        on_embankment: false,
        line: None,
    };
    let line = fit.summary();
    assert!(line.contains("1:1-2+2:2-3"), "{line}");
    assert!(line.contains("panels 3 x 2 at scale 0.98"), "{line}");
    assert!(line.contains("bridge_wood2 has no room"), "{line}");
    assert!(line.contains("slid 1.5 m"), "{line}");
    assert!(line.contains("2.5 m"), "{line}");
    assert_eq!(BridgeKind::Fill.to_string(), "fill");
}

#[test]
fn every_lead_is_told_in_words() {
    use naves_core::bridgekind::{Lead, RoomEnd};
    for (lead, text) in [
        (Lead::Straight, "none needed"),
        (Lead::Unbuilt, "plain road"),
        (Lead::Beyond(RoomEnd::Junction), "junction"),
        (
            Lead::Laid {
                turn_deg: 30.0,
                straight: 8.0,
                replaced: 40.0,
            },
            "lead of 8.0 m for a turn of 30.0 degrees",
        ),
        (
            Lead::NoRoom {
                turn_deg: 30.0,
                room: 1.5,
            },
            "no room for a lead (1.5 m)",
        ),
    ] {
        assert!(lead.to_string().contains(text), "{lead}");
    }
}

/// The centre and the side of the map of the projects below, and the flat ground, the width and the depth of the
/// valley in it (as `edits.rs` writes its hollow).
const CENTRE: (f64, f64) = (47.55, 12.975);
const MAP_M: f64 = 1000.0;
const FLAT_M: f64 = 500.0;
const VALLEY_M: f64 = 30.0;
/// How deep the valley of the heightmap below is, in map metres, and how deep the one of the DEM is in the real
/// metres the project's height scale halves.
const DEPTH_M: f64 = 5.0;
const DEM_DEPTH_M: f64 = 8.0;

fn lon_of(x: f64) -> f64 {
    CENTRE.1 + (x - MAP_M / 2.0) / 75_100.0
}

fn lat_of(y: f64) -> f64 {
    CENTRE.0 - (y - MAP_M / 2.0) / 111_000.0
}

/// The original ground at the map's `x`: [`FLAT_M`], and a valley [`VALLEY_M`] wide and `depth` deep at the middle
/// of the map, so that a 30 m bridge from x = 485 to 515 stands over it.
fn ground_with(x: f64, depth: f64, flat: f64) -> f64 {
    let half = VALLEY_M / 2.0;
    let across = (x - 500.0).abs();
    if across < half {
        flat - depth * (1.0 - across / half)
    } else {
        flat
    }
}

/// The ground of the heightmap below, in map metres.
fn ground(x: f64) -> f64 {
    ground_with(x, DEPTH_M, FLAT_M)
}

/// A heightmap of 250 cells of 4 m over the ground of [`ground`], with the valley running north to south.
fn valley_heightmap() -> Heightmap {
    let size = 250_u32;
    let cell_m = 4.0_f32;
    let mut h = Vec::with_capacity(250 * 250);
    for _ in 0..size {
        for column in 0..size {
            h.push(ground(f64::from(column) * f64::from(cell_m)) as f32);
        }
    }
    Heightmap { size, cell_m, h }
}

fn way(id: i64, nodes: &[i64], points: &[(f64, f64)], bridge: bool) -> Feature {
    Feature {
        id: format!("osm/way/{id}/0"),
        way_id: id,
        source: Source::Osm,
        kind: FeatureKind::Road {
            service: false,
            family: Family::Grav,
            drivable: true,
            bridge,
            tunnel: false,
            roundabout: false,
            layer: i8::from(bridge),
            use_sidepath: false,
            oneway: naves_core::features::Oneway::No,
            paving: None,
            held: false,
            plan: false,
            earthwork: true,
            link: false,
            unclassified: false,
        },
        points: points.to_vec(),
        nodes: nodes.to_vec(),
    }
}

/// A gravel track from x = 100 to 900 at y = 500 whose 30 m middle (way 11, from x = 485 to 515) is a bridge over
/// the valley, with 385 m of road on each side: no model spans the bridge, because the posts of `bridge_wood_25`
/// do not reach the ground in the valley and `bridge_wood2` is too short.
fn track_over_the_valley() -> Vec<Feature> {
    vec![
        way(10, &[50, 51], &[(100.0, 500.0), (485.0, 500.0)], false),
        way(11, &[51, 52], &[(485.0, 500.0), (515.0, 500.0)], true),
        way(12, &[52, 53], &[(515.0, 500.0), (900.0, 500.0)], false),
    ]
}

/// A river crossing the bridge at its middle, square to it. (A stream under a bridge that stands less than 6 m above
/// it is a fill with a culvert, which is not what these tests are about: the valley is 5 m deep.)
fn stream() -> WaterLine {
    WaterLine {
        way: 0,
        points: vec![(500.0, 400.0), (500.0, 600.0)],
        kind: WaterKind::River,
        width_m: None,
        intermittent: false,
    }
}

/// The graph of `features` with the bridges fitted on the ground of [`ground`] and `water` under them.
fn fitted(
    features: &[Feature],
    catalog: &PieceCatalog,
    water: &[WaterLine],
) -> (RoadGraph, Vec<BridgeFit>) {
    fit_bridges_with_water(
        &build_graph(features),
        &|site| choose(catalog, site),
        &|p| ground(p.0),
        &BridgeWater {
            lines: water,
            in_water: &|_| false,
        },
        &[],
    )
}

/// Where the placed road of `stretch` is: the joints of every strip whose segment belongs to it, as `(x, y, height)`
/// in map metres, each once.
fn joints_of(placed: &Placed, stretch: &str) -> Vec<(f64, f64, f64)> {
    let mut out: Vec<(f64, f64, f64)> = Vec::new();
    for strip in &placed.profiles.strips {
        for (k, &slot) in strip.slots.iter().enumerate() {
            if placed
                .net
                .roads
                .get(slot)
                .is_none_or(|road| road.slot.stretch != stretch)
            {
                continue;
            }
            for joint in [strip.joints.get(k), strip.joints.get(k + 1)]
                .into_iter()
                .flatten()
            {
                if !out
                    .iter()
                    .any(|seen| (seen.0 - joint.0).abs() < 1e-6 && (seen.1 - joint.1).abs() < 1e-6)
                {
                    out.push(*joint);
                }
            }
        }
    }
    out
}

/// The joints of the placed road of `stretch` that lie on `line`, each with the line's height there.
fn joints_on_the_line(
    placed: &Placed,
    stretch: &str,
    line: &BridgeLine,
) -> Vec<((f64, f64, f64), f64)> {
    joints_of(placed, stretch)
        .into_iter()
        .filter_map(|joint| {
            line.height_at((joint.0, joint.1))
                .map(|height| (joint, height))
        })
        .collect()
}

#[test]
fn an_embankment_is_held_to_its_bridge_line() {
    // a 30 m bridge over a 5 m valley with nothing underneath it is plain road on an embankment, held to the line
    // between the ground at its two ends: the road does not follow the valley down, and the dips stage fills the
    // ground up to it
    let catalog = synthetic_catalog();
    let features = track_over_the_valley();
    let (graph, fits) = fitted(&features, &catalog, &[]);
    let fit = &fits[0];
    assert_eq!(fit.kind, BridgeKind::Embankment, "{fit:?}");
    assert!(fit.on_embankment, "{fit:?}");
    let line = fit.line.clone().unwrap_or_else(|| panic!("no bridge line"));
    let placed = place_once_with(
        &graph,
        &catalog,
        &valley_heightmap(),
        &[],
        &[],
        std::slice::from_ref(&line),
        &[],
    )
    .unwrap();
    let held = joints_on_the_line(&placed, &fit.stretch, &line);
    assert!(!held.is_empty(), "no road of the bridge is on its line");
    for ((x, y, height), on_line) in &held {
        assert!(
            (height - on_line).abs() < 0.5,
            "{height} at ({x}, {y}) is not on the line ({on_line})"
        );
    }
    // the road at the valley's middle is at the line (the ground of the bridge's two ends), not down in the valley
    let middle = held
        .into_iter()
        .min_by(|a, b| {
            (a.0.0 - 500.0)
                .hypot(a.0.1 - 500.0)
                .total_cmp(&(b.0.0 - 500.0).hypot(b.0.1 - 500.0))
        })
        .unwrap()
        .0;
    assert!(
        (middle.2 - FLAT_M).abs() < 0.5,
        "the road at the valley's middle is at {} and not on the line",
        middle.2
    );
    assert!(
        middle.2 - ground(middle.0) > 2.0,
        "the road at ({}, {}) is only {} above the ground",
        middle.0,
        middle.1,
        middle.2 - ground(middle.0)
    );
}

#[test]
fn a_model_over_a_stream_holds_the_road_before_it_to_the_line() {
    // the same bridge with a stream under its middle: the part over the stream is a model, at its own size, and the
    // road before it is an embankment held to the bridge line, so that road does not follow the valley down either
    let catalog = synthetic_catalog();
    let features = track_over_the_valley();
    let (graph, fits) = fitted(&features, &catalog, &[stream()]);
    let fit = &fits[0];
    assert!(fit.on_embankment, "{fit:?}");
    assert!(
        matches!(fit.kind, BridgeKind::Model { .. }),
        "{:?}",
        fit.kind
    );
    let id = fit.stretch.clone();
    let line = fit.line.clone().unwrap_or_else(|| panic!("no bridge line"));
    let placed = place_once_with(
        &graph,
        &catalog,
        &valley_heightmap(),
        &[],
        &[],
        std::slice::from_ref(&line),
        &[],
    )
    .unwrap();
    // the road before the part is its own stretch, held to the line
    let before = joints_on_the_line(&placed, &format!("{id}/before"), &line);
    assert!(!before.is_empty(), "no road of {id}/before is on the line");
    for ((x, y, height), on_line) in &before {
        assert!(
            (height - on_line).abs() < 0.5,
            "{id}/before: {height} at ({x}, {y}) is not on the line ({on_line})"
        );
    }
    // its inner end is at the line although the ground there is more than a metre below it
    let inner = before
        .into_iter()
        .max_by(|a, b| (a.0.0 - 485.0).abs().total_cmp(&(b.0.0 - 485.0).abs()))
        .unwrap()
        .0;
    assert!(
        inner.2 - ground(inner.0) > 1.0,
        "the road at ({}, {}) is only {} above the ground",
        inner.0,
        inner.1,
        inner.2 - ground(inner.0)
    );
    // the deck's slots are the bridge's own stretch: the height solve reads them to hold the deck's ends to the line
    let deck: Vec<&naves_core::roadplace::PlacedRoad> = placed
        .net
        .roads
        .iter()
        .filter(|road| road.kind == naves_core::roadplace::PlacedKind::Bridge)
        .collect();
    assert!(!deck.is_empty(), "no deck over the stream");
    for road in deck {
        assert_eq!(
            road.slot.stretch, id,
            "the deck is not on the bridge's stretch"
        );
    }
}

/// A GeoTIFF of 0.00005 degree pixels around the map with the valley of [`ground`] in it.
fn dem() -> Vec<u8> {
    let (west, pixel) = (12.96, 0.00005);
    let (columns, rows) = (600_u32, 400_u32);
    let mut data = Vec::new();
    for _ in 0..rows {
        for column in 0..columns {
            let lon = west + (f64::from(column) + 0.5) * pixel;
            let x = (lon - CENTRE.1) * 75_100.0 + MAP_M / 2.0;
            data.push(ground_with(x, DEM_DEPTH_M, 2.0 * FLAT_M) as f32);
        }
    }
    geotiff(&data)
}

/// The GeoTIFF of a 0.00005 degree pixel DEM around the map, `data` row first from the north, 600 x 400 pixels.
fn geotiff(data: &[f32]) -> Vec<u8> {
    let (west, north, pixel) = (12.96, 47.56, 0.00005);
    let (columns, rows) = (600_u32, 400_u32);
    let mut cur = Cursor::new(Vec::new());
    {
        let mut enc = TiffEncoder::new(&mut cur).unwrap();
        let mut img = enc
            .new_image::<colortype::Gray32Float>(columns, rows)
            .unwrap();
        let keys: [u16; 16] = [1, 1, 0, 3, 1024, 0, 1, 2, 1025, 0, 1, 1, 2048, 0, 1, 4326];
        img.encoder()
            .write_tag(Tag::ModelPixelScaleTag, &[pixel, pixel, 0.0][..])
            .unwrap();
        img.encoder()
            .write_tag(
                Tag::ModelTiepointTag,
                &[0.0, 0.0, 0.0, west, north, 0.0][..],
            )
            .unwrap();
        img.encoder()
            .write_tag(Tag::GeoKeyDirectoryTag, &keys[..])
            .unwrap();
        img.write_data(data).unwrap();
    }
    cur.into_inner()
}

/// The project of the tests below: a gravel track from x = 100 to 900 at y = 500 whose 30 m middle (way 11, from
/// x = 485 to 515) is a bridge over the valley, with a river crossing it square under its middle (see [`stream`]).
fn valley_project(dir: &Path) -> (PathBuf, Project, FakeEnv) {
    let env = FakeEnv::new(&dir.join("fake")).unwrap();
    let proj = dir.join("proj");
    std::fs::create_dir_all(proj.join("dem")).unwrap();
    std::fs::create_dir_all(proj.join("osm")).unwrap();
    std::fs::write(proj.join("dem/valley.tif"), dem()).unwrap();
    let nodes = [
        (50, lat_of(500.0), lon_of(100.0)),
        (51, lat_of(500.0), lon_of(485.0)),
        (52, lat_of(500.0), lon_of(515.0)),
        (53, lat_of(500.0), lon_of(900.0)),
        (60, lat_of(400.0), lon_of(500.0)),
        (61, lat_of(600.0), lon_of(500.0)),
    ];
    let track = vec![("highway", "track"), ("tracktype", "grade2")];
    let mut deck = track.clone();
    deck.push(("bridge", "yes"));
    let ways = [
        (10, vec![50, 51], track.clone()),
        (11, vec![51, 52], deck),
        (12, vec![52, 53], track),
        (13, vec![60, 61], vec![("waterway", "river")]),
    ];
    std::fs::write(proj.join("osm/bridge.osm.pbf"), pbf(&nodes, &ways)).unwrap();

    let mut p = Project::new("Test", CENTRE.0, CENTRE.1, MAP_M);
    p.scale.horizontal = 1.0;
    p.grid.terrain_size = 512;
    p.grid.land_size = 64;
    p.sources.dem = vec!["dem/valley.tif".into()];
    p.sources.osm = vec!["osm/bridge.osm.pbf".into()];
    p.save(&proj).unwrap();
    naves_export::osm_import::import(&proj, &p, false).unwrap();
    (proj, p, env)
}

#[test]
fn a_replacement_finds_the_bridge_part_of_a_split() {
    // the bridge over the stream is split into road, bridge and road; the bridge part keeps the bridge's own stretch
    // id, so a replacement of `edits/objects.toml` keyed by that id still finds it
    let dir = tempfile::tempdir().unwrap();
    let (proj, p, env) = valley_project(dir.path());
    let generated = generate(&proj, &p, &env.tools(), &|_| {}).unwrap();
    assert_eq!(generated.bridges.len(), 1, "{:?}", generated.bridges);
    let fit = &generated.bridges[0];
    assert!(fit.on_embankment, "{fit:?}");
    assert_eq!(fit.stretch, "11:51-52", "{fit:?}");
    let line = fit
        .line
        .as_ref()
        .unwrap_or_else(|| panic!("no bridge line"));
    assert!(
        line.stretches.contains("11:51-52/before"),
        "{:?}",
        line.stretches
    );

    // a replacement keyed by the bridge's id (way 11, at the bridge's middle)
    let frame = read_source(&proj, &p).unwrap().frame;
    let model = synthetic_catalog()
        .bridges()
        .iter()
        .map(|b| b.model.clone())
        .find(|model| model.contains("stone_25"))
        .unwrap();
    let mut edits = ObjectEdits::default();
    edits
        .set_bridge(NewBridge {
            at: frame.to_geo(500.0, 500.0).unwrap(),
            ways: vec![ElementId::Osm(11)],
            model: model.clone(),
            yaw_deg: None,
            offset_m: 0.0,
            earthwork: Earthwork::Fit,
            by: By::User,
        })
        .unwrap();
    edits.save(&proj).unwrap();
    let after = generate(&proj, &p, &env.tools(), &|_| {}).unwrap();
    assert_eq!(
        after.objects_report.replaced_bridges, 1,
        "{:?}",
        after.objects_report
    );
    let replaced: Vec<&PlacedObject> = after.objects.iter().filter(|o| o.model == model).collect();
    assert_eq!(replaced.len(), 1, "{:?}", after.objects);
    // the replacement stands in the part over the stream, not on the road beside it
    let object = replaced[0];
    assert!(
        (object.x - 500.0).abs() < 10.0,
        "the replacement is at {} and not in the part over the stream",
        object.x
    );
}

/// [`naves_export::build::build`] without the plants ([`Stages::NO_PLANTS`]).
fn build(
    project_dir: &std::path::Path,
    tools: &naves_export::tools::Tools,
    progress: &dyn Fn(&str),
) -> Result<naves_export::build::BuildOutput, naves_export::build::BuildError> {
    naves_export::build::build_with(project_dir, tools, Stages::NO_PLANTS, progress)
}

/// [`naves_export::generate::generate`] without the plants ([`Stages::NO_PLANTS`]).
fn generate(
    project_dir: &std::path::Path,
    project: &naves_core::project::Project,
    tools: &naves_export::tools::Tools,
    progress: &dyn Fn(&str),
) -> Result<naves_export::generate::Generated, naves_export::build::BuildError> {
    naves_export::generate::generate_with(project_dir, project, tools, Stages::NO_PLANTS, progress)
}
