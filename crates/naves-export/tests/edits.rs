// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The build applies the hand-made road edits of `edits/ways.toml`.

#![cfg(unix)]
#![expect(
    clippy::unwrap_used,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::type_complexity,
    clippy::panic,
    reason = "test helper code; failing loudly is the point, and the protobuf helpers are one-off"
)]

mod kept;
mod pbo_pack;

use std::io::Cursor;
use std::path::{Path, PathBuf};

use naves_core::catalog::testing::synthetic_catalog;
use naves_core::catalog::{Family, PieceKind, RailPart};
use naves_core::edits::{
    Attached, By, ClassSet, Earthwork, EdgeSet, ElementId, GroundEdits, GroundReport, Height,
    HeightMode, NewBridge, NewGroundArea, NewModel, NewObjectEdit, NewShape, ObjectAction,
    ObjectEdits, ShapeKind, Stage, TerrainEdits, USER_ID_BASE, WayEdits,
};
use naves_core::heightmap::MapGeo;
use naves_core::objects::{
    ObjectId, Override, Overrides, PinnedEdit, PlacedObject, piece_transform,
};
use naves_core::osm::OsmWay;
use naves_core::project::Project;
use naves_core::surface::SurfaceClass;
use naves_core::validate::{Rule, Violation};
use naves_export::build::{BuildError, build_with};
use naves_export::generate::{Stages, built_spans, generate_from, generate_with, read_source};
use naves_export::testing::{FakeEnv, SYNTHETIC_CENTRE};
use naves_export::transform::{Orientation, object_transform};
use tiff::encoder::{TiffEncoder, colortype};
use tiff::tags::Tag;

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

/// The flat height of the DEM, and the hollow at the middle of the map.
const FLAT_M: f32 = 500.0;
const HOLLOW_M: f64 = 200.0;
const DEPTH_M: f64 = 3.0;
/// The map centre, in degrees and in map metres.
const CENTRE: (f64, f64) = (47.55, 12.975);
const MAP_M: f64 = 1000.0;

/// Degrees of longitude and latitude per map metre around [`CENTRE`].
fn lon_of(x: f64) -> f64 {
    CENTRE.1 + (x - MAP_M / 2.0) / 75_100.0
}

fn lat_of(y: f64) -> f64 {
    CENTRE.0 - (y - MAP_M / 2.0) / 111_000.0
}

/// A GeoTIFF of 0.00005 degree pixels around the map with a hollow at its middle.
fn dem() -> Vec<u8> {
    let (west, pixel) = (12.96, 0.00005);
    let (columns, rows) = (600_u32, 400_u32);
    let mut data = Vec::new();
    for _ in 0..rows {
        for c in 0..columns {
            let lon = west + (f64::from(c) + 0.5) * pixel;
            let across = (lon - CENTRE.1).abs() / (HOLLOW_M / 2.0 / 75_100.0);
            data.push(FLAT_M - (DEPTH_M * (1.0 - across).max(0.0)) as f32);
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

/// A project of 1000 m with a car park around the middle, a service road that ends 100 m inside it (without
/// A project of 1000 m with the DEM and, with `road`, the extract with one service road (way 10) from x = 100 to
/// x = 400 along y = 500.
fn project(proj: &Path, road: bool) -> Project {
    std::fs::create_dir_all(proj.join("dem")).unwrap();
    std::fs::write(proj.join("dem/hollow.tif"), dem()).unwrap();
    let mut p = Project::new("Test", CENTRE.0, CENTRE.1, MAP_M);
    p.scale.horizontal = 1.0;
    p.scale.height = 1.0;
    p.grid.terrain_size = 512;
    p.grid.land_size = 64;
    p.sources.dem = vec!["dem/hollow.tif".into()];
    if road {
        std::fs::create_dir_all(proj.join("osm")).unwrap();
        let nodes = [
            (50, lat_of(500.0), lon_of(100.0)),
            (51, lat_of(500.0), lon_of(400.0)),
        ];
        let ways = [(10, vec![50, 51], vec![("highway", "service")])];
        std::fs::write(proj.join("osm/road.osm.pbf"), pbf(&nodes, &ways)).unwrap();
        p.sources.osm = vec!["osm/road.osm.pbf".into()];
    }
    p.save(proj).unwrap();
    if road {
        naves_export::osm_import::import(proj, &p, false).unwrap();
    }
    p
}

/// The slope of [`slope_dem`], in metres per metre up to the north: 10 %.
const SLOPE: f64 = 0.10;

/// The map y in metres of a latitude: the inverse of [`lat_of`].
fn map_y_of(lat: f64) -> f64 {
    MAP_M / 2.0 - (lat - CENTRE.0) * 111_000.0
}

/// A GeoTIFF of the flat height with a 10 % slope up to the north: ground that is not flat, so a pad under a model
/// shows.
fn slope_dem() -> Vec<u8> {
    let (north, pixel) = (47.56, 0.00005);
    let (columns, rows) = (600_u32, 400_u32);
    let mut data = Vec::new();
    for row in 0..rows {
        let lat = north - (f64::from(row) + 0.5) * pixel;
        for _ in 0..columns {
            data.push(FLAT_M + (SLOPE * map_y_of(lat)) as f32);
        }
    }
    geotiff(&data)
}

/// A project of 1000 m with the sloped DEM and the service road from x = 100 to x = 400 along y = 500: a map with
/// the catalog of road pieces (it needs a road for that) and ground a model can be fitted into.
fn slope_project(proj: &Path) -> Project {
    slope_project_at(proj, 1.0)
}

/// The same with `horizontal` map metres per real metre, so that the map is `MAP_M * horizontal` metres wide.
fn slope_project_at(proj: &Path, horizontal: f64) -> Project {
    std::fs::create_dir_all(proj.join("dem")).unwrap();
    std::fs::write(proj.join("dem/slope.tif"), slope_dem()).unwrap();
    std::fs::create_dir_all(proj.join("osm")).unwrap();
    let nodes = [
        (50, lat_of(500.0), lon_of(100.0)),
        (51, lat_of(500.0), lon_of(400.0)),
    ];
    let ways = [(10, vec![50, 51], vec![("highway", "service")])];
    std::fs::write(proj.join("osm/road.osm.pbf"), pbf(&nodes, &ways)).unwrap();
    let mut p = Project::new("Test", CENTRE.0, CENTRE.1, MAP_M);
    p.scale.horizontal = horizontal;
    p.scale.height = 1.0;
    p.grid.terrain_size = 512;
    p.grid.land_size = 64;
    p.sources.dem = vec!["dem/slope.tif".into()];
    p.sources.osm = vec!["osm/road.osm.pbf".into()];
    p.save(proj).unwrap();
    naves_export::osm_import::import(proj, &p, false).unwrap();
    p
}

/// The original of way 10, as the extract has it.
fn original() -> OsmWay {
    OsmWay {
        id: 10,
        tags: [("highway".to_string(), "service".to_string())].into(),
        nodes: vec![50, 51],
        points: vec![
            (lat_of(500.0), lon_of(100.0)),
            (lat_of(500.0), lon_of(400.0)),
        ],
    }
}

fn setup() -> (tempfile::TempDir, FakeEnv, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let env = FakeEnv::new(&dir.path().join("fake")).unwrap();
    let proj = dir.path().join("proj");
    std::fs::create_dir_all(&proj).unwrap();
    (dir, env, proj)
}

fn quiet(_: &str) {}

fn highway(kind: &str) -> std::collections::BTreeMap<String, String> {
    [("highway".to_string(), kind.to_string())].into()
}

/// Adds a track of two user nodes at the given map metres.
fn add_track(edits: &mut WayEdits, from: (f64, f64), to: (f64, f64)) -> ElementId {
    let a = edits
        .new_node(lat_of(from.1), lon_of(from.0), By::User)
        .unwrap();
    let b = edits
        .new_node(lat_of(to.1), lon_of(to.0), By::User)
        .unwrap();
    edits
        .add_way(highway("track"), vec![a, b], By::User)
        .unwrap()
}

#[test]
fn edits_change_the_built_roads() {
    let (_dir, env, proj) = setup();
    let p = project(&proj, true);
    let before = generate_with(&proj, &p, &env.tools(), Stages::NO_PLANTS, &quiet).unwrap();
    assert!(before.features.iter().any(|f| f.way_id == 10));
    assert!(before.stats.pieces > 0);
    assert_eq!(before.edits.applied, 0);

    let mut edits = WayEdits::default();
    edits.delete_way(&original(), By::User).unwrap();
    edits.save(&proj).unwrap();
    let after = generate_with(&proj, &p, &env.tools(), Stages::NO_PLANTS, &quiet).unwrap();
    assert!(after.features.iter().all(|f| f.way_id != 10));
    assert_eq!(after.stats.pieces, 0);
    assert_eq!(after.edits.applied, 1);
    assert!(after.violations.iter().all(|v| v.rule != Rule::EditBroken));
}

#[test]
fn custom_map_without_osm() {
    let (_dir, env, proj) = setup();
    let p = project(&proj, false);
    let mut edits = WayEdits::default();
    let way = add_track(&mut edits, (100.0, 500.0), (400.0, 500.0));
    edits.save(&proj).unwrap();
    let generated = generate_with(&proj, &p, &env.tools(), Stages::NO_PLANTS, &quiet).unwrap();
    assert_eq!(generated.edits.applied, 1);
    assert_eq!(generated.features.len(), 1);
    assert!(
        generated.features[0]
            .id
            .starts_with(&format!("user/way/{}/", way.raw().unwrap() - (1_i64 << 40))),
        "{}",
        generated.features[0].id
    );
    assert!(generated.stats.pieces > 0, "{:?}", generated.stats);
}

#[test]
fn edit_outside_map_is_reported() {
    let (_dir, env, proj) = setup();
    let p = project(&proj, false);
    let mut edits = WayEdits::default();
    let way = add_track(&mut edits, (100.0, 5500.0), (400.0, 5500.0));
    edits.save(&proj).unwrap();
    let generated = generate_with(&proj, &p, &env.tools(), Stages::NO_PLANTS, &quiet).unwrap();
    let found: Vec<_> = generated
        .violations
        .iter()
        .filter(|v| v.rule == Rule::EditOutsideMap)
        .collect();
    assert_eq!(found.len(), 1, "{:?}", generated.violations);
    assert!(
        found[0].message.contains(&format!("way {way}")),
        "{}",
        found[0].message
    );
    assert_eq!(generated.edits_outside.len(), 1);
    assert_eq!(generated.features.len(), 0);
}

#[test]
fn broken_edit_does_not_stop_the_build() {
    let (_dir, env, proj) = setup();
    let p = project(&proj, false);
    let mut edits = WayEdits::default();
    let a = edits
        .new_node(lat_of(500.0), lon_of(100.0), By::User)
        .unwrap();
    edits
        .add_way(highway("track"), vec![a, ElementId::Osm(987_654)], By::User)
        .unwrap();
    edits.save(&proj).unwrap();
    let generated = generate_with(&proj, &p, &env.tools(), Stages::NO_PLANTS, &quiet).unwrap();
    let found: Vec<_> = generated
        .violations
        .iter()
        .filter(|v| v.rule == Rule::EditBroken)
        .collect();
    assert_eq!(found.len(), 1, "{:?}", generated.violations);
    assert!(found[0].message.contains("987654"), "{}", found[0].message);
    assert_eq!(generated.features.len(), 0);
}

#[test]
fn damaged_edits_file_stops_the_build() {
    let (_dir, env, proj) = setup();
    let p = project(&proj, false);
    let mut edits = WayEdits::default();
    edits.new_node(47.55, 12.975, By::User).unwrap();
    edits.save(&proj).unwrap();
    let file = proj.join("edits/ways.toml");
    let text = std::fs::read_to_string(&file).unwrap();
    let damaged: Vec<String> = text
        .lines()
        .map(|l| {
            if l.starts_with("lat =") {
                "lat = 200.0".to_string()
            } else {
                l.to_string()
            }
        })
        .collect();
    std::fs::write(&file, damaged.join("\n")).unwrap();
    let err = generate_with(&proj, &p, &env.tools(), Stages::NO_PLANTS, &quiet).unwrap_err();
    assert!(matches!(err, BuildError::Edits { .. }), "{err}");
    let text = err.to_string();
    assert!(text.contains("ways.toml"), "{text}");
    assert!(text.contains("node"), "{text}");
}

#[test]
fn the_report_counts_the_edits() {
    let (_dir, env, proj) = setup();
    project(&proj, false);
    let mut edits = WayEdits::default();
    add_track(&mut edits, (100.0, 500.0), (400.0, 500.0));
    edits.save(&proj).unwrap();
    let out = build_with(&proj, &env.tools(), Stages::NO_PLANTS, &quiet).unwrap();
    let report: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(proj.join("build/report.json")).unwrap())
            .unwrap();
    assert_eq!(report["edits"]["applied"], 1);
    assert_eq!(report["edits"]["broken"], 0);
    assert_eq!(report["edits"]["changed"], 0);
    assert_eq!(report["edits"]["outside"], 0);
    let line = out.edits.as_deref().expect("an edits line");
    assert!(line.contains("1 applied"), "{line}");
}

#[test]
fn read_source_applies_the_edits() {
    let (_dir, _env, proj) = setup();
    let p = project(&proj, true);
    let mut edits = WayEdits::default();
    edits.delete_way(&original(), By::User).unwrap();
    let way = add_track(&mut edits, (100.0, 500.0), (400.0, 500.0));
    edits.save(&proj).unwrap();
    let source = read_source(&proj, &p).unwrap();
    assert!(source.extract.ways.iter().any(|w| w.id == 10));
    assert!(source.ways.ways.iter().all(|w| w.id != 10));
    let ElementId::User(n) = way else {
        panic!("{way:?}")
    };
    let user_id = USER_ID_BASE + i64::try_from(n).unwrap();
    assert!(source.ways.ways.iter().any(|w| w.id == user_id));
    assert_eq!(source.report.applied, 2);
}

#[test]
fn read_source_without_osm_is_the_edits_alone() {
    let (_dir, _env, proj) = setup();
    let p = project(&proj, false);
    let mut edits = WayEdits::default();
    add_track(&mut edits, (100.0, 500.0), (400.0, 500.0));
    edits.save(&proj).unwrap();
    let source = read_source(&proj, &p).unwrap();
    assert_eq!(source.extract.ways.len(), 0);
    assert_eq!(source.ways.ways.len(), 1);
}

#[test]
fn reapply_follows_the_edit_set() {
    let (_dir, _env, proj) = setup();
    let p = project(&proj, true);
    let mut source = read_source(&proj, &p).unwrap();
    assert!(source.ways.ways.iter().any(|w| w.id == 10));
    source.edits.delete_way(&original(), By::User).unwrap();
    source.reapply();
    assert!(source.ways.ways.iter().all(|w| w.id != 10));
    assert!(source.extract.ways.iter().any(|w| w.id == 10));
}

#[test]
fn generate_from_does_not_read_the_extract_again() {
    let (_dir, env, proj) = setup();
    let p = project(&proj, true);
    let source = read_source(&proj, &p).unwrap();
    // the project's copy loses its road (a refresh from an extract without it); a build that read it again would
    // find no features
    let nodes = [(50, lat_of(500.0), lon_of(100.0))];
    std::fs::write(proj.join("osm/road.osm.pbf"), pbf(&nodes, &[])).unwrap();
    naves_export::osm_import::import(&proj, &p, true).unwrap();
    let again = generate_from(
        &proj,
        &p,
        &env.tools(),
        Stages::NO_PLANTS,
        Some(source),
        &quiet,
    )
    .unwrap();
    assert!(again.features.iter().any(|f| f.way_id == 10));
    let fresh = generate_with(&proj, &p, &env.tools(), Stages::NO_PLANTS, &quiet).unwrap();
    assert!(fresh.features.iter().all(|f| f.way_id != 10));
}

// ---- terrain edits (edits/terrain.toml) ----

/// A square ring of half side `half` around the map point `(x, y)`, as `(lat, lon)`.
fn square(x: f64, y: f64, half: f64) -> Vec<(f64, f64)> {
    [(-half, -half), (half, -half), (half, half), (-half, half)]
        .iter()
        .map(|(dx, dy)| (lat_of(y + dy), lon_of(x + dx)))
        .collect()
}

fn area(kind: ShapeKind, ring: Vec<(f64, f64)>, stage: Stage) -> NewShape {
    NewShape {
        kind,
        ring,
        line: Vec::new(),
        width_m: None,
        target: None,
        from: None,
        to: None,
        height_m: None,
        blend_m: 10.0,
        stage,
        attached: None,
        by: By::User,
    }
}

fn pad(ring: Vec<(f64, f64)>, offset: f64, stage: Stage) -> NewShape {
    NewShape {
        target: Some(Height::Offset(offset)),
        ..area(ShapeKind::Pad, ring, stage)
    }
}

fn pit(ring: Vec<(f64, f64)>, depth: f64, stage: Stage) -> NewShape {
    NewShape {
        height_m: Some(depth),
        ..area(ShapeKind::Pit, ring, stage)
    }
}

fn shapes(proj: &Path, new: Vec<NewShape>) {
    let mut edits = TerrainEdits::default();
    for n in new {
        edits.add_shape(n).unwrap();
    }
    edits.save(proj).unwrap();
}

fn height(hm: &naves_core::heightmap::Heightmap, p: &Project, proj: &Path, at: (f64, f64)) -> f64 {
    let frame = read_source(proj, p).unwrap().frame;
    let (east, north) = frame.to_map(lat_of(at.1), lon_of(at.0)).unwrap();
    f64::from(hm.sample(east, north).height)
}

#[test]
fn a_ground_pad_lifts_the_ground_the_roads_are_fitted_on() {
    let (_dir, env, proj) = setup();
    let p = project(&proj, true);
    shapes(
        &proj,
        vec![pad(square(750.0, 750.0, 40.0), 5.0, Stage::Ground)],
    );
    let g = generate_with(&proj, &p, &env.tools(), Stages::NO_PLANTS, &quiet).unwrap();
    let (dem, base, hm) = (
        height(&g.dem, &p, &proj, (750.0, 750.0)),
        height(&g.base, &p, &proj, (750.0, 750.0)),
        height(&g.heightmap, &p, &proj, (750.0, 750.0)),
    );
    assert!((dem - 500.0).abs() < 0.01, "{dem}");
    assert!((base - 505.0).abs() < 0.01, "{base}");
    assert!((hm - 505.0).abs() < 0.01, "{hm}");
    assert_eq!(g.terrain.applied, 1);
    assert_eq!(g.terrain.issues.len(), 0);
}

#[test]
fn a_pad_under_a_road_is_a_conflict() {
    let (_dir, env, proj) = setup();
    let p = project(&proj, true);
    shapes(
        &proj,
        vec![pad(square(250.0, 500.0, 40.0), 5.0, Stage::Ground)],
    );
    let g = generate_with(&proj, &p, &env.tools(), Stages::NO_PLANTS, &quiet).unwrap();
    assert!(
        g.violations
            .iter()
            .any(|v| v.rule == Rule::RoadConflict && v.message.contains("by hand")),
        "{:?}",
        g.violations
    );
    let hm = height(&g.heightmap, &p, &proj, (250.0, 520.0));
    let dem = height(&g.dem, &p, &proj, (250.0, 520.0));
    assert!((hm - (dem + 5.0)).abs() < 0.05, "{hm} {dem}");
}

#[test]
fn a_finish_shape_comes_after_the_roads() {
    let (_dir, env, proj) = setup();
    let p = project(&proj, true);
    let without = generate_with(&proj, &p, &env.tools(), Stages::NO_PLANTS, &quiet).unwrap();
    shapes(
        &proj,
        vec![pit(square(250.0, 500.0, 40.0), 4.0, Stage::Finish)],
    );
    let with = generate_with(&proj, &p, &env.tools(), Stages::NO_PLANTS, &quiet).unwrap();
    let a = height(&without.heightmap, &p, &proj, (250.0, 500.0));
    let b = height(&with.heightmap, &p, &proj, (250.0, 500.0));
    assert!(b < a - 3.0, "{a} {b}");
    assert_eq!(with.objects, without.objects);
    assert!(
        with.violations
            .iter()
            .any(|v| v.rule == Rule::RoadMissesTerrain),
        "{:?}",
        with.violations
    );
}

#[test]
fn a_terrain_edit_outside_the_map_is_kept() {
    let (_dir, env, proj) = setup();
    let p = project(&proj, false);
    shapes(
        &proj,
        vec![pad(square(500.0, 5500.0, 40.0), 5.0, Stage::Ground)],
    );
    let file = proj.join("edits/terrain.toml");
    let before = std::fs::read(&file).unwrap();
    let g = generate_with(&proj, &p, &env.tools(), Stages::NO_PLANTS, &quiet).unwrap();
    let found: Vec<_> = g
        .violations
        .iter()
        .filter(|v| v.rule == Rule::EditOutsideMap)
        .collect();
    assert_eq!(found.len(), 1, "{:?}", g.violations);
    assert!(
        found[0].message.contains("Terrain edit 1"),
        "{}",
        found[0].message
    );
    assert_eq!(g.terrain.applied, 0);
    assert_eq!(std::fs::read(&file).unwrap(), before);
}

#[test]
fn a_shape_of_a_missing_way_is_broken() {
    let (_dir, env, proj) = setup();
    let p = project(&proj, false);
    let mut shape = pad(square(750.0, 750.0, 40.0), 5.0, Stage::Ground);
    shape.attached = Some(Attached::Way(ElementId::Osm(424_242)));
    shapes(&proj, vec![shape]);
    let g = generate_with(&proj, &p, &env.tools(), Stages::NO_PLANTS, &quiet).unwrap();
    let found: Vec<_> = g
        .violations
        .iter()
        .filter(|v| v.rule == Rule::EditBroken)
        .collect();
    assert_eq!(found.len(), 1, "{:?}", g.violations);
    assert!(
        found[0].message.contains("belongs to way") && found[0].message.contains("424242"),
        "{}",
        found[0].message
    );
}

#[test]
fn earthwork_off_leaves_the_ground() {
    let (_dir, env, proj) = setup();
    let p = project(&proj, false);
    let mut edits = WayEdits::default();
    let a = edits
        .new_node(lat_of(500.0), lon_of(100.0), By::User)
        .unwrap();
    let b = edits
        .new_node(lat_of(500.0), lon_of(400.0), By::User)
        .unwrap();
    let mut tags = highway("track");
    tags.insert("naves:earthwork".into(), "no".into());
    edits.add_way(tags, vec![a, b], By::User).unwrap();
    edits.save(&proj).unwrap();
    let g = generate_with(&proj, &p, &env.tools(), Stages::NO_PLANTS, &quiet).unwrap();
    assert!(g.stats.pieces > 0);
    assert_eq!(g.heightmap.h, g.base.h);
    // the control: the same way with earthwork shapes the ground
    let mut edits = WayEdits::default();
    let a = edits
        .new_node(lat_of(500.0), lon_of(100.0), By::User)
        .unwrap();
    let b = edits
        .new_node(lat_of(500.0), lon_of(400.0), By::User)
        .unwrap();
    edits
        .add_way(highway("track"), vec![a, b], By::User)
        .unwrap();
    edits.save(&proj).unwrap();
    let control = generate_with(&proj, &p, &env.tools(), Stages::NO_PLANTS, &quiet).unwrap();
    assert_ne!(control.heightmap.h, control.base.h);
}

#[test]
fn a_build_without_terrain_edits_is_unchanged() {
    let (_dir, env, proj) = setup();
    let p = project(&proj, true);
    let none = generate_with(&proj, &p, &env.tools(), Stages::NO_PLANTS, &quiet).unwrap();
    assert_eq!(none.base.h, none.dem.h);
    assert_eq!(none.terrain.applied, 0);
    TerrainEdits::default().save(&proj).unwrap();
    let empty = generate_with(&proj, &p, &env.tools(), Stages::NO_PLANTS, &quiet).unwrap();
    assert_eq!(empty.heightmap.h, none.heightmap.h);
    assert_eq!(empty.objects, none.objects);
    assert_eq!(empty.violations, none.violations);
}

#[test]
fn the_report_counts_terrain_edits() {
    let (_dir, env, proj) = setup();
    project(&proj, false);
    shapes(
        &proj,
        vec![
            pad(square(750.0, 750.0, 40.0), 5.0, Stage::Ground),
            pit(square(500.0, 5500.0, 40.0), 2.0, Stage::Finish),
        ],
    );
    let out = build_with(&proj, &env.tools(), Stages::NO_PLANTS, &quiet).unwrap();
    let report: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(proj.join("build/report.json")).unwrap())
            .unwrap();
    assert_eq!(report["edits"]["terrain_applied"], 1);
    assert_eq!(report["edits"]["terrain_broken"], 0);
    assert_eq!(report["edits"]["terrain_outside"], 1);
    let line = out.edits.as_deref().expect("an edits line");
    assert!(line.contains("1 terrain edits applied"), "{line}");
}

// ---- ground edits (edits/ground.toml) ----

/// A ground edit of `class` and `edge` over the square of half side `half` around the map point `(x, y)`, in map
/// metres (projected with the project's own frame, not the linear latitudes of the other helpers).
fn ground_area(
    p: &Project,
    x: f64,
    y: f64,
    half: f64,
    class: Option<ClassSet>,
    edge: Option<EdgeSet>,
) -> NewGroundArea {
    let geo = MapGeo::new(p).unwrap();
    let corner = |dx: f64, dy: f64| geo.to_geo(x + dx, y + dy).unwrap();
    NewGroundArea {
        ring: vec![
            corner(-half, -half),
            corner(half, -half),
            corner(half, half),
            corner(-half, half),
        ],
        class,
        edge_m: edge,
        by: By::User,
    }
}

/// Writes `edits/ground.toml` with these areas; returns their ids.
fn write_ground(proj: &Path, areas: Vec<NewGroundArea>) -> Vec<u64> {
    let mut edits = GroundEdits::default();
    let ids = areas
        .into_iter()
        .map(|area| edits.add_area(area).unwrap())
        .collect();
    edits.save(proj).unwrap();
    ids
}

/// The edge width of the cell nearest to the map point `(x, y)`, in steps of 0.125 m.
fn edge_at(grid: &naves_core::surface::SurfaceGrid, x: f64, y: f64) -> u8 {
    let (col, row) = grid.cell_at(x, y);
    grid.cell_index(col, row)
        .map_or(0, |index| grid.edge_of(index))
}

#[test]
fn build_applies_ground_edits() {
    let (_dir, env, proj) = setup();
    let p = project(&proj, false);
    let before = generate_with(&proj, &p, &env.tools(), Stages::NO_PLANTS, &quiet).unwrap();
    assert_eq!(before.surfaces.at(750.0, 750.0), SurfaceClass::Grass);
    assert_eq!(before.ground, GroundReport::default(), "no file, no edits");

    let ids = write_ground(
        &proj,
        vec![ground_area(
            &p,
            750.0,
            750.0,
            40.0,
            Some(ClassSet::Class(SurfaceClass::Tarmac)),
            Some(EdgeSet::Metres(0.0)),
        )],
    );
    let after = generate_with(&proj, &p, &env.tools(), Stages::NO_PLANTS, &quiet).unwrap();
    assert_eq!(after.surfaces.at(750.0, 750.0), SurfaceClass::Tarmac);
    assert_eq!(edge_at(&after.surfaces, 750.0, 750.0), 0, "the edit's edge");
    assert_eq!(
        after.surfaces.at(600.0, 600.0),
        SurfaceClass::Grass,
        "outside the area"
    );
    assert_eq!(
        edge_at(&after.surfaces, 600.0, 600.0),
        naves_core::surface::edge_units(p.ground.edge_m),
        "the project's width outside the area"
    );
    assert_eq!(after.ground.applied, 1);
    assert_eq!(ids, vec![1]);
    assert_eq!(
        after.ground,
        GroundReport {
            applied: 1,
            off_map: Vec::new(),
            unprojected: Vec::new(),
        }
    );
}

#[test]
fn road_bed_wins_over_ground_edit() {
    let (_dir, env, proj) = setup();
    let p = project(&proj, true);
    let plain = generate_with(&proj, &p, &env.tools(), Stages::NO_PLANTS, &quiet).unwrap();
    // the middle of the built road: the pieces are fitted, so its line is where the feature is
    let road = plain.features.first().expect("the service road");
    let (first, last) = (road.points.first(), road.points.last());
    let [first, last] = [first, last].map(|p| *p.expect("two points"));
    let mid = (
        f64::midpoint(first.0, last.0),
        f64::midpoint(first.1, last.1),
    );
    assert_eq!(
        plain.surfaces.at(mid.0, mid.1),
        SurfaceClass::Soil,
        "the bed"
    );

    write_ground(
        &proj,
        vec![ground_area(
            &p,
            mid.0,
            mid.1,
            60.0,
            Some(ClassSet::Class(SurfaceClass::Tarmac)),
            None,
        )],
    );
    let g = generate_with(&proj, &p, &env.tools(), Stages::NO_PLANTS, &quiet).unwrap();
    assert!(g.stats.pieces > 0);
    assert_eq!(
        g.surfaces.at(mid.0, mid.1),
        SurfaceClass::Soil,
        "the bed is painted after the edit"
    );
    assert_eq!(
        edge_at(&g.surfaces, mid.0, mid.1),
        0,
        "a bed is a hard edge"
    );
    assert_eq!(
        g.surfaces.at(mid.0, mid.1 + 45.0),
        SurfaceClass::Tarmac,
        "the edit beside the bed"
    );
}

/// A project of 1000 m with a car park (OSM way 100, 300..700 m, `surface=asphalt`) and a footway straight
/// through it (way 20, y = 500 from x = 350 to x = 650).
fn lot_project(proj: &Path) -> Project {
    std::fs::create_dir_all(proj.join("dem")).unwrap();
    std::fs::create_dir_all(proj.join("osm")).unwrap();
    std::fs::write(proj.join("dem/hollow.tif"), dem()).unwrap();
    let corners = [
        (300.0, 300.0),
        (700.0, 300.0),
        (700.0, 700.0),
        (300.0, 700.0),
    ];
    let mut nodes: Vec<(i64, f64, f64)> = corners
        .iter()
        .enumerate()
        .map(|(i, &(x, y))| (100 + i64::try_from(i).unwrap(), lat_of(y), lon_of(x)))
        .collect();
    nodes.push((110, lat_of(500.0), lon_of(350.0)));
    nodes.push((111, lat_of(500.0), lon_of(650.0)));
    let ways = [
        (
            100,
            vec![100, 101, 102, 103, 100],
            vec![("amenity", "parking"), ("surface", "asphalt")],
        ),
        (20, vec![110, 111], vec![("highway", "footway")]),
    ];
    std::fs::write(proj.join("osm/lot.osm.pbf"), pbf(&nodes, &ways)).unwrap();
    let mut p = Project::new("Test", CENTRE.0, CENTRE.1, MAP_M);
    p.scale.horizontal = 1.0;
    p.scale.height = 1.0;
    p.grid.terrain_size = 512;
    p.grid.land_size = 64;
    p.sources.dem = vec!["dem/hollow.tif".into()];
    p.sources.osm = vec!["osm/lot.osm.pbf".into()];
    p.save(proj).unwrap();
    naves_export::osm_import::import(proj, &p, false).unwrap();
    p
}

#[test]
fn ground_edit_wins_over_lot_and_path() {
    let (_dir, env, proj) = setup();
    let p = lot_project(&proj);
    let before = generate_with(&proj, &p, &env.tools(), Stages::NO_PLANTS, &quiet).unwrap();
    let lots = before.lots.as_ref().expect("the lot stage ran");
    assert_eq!(lots.class_of("osm/way/100"), Some(SurfaceClass::Tarmac));
    assert_eq!(
        before.surfaces.at(500.0, 520.0),
        SurfaceClass::Tarmac,
        "the lot"
    );
    assert_eq!(
        before.surfaces.at(500.0, 500.0),
        SurfaceClass::Soil,
        "the footway"
    );

    write_ground(
        &proj,
        vec![ground_area(
            &p,
            500.0,
            520.0,
            45.0,
            Some(ClassSet::Class(SurfaceClass::Sand)),
            None,
        )],
    );
    let after = generate_with(&proj, &p, &env.tools(), Stages::NO_PLANTS, &quiet).unwrap();
    assert_eq!(
        after.surfaces.at(500.0, 520.0),
        SurfaceClass::Sand,
        "the lot"
    );
    assert_eq!(
        after.surfaces.at(500.0, 500.0),
        SurfaceClass::Sand,
        "the path"
    );
    assert_eq!(
        after.surfaces.at(650.0, 650.0),
        SurfaceClass::Tarmac,
        "the lot outside the area"
    );
}

#[test]
fn report_counts_ground_edits() {
    let (_dir, env, proj) = setup();
    let p = project(&proj, false);
    write_ground(
        &proj,
        vec![
            ground_area(
                &p,
                500.0,
                500.0,
                40.0,
                Some(ClassSet::Class(SurfaceClass::Tarmac)),
                None,
            ),
            ground_area(
                &p,
                500.0,
                5500.0,
                40.0,
                Some(ClassSet::Class(SurfaceClass::Tarmac)),
                None,
            ),
        ],
    );
    let out = build_with(&proj, &env.tools(), Stages::NO_PLANTS, &quiet).unwrap();
    let report: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(proj.join("build/report.json")).unwrap())
            .unwrap();
    assert_eq!(report["edits"]["ground_applied"], 1);
    assert_eq!(report["edits"]["ground_off_map"], 1);
    assert_eq!(report["edits"]["ground_unprojected"], 0);
    let line = out.edits.as_deref().expect("an edits line");
    assert!(line.contains("1 ground edits applied"), "{line}");
    assert!(
        out.warnings.iter().any(|w| w.contains(
            "1 ground edit(s) in edits/ground.toml cover no cell of this map; they are kept in the \
             file and apply again when the map covers them"
        )),
        "{:?}",
        out.warnings
    );
}

#[test]
fn damaged_ground_file_stops_the_build() {
    let (_dir, env, proj) = setup();
    let p = project(&proj, false);
    write_ground(
        &proj,
        vec![ground_area(
            &p,
            500.0,
            500.0,
            40.0,
            Some(ClassSet::Class(SurfaceClass::Tarmac)),
            None,
        )],
    );
    let file = proj.join("edits/ground.toml");
    let text = std::fs::read_to_string(&file).unwrap();
    let damaged: Vec<String> = text
        .lines()
        .map(|l| {
            if l.starts_with("class =") {
                "class = \"mud\"".to_string()
            } else {
                l.to_string()
            }
        })
        .collect();
    std::fs::write(&file, damaged.join("\n")).unwrap();
    let err = generate_with(&proj, &p, &env.tools(), Stages::NO_PLANTS, &quiet).unwrap_err();
    assert!(matches!(err, BuildError::Edits { .. }), "{err}");
    let text = err.to_string();
    assert!(text.contains("ground.toml"), "{text}");
}

/// The edit of a generated object in the old `edits/overrides.toml` for `object`, in map metres.
fn pinned_edit(object: &PlacedObject, what: Override) -> PinnedEdit {
    PinnedEdit {
        id: object.id.clone().unwrap(),
        generated_model: object.model.clone(),
        generated_at: (object.x, object.y),
        generated_yaw: object.yaw,
        edit: what,
    }
}

#[test]
fn a_build_with_only_overrides_is_unchanged() {
    let (_dir, env, proj) = setup();
    let p = project(&proj, true);
    let before = generate_with(&proj, &p, &env.tools(), Stages::NO_PLANTS, &quiet).unwrap();
    let object = before.objects.first().unwrap().clone();

    let mut overrides = Overrides::default();
    overrides
        .edits
        .push(pinned_edit(&object, Override::Deleted));
    overrides.save(&proj).unwrap();

    let after = generate_with(&proj, &p, &env.tools(), Stages::NO_PLANTS, &quiet).unwrap();
    assert!(
        after.objects.iter().all(|o| o.id != object.id),
        "{:?}",
        after.objects
    );
    assert_eq!(after.objects.len() + 1, before.objects.len());
    assert!(
        after
            .violations
            .iter()
            .all(|v| v.rule != Rule::OrphanedEdit),
        "{:?}",
        after.violations
    );
}

#[test]
fn objects_win_over_old_overrides() {
    let (_dir, env, proj) = setup();
    let p = project(&proj, true);
    let before = generate_with(&proj, &p, &env.tools(), Stages::NO_PLANTS, &quiet).unwrap();
    let object = before.objects.first().unwrap().clone();
    let frame = read_source(&proj, &p).unwrap().frame;
    let (lat, lon) = frame.to_geo(object.x, object.y).unwrap();
    let target = frame.to_geo(object.x + 5.0, object.y + 5.0).unwrap();

    // the old file deletes the object, the new one moves it: the new one wins, and only once
    let mut overrides = Overrides::default();
    overrides
        .edits
        .push(pinned_edit(&object, Override::Deleted));
    overrides.save(&proj).unwrap();
    let mut objects = ObjectEdits::default();
    objects
        .set_object_edit(NewObjectEdit {
            object: object.id.clone().unwrap(),
            generated_model: object.model.clone(),
            generated_at: (lat, lon),
            generated_yaw_deg: object.yaw.to_degrees(),
            edit: ObjectAction::Moved {
                at: target,
                yaw_deg: 90.0,
            },
            by: By::User,
        })
        .unwrap();
    objects.save(&proj).unwrap();

    let after = generate_with(&proj, &p, &env.tools(), Stages::NO_PLANTS, &quiet).unwrap();
    let found: Vec<&PlacedObject> = after.objects.iter().filter(|o| o.id == object.id).collect();
    assert_eq!(found.len(), 1, "{:?}", after.objects);
    assert_eq!(after.objects.len(), before.objects.len());
    assert!(
        (found[0].x - (object.x + 5.0)).abs() < 0.01
            && (found[0].y - (object.y + 5.0)).abs() < 0.01,
        "{} {} vs {} {}",
        found[0].x,
        found[0].y,
        object.x,
        object.y
    );
    assert!(
        after
            .violations
            .iter()
            .all(|v| v.rule != Rule::OrphanedEdit),
        "{:?}",
        after.violations
    );
}

// ---- object builds (the models and bridge replacements of edits/objects.toml) ----

/// The model of a placed model in these tests: a rock that is not a road part.
const ROCK: &str = "dz\\rocks\\rock_big.p3d";
/// A second placed model.
const STONE: &str = "dz\\rocks\\stone_small.p3d";

/// The catalog's path for the bridge model whose name holds `name`.
fn catalog_bridge(name: &str) -> String {
    synthetic_catalog()
        .bridges()
        .iter()
        .map(|b| b.model.clone())
        .find(|model| model.contains(name))
        .unwrap_or_else(|| panic!("no bridge model {name}"))
}

/// The catalog's entry for `model`.
fn bridge_model(model: &str) -> naves_core::catalog::BridgeModel {
    synthetic_catalog()
        .bridges()
        .iter()
        .find(|b| b.model == model)
        .cloned()
        .unwrap_or_else(|| panic!("no bridge model {model}"))
}

/// A project of 1000 m with a gravel track east to west along y = 500 whose 30 m middle (way 11) is a bridge, on
/// the DEM with the hollow and at half the height scale.
fn bridge_project(proj: &Path) -> Project {
    std::fs::create_dir_all(proj.join("dem")).unwrap();
    std::fs::create_dir_all(proj.join("osm")).unwrap();
    std::fs::write(proj.join("dem/hollow.tif"), dem()).unwrap();
    let nodes = [
        (50, lat_of(500.0), lon_of(100.0)),
        (51, lat_of(500.0), lon_of(400.0)),
        (52, lat_of(500.0), lon_of(430.0)),
        (53, lat_of(500.0), lon_of(900.0)),
        // a river under the middle of the deck: water keeps a bridge whatever its height (a bridge with nothing
        // underneath it is plain road, see `naves_core::bridgekind::LEVEL_MAX_M`)
        (54, lat_of(490.0), lon_of(415.0)),
        (55, lat_of(510.0), lon_of(415.0)),
    ];
    let track = vec![("highway", "track"), ("tracktype", "grade2")];
    let mut deck = track.clone();
    deck.push(("bridge", "yes"));
    let ways = [
        (10, vec![50, 51], track.clone()),
        (11, vec![51, 52], deck),
        (12, vec![52, 53], track),
        (13, vec![54, 55], vec![("waterway", "river")]),
    ];
    std::fs::write(proj.join("osm/bridge.osm.pbf"), pbf(&nodes, &ways)).unwrap();
    let mut p = Project::new("Test", CENTRE.0, CENTRE.1, MAP_M);
    p.scale.horizontal = 1.0;
    p.scale.height = 0.5;
    p.grid.terrain_size = 512;
    p.grid.land_size = 64;
    p.sources.dem = vec!["dem/hollow.tif".into()];
    p.sources.osm = vec!["osm/bridge.osm.pbf".into()];
    p.save(proj).unwrap();
    naves_export::osm_import::import(proj, &p, false).unwrap();
    p
}

/// A model the user places, on the ground unless `height` says otherwise.
fn new_model(model: &str, at: (f64, f64), yaw_deg: f64, scale: f64) -> NewModel {
    NewModel {
        model: model.to_string(),
        at,
        yaw_deg,
        pitch_deg: 0.0,
        roll_deg: 0.0,
        scale,
        height: HeightMode::Ground,
        earthwork: None,
        by: By::User,
    }
}

/// A bridge replacement by `model` at `at`, at the model's own size.
fn new_bridge(at: (f64, f64), ways: Vec<ElementId>, model: &str) -> NewBridge {
    NewBridge {
        at,
        ways,
        model: model.to_string(),
        yaw_deg: None,
        offset_m: 0.0,
        earthwork: Earthwork::Fit,
        by: By::User,
    }
}

#[test]
fn a_generated_junction_keeps_its_position() {
    let (_dir, env, proj) = setup();
    let p = bridge_project(&proj);
    // two roads that meet in a T
    let nodes = [
        (50, lat_of(500.0), lon_of(100.0)),
        (51, lat_of(500.0), lon_of(500.0)),
        (52, lat_of(500.0), lon_of(900.0)),
        (53, lat_of(800.0), lon_of(500.0)),
    ];
    let road = vec![("highway", "secondary")];
    let ways = [
        (10, vec![50, 51, 52], road.clone()),
        (11, vec![51, 53], road),
    ];
    std::fs::write(proj.join("osm/bridge.osm.pbf"), pbf(&nodes, &ways)).unwrap();
    naves_export::osm_import::import(&proj, &p, true).unwrap();
    let generated = generate_with(&proj, &p, &env.tools(), Stages::NO_PLANTS, &quiet).unwrap();
    build_with(&proj, &env.tools(), Stages::NO_PLANTS, &quiet).unwrap();
    let seen = kept::assert_kept(&proj, &generated, |_| true);
    let catalog = synthetic_catalog();
    assert!(
        catalog.junctions().any(|j| seen.contains(&j.model)),
        "no junction: {seen:?}"
    );
}

#[test]
fn a_placed_model_is_in_the_world() {
    let (_dir, env, proj) = setup();
    let p = bridge_project(&proj);
    let frame = read_source(&proj, &p).unwrap().frame;
    let first = (lat_of(500.0), lon_of(750.0));
    let second = (lat_of(750.0), lon_of(250.0));
    let mut edits = ObjectEdits::default();
    let mut offset = new_model(ROCK, first, 30.0, 1.5);
    offset.height = HeightMode::Offset(2.0);
    assert_eq!(edits.add_model(offset).unwrap(), 1);
    assert_eq!(
        edits.add_model(new_model(STONE, second, 0.0, 1.0)).unwrap(),
        2
    );
    edits.save(&proj).unwrap();

    let g = generate_with(&proj, &p, &env.tools(), Stages::NO_PLANTS, &quiet).unwrap();
    // the placed models come after the generated ones, by id
    let placed: Vec<usize> = g
        .objects
        .iter()
        .enumerate()
        .filter(|(_, o)| o.model == ROCK || o.model == STONE)
        .map(|(i, _)| i)
        .collect();
    assert_eq!(placed.len(), 2, "{:?}", g.objects);
    let first_placed = placed.first().copied().unwrap();
    let last = g.objects.len() - 1;
    assert_eq!(placed.last().copied().unwrap(), last);
    assert!(
        g.objects.iter().take(first_placed).all(|o| o.id.is_some()),
        "a generated object stands before the placed ones"
    );
    assert_eq!(g.objects.last().unwrap().model, STONE);
    // the first: where it was given, turned, scaled and 2 m above the ground at half the height scale
    let (x, y) = frame.to_map(first.0, first.1).unwrap();
    let (object, height) = g
        .objects
        .iter()
        .zip(&g.heights)
        .find(|(o, _)| o.model == ROCK)
        .unwrap();
    assert!(object.id.is_none());
    assert!(
        (object.x - x).abs() < 1e-6 && (object.y - y).abs() < 1e-6,
        "{} {}",
        object.x,
        object.y
    );
    assert!((object.yaw - 30.0_f64.to_radians()).abs() < 1e-9);
    assert!((object.scale - 1.5).abs() < 1e-9);
    let ground = g.heightmap.sample_game(x, y);
    assert!(
        (f64::from(*height) - (ground + 1.0)).abs() < 0.01,
        "{height} is not {ground} plus 1 m"
    );
    // the second stands on the ground
    let (x, y) = frame.to_map(second.0, second.1).unwrap();
    let (_, height) = g
        .objects
        .iter()
        .zip(&g.heights)
        .find(|(o, _)| o.model == STONE)
        .unwrap();
    let ground = g.heightmap.sample_game(x, y);
    assert!(
        (f64::from(*height) - ground).abs() < 0.01,
        "{height} {ground}"
    );
    assert_eq!(g.objects_report.placed, 2);
    assert_eq!(g.objects_report.outside, Vec::<u64>::new());
    assert_eq!(g.heights.len(), g.objects.len());
}

#[test]
fn a_placed_model_is_turned_in_the_world_and_a_road_part_stays_upright() {
    let (_dir, env, proj) = setup();
    let p = bridge_project(&proj);
    let frame = read_source(&proj, &p).unwrap().frame;
    let at = |x, y| (lat_of(y), lon_of(x));
    let piece = straight_piece(Family::Asf3, "_25");
    pbo_pack::pack(
        &env.steam.join("steamapps/common/DayZ"),
        "Addons/rocks.pbo",
        "DZ\\rocks",
        &[(
            "rock_big.p3d",
            naves_formats::odol::synthetic::boxed_model_bytes(
                [-1.0; 3],
                [1.0; 3],
                SYNTHETIC_CENTRE,
            ),
        )],
    );
    let mut edits = ObjectEdits::default();
    let mut rock = new_model(ROCK, at(750.0, 500.0), 30.0, 1.5);
    (rock.pitch_deg, rock.roll_deg) = (20.0, -10.0);
    edits.add_model(rock).unwrap();
    let mut road = new_model(&piece, at(250.0, 750.0), 30.0, 1.0);
    (road.pitch_deg, road.roll_deg) = (20.0, -10.0);
    road.earthwork = Some(Earthwork::None);
    edits.add_model(road).unwrap();
    edits.save(&proj).unwrap();

    let g = generate_with(&proj, &p, &env.tools(), Stages::NO_PLANTS, &quiet).unwrap();
    let last = g.objects.len() - 1;
    let (rock_at, road_at) = (last - 1, last);
    assert_eq!(g.objects[rock_at].model, ROCK);
    assert_eq!(g.objects[road_at].model, piece);
    assert_eq!(g.pitches.len(), g.objects.len());
    assert_eq!(g.rolls.len(), g.objects.len());
    assert!((g.pitches[rock_at] - 20.0_f64.to_radians()).abs() < 1e-12);
    assert!((g.rolls[rock_at] + 10.0_f64.to_radians()).abs() < 1e-12);
    assert_eq!((g.pitches[road_at], g.rolls[road_at]), (0.0, 0.0));
    let warnings: Vec<&String> = g
        .warnings
        .iter()
        .filter(|w| w.contains("built upright"))
        .collect();
    assert_eq!(warnings.len(), 1, "{:?}", g.warnings);
    assert!(warnings[0].contains("model 2"), "{}", warnings[0]);
    // the rock stands on the height the game reads
    let (x, y) = frame
        .to_map(at(750.0, 500.0).0, at(750.0, 500.0).1)
        .unwrap();
    let ground = g.heightmap.sample_game(x, y);
    assert!((f64::from(g.heights[rock_at]) - ground).abs() < 1e-4);

    build_with(&proj, &env.tools(), Stages::NO_PLANTS, &quiet).unwrap();
    let world = kept::staged(&proj);
    let free = Orientation::Free {
        pitch_rad: g.pitches[rock_at],
        roll_rad: g.rolls[rock_at],
    };
    let expected = object_transform(
        &g.objects[rock_at],
        g.heights[rock_at],
        free,
        Some(SYNTHETIC_CENTRE),
    );
    assert_eq!(world[rock_at].1, expected);
    let upright = piece_transform(&g.objects[road_at], g.heights[road_at]);
    assert_eq!(world[road_at].1, upright);
}

#[test]
fn a_turned_road_part_stays_upright_on_a_map_without_roads() {
    let (_dir, env, proj) = setup();
    // no OpenStreetMap data and no drawn way: the road stage reads no catalogue
    let p = project(&proj, false);
    let piece = straight_piece(Family::Asf3, "_25");
    let mut edits = ObjectEdits::default();
    let mut road = new_model(&piece, (lat_of(750.0), lon_of(250.0)), 30.0, 1.0);
    (road.pitch_deg, road.roll_deg) = (20.0, -10.0);
    road.earthwork = Some(Earthwork::None);
    edits.add_model(road).unwrap();
    edits.save(&proj).unwrap();

    let g = generate_with(&proj, &p, &env.tools(), Stages::NO_PLANTS, &quiet).unwrap();
    assert!(g.features.is_empty(), "{:?}", g.features);
    assert_eq!(g.objects.len(), 1);
    assert_eq!((g.pitches[0], g.rolls[0]), (0.0, 0.0));
    assert!(
        g.warnings
            .iter()
            .any(|w| w.contains("model 1") && w.contains("built upright")),
        "{:?}",
        g.warnings
    );

    build_with(&proj, &env.tools(), Stages::NO_PLANTS, &quiet).unwrap();
    let world = kept::staged(&proj);
    assert_eq!(world[0].1, piece_transform(&g.objects[0], g.heights[0]));
}

#[test]
fn a_turned_house_stays_upright_and_needs_no_road_catalogue() {
    let (dir, env, proj) = setup();
    // no OpenStreetMap data and no drawn way: the road stage reads no catalogue
    let p = project(&proj, false);
    let mut edits = ObjectEdits::default();
    let model = r"dz\structures\residential\houses\house_1w01.p3d";
    let mut house = new_model(model, (lat_of(750.0), lon_of(250.0)), 30.0, 1.0);
    (house.pitch_deg, house.roll_deg) = (20.0, -10.0);
    edits.add_model(house).unwrap();
    edits.save(&proj).unwrap();
    let mut tools = env.tools();
    tools.dayz_server = dir.path().join("no server");

    let g = generate_with(&proj, &p, &tools, Stages::default(), &quiet).unwrap();
    assert_eq!(g.objects.len(), 1);
    assert_eq!((g.pitches[0], g.rolls[0]), (0.0, 0.0));
    let warnings: Vec<&String> = (g.warnings.iter())
        .filter(|w| w.contains("model 1") && w.contains("built upright"))
        .collect();
    assert_eq!(warnings.len(), 1, "{:?}", g.warnings);
}

#[test]
fn a_turned_road_part_without_a_server_install_is_a_warning() {
    let (dir, env, proj) = setup();
    // no OpenStreetMap data and no drawn way: nothing else needs the road models
    let p = project(&proj, false);
    let piece = straight_piece(Family::Asf3, "_25");
    let mut edits = ObjectEdits::default();
    let mut road = new_model(&piece, (lat_of(750.0), lon_of(250.0)), 30.0, 1.0);
    road.pitch_deg = 20.0;
    road.earthwork = Some(Earthwork::None);
    edits.add_model(road.clone()).unwrap();
    road.pitch_deg = 0.0;
    edits.add_model(road.clone()).unwrap();
    road.roll_deg = 5.0;
    edits.add_model(road).unwrap();
    edits.save(&proj).unwrap();
    let mut tools = env.tools();
    tools.dayz_server = dir.path().join("no server");

    let g = generate_with(&proj, &p, &tools, Stages::NO_PLANTS, &quiet).unwrap();
    assert_eq!(g.objects.len(), 3);
    let warnings: Vec<&String> = g
        .warnings
        .iter()
        .filter(|w| w.contains("pitch_deg") && w.contains("no server"))
        .collect();
    // one for each turned one, none for the upright one between them
    assert_eq!(warnings.len(), 2, "{:?}", g.warnings);
    assert!(warnings[0].contains("model 1 "), "{}", warnings[0]);
    assert!(warnings[1].contains("model 3 "), "{}", warnings[1]);
}

#[test]
fn a_bridge_replacement_takes_the_whole_span() {
    let (_dir, env, proj) = setup();
    let p = bridge_project(&proj);
    let before = generate_with(&proj, &p, &env.tools(), Stages::NO_PLANTS, &quiet).unwrap();
    assert_eq!(before.spans.len(), 1, "{:?}", before.spans);
    let span = before.spans.first().unwrap().clone();
    assert_eq!(span.ways, vec![11], "{}", span.id);
    assert_ne!(span.objects.len(), 0);
    let model = catalog_bridge("metal_25");
    let port_distance = bridge_model(&model).length;
    // the span is not the replacement model's own length, so a fit would stretch the model
    assert!(
        (span.length - port_distance).abs() > 1.0,
        "{} {port_distance}",
        span.length
    );

    let frame = read_source(&proj, &p).unwrap().frame;
    let at = frame.to_geo(span.at.0, span.at.1).unwrap();
    let mut edits = ObjectEdits::default();
    edits
        .set_bridge(new_bridge(at, vec![ElementId::Osm(11)], &model))
        .unwrap();
    edits.save(&proj).unwrap();

    let after = generate_with(&proj, &p, &env.tools(), Stages::NO_PLANTS, &quiet).unwrap();
    // none of the span's objects remains
    for id in &span.objects {
        assert!(
            after.objects.iter().all(|o| o.id.as_ref() != Some(id)),
            "{id} is still built"
        );
    }
    // one object of the new model, at the span's centre, turned with it and at the model's own size
    let replaced: Vec<&PlacedObject> = after.objects.iter().filter(|o| o.model == model).collect();
    assert_eq!(replaced.len(), 1, "{:?}", after.objects);
    let object = replaced.first().unwrap();
    assert!(object.id.is_none());
    assert!(
        (object.x - span.at.0).abs() < 1e-6 && (object.y - span.at.1).abs() < 1e-6,
        "{} {} vs {:?}",
        object.x,
        object.y,
        span.at
    );
    assert!((object.yaw - span.heading).abs() < 1e-6);
    assert!(
        (object.scale - 1.0).abs() < 1e-9,
        "{} is not the model's own size",
        object.scale
    );
    // its height is the deck less the model's deck height, which is not scaled either
    let (_, height) = after
        .objects
        .iter()
        .zip(&after.heights)
        .find(|(o, _)| o.model == model)
        .unwrap();
    let expected = span.deck - bridge_model(&model).deck_height;
    assert!(
        (f64::from(*height) - expected).abs() < 1e-3,
        "{height} is not {expected}"
    );
    assert_eq!(after.objects_report.replaced_bridges, 1);
    assert_eq!(after.objects_report.broken, Vec::<u64>::new());
    assert!(after.violations.iter().all(|v| v.rule != Rule::EditBroken));
    // the span is still listed, so the editor can say what replaced it
    assert_eq!(after.spans.len(), before.spans.len());
}

/// The editor has to tell which entry an object without an id came from.
#[test]
fn a_bridge_replacement_among_the_objects_names_its_entry() {
    let (_dir, env, proj) = setup();
    let p = bridge_project(&proj);
    let before = generate_with(&proj, &p, &env.tools(), Stages::NO_PLANTS, &quiet).unwrap();
    assert_eq!(before.bridge_entries, []);
    let span = before.spans.first().unwrap().clone();
    let frame = read_source(&proj, &p).unwrap().frame;
    let at = frame.to_geo(span.at.0, span.at.1).unwrap();
    let mut edits = ObjectEdits::default();
    let model = catalog_bridge("metal_25");
    // a placed model stands before the bridge in the list and takes the first id
    let house = edits.add_model(new_model(&model, at, 0.0, 1.0)).unwrap();
    let bridge = edits
        .set_bridge(new_bridge(at, vec![ElementId::Osm(11)], &model))
        .unwrap();
    assert_ne!(house, bridge);
    edits.save(&proj).unwrap();
    let after = generate_with(&proj, &p, &env.tools(), Stages::NO_PLANTS, &quiet).unwrap();
    let of_the_model: Vec<usize> = (0..after.objects.len())
        .filter(|&i| after.objects[i].model == model)
        .collect();
    assert_eq!(of_the_model.len(), 2);
    assert_eq!(after.bridge_entries, [(of_the_model[1], bridge)]);
}

/// The same replacement, but with the `scale` an older Náves wrote into the file: it is ignored, and the model is
/// laid at its own size.
#[test]
fn a_scale_of_an_old_file_does_not_stretch_the_model() {
    let (_dir, env, proj) = setup();
    let p = bridge_project(&proj);
    let before = generate_with(&proj, &p, &env.tools(), Stages::NO_PLANTS, &quiet).unwrap();
    let span = before.spans.first().unwrap().clone();
    let frame = read_source(&proj, &p).unwrap().frame;
    let model = catalog_bridge("metal_25");
    let at = frame.to_geo(span.at.0, span.at.1).unwrap();
    let mut edits = ObjectEdits::default();
    edits
        .set_bridge(new_bridge(at, vec![ElementId::Osm(11)], &model))
        .unwrap();
    edits.save(&proj).unwrap();

    // a save writes no scale; an old file's is read and ignored
    let file = proj.join("edits/objects.toml");
    let text = std::fs::read_to_string(&file).unwrap();
    assert!(
        !text.contains("scale"),
        "a replacement has no scale: {text}"
    );
    let scaled = text.replace("[[bridge]]", "[[bridge]]\nscale = 0.6");
    assert_ne!(scaled, text, "the file has a bridge entry: {text}");
    std::fs::write(&file, &scaled).unwrap();

    let after = generate_with(&proj, &p, &env.tools(), Stages::NO_PLANTS, &quiet).unwrap();
    assert_eq!(after.objects_report.replaced_bridges, 1);
    let placed: Vec<&PlacedObject> = after.objects.iter().filter(|o| o.model == model).collect();
    assert_eq!(placed.len(), 1, "{:?}", after.objects);
    let object = placed.first().unwrap();
    assert!(
        (object.scale - 1.0).abs() < 1e-9,
        "{} is not the model's own size",
        object.scale
    );
}

#[test]
fn a_replacement_without_its_bridge_is_kept() {
    let (_dir, env, proj) = setup();
    let p = bridge_project(&proj);
    let before = generate_with(&proj, &p, &env.tools(), Stages::NO_PLANTS, &quiet).unwrap();
    let span = before.spans.first().unwrap().clone();
    let frame = read_source(&proj, &p).unwrap().frame;
    // 40 m along the road from the span's middle: no bridge there
    let at = frame.to_geo(span.at.0 + 40.0, span.at.1).unwrap();
    let model = catalog_bridge("metal_25");
    let mut edits = ObjectEdits::default();
    edits
        .set_bridge(new_bridge(at, vec![ElementId::Osm(11)], &model))
        .unwrap();
    edits.save(&proj).unwrap();
    let file = proj.join("edits/objects.toml");
    let bytes = std::fs::read(&file).unwrap();

    let after = generate_with(&proj, &p, &env.tools(), Stages::NO_PLANTS, &quiet).unwrap();
    let found: Vec<&Violation> = after
        .violations
        .iter()
        .filter(|v| v.rule == Rule::EditBroken)
        .collect();
    assert_eq!(found.len(), 1, "{:?}", after.violations);
    assert!(
        found
            .first()
            .unwrap()
            .message
            .contains("Bridge replacement 1 finds no bridge within 25 m"),
        "{}",
        found.first().unwrap().message
    );
    // the bridge is built as generated, and the file is untouched
    assert!(
        span.objects
            .iter()
            .all(|id| after.objects.iter().any(|o| o.id.as_ref() == Some(id))),
        "the bridge of the span is not built"
    );
    assert!(after.objects.iter().all(|o| o.model != model));
    assert_eq!(after.objects_report.replaced_bridges, 0);
    assert_eq!(after.objects_report.broken, vec![1]);
    assert_eq!(std::fs::read(&file).unwrap(), bytes);
}

#[test]
fn a_model_outside_the_map_is_kept_and_not_built() {
    let (_dir, env, proj) = setup();
    let p = bridge_project(&proj);
    let at = (lat_of(5500.0), lon_of(500.0));
    let mut edits = ObjectEdits::default();
    edits.add_model(new_model(ROCK, at, 0.0, 1.0)).unwrap();
    edits.save(&proj).unwrap();
    let file = proj.join("edits/objects.toml");
    let bytes = std::fs::read(&file).unwrap();

    let g = generate_with(&proj, &p, &env.tools(), Stages::NO_PLANTS, &quiet).unwrap();
    assert!(g.objects.iter().all(|o| o.model != ROCK), "{:?}", g.objects);
    let found: Vec<&Violation> = g
        .violations
        .iter()
        .filter(|v| v.rule == Rule::EditOutsideMap)
        .collect();
    assert_eq!(found.len(), 1, "{:?}", g.violations);
    assert!(
        found
            .first()
            .unwrap()
            .message
            .contains("Placed model 1 lies outside the map"),
        "{}",
        found.first().unwrap().message
    );
    assert_eq!(g.objects_report.placed, 0);
    assert_eq!(g.objects_report.outside, vec![1]);
    assert_eq!(std::fs::read(&file).unwrap(), bytes);
}

/// A road of a hand-built network, from `from` to `to` in map metres: enough of a [`PlacedRoad`] for the grouping of
/// spans, which reads the kind, the pose the road enters and leaves and its identity.
fn network_road(
    stretch: &str,
    index: u32,
    kind: naves_core::roadplace::PlacedKind,
    from: (f64, f64),
    to: (f64, f64),
) -> naves_core::roadplace::PlacedRoad {
    let pose = |at: (f64, f64)| naves_core::roadfit::Pose {
        x: at.0,
        y: at.1,
        heading: 0.0,
    };
    naves_core::roadplace::PlacedRoad {
        slot: naves_core::roadplace::Slot {
            stretch: stretch.to_string(),
            index,
        },
        kind,
        family: naves_core::catalog::Family::Mud,
        drivable: true,
        model: "dz\\roads\\road_2l.p3d".to_string(),
        origin: pose(from),
        start: pose(from),
        end: pose(to),
        width: 6.0,
        scale: 1.0,
        abreast: 1,
    }
}

#[test]
fn a_span_ends_where_its_stretch_ends() {
    let piece = naves_core::roadplace::PlacedKind::Piece;
    let bridge = naves_core::roadplace::PlacedKind::Bridge;
    let flat = naves_core::heightmap::Heightmap {
        size: 2,
        cell_m: 10.0,
        h: vec![0.0; 4],
    };
    // where `ports` has to be, to 1e-9 m
    let at = |ports: [(f64, f64); 2], want: [(f64, f64); 2]| {
        ports
            .iter()
            .zip(want.iter())
            .all(|(have, want)| (have.0 - want.0).abs() < 1e-9 && (have.1 - want.1).abs() < 1e-9)
    };
    // the end of one stretch's bridge is followed by the start of the next stretch's bridge in the network: two
    // bridges back to back, and each replacement may take only its own
    let net = naves_core::roadplace::PlacedNetwork {
        roads: vec![
            network_road("100:1-2", 0, piece, (0.0, 0.0), (40.0, 0.0)),
            network_road("100:1-2/bridge0", 0, bridge, (40.0, 0.0), (80.0, 0.0)),
            network_road("200:1-2", 0, bridge, (80.0, 0.0), (110.0, 0.0)),
            network_road("200:1-2", 1, piece, (110.0, 0.0), (150.0, 0.0)),
        ],
        ..naves_core::roadplace::PlacedNetwork::default()
    };
    let spans = built_spans(&net, &std::collections::BTreeMap::new(), &flat, None);
    assert_eq!(spans.len(), 2, "{spans:?}");
    let first = &spans[0];
    let second = &spans[1];
    assert_eq!(first.id, "100:1-2/bridge0");
    assert_eq!(first.ways, vec![100]);
    assert_eq!(first.objects.len(), 1, "{first:?}");
    assert!((first.length - 40.0).abs() < 1e-9, "{}", first.length);
    assert!(
        at(first.ports, [(40.0, 0.0), (80.0, 0.0)]),
        "{:?}",
        first.ports
    );
    assert_eq!(second.id, "200:1-2");
    assert_eq!(second.ways, vec![200]);
    assert_eq!(second.objects.len(), 1, "{second:?}");
    assert!((second.length - 30.0).abs() < 1e-9, "{}", second.length);
    assert!(
        at(second.ports, [(80.0, 0.0), (110.0, 0.0)]),
        "{:?}",
        second.ports
    );
    // two objects of one stretch that follow each other are still one span
    let net = naves_core::roadplace::PlacedNetwork {
        roads: vec![
            network_road("300:1-2/bridge0", 0, bridge, (0.0, 0.0), (30.0, 0.0)),
            network_road("300:1-2/bridge0", 1, bridge, (30.0, 0.0), (60.0, 0.0)),
        ],
        ..naves_core::roadplace::PlacedNetwork::default()
    };
    let spans = built_spans(&net, &std::collections::BTreeMap::new(), &flat, None);
    assert_eq!(spans.len(), 1, "{spans:?}");
    assert!((spans[0].length - 60.0).abs() < 1e-9, "{}", spans[0].length);
    assert_eq!(spans[0].objects.len(), 2);
}

#[test]
fn the_report_counts_object_edits() {
    let (_dir, env, proj) = setup();
    let p = bridge_project(&proj);
    let before = generate_with(&proj, &p, &env.tools(), Stages::NO_PLANTS, &quiet).unwrap();
    let span = before.spans.first().unwrap().clone();
    let frame = read_source(&proj, &p).unwrap().frame;
    let model = catalog_bridge("metal_25");
    let mut edits = ObjectEdits::default();
    // one model inside the map, one outside it
    edits
        .add_model(new_model(ROCK, (lat_of(500.0), lon_of(750.0)), 0.0, 1.0))
        .unwrap();
    edits
        .add_model(new_model(STONE, (lat_of(5500.0), lon_of(500.0)), 0.0, 1.0))
        .unwrap();
    // the bridge of the fixture, and a replacement with no bridge near it
    let at = frame.to_geo(span.at.0, span.at.1).unwrap();
    edits
        .set_bridge(new_bridge(at, vec![ElementId::Osm(11)], &model))
        .unwrap();
    let off = frame.to_geo(span.at.0 + 40.0, span.at.1).unwrap();
    edits
        .set_bridge(new_bridge(off, vec![ElementId::Osm(99)], &model))
        .unwrap();
    edits.save(&proj).unwrap();

    // the rock is in an archive of the game
    pbo_pack::pack(
        &env.steam.join("steamapps/common/DayZ"),
        "Addons/rocks.pbo",
        "DZ\\rocks",
        &[(
            "rock_big.p3d",
            naves_formats::odol::synthetic::boxed_model_bytes([-1.0; 3], [1.0; 3], [0.0; 3]),
        )],
    );
    let out = build_with(&proj, &env.tools(), Stages::NO_PLANTS, &quiet).unwrap();
    let report: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(proj.join("build/report.json")).unwrap())
            .unwrap();
    assert_eq!(report["edits"]["models_placed"], 1, "{report}");
    assert_eq!(report["edits"]["bridges_replaced"], 1, "{report}");
    assert_eq!(report["edits"]["objects_broken"], 1, "{report}");
    assert_eq!(report["edits"]["objects_outside"], 1, "{report}");
    let line = out.edits.as_deref().expect("an edits line");
    assert!(line.contains("models placed"), "{line}");
    assert!(line.contains("bridges replaced"), "{line}");
}

#[test]
fn the_report_counts_the_object_edits_it_applied() {
    let (_dir, env, proj) = setup();
    let p = project(&proj, true);
    let before = generate_with(&proj, &p, &env.tools(), Stages::NO_PLANTS, &quiet).unwrap();
    let frame = read_source(&proj, &p).unwrap().frame;
    let moved = before.objects[0].clone();
    let deleted = before.objects[1].clone();
    let mut edits = ObjectEdits::default();
    // one object moved and one taken away, both where the build made them
    let (lat, lon) = frame.to_geo(moved.x, moved.y).unwrap();
    let at = frame.to_geo(moved.x + 5.0, moved.y + 5.0).unwrap();
    edits
        .set_object_edit(NewObjectEdit {
            object: moved.id.clone().unwrap(),
            generated_model: moved.model.clone(),
            generated_at: (lat, lon),
            generated_yaw_deg: moved.yaw.to_degrees(),
            edit: ObjectAction::Moved { at, yaw_deg: 90.0 },
            by: By::User,
        })
        .unwrap();
    let (lat, lon) = frame.to_geo(deleted.x, deleted.y).unwrap();
    edits
        .set_object_edit(NewObjectEdit {
            object: deleted.id.clone().unwrap(),
            generated_model: deleted.model.clone(),
            generated_at: (lat, lon),
            generated_yaw_deg: deleted.yaw.to_degrees(),
            edit: ObjectAction::Deleted,
            by: By::User,
        })
        .unwrap();
    // an entry whose object no build made: it is kept as an orphan and is not counted
    let gone = ObjectId {
        slot: moved.id.clone().unwrap().slot + 100,
        ..moved.id.clone().unwrap()
    };
    edits
        .set_object_edit(NewObjectEdit {
            object: gone,
            generated_model: moved.model.clone(),
            generated_at: (lat_of(900.0), lon_of(900.0)),
            generated_yaw_deg: 0.0,
            edit: ObjectAction::Moved {
                at: (lat_of(910.0), lon_of(900.0)),
                yaw_deg: 0.0,
            },
            by: By::User,
        })
        .unwrap();
    edits.save(&proj).unwrap();

    let out = build_with(&proj, &env.tools(), Stages::NO_PLANTS, &quiet).unwrap();
    let report: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(proj.join("build/report.json")).unwrap())
            .unwrap();
    assert_eq!(report["edits"]["objects_edited"], 2, "{report}");
    let line = out.edits.as_deref().expect("an edits line");
    assert!(line.contains("2 object edits applied"), "{line}");
}

// ---- fit shapes: the earthwork the build makes for placed road parts and replaced bridges ----

/// The catalog's straight road piece of `family` whose path holds `name`.
fn straight_piece(family: Family, name: &str) -> String {
    synthetic_catalog()
        .pieces(family)
        .iter()
        .filter(|piece| piece.kind == PieceKind::Straight)
        .map(|piece| piece.model.clone())
        .find(|model| model.contains(name))
        .unwrap_or_else(|| panic!("no straight piece {name} in {family:?}"))
}

/// The half length and the half width of the catalog outline of `model`.
fn outline_halves(model: &str) -> (f64, f64) {
    let outline = synthetic_catalog()
        .footprint(model)
        .unwrap_or_else(|| panic!("no outline for {model}"));
    let half = |along: bool| {
        outline
            .iter()
            .map(|p| if along { p.0.abs() } else { p.1.abs() })
            .fold(0.0_f64, f64::max)
    };
    (half(true), half(false))
}

/// Where `point` (map metres) lies in the frame of a model at `origin` turned by `yaw_deg` (degrees clockwise from
/// north): the local x runs along the model, its length, and the local y across it, its width.
fn local(point: (f64, f64), origin: (f64, f64), yaw_deg: f64) -> (f64, f64) {
    let (sin, cos) = yaw_deg.to_radians().sin_cos();
    let (dx, dy) = (point.0 - origin.0, point.1 - origin.1);
    (dx * sin + dy * cos, dx * cos - dy * sin)
}

#[test]
fn a_placed_piece_flattens_its_footprint() {
    let (_dir, env, proj) = setup();
    let p = slope_project(&proj);
    let frame = read_source(&proj, &p).unwrap().frame;
    let piece = straight_piece(Family::Asf3, "_25");
    let (half_length, half_width) = outline_halves(&piece);
    assert!(
        half_length - half_width > 5.0,
        "the outline is not that of a long piece: {half_length} by {half_width}"
    );
    let origin = (600.0, 700.0);
    let yaw_deg = 30.0;
    let at = frame.to_geo(origin.0, origin.1).unwrap();
    let mut edits = ObjectEdits::default();
    // the earthwork is left out: a road part is fitted by default
    assert_eq!(
        edits
            .add_model(new_model(&piece, at, yaw_deg, 1.0))
            .unwrap(),
        1
    );
    edits.save(&proj).unwrap();

    let g = generate_with(&proj, &p, &env.tools(), Stages::NO_PLANTS, &quiet).unwrap();
    assert_eq!(g.objects_report.placed, 1);
    // the pad is the ground at the origin, which the pad leaves as it was
    let target = f64::from(g.heightmap.sample(origin.0, origin.1).height);
    let slope = f64::from(g.dem.sample(origin.0, origin.1).height);
    assert!(
        (target - slope).abs() < 1e-3,
        "the ground at the origin is {target}, not the {slope} of the slope"
    );
    let cell = f64::from(g.heightmap.cell_m);
    let mut inside = 0;
    let mut outside = 0;
    for row in 0..g.heightmap.size {
        for col in 0..g.heightmap.size {
            let point = (f64::from(col) * cell, f64::from(row) * cell);
            if (point.0 - origin.0).abs() > 40.0 || (point.1 - origin.1).abs() > 40.0 {
                continue;
            }
            let (along, across) = local(point, origin, yaw_deg);
            let out =
                ((along.abs() - half_length).max(0.0)).hypot((across.abs() - half_width).max(0.0));
            let height = f64::from(g.heightmap.at(col, row));
            if out == 0.0 && half_length - along.abs() >= cell && half_width - across.abs() >= cell
            {
                assert!(
                    (height - target).abs() < 0.05,
                    "the vertex at {point:?} ({along:.1} along, {across:.1} across) is {height}, not the pad's \
                     {target}"
                );
                inside += 1;
            } else if out > 3.0 + cell {
                let dem = f64::from(g.dem.at(col, row));
                assert!(
                    (height - dem).abs() < 1e-3,
                    "the vertex at {point:?} is {height}, not the ground's {dem}"
                );
                outside += 1;
            }
        }
    }
    // a piece whose length was laid across its width would leave the ends of the outline outside the pad
    assert!(inside >= 8, "only {inside} vertices lie inside the outline");
    assert!(outside >= 8, "only {outside} vertices lie outside the pad");
}

#[test]
fn a_fitted_piece_keeps_its_game_size_on_a_half_scale_map() {
    let (_dir, env, proj) = setup();
    // half the real extent onto the map: the outline of a game model is map metres all the same, so the pad it gets
    // is the same size as on a map of 1 map metre per real metre
    let p = slope_project_at(&proj, 0.5);
    let frame = read_source(&proj, &p).unwrap().frame;
    let piece = straight_piece(Family::Asf3, "_25");
    let (half_length, half_width) = outline_halves(&piece);
    assert!(
        half_length - half_width > 5.0,
        "the outline is not that of a long piece: {half_length} by {half_width}"
    );
    let centre = p.map_size_m() / 2.0;
    let origin = (centre, centre);
    // north, so that the piece runs along +y
    let yaw_deg = 0.0;
    let at = frame.to_geo(origin.0, origin.1).unwrap();
    let mut edits = ObjectEdits::default();
    assert_eq!(
        edits
            .add_model(new_model(&piece, at, yaw_deg, 1.0))
            .unwrap(),
        1
    );
    edits.save(&proj).unwrap();

    let g = generate_with(&proj, &p, &env.tools(), Stages::NO_PLANTS, &quiet).unwrap();
    assert_eq!(g.objects_report.placed, 1);
    let target = f64::from(g.heightmap.sample(origin.0, origin.1).height);
    let cell = f64::from(g.heightmap.cell_m);
    let mut reached = 0.0_f64;
    for row in 0..g.heightmap.size {
        for col in 0..g.heightmap.size {
            let point = (f64::from(col) * cell, f64::from(row) * cell);
            if (point.0 - origin.0).abs() > 30.0 || (point.1 - origin.1).abs() > 30.0 {
                continue;
            }
            let (along, across) = local(point, origin, yaw_deg);
            if across.abs() > half_width || along.abs() > half_length {
                continue;
            }
            if (f64::from(g.heightmap.at(col, row)) - target).abs() < 0.05 {
                reached = reached.max(along.abs());
            }
        }
    }
    // the pad reaches the ends of the piece, not half of them
    assert!(
        reached > half_length * 0.8,
        "the pad reaches {reached:.1} m along the piece, not the {half_length:.1} m of its game size: the \
         footprint was fitted at {:.0} % of the model's size",
        reached / half_length * 100.0
    );
}

#[test]
fn earthwork_none_leaves_the_ground() {
    let (_dir, env, proj) = setup();
    let p = slope_project(&proj);
    let frame = read_source(&proj, &p).unwrap().frame;
    let plain = generate_with(&proj, &p, &env.tools(), Stages::NO_PLANTS, &quiet).unwrap();
    let piece = straight_piece(Family::Asf3, "_25");
    let at = frame.to_geo(600.0, 700.0).unwrap();
    let mut edits = ObjectEdits::default();
    let mut entry = new_model(&piece, at, 30.0, 1.0);
    entry.earthwork = Some(Earthwork::None);
    edits.add_model(entry).unwrap();
    edits.save(&proj).unwrap();

    let off = generate_with(&proj, &p, &env.tools(), Stages::NO_PLANTS, &quiet).unwrap();
    assert_eq!(off.objects_report.placed, 1);
    assert_eq!(
        off.heightmap.h, plain.heightmap.h,
        "a model with earthwork none changed the ground"
    );
}

#[test]
fn other_models_have_no_fit() {
    let (_dir, env, proj) = setup();
    let p = slope_project(&proj);
    let frame = read_source(&proj, &p).unwrap().frame;
    let plain = generate_with(&proj, &p, &env.tools(), Stages::NO_PLANTS, &quiet).unwrap();
    let mut edits = ObjectEdits::default();
    // a model the catalog does not know, and a bridge model: the catalog knows it, but it is no road part
    edits
        .add_model(new_model(
            ROCK,
            frame.to_geo(600.0, 700.0).unwrap(),
            30.0,
            1.0,
        ))
        .unwrap();
    let bridge = catalog_bridge("metal_25");
    edits
        .add_model(new_model(
            &bridge,
            frame.to_geo(650.0, 350.0).unwrap(),
            15.0,
            1.0,
        ))
        .unwrap();
    edits.save(&proj).unwrap();

    let g = generate_with(&proj, &p, &env.tools(), Stages::NO_PLANTS, &quiet).unwrap();
    assert_eq!(g.objects_report.placed, 2);
    assert_eq!(
        g.heightmap.h, plain.heightmap.h,
        "a model that is no road part got the ground shaped to it"
    );
}

/// The first rail model of the synthetic catalog that is `part`.
fn rail_model(part: RailPart) -> String {
    synthetic_catalog()
        .rail(Family::Rail)
        .iter()
        .find(|piece| piece.part == part)
        .map_or_else(
            || panic!("no rail model {part:?}"),
            |piece| piece.model.clone(),
        )
}

/// The terrain of the slope project with `model` placed at (600, 700) with `earthwork`, and the same without the model.
fn ground_with_placed(model: &str, earthwork: Option<Earthwork>) -> (Vec<f32>, Vec<f32>) {
    let (_dir, env, proj) = setup();
    let p = slope_project(&proj);
    let frame = read_source(&proj, &p).unwrap().frame;
    let plain = generate_with(&proj, &p, &env.tools(), Stages::NO_PLANTS, &quiet).unwrap();
    let mut edits = ObjectEdits::default();
    let mut entry = new_model(model, frame.to_geo(600.0, 700.0).unwrap(), 30.0, 1.0);
    entry.earthwork = earthwork;
    edits.add_model(entry).unwrap();
    edits.save(&proj).unwrap();
    let g = generate_with(&proj, &p, &env.tools(), Stages::NO_PLANTS, &quiet).unwrap();
    assert_eq!(g.objects_report.placed, 1);
    (g.heightmap.h, plain.heightmap.h)
}

#[test]
fn a_placed_grey_road_piece_shapes_the_ground_like_the_brown_one() {
    let catalog = synthetic_catalog();
    let grey = catalog
        .grey()
        .iter()
        .find(|p| p.model.ends_with("_25.p3d") && p.kind == PieceKind::Straight)
        .unwrap();
    let brown = catalog.brown_twin(grey).unwrap();
    // not asked for: a road part is fitted
    let (with_grey, plain) = ground_with_placed(&grey.model, None);
    assert!(with_grey != plain, "the ground is not shaped");
    let (with_brown, _) = ground_with_placed(&brown.model, None);
    assert!(with_grey == with_brown, "the ground is shaped otherwise");
}

#[test]
fn a_placed_rail_model_shapes_the_ground_only_with_earthwork_fit() {
    // a piece of track and a rail bridge, which the catalog has an outline of; the road bridge of the same kind of entry
    // is the control: a placed bridge model shapes the ground under its outline when it is asked to, like any model
    let road_bridge = catalog_bridge("metal_25");
    for (name, model) in [
        ("rail straight", rail_model(RailPart::Straight)),
        ("rail bridge", rail_model(RailPart::Bridge)),
        ("road bridge", road_bridge),
    ] {
        let (fit, plain) = ground_with_placed(&model, Some(Earthwork::Fit));
        assert_ne!(fit, plain, "{name} with earthwork fit left the ground");
        // not asked: no road part, so nothing (the default of a rail model stays none)
        let (default, plain) = ground_with_placed(&model, None);
        assert_eq!(default, plain, "{name} without earthwork shaped the ground");
    }
}

#[test]
fn a_placed_piece_of_track_flattens_the_ground_it_lies_on() {
    // the build puts the author's zero of the track at the point, and its middle is at the bounding centre
    let model = "dz\\structures\\rail\\tracks\\rail_tracke_25.p3d";
    let (half_length, half_width) = outline_halves(model);
    let [centre_x, _, centre_z] = SYNTHETIC_CENTRE.map(f64::from);
    let (fit, plain) = ground_with_placed(model, Some(Earthwork::Fit));
    let size = u32::try_from(fit.len().isqrt()).unwrap();
    let cell = MAP_M / f64::from(size);
    let origin = (600.0, 700.0);
    let height =
        |heights: &[f32], col: u32, row: u32| f64::from(heights[(row * size + col) as usize]);
    let target = height(
        &plain,
        (origin.0 / cell).round() as u32,
        (origin.1 / cell).round() as u32,
    );
    let (mut inside, mut outside) = (0, 0);
    for row in 0..size {
        for col in 0..size {
            let point = (f64::from(col) * cell, f64::from(row) * cell);
            let (along, across) = local(point, origin, 30.0);
            let (along, across) = ((along - centre_z).abs(), (across - centre_x).abs());
            if along <= half_length && across <= half_width {
                let ground = height(&fit, col, row);
                assert!(
                    (ground - target).abs() < 0.5,
                    "{along:.1} along and {across:.1} across the track the ground is {ground}, not {target}"
                );
                inside += 1;
            } else if along > half_length + 3.0 + cell || across > half_width + 3.0 + cell {
                assert!(
                    (height(&fit, col, row) - height(&plain, col, row)).abs() < 1e-3,
                    "the ground {along:.1} along and {across:.1} across was shaped"
                );
                outside += 1;
            }
        }
    }
    assert!(inside >= 8 && outside >= 8, "{inside} {outside}");
}

#[test]
fn a_replaced_bridge_meets_the_ground_at_its_ports() {
    let (_dir, env, proj) = setup();
    let p = bridge_project(&proj);
    let before = generate_with(&proj, &p, &env.tools(), Stages::NO_PLANTS, &quiet).unwrap();
    let span = before.spans.first().unwrap().clone();
    let frame = read_source(&proj, &p).unwrap().frame;
    let model = catalog_bridge("metal_25");
    let mut edits = ObjectEdits::default();
    let at = frame.to_geo(span.at.0, span.at.1).unwrap();
    edits
        .set_bridge(new_bridge(at, vec![ElementId::Osm(11)], &model))
        .unwrap();
    edits.save(&proj).unwrap();

    let after = generate_with(&proj, &p, &env.tools(), Stages::NO_PLANTS, &quiet).unwrap();
    assert_eq!(after.objects_report.replaced_bridges, 1);
    let (sin, cos) = span.heading.sin_cos();
    for (port, deck) in span.ports.iter().zip(span.port_decks) {
        let ground = f64::from(after.heightmap.sample(port.0, port.1).height);
        assert!(
            (ground - deck).abs() < 0.1,
            "the ground at {port:?} is {ground}, not the deck's {deck}"
        );
        // 2.5 m into the span from the port, on the middle of the deck: the ground under a bridge keeps its height, so
        // the pad is what brings it up to the deck there
        let (dx, dy) = (span.at.0 - port.0, span.at.1 - port.1);
        let inward = if dx * sin + dy * cos > 0.0 { 1.0 } else { -1.0 };
        let into = (port.0 + inward * 2.5 * sin, port.1 + inward * 2.5 * cos);
        let was = f64::from(before.heightmap.sample(into.0, into.1).height);
        assert!(
            was + 0.3 < deck,
            "the ground at {into:?} was {was}, not well below the deck's {deck}: the pad is not what is seen"
        );
        let now = f64::from(after.heightmap.sample(into.0, into.1).height);
        assert!(
            (now - deck).abs() < 0.1,
            "the ground at {into:?} is {now}, not the deck's {deck}"
        );
    }
}

#[test]
fn a_fit_without_an_outline_is_a_warning_per_model() {
    let (_dir, env, proj) = setup();
    let p = slope_project(&proj);
    let frame = read_source(&proj, &p).unwrap().frame;
    let mut edits = ObjectEdits::default();
    // the same unknown model twice, written both ways, asks for a fit; another one does not
    for (model, at, earthwork) in [
        (ROCK.to_string(), (600.0, 700.0), Some(Earthwork::Fit)),
        (
            ROCK.to_uppercase().replace('\\', "/"),
            (650.0, 700.0),
            Some(Earthwork::Fit),
        ),
        ("dz\\other\\hut.p3d".to_string(), (700.0, 700.0), None),
    ] {
        let mut entry = new_model(&model, frame.to_geo(at.0, at.1).unwrap(), 0.0, 1.0);
        entry.earthwork = earthwork;
        edits.add_model(entry).unwrap();
    }
    edits.save(&proj).unwrap();

    let g = generate_with(&proj, &p, &env.tools(), Stages::NO_PLANTS, &quiet).unwrap();
    let told: Vec<&String> = g
        .warnings
        .iter()
        .filter(|w| w.contains("earthwork"))
        .collect();
    assert_eq!(told.len(), 1, "{:?}", g.warnings);
    assert!(
        told[0].contains(&ROCK.to_ascii_lowercase()) && told[0].contains("2 placed"),
        "{}",
        told[0]
    );
}

#[test]
fn a_road_part_written_with_slashes_and_capitals_gets_its_pad() {
    let bridge_free = synthetic_catalog().panels().first().unwrap().model.clone();
    let written = bridge_free.to_uppercase().replace('\\', "/");
    let (fit, plain) = ground_with_placed(&written, None);
    assert_ne!(fit, plain, "{written} got no pad");
}
