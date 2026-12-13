// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The rail stage in the build: with it off, the railways of the OpenStreetMap data change no output, with it on
//! their features reach the build.

#![cfg(unix)]
#![expect(
    clippy::unwrap_used,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "test helper code; failing loudly is the point, and the protobuf helpers are one-off"
)]

use std::io::Cursor;
use std::path::{Path, PathBuf};

use naves_core::features::FeatureKind;
use naves_core::project::Project;
use naves_core::rail::RAIL_ENABLED;
use naves_export::build::build_with;
use naves_export::generate::{Stages, generate_with};
use naves_export::testing::FakeEnv;
use tiff::encoder::{TiffEncoder, colortype};
use tiff::tags::Tag;

// --- a project with a railway, through the build ----------------------------------------------------------------------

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

/// A minimal OSM PBF: nodes (id, lat, lon in degrees; some with the tags of `node_tags`) and ways (id, node ids, tags).
#[expect(
    clippy::type_complexity,
    reason = "the node and way tables of a fixture"
)]
fn pbf_tagged(
    nodes: &[(i64, f64, f64)],
    node_tags: &[(i64, Vec<(&str, &str)>)],
    ways: &[(i64, Vec<i64>, Vec<(&str, &str)>)],
) -> Vec<u8> {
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
        if let Some((_, tags)) = node_tags.iter().find(|(n, _)| *n == id) {
            let keys: Vec<u64> = tags.iter().map(|(k, _)| table(k, &mut strings)).collect();
            let vals: Vec<u64> = tags.iter().map(|(_, v)| table(v, &mut strings)).collect();
            bytes_field(2, &packed(keys), &mut node);
            bytes_field(3, &packed(vals), &mut node);
        }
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
    dem_with(DEPTH_M, HOLLOW_M)
}

/// [`dem`] with a hollow of `depth` m and `width` m.
fn dem_with(depth: f64, width: f64) -> Vec<u8> {
    let (west, north, pixel) = (12.96, 47.56, 0.00005);
    let (columns, rows) = (600_u32, 400_u32);
    let mut data = Vec::new();
    for _ in 0..rows {
        for c in 0..columns {
            let lon = west + (f64::from(c) + 0.5) * pixel;
            let across = (lon - CENTRE.1).abs() / (width / 2.0 / 75_100.0);
            data.push(FLAT_M - (depth * (1.0 - across).max(0.0)) as f32);
        }
    }
    tiff_of(&data, columns, rows, west, north, pixel)
}

/// A GeoTIFF of `data` (`columns` by `rows`, row after row from the north) with its north-west corner at `west`, `north` and pixels
/// of `pixel` degrees.
fn tiff_of(data: &[f32], columns: u32, rows: u32, west: f64, north: f64, pixel: f64) -> Vec<u8> {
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

/// A GeoTIFF of 0.00005 degree pixels around the map whose ground rises by `slope` (rise over run) towards the north of y = 500
/// (the side of smaller y), with no hollow.
fn dem_tilted(slope: f64) -> Vec<u8> {
    dem_sloped(slope, 0.0)
}

/// A GeoTIFF of ground that rises by `north` metres for each metre to the north (y down) and by `east` for each metre to the east,
/// 500 m high at the middle of the map.
fn dem_sloped(north: f64, east: f64) -> Vec<u8> {
    let (west, top, pixel) = (12.96, 47.56, 0.00005);
    let (columns, rows) = (600_u32, 400_u32);
    let mut data = Vec::new();
    for r in 0..rows {
        let lat = top - (f64::from(r) + 0.5) * pixel;
        let y = (CENTRE.0 - lat) * 111_000.0 + MAP_M / 2.0;
        for c in 0..columns {
            let lon = west + (f64::from(c) + 0.5) * pixel;
            let x = (lon - CENTRE.1) * 75_100.0 + MAP_M / 2.0;
            data.push(FLAT_M + (north * (500.0 - y) + east * (x - 500.0)) as f32);
        }
    }
    tiff_of(&data, columns, rows, west, top, pixel)
}

/// A project of 1000 m with a road, and with `with_rail` a standard gauge line, an abandoned line and a narrow gauge
/// line across it.
fn project(proj: &Path, with_rail: bool) -> Project {
    project_with(proj, with_rail, false)
}

/// [`project`], and with `short` also a line of 100.3 m (way 23): not a sum of the synthetic straights.
fn project_with(proj: &Path, with_rail: bool, short: bool) -> Project {
    project_full(
        proj,
        Ways {
            rail: with_rail,
            short,
            beside: false,
            road: true,
            crossing: false,
            bridges: false,
            grade: false,
            lake: false,
            tunnel: false,
            edge: None,
            deep: false,
            kinked: false,
            trackbed_crossed: false,
            hillside: None,
            station: None,
            tilt: None,
        },
    )
}

/// Which ways [`project_full`] writes.
#[derive(Clone, Copy)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "one switch for each way the test project may have"
)]
struct Ways {
    rail: bool,
    short: bool,
    beside: bool,
    road: bool,
    /// Two roads across the standard gauge line: a tertiary road (way 40) and a residential street (way 41).
    crossing: bool,
    /// A standard gauge line of three ways with a bridge in the middle over a tertiary road (ways 28, 38, 48 and 49), and
    /// an abandoned line of three ways whose middle one is a bridge (ways 29, 39 and 59).
    bridges: bool,
    /// A standard gauge line of three ways (58, 68 and 78) whose middle one is a bridge on the slope of a steep hollow.
    grade: bool,
    /// A lake (way 90, `natural=water`) of 120 m by 60 m around the standard gauge line of way 20 at x = 500.
    lake: bool,
    /// A standard gauge line in a tunnel (way 24) from x = 100 to x = 400 at y = 600.
    tunnel: bool,
    /// A standard gauge line (way 25) from x = 700 to the given x (way 35 goes on from there, out of the map at its east
    /// edge, as a bridge when the flag is set).
    edge: Option<(f64, bool)>,
    /// A hollow of 120 m in 1600 m, so that the lines across it need a cut or fill of more than 10 m.
    deep: bool,
    /// With `grade`: the line after the bridge (way 78) leaves the bridge's line 8 degrees off its heading, so that the track after
    /// the bridge, which overshoots its line, cannot follow it from the bridge's end.
    kinked: bool,
    /// A tertiary road (way 42) across the abandoned line of way 21 at x = 300 (a trackbed: no track there).
    trackbed_crossed: bool,
    /// A single track (way 26) from x = 200 to 800 at y = 500 and a tertiary road (way 36) beside it, its edge 6 m from the
    /// track's centre (its centre at y = 490.5), on ground that rises across them by the given metres from the track to the road
    /// (falls where it is negative); no hollow.
    hillside: Option<f64>,
    /// A station (node 186, x = 500) on a single track (way 27) along y = 500 from x = 100 to 900, and a loop (way 37) beside it
    /// at the given spacing (centre to centre), joined to it at both ends: from x = 250 to 750 when the flag is set, else a short
    /// one from x = 420 to 580 (too short to be moved far).
    station: Option<(f64, bool)>,
    /// Ground that rises by the given metres for each metre to the east, no hollow; and with `station` a tertiary
    /// road (way 47) at x = 300 across the station's track and its loop when the flag is set.
    tilt: Option<(f64, bool)>,
}

/// [`project_with`], and with `beside` also a road (way 30) 4 m from the double track, inside its bed (way 20), the length of the map.
#[expect(
    clippy::too_many_lines,
    reason = "the node and way tables of the fixture"
)]
fn project_full(proj: &Path, ways: Ways) -> Project {
    let Ways {
        rail: with_rail,
        short,
        beside,
        road,
        crossing,
        bridges,
        grade,
        lake,
        tunnel,
        edge,
        deep,
        kinked,
        trackbed_crossed,
        hillside,
        station,
        tilt,
    } = ways;
    std::fs::create_dir_all(proj.join("dem")).unwrap();
    std::fs::create_dir_all(proj.join("osm")).unwrap();
    let dem = if let Some(rise) = hillside {
        dem_tilted(rise / 9.5)
    } else if let Some((slope, _)) = tilt {
        dem_sloped(0.0, slope)
    } else if deep && grade {
        // a ravine that a bridge starts in
        dem_with(100.0, 60.0)
    } else if deep {
        dem_with(120.0, 1600.0)
    } else if grade {
        dem_with(120.0, 4000.0)
    } else {
        dem()
    };
    std::fs::write(proj.join("dem/hollow.tif"), dem).unwrap();
    let nodes: Vec<(i64, f64, f64)> = vec![
        (50, lat_of(500.0), lon_of(100.0)),
        (51, lat_of(500.0), lon_of(400.0)),
        (60, lat_of(200.0), lon_of(100.0)),
        (61, lat_of(200.0), lon_of(900.0)),
        (70, lat_of(700.0), lon_of(100.0)),
        (71, lat_of(700.0), lon_of(900.0)),
        (80, lat_of(850.0), lon_of(100.0)),
        (90, lat_of(300.0), lon_of(100.0)),
        (91, lat_of(300.0), lon_of(200.3)),
        (81, lat_of(850.0), lon_of(900.0)),
        (30, lat_of(204.0), lon_of(100.0)),
        (31, lat_of(204.0), lon_of(900.0)),
        (40, lat_of(100.0), lon_of(300.0)),
        (41, lat_of(400.0), lon_of(300.0)),
        (42, lat_of(100.0), lon_of(800.0)),
        (43, lat_of(400.0), lon_of(800.0)),
        (100, lat_of(150.0), lon_of(100.0)),
        (101, lat_of(150.0), lon_of(300.0)),
        (102, lat_of(150.0), lon_of(400.0)),
        (103, lat_of(150.0), lon_of(900.0)),
        (104, lat_of(50.0), lon_of(350.0)),
        (105, lat_of(250.0), lon_of(350.0)),
        (110, lat_of(930.0), lon_of(100.0)),
        (111, lat_of(930.0), lon_of(450.0)),
        (112, lat_of(930.0), lon_of(550.0)),
        (113, lat_of(930.0), lon_of(900.0)),
        (120, lat_of(300.0), lon_of(500.0)),
        (121, lat_of(300.0), lon_of(620.0)),
        (
            123,
            lat_of(if kinked {
                300.0 + 280.0 * 8.0_f64.to_radians().tan()
            } else {
                300.0
            }),
            lon_of(900.0),
        ),
        (130, lat_of(140.0), lon_of(440.0)),
        (131, lat_of(140.0), lon_of(560.0)),
        (132, lat_of(260.0), lon_of(560.0)),
        (133, lat_of(260.0), lon_of(440.0)),
        (140, lat_of(600.0), lon_of(100.0)),
        (141, lat_of(600.0), lon_of(400.0)),
        (150, lat_of(400.0), lon_of(700.0)),
        (151, lat_of(400.0), lon_of(edge.map_or(900.0, |e| e.0))),
        (152, lat_of(400.0), lon_of(1100.0)),
        (160, lat_of(600.0), lon_of(300.0)),
        (161, lat_of(800.0), lon_of(300.0)),
        (170, lat_of(500.0), lon_of(200.0)),
        (171, lat_of(500.0), lon_of(800.0)),
        (172, lat_of(490.5), lon_of(100.0)),
        (173, lat_of(490.5), lon_of(900.0)),
    ];
    let mut nodes = nodes;
    let mut node_tags: Vec<(i64, Vec<(&str, &str)>)> = Vec::new();
    if hillside.is_some() {
        // a signal in the middle of the line beside the road
        nodes.push((174, lat_of(500.0), lon_of(500.0)));
        node_tags.push((174, vec![("railway", "signal")]));
    }
    if let Some((spacing, long)) = station {
        let (from, to, lead) = if long {
            (250.0, 750.0, 100.0)
        } else {
            (420.0, 580.0, 20.0)
        };
        nodes.extend([
            (180, lat_of(500.0), lon_of(100.0)),
            (181, lat_of(500.0), lon_of(from)),
            (186, lat_of(500.0), lon_of(500.0)),
            (182, lat_of(500.0), lon_of(to)),
            (183, lat_of(500.0), lon_of(900.0)),
            (184, lat_of(500.0 + spacing), lon_of(from + lead)),
            (185, lat_of(500.0 + spacing), lon_of(to - lead)),
        ]);
        node_tags.push((186, vec![("railway", "station"), ("name", "Test")]));
        nodes.extend([
            (187, lat_of(440.0), lon_of(300.0)),
            (188, lat_of(570.0), lon_of(300.0)),
        ]);
    }
    let mut ways = Vec::new();
    if road {
        ways.push((10, vec![50, 51], vec![("highway", "service")]));
    }
    if with_rail {
        ways.push((20, vec![60, 61], vec![("railway", "rail"), ("tracks", "2")]));
        ways.push((21, vec![70, 71], vec![("railway", "abandoned")]));
        ways.push((22, vec![80, 81], vec![("railway", "narrow_gauge")]));
    }
    if beside {
        ways.push((30, vec![30, 31], vec![("highway", "tertiary")]));
    }
    if crossing {
        ways.push((40, vec![40, 41], vec![("highway", "tertiary")]));
        ways.push((41, vec![42, 43], vec![("highway", "residential")]));
    }
    if trackbed_crossed {
        ways.push((42, vec![160, 161], vec![("highway", "tertiary")]));
    }
    if hillside.is_some() {
        ways.push((26, vec![170, 174, 171], vec![("railway", "rail")]));
        ways.push((36, vec![172, 173], vec![("highway", "tertiary")]));
    }
    if station.is_some() {
        ways.push((27, vec![180, 181, 186, 182, 183], vec![("railway", "rail")]));
        ways.push((37, vec![181, 184, 185, 182], vec![("railway", "rail")]));
        if tilt.is_some_and(|t| t.1) {
            ways.push((47, vec![187, 188], vec![("highway", "tertiary")]));
        }
    }
    if lake {
        ways.push((
            90,
            vec![130, 131, 132, 133, 130],
            vec![("natural", "water")],
        ));
    }
    if tunnel {
        ways.push((
            24,
            vec![140, 141],
            vec![("railway", "rail"), ("tunnel", "yes"), ("layer", "-1")],
        ));
    }
    if let Some((_, bridge)) = edge {
        ways.push((25, vec![150, 151], vec![("railway", "rail")]));
        let mut tags = vec![("railway", "rail")];
        if bridge {
            tags.extend([("bridge", "yes"), ("layer", "1")]);
        }
        ways.push((35, vec![151, 152], tags));
    }
    if short {
        ways.push((23, vec![90, 91], vec![("railway", "rail")]));
    }
    if bridges {
        ways.push((28, vec![100, 101], vec![("railway", "rail")]));
        ways.push((
            38,
            vec![101, 102],
            vec![("railway", "rail"), ("bridge", "yes"), ("layer", "1")],
        ));
        ways.push((48, vec![102, 103], vec![("railway", "rail")]));
        ways.push((49, vec![104, 105], vec![("highway", "tertiary")]));
        ways.push((29, vec![110, 111], vec![("railway", "abandoned")]));
        ways.push((
            39,
            vec![111, 112],
            vec![("railway", "abandoned"), ("bridge", "yes")],
        ));
        ways.push((59, vec![112, 113], vec![("railway", "abandoned")]));
    }
    if grade {
        // a line whose bridge (way 68) stands on the slope into the hollow
        ways.push((
            68,
            vec![120, 121],
            vec![("railway", "rail"), ("bridge", "yes"), ("layer", "1")],
        ));
        ways.push((78, vec![121, 123], vec![("railway", "rail")]));
    }
    std::fs::write(
        proj.join("osm/rail.osm.pbf"),
        pbf_tagged(&nodes, &node_tags, &ways),
    )
    .unwrap();
    let mut p = Project::new("Test", CENTRE.0, CENTRE.1, MAP_M);
    p.scale.horizontal = 1.0;
    p.scale.height = 1.0;
    p.grid.terrain_size = 512;
    p.grid.land_size = 64;
    p.sources.dem = vec!["dem/hollow.tif".into()];
    p.sources.osm = vec!["osm/rail.osm.pbf".into()];
    p.save(proj).unwrap();
    naves_export::osm_import::import(proj, &p, false).unwrap();
    p
}

fn quiet(_: &str) {}

fn setup() -> (tempfile::TempDir, FakeEnv, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let env = FakeEnv::new(&dir.path().join("fake")).unwrap();
    let proj = dir.path().join("proj");
    std::fs::create_dir_all(&proj).unwrap();
    (dir, env, proj)
}

fn stages(rail: bool) -> Stages {
    Stages {
        rail,
        ..Stages::default()
    }
}

/// Every file under `root`, relative path and bytes, sorted by path.
fn tree(root: &Path) -> Vec<(String, Vec<u8>)> {
    let mut found = Vec::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        for entry in std::fs::read_dir(&dir).unwrap() {
            let entry = entry.unwrap();
            let path = entry.path();
            if path.is_dir() {
                stack.push(path);
            } else {
                let relative = path
                    .strip_prefix(root)
                    .unwrap()
                    .to_string_lossy()
                    .into_owned();
                found.push((relative, std::fs::read(&path).unwrap()));
            }
        }
    }
    found.sort_by(|a, b| a.0.cmp(&b.0));
    found
}

fn copy_dir(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for entry in std::fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        std::fs::copy(entry.path(), to.join(entry.file_name())).unwrap();
    }
}

#[test]
fn the_default_follows_the_constant() {
    assert_eq!(Stages::DEFAULT.rail, RAIL_ENABLED);
    // the switch ships off until the rails were checked in the game (spec 5.9)
    assert_eq!(format!("{RAIL_ENABLED}"), "false");
}

#[test]
fn with_rail_off_the_build_is_unchanged() {
    let (_dir, env, proj) = setup();
    let p = project(&proj, true);
    let with_rail = generate_with(&proj, &p, &env.tools(), stages(false), &quiet).unwrap();
    // no rail-derived feature, not even the path of the abandoned line, reaches the build
    assert!(
        with_rail
            .features
            .iter()
            .all(|f| matches!(f.kind, FeatureKind::Road { .. }))
    );
    let (_dir2, env2, proj2) = setup();
    let p2 = project(&proj2, false);
    let without = generate_with(&proj2, &p2, &env2.tools(), stages(false), &quiet).unwrap();
    assert_eq!(with_rail.heightmap.h, without.heightmap.h);
    assert_eq!(with_rail.surfaces, without.surfaces);
    assert_eq!(with_rail.features, without.features);
    assert_eq!(with_rail.violations, without.violations);
    assert_eq!(with_rail.warnings, without.warnings);
    // and every file the build writes is the same, byte for byte
    build_with(&proj, &env.tools(), stages(false), &quiet).unwrap();
    // each project makes its own signing key on its first build, and the signature and the public key follow it: the
    // second project signs with the key of the first
    copy_dir(&proj.join("secrets"), &proj2.join("secrets"));
    build_with(&proj2, &env2.tools(), stages(false), &quiet).unwrap();
    // the whole of `build/`: after a build `Layout::install` has moved the packed mod and the missions out of `staging`.
    // `logs/` holds the tools' own logs; `report.json` lists the input inventory under "osm", which names a Railway kind
    // for the project that has the railway, so that key is left out of the comparison
    let built = |dir: &Path| {
        tree(&dir.join("build"))
            .into_iter()
            .filter(|(name, _)| !name.starts_with("logs/"))
            .map(|(name, bytes)| {
                if name == "report.json" {
                    let mut report: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
                    report.as_object_mut().unwrap().remove("osm");
                    (name, serde_json::to_vec(&report).unwrap())
                } else {
                    (name, bytes)
                }
            })
            .collect::<Vec<_>>()
    };
    let (a, b) = (built(&proj), built(&proj2));
    assert!(a.iter().any(|(n, _)| n == "report.json"));
    assert!(a.iter().any(|(n, _)| n.starts_with("missions/")));
    assert!(a.iter().any(|(n, _)| n.starts_with("@naves_")));
    let names = |t: &[(String, Vec<u8>)]| t.iter().map(|(n, _)| n.clone()).collect::<Vec<_>>();
    assert_eq!(names(&a), names(&b));
    for ((name, left), (_, right)) in a.iter().zip(&b) {
        assert!(left == right, "{name} differs");
    }
}

#[test]
fn with_rail_on_the_rail_features_reach_the_build() {
    let (_dir, env, proj) = setup();
    let p = project(&proj, true);
    let on = generate_with(&proj, &p, &env.tools(), stages(true), &quiet).unwrap();
    let rails = on
        .features
        .iter()
        .filter(|f| matches!(f.kind, FeatureKind::Rail { .. }))
        .count();
    assert_eq!(rails, 3);
    let trackbeds = on
        .features
        .iter()
        .filter(|f| matches!(f.kind, FeatureKind::Path { trackbed: true, .. }))
        .count();
    assert_eq!(trackbeds, 1);
    // the road is still there
    assert!(
        on.features
            .iter()
            .any(|f| matches!(f.kind, FeatureKind::Road { .. }))
    );
}

#[test]
fn with_rail_on_the_track_pieces_are_objects_with_stable_ids() {
    let (_dir, env, proj) = setup();
    let p = project(&proj, true);
    let on = generate_with(&proj, &p, &env.tools(), stages(true), &quiet).unwrap();
    let rail_objects: Vec<_> = on
        .objects
        .iter()
        .filter(|o| o.id.as_ref().is_some_and(|id| id.preset == "rail"))
        .collect();
    assert_ne!(rail_objects.len(), 0);
    // `rail/<stretch>/<slot>`: the stretch of way 20 (standard gauge) and of way 22 (narrow gauge), nothing for the
    // abandoned line of way 21 (a trackbed only)
    let ids: Vec<String> = rail_objects
        .iter()
        .map(|o| o.id.as_ref().unwrap().to_string())
        .collect();
    assert!(ids.iter().any(|id| id.starts_with("rail/20:")), "{ids:?}");
    assert!(ids.iter().any(|id| id.starts_with("rail/22:")), "{ids:?}");
    assert!(!ids.iter().any(|id| id.starts_with("rail/21:")), "{ids:?}");
    let first_standard = rail_objects
        .iter()
        .find(|o| o.id.as_ref().unwrap().to_string().starts_with("rail/20:"))
        .unwrap();
    assert!(
        first_standard.model.contains("rail_tracke_"),
        "{}",
        first_standard.model
    );
    let first_narrow = rail_objects
        .iter()
        .find(|o| o.id.as_ref().unwrap().to_string().starts_with("rail/22:"))
        .unwrap();
    assert!(
        first_narrow.model.contains("rail_tracksmall_"),
        "{}",
        first_narrow.model
    );
    // the same build twice gives the same objects
    let again = generate_with(&proj, &p, &env.tools(), stages(true), &quiet).unwrap();
    let ids_again: Vec<String> = again
        .objects
        .iter()
        .filter(|o| o.id.as_ref().is_some_and(|id| id.preset == "rail"))
        .map(|o| o.id.as_ref().unwrap().to_string())
        .collect();
    assert_eq!(ids, ids_again);
    // a straight line is never left out (its end may miss by what the straights' sums cannot reach: a reported miss)
    assert!(
        on.violations
            .iter()
            .all(|v| v.rule.id() != "rail_gap" || !v.message.contains("left out"))
    );
    // and with the stage off none of this exists
    let off = generate_with(&proj, &p, &env.tools(), stages(false), &quiet).unwrap();
    assert!(
        off.objects
            .iter()
            .all(|o| o.id.as_ref().is_none_or(|id| id.preset != "rail"))
    );
}

#[test]
fn with_rail_on_the_track_stands_on_the_rail_profile() {
    let (_dir, env, proj) = setup();
    let p = project(&proj, true);
    let on = generate_with(&proj, &p, &env.tools(), stages(true), &quiet).unwrap();
    // the pieces of way 20 across the hollow, in the order of their slots, with the height they stand at
    let mut track: Vec<(u32, f64, f64, f64)> = on
        .objects
        .iter()
        .zip(&on.heights)
        .filter_map(|(o, h)| {
            let id = o.id.as_ref()?;
            id.feature
                .starts_with("20:")
                .then_some((id.slot, o.x, o.y, f64::from(*h)))
        })
        .collect();
    track.sort_by_key(|t| t.0);
    assert!(track.len() > 10, "{} pieces", track.len());
    let grades: Vec<f64> = track
        .windows(2)
        .map(|w| (w[1].3 - w[0].3) / (w[1].1 - w[0].1).hypot(w[1].2 - w[0].2))
        .collect();
    let steepest = grades.iter().fold(0.0_f64, |m, g| m.max(g.abs()));
    assert!(steepest <= 0.04 + 1e-3, "steepest grade {steepest}");
    // the grade changes gently from piece to piece (the hollow's edges are a 3 % break in the ground)
    let change = grades
        .windows(2)
        .fold(0.0_f64, |m, w| m.max((w[1] - w[0]).abs()));
    assert!(change <= 0.005 + 2e-3, "biggest change of grade {change}");
    // so the track does not follow the ground into the hollow (the terrain is shaped to the track, the base is not)
    let off = track
        .iter()
        .map(|t| (t.3 - f64::from(on.base.sample(t.1, t.2).height)).abs())
        .fold(0.0_f64, f64::max);
    assert!(off > 0.3, "the track follows the ground: {off} m");
    // the same build twice stands at the same heights
    let again = generate_with(&proj, &p, &env.tools(), stages(true), &quiet).unwrap();
    assert_eq!(on.heights, again.heights);
}

#[test]
fn with_rail_on_the_grid_solve_the_track_keeps_the_rail_grade() {
    let (_dir, env, proj) = setup();
    let mut p = project(&proj, true);
    p.roads.height_solve = naves_core::project::HeightSolve::Grid;
    let on = generate_with(&proj, &p, &env.tools(), stages(true), &quiet).unwrap();
    let mut track: Vec<(u32, f64, f64, f64)> = on
        .objects
        .iter()
        .zip(&on.heights)
        .filter_map(|(o, h)| {
            let id = o.id.as_ref()?;
            id.feature
                .starts_with("20:")
                .then_some((id.slot, o.x, o.y, f64::from(*h)))
        })
        .collect();
    track.sort_by_key(|t| t.0);
    assert!(track.len() > 10, "{} pieces", track.len());
    let steepest = track
        .windows(2)
        .map(|w| ((w[1].3 - w[0].3) / (w[1].1 - w[0].1).hypot(w[1].2 - w[0].2)).abs())
        .fold(0.0_f64, f64::max);
    assert!(steepest <= 0.04 + 5e-3, "steepest grade {steepest}");
    // the road of the project is still there and the build says nothing about rail limits it could not keep
    assert!(
        on.violations.iter().all(|v| v.rule.id() != "rail_grade"),
        "{:?}",
        on.violations
    );
}

#[test]
fn a_rail_that_does_not_close_keeps_its_track_and_is_reported() {
    let (_dir, env, proj) = setup();
    let p = project_with(&proj, false, true);
    let on = generate_with(&proj, &p, &env.tools(), stages(true), &quiet).unwrap();
    let gaps: Vec<_> = on
        .violations
        .iter()
        .filter(|v| v.rule.id() == "rail_gap")
        .collect();
    assert_eq!(gaps.len(), 1, "{gaps:?}");
    assert!(gaps[0].message.contains("23:"), "{}", gaps[0].message);
    assert!(on.objects.iter().any(|o| {
        o.id.as_ref()
            .is_some_and(|id| id.to_string().starts_with("rail/23:"))
    }));
}

/// The piece of the track with the most fill or cut under it, among those of a stretch that starts with `prefix`: the
/// place, the height of the track and the ground there.
fn deepest(on: &naves_export::generate::Generated, prefix: &str) -> (f64, f64, f64, f64) {
    let mut best = (0.0_f64, 0.0_f64, 0.0_f64, 0.0_f64);
    for (o, h) in on.objects.iter().zip(&on.heights) {
        if !o
            .id
            .as_ref()
            .is_some_and(|id| id.feature.starts_with(prefix))
        {
            continue;
        }
        let ground = f64::from(on.base.sample(o.x, o.y).height);
        // the track stands below the height of its bed by the sink of its set (R38)
        let sink = if prefix.starts_with("22:") {
            naves_core::rail::RAIL_SINK_SMALL_M
        } else {
            naves_core::rail::RAIL_SINK_M
        };
        let level = f64::from(*h) + sink;
        if (level - ground).abs() > (best.2 - best.3).abs() {
            best = (o.x, o.y, level, ground);
        }
    }
    best
}

fn at(on: &naves_export::generate::Generated, x: f64, y: f64) -> f64 {
    f64::from(on.heightmap.sample(x, y).height)
}

#[test]
fn with_rail_on_the_bed_is_level_across_and_double_track_is_wider() {
    let (_dir, env, proj) = setup();
    let p = project(&proj, true);
    let on = generate_with(&proj, &p, &env.tools(), stages(true), &quiet).unwrap();
    // the double track (way 20) is held level to 5.25 m and its ring; the single narrow gauge line (way 22) is not
    let (x, y, track, ground) = deepest(&on, "20:");
    assert!((track - ground).abs() > 0.5, "{track} over {ground}");
    for dy in [0.0, 3.0, -3.0, 6.0, -6.0] {
        let h = at(&on, x, y + dy);
        assert!(
            (h - track).abs() < 0.1,
            "double track, {dy} m across: {h} not {track}"
        );
    }
    assert!(
        (at(&on, x, y + 11.0) - ground).abs() < 0.1,
        "the slope has ended"
    );
    let (x, y, track, ground) = deepest(&on, "22:");
    assert!((track - ground).abs() > 0.5, "{track} over {ground}");
    for dy in [0.0, 3.0, -3.0] {
        assert!((at(&on, x, y + dy) - track).abs() < 0.1);
    }
    assert!(
        at(&on, x, y + 6.0) < track - 0.3,
        "single track: the bed is narrower, the slope starts at 6 m"
    );
}

#[test]
fn with_rail_on_a_trackbed_gets_the_profile_and_the_bed() {
    let (_dir, env, proj) = setup();
    let p = project(&proj, true);
    let off = generate_with(&proj, &p, &env.tools(), stages(false), &quiet).unwrap();
    let on = generate_with(&proj, &p, &env.tools(), stages(true), &quiet).unwrap();
    // the abandoned line (way 21) has no pieces, but it is shaped: along it the ground differs from the build without
    // the stage, and the bed is level across
    let y = 300.0;
    let shaped = (400..=600)
        .step_by(10)
        .map(|x| (at(&on, f64::from(x), y) - at(&off, f64::from(x), y)).abs())
        .fold(0.0_f64, f64::max);
    assert!(shaped > 0.3, "the trackbed is not shaped: {shaped}");
    let x = (400..=600)
        .step_by(10)
        .max_by(|a, b| {
            let d = |x: &i32| (at(&on, f64::from(*x), y) - at(&off, f64::from(*x), y)).abs();
            d(a).total_cmp(&d(b))
        })
        .map(f64::from)
        .unwrap();
    for dy in [-4.0, -2.0, 2.0, 4.0] {
        assert!((at(&on, x, y + dy) - at(&on, x, y)).abs() < 0.1, "{dy}");
    }
    assert!(on.objects.iter().all(|o| {
        o.id.as_ref()
            .is_none_or(|id| !id.feature.starts_with("21:"))
    }));
}

#[test]
fn the_grid_solve_gives_the_double_track_its_wider_bed() {
    let (_dir, env, proj) = setup();
    let mut p = project(&proj, true);
    p.roads.height_solve = naves_core::project::HeightSolve::Grid;
    let on = generate_with(&proj, &p, &env.tools(), stages(true), &quiet).unwrap();
    let (x, y, track, ground) = deepest(&on, "20:");
    assert!((track - ground).abs() > 0.5, "{track} over {ground}");
    for dy in [0.0, 4.0, -4.0] {
        assert!((at(&on, x, y + dy) - track).abs() < 0.2, "{dy}");
    }
    // beyond the bed the bank leaves it and meets the ground again
    assert!(at(&on, x, y + 11.0) - f64::from(on.base.sample(x, y + 11.0).height) < 0.01);
}

#[test]
fn a_rail_beside_a_road_is_moved_away_to_the_clearance_and_what_is_left_short_is_reported() {
    // R39: the road (way 30, 4 m from the double track of way 20) never moves; the track is moved away from it, between the ends it
    // cannot move (the ends of the line are held), so the middle gets the room (road edge + 6 m) and the ends stay short and are told
    let (_dir, env, proj) = setup();
    let p = project_full(&proj, rails_and(|w| w.beside = true));
    let on = generate_with(&proj, &p, &env.tools(), stages(true), &quiet).unwrap();
    let roads: Vec<_> = on
        .objects
        .iter()
        .filter(|o| {
            o.id.as_ref()
                .is_some_and(|id| id.feature.starts_with("30:"))
        })
        .collect();
    assert!(roads.len() > 4);
    // the road's line through its first and last piece
    let (a, b) = (roads[0], roads[roads.len() - 1]);
    let (dx, dy) = (b.x - a.x, b.y - a.y);
    let length = dx.hypot(dy);
    let across = |x: f64, y: f64| ((x - a.x) * dy - (y - a.y) * dx).abs() / length;
    let middle: Vec<f64> = stretch_objects(&on, "20:")
        .iter()
        .filter(|q| q.2 > 400.0 && q.2 < 600.0)
        .map(|q| across(q.2, q.3))
        .collect();
    assert_ne!(middle.len(), 0);
    // the line was 4 m from the road's line and is moved to the clearance (the road's half width and 6 m), by the cap at most: it
    // stands that far from it less the fit's metre aside; the ends, held, stay short and are told
    let wanted = (4.0 + naves_core::railclear::MAX_PUSH_M).min(
        naves_core::catalog::Family::Asf3.width_m() / 2.0
            + naves_core::railclear::RAIL_ROAD_CLEARANCE_M,
    );
    for d in &middle {
        assert!(*d >= wanted - 1.0, "{d} m from the road, {middle:?}");
    }
    // and the part that could not be moved is told with its shortfall
    assert!(
        on.violations
            .iter()
            .any(|v| v.rule.id() == "road_rail_conflict" && v.message.contains("clearance")),
        "{:?}",
        on.violations
    );
}

#[test]
fn a_track_beside_a_road_is_not_on_it() {
    // R65: the road (way 30) runs 4 m from the line of way 20 the length of the map; where the line's held ends keep the track
    // that close, its centre runs outside the road's surface (half width 3.5 m): the rails touch the edge but stand beside the
    // road, and every piece is made
    let (_dir, env, proj) = setup();
    let p = project_full(&proj, rails_and(|w| w.beside = true));
    let on = generate_with(&proj, &p, &env.tools(), stages(true), &quiet).unwrap();
    assert!(
        on.violations
            .iter()
            .all(|v| v.rule.id() != "rail_piece_on_road"),
        "{:?}",
        on.violations
    );
    let ends: Vec<_> = stretch_objects(&on, "20:")
        .into_iter()
        .filter(|q| q.2 < 160.0 || q.2 > 840.0)
        .collect();
    assert!(
        !ends.is_empty(),
        "the beside fixture has pieces off the road"
    );
}

#[test]
fn the_move_away_from_a_road_leaves_less_short_than_there_was() {
    // R51: what is short after the fit (on the lines as placed) is measured against the room fixed on the line of OpenStreetMap, and
    // the move must lessen it in all: the road 4 m from the double track along the whole map, in both solves
    for grid in [false, true] {
        let (_dir, env, proj) = setup();
        let mut p = project_full(&proj, rails_and(|w| w.beside = true));
        if grid {
            p.roads.height_solve = naves_core::project::HeightSolve::Grid;
        }
        let on = generate_with(&proj, &p, &env.tools(), stages(true), &quiet).unwrap();
        let rail = on.rail.as_ref().unwrap();
        let total = |runs: &[naves_export::generate::ClearanceRun]| -> f64 {
            runs.iter().map(|r| r.shortfall_m * r.length_m).sum()
        };
        let (before, after) = (total(&rail.clearance_before), total(&rail.clearance_after));
        assert!(before > 0.0, "{:?}", rail.clearance_before);
        assert!(
            after < before,
            "grid {grid}: {after} short after the move, {before} before: {:?} -> {:?}",
            rail.clearance_before,
            rail.clearance_after
        );
    }
}

#[test]
fn the_ground_between_a_rail_and_a_road_beside_it_is_one_slope_within_the_limits() {
    // R52, maintainer finding 2: a single track 6 m from the edge of a road 2 m higher (the rail cuts into the hillside) and one 2 m
    // lower (the rail stands on a fill): after the build the ground between the bed's edge and the road's edge lies between the two
    // and is nowhere steeper than the rail's cut (1:1.5) or fill (1:2) slope, in both solves
    for rise in [2.0, -2.0] {
        for grid in [false, true] {
            check_ground_between(rise, grid);
        }
    }
}

#[test]
fn a_platform_between_its_track_and_a_loop_too_close_to_it_is_told_and_not_placed() {
    // R54: the loop shares the nodes of its switches with the platform's track, yet it is another track: 4.5 m from the track, on
    // a loop too short to be moved far, the platform between them stands on it; the platform on the other side is made
    let on = station_build(4.5, false);
    let told = platform_findings(&on);
    assert_eq!(told.len(), 1, "{told:?}");
    assert_eq!(platform_starts(&on), 2, "one platform of two ends");
}

#[test]
fn the_track_after_a_platform_on_the_same_line_does_not_count_against_it() {
    // the loop far enough (12 m): both platforms of the station are made, the main track goes on through both switches
    let on = station_build(12.0, true);
    assert!(
        platform_findings(&on).is_empty(),
        "{:?}",
        platform_findings(&on)
    );
    assert_eq!(platform_starts(&on), 4);
}

#[test]
fn a_loop_too_close_to_a_platform_is_moved_away_from_it() {
    // R54: the platform between the track and a loop 7.5 m from it lacks 0.2 m; the loop is moved away from the platform before
    // the track is fitted (as from a road), and both platforms are made. (At 7 m the move sharpens the kink of the loop's broken
    // join at its turnout by 1.01 degrees, so it is dropped: a move must not make a broken join worse.)
    let on = station_build(7.5, true);
    assert!(
        platform_findings(&on).is_empty(),
        "{:?}",
        platform_findings(&on)
    );
    assert_eq!(platform_starts(&on), 4);
}

#[test]
fn the_joints_of_a_graded_curve_meet_at_the_rail_top() {
    check_curve_joints(false);
}

#[test]
fn the_joints_of_a_graded_curve_meet_at_the_rail_top_in_the_grid_solve_with_a_crossing() {
    check_curve_joints(true);
}

/// R37: the loop of a station on ground that rises 2 % to the east leaves the track and comes back to it with curves, turned and
/// upright; at every joint of two pieces the rail tops of both, from the end poses of the catalog, meet within a centimetre. In the
/// grid solve a road crosses the track and the loop on the curves.
fn check_curve_joints(grid: bool) {
    let (_dir, env, proj) = setup();
    let mut project = project_full(
        &proj,
        rails_and(|w| {
            w.rail = false;
            w.road = false;
            w.crossing = true;
            w.station = Some((12.0, true));
            w.tilt = Some((0.02, grid));
        }),
    );
    if grid {
        project.roads.height_solve = naves_core::project::HeightSolve::Grid;
    }
    let on = generate_with(&proj, &project, &env.tools(), stages(true), &quiet).unwrap();
    let (ends, curves, turned) = rail_ends(&on, "");
    let mut joints = 0;
    for ((a, pa), (b, pb)) in rail_joints(&ends) {
        joints += 1;
        assert!(
            (pa.2 - pb.2).abs() < 0.01,
            "grid {grid}: the joint of {a} and {b} at ({:.1}, {:.1}): rail tops {:.3} and {:.3}",
            pa.0,
            pa.1,
            pa.2,
            pb.2
        );
    }
    let pitched = on
        .objects
        .iter()
        .zip(&on.pitches)
        .filter(|(o, p)| o.id.as_ref().is_some_and(|id| id.preset == "rail") && p.abs() > 0.004)
        .count();
    assert!(pitched >= 20, "{pitched} pitched pieces");
    assert!(turned >= 4, "{turned} turned pieces");
    if grid {
        // the road crosses the track and the loop 6 m apart: each crossing gets its block, the humps of the two do not add up
        let steps: Vec<&String> = on
            .violations
            .iter()
            .filter(|v| v.rule.id() == "rail_level_crossing_step")
            .map(|v| &v.message)
            .collect();
        assert!(steps.is_empty(), "{steps:?}");
        let blocks = on
            .objects
            .iter()
            .filter(|o| {
                o.model == naves_core::rail::CROSSING_BLOCK_10
                    || o.model == naves_core::rail::CROSSING_BLOCK_25
            })
            .count();
        assert_eq!(blocks, 2);
    }
    assert!(curves >= 4, "{curves} curves");
    assert!(joints >= 30, "{joints} joints");
}

/// An end of a rail piece ([`rail_ends`]): the piece and the place and height of the rail top there.
type RailEnd = (String, (f64, f64, f64));

/// The ends of the rail pieces of the stretches whose ids start with `prefix` (all with ""), from the end poses of the catalog:
/// the piece (`<stretch>/<slot>`) and the place and height of the rail top there (a bridge's deck, where the rails lie on it);
/// and how many of the pieces are curves and how many lie turned.
fn rail_ends(on: &naves_export::generate::Generated, prefix: &str) -> (Vec<RailEnd>, usize, usize) {
    let catalog = naves_core::catalog::testing::synthetic_catalog();
    let mut ends: Vec<RailEnd> = Vec::new();
    let (mut curves, mut turned) = (0, 0);
    for ((o, h), pitch) in on.objects.iter().zip(&on.heights).zip(&on.pitches) {
        let Some(id) = o.id.as_ref() else { continue };
        if id.preset != "rail"
            || id.slot >= naves_core::rail::POINT_SLOT_BASE
            || !id.feature.starts_with(prefix)
        {
            continue;
        }
        let model = o.model.to_lowercase().replace('/', "\\");
        let Some(piece) = catalog
            .rail(naves_core::catalog::Family::Rail)
            .iter()
            .find(|p| p.model.to_lowercase() == model)
        else {
            continue;
        };
        if piece.part == naves_core::catalog::RailPart::Arc {
            curves += 1;
        }
        let top = naves_core::rail::bridge_deck_y(piece).unwrap_or(naves_core::rail::RAIL_TOP_Y);
        let (sin, cos) = o.yaw.sin_cos();
        for port in &piece.ports {
            ends.push((
                format!("{}/{}", id.feature, id.slot),
                (
                    o.x + port.x * cos + port.y * sin,
                    o.y - port.x * sin + port.y * cos,
                    f64::from(*h) + top + port.y * pitch.sin(),
                ),
            ));
        }
        if (piece.ports.first().map_or(0.0, |p| p.heading) - o.yaw).cos() < 0.0 {
            turned += 1;
        }
    }
    (ends, curves, turned)
}

/// The joints of `ends` ([`rail_ends`]): the pairs of ends of two pieces within 5 cm of each other.
fn rail_joints(ends: &[RailEnd]) -> Vec<(&RailEnd, &RailEnd)> {
    let mut out = Vec::new();
    for (i, a) in ends.iter().enumerate() {
        for b in ends.iter().skip(i + 1) {
            if a.0 != b.0 && (a.1.0 - b.1.0).hypot(a.1.1 - b.1.1) <= 0.05 {
                out.push((a, b));
            }
        }
    }
    out
}

fn station_build(spacing: f64, long: bool) -> naves_export::generate::Generated {
    let (_dir, env, proj) = setup();
    let project = project_full(
        &proj,
        rails_and(|w| {
            // a road away from the station: a project without roads makes no railway points
            w.rail = false;
            w.road = false;
            w.crossing = true;
            w.station = Some((spacing, long));
        }),
    );
    generate_with(&proj, &project, &env.tools(), stages(true), &quiet).unwrap()
}

fn platform_findings(on: &naves_export::generate::Generated) -> Vec<String> {
    on.violations
        .iter()
        .filter(|v| v.message.starts_with("platform at"))
        .map(|v| v.message.clone())
        .collect()
}

fn platform_starts(on: &naves_export::generate::Generated) -> usize {
    on.objects
        .iter()
        .filter(|o| o.model == naves_core::rail::PLATFORM_START_MODEL)
        .count()
}

#[test]
fn a_signal_on_a_line_moved_away_from_a_road_is_made() {
    // the line beside the road on the hillside is moved away from it (no longer through its nodes): its signal is found on the line
    // of OpenStreetMap and made on the moved line
    let (_dir, env, proj) = setup();
    let project = project_full(
        &proj,
        rails_and(|w| {
            w.rail = false;
            w.road = false;
            w.hillside = Some(2.0);
        }),
    );
    let on = generate_with(&proj, &project, &env.tools(), stages(true), &quiet).unwrap();
    let signals = on
        .objects
        .iter()
        .filter(|o| o.model == naves_core::rail::SIGNAL_MODEL)
        .count();
    assert_eq!(signals, 1);
}

fn check_ground_between(rise: f64, grid: bool) {
    let (_dir, env, proj) = setup();
    let mut project = project_full(
        &proj,
        rails_and(|w| {
            w.rail = false;
            w.road = false;
            w.hillside = Some(rise);
        }),
    );
    if grid {
        project.roads.height_solve = naves_core::project::HeightSolve::Grid;
    }
    let on = generate_with(&proj, &project, &env.tools(), stages(true), &quiet).unwrap();
    let road: Vec<(f64, f64)> = on
        .objects
        .iter()
        .filter(|o| {
            o.id.as_ref()
                .is_some_and(|id| id.feature.starts_with("36:"))
        })
        .map(|o| (o.x, o.y))
        .collect();
    assert!(road.len() > 4, "{:?}", on.objects.len());
    let mut checked = 0;
    for piece in stretch_objects(&on, "26:") {
        // the middle of the line: the ends are held where they are and may stay short (and are told)
        if (piece.2 - 500.0).abs() > 120.0 {
            continue;
        }
        let profile = piece.4 + naves_core::rail::RAIL_SINK_M;
        // the road's centre line through its two pieces nearest to the piece, and the way across to it
        let mut by_distance = road.clone();
        by_distance.sort_by(|a, b| {
            (a.0 - piece.2)
                .hypot(a.1 - piece.3)
                .total_cmp(&(b.0 - piece.2).hypot(b.1 - piece.3))
        });
        let [first, second, ..] = by_distance[..] else {
            unreachable!("more than four road pieces")
        };
        let t = ((piece.2 - first.0) * (second.0 - first.0)
            + (piece.3 - first.1) * (second.1 - first.1))
            / ((second.0 - first.0).powi(2) + (second.1 - first.1).powi(2));
        let foot = (
            first.0 + t * (second.0 - first.0),
            first.1 + t * (second.1 - first.1),
        );
        let dy = foot.1 - piece.3;
        let across = dy.signum();
        let road_edge =
            (foot.0 - piece.2).hypot(dy) - naves_core::catalog::Family::Asf3.width_m() / 2.0;
        let surface = f64::from(on.heightmap.sample(foot.0, foot.1).height);
        let (low, high) = (profile.min(surface), profile.max(surface));
        let limit = if surface > profile {
            naves_core::rail::RAIL_CUT_SLOPE
        } else {
            naves_core::rail::RAIL_FILL_SLOPE
        };
        let bed_edge = naves_core::rail::RAIL_BED_SINGLE_M / 2.0;
        assert!(
            road_edge > bed_edge + 1.0,
            "rise {rise} grid {grid}: the road's edge {road_edge} m from the track"
        );
        let height = |d: f64| f64::from(on.heightmap.sample(piece.2, piece.3 + across * d).height);
        let mut d = bed_edge;
        while d < road_edge {
            let (h, next) = (height(d), height((d + 0.5).min(road_edge)));
            assert!(
                h >= low - 0.1 && h <= high + 0.1,
                "rise {rise} grid {grid} at {piece:?}: {h} at {d} m outside {low}..{high}"
            );
            assert!(
                (next - h).abs() / 0.5 <= limit + 0.05,
                "rise {rise} grid {grid} at {piece:?}: {:.3} at {d} m, steeper than {limit} (road edge {road_edge} m)",
                (next - h).abs() / 0.5
            );
            d += 0.5;
        }
        checked += 1;
    }
    assert!(checked >= 3, "rise {rise} grid {grid}: {checked}");
}

#[test]
fn side_by_side_rail_and_road_conflict_is_reported() {
    let (_dir, env, proj) = setup();
    let p = project_full(
        &proj,
        Ways {
            rail: true,
            short: false,
            beside: true,
            road: true,
            crossing: false,
            bridges: false,
            grade: false,
            lake: false,
            tunnel: false,
            edge: None,
            deep: false,
            kinked: false,
            trackbed_crossed: false,
            hillside: None,
            station: None,
            tilt: None,
        },
    );
    let on = generate_with(&proj, &p, &env.tools(), stages(true), &quiet).unwrap();
    let conflicts: Vec<_> = on
        .violations
        .iter()
        .filter(|v| v.rule.id() == "road_rail_conflict")
        .collect();
    assert!(!conflicts.is_empty(), "{:?}", on.violations);
    // both stretches are named
    assert!(
        conflicts.iter().all(
            |v| (v.message.contains("30:") || v.message.contains("way/30"))
                && v.message.contains("20:")
        ),
        "{conflicts:?}"
    );
    // in addition to the road's own finding, at the same place
    for c in conflicts
        .iter()
        .filter(|c| !c.message.contains("clearance"))
    {
        assert!(
            on.violations.iter().any(|v| v.at == c.at
                && matches!(
                    v.rule.id(),
                    "road_not_drivable" | "road_misses_terrain" | "road_conflict"
                )),
            "{c:?}"
        );
    }
    // without the rail stage there is nothing to conflict with
    let off = generate_with(&proj, &p, &env.tools(), stages(false), &quiet).unwrap();
    assert!(
        off.violations
            .iter()
            .all(|v| v.rule.id() != "road_rail_conflict")
    );
}

#[test]
fn a_project_with_rails_and_no_road_shapes_the_terrain_to_them() {
    let (_dir, env, proj) = setup();
    let p = project_full(
        &proj,
        Ways {
            rail: true,
            short: false,
            beside: false,
            road: false,
            crossing: false,
            bridges: false,
            grade: false,
            lake: false,
            tunnel: false,
            edge: None,
            deep: false,
            kinked: false,
            trackbed_crossed: false,
            hillside: None,
            station: None,
            tilt: None,
        },
    );
    let off = generate_with(&proj, &p, &env.tools(), stages(false), &quiet).unwrap();
    let on = generate_with(&proj, &p, &env.tools(), stages(true), &quiet).unwrap();
    let (x, y, track, ground) = deepest(&on, "20:");
    assert!((track - ground).abs() > 0.5, "{track} over {ground}");
    assert!((at(&on, x, y) - track).abs() < 0.1);
    assert!((at(&off, x, y) - ground).abs() < 0.1);
}

/// The objects of the crossings of way 20: `(model, slot, x, y, height)`, in the order of their slots.
fn crossing_objects(on: &naves_export::generate::Generated) -> Vec<(String, u32, f64, f64, f64)> {
    let mut found: Vec<_> = on
        .objects
        .iter()
        .zip(&on.heights)
        .filter_map(|(o, h)| {
            let id = o.id.as_ref()?;
            (id.preset == "rail" && id.feature.starts_with("20:") && id.slot >= 1_000_000)
                .then(|| (o.model.clone(), id.slot, o.x, o.y, f64::from(*h)))
        })
        .collect();
    found.sort_by_key(|f| f.1);
    found
}

#[test]
fn a_level_crossing_gets_a_block_and_barriers_by_the_class_of_the_road() {
    let (_dir, env, proj) = setup();
    let p = project_full(
        &proj,
        Ways {
            rail: true,
            short: false,
            beside: false,
            road: false,
            crossing: true,
            bridges: false,
            grade: false,
            lake: false,
            tunnel: false,
            edge: None,
            deep: false,
            kinked: false,
            trackbed_crossed: false,
            hillside: None,
            station: None,
            tilt: None,
        },
    );
    let on = generate_with(&proj, &p, &env.tools(), stages(true), &quiet).unwrap();
    let found = crossing_objects(&on);
    // the tertiary road at x = 300: a block of the narrow kind (7 m) and two barriers; the street at x = 800: a block
    // for the wider road (10 m) and no barriers
    let models: Vec<&str> = found.iter().map(|f| f.0.as_str()).collect();
    assert_eq!(
        models,
        [
            naves_core::rail::CROSSING_BLOCK_10,
            naves_core::rail::CROSSING_BARRIER,
            naves_core::rail::CROSSING_BARRIER,
            naves_core::rail::CROSSING_BLOCK_25
        ],
        "{found:?}"
    );
    // the slots are their own namespace, the crossings counted along the stretch
    assert_eq!(
        found.iter().map(|f| f.1).collect::<Vec<_>>(),
        [1_000_000, 1_000_001, 1_000_002, 1_000_008]
    );
    // the block lies on the track at the crossing, the barriers on each side of it along the road
    let block = &found[0];
    // (the map's axes are turned against the parallels by the convergence of the grid, 1.5 degrees here)
    assert!(
        (block.2 - 300.0).abs() < 12.0 && (block.3 - 800.0).abs() < 12.0,
        "{block:?}"
    );
    let (a, b) = (&found[1], &found[2]);
    assert!((a.2 - block.2).abs() < 8.0 && (b.2 - block.2).abs() < 8.0);
    assert!(
        (a.3 - block.3) * (b.3 - block.3) < 0.0,
        "one barrier on each side: {a:?} {b:?}"
    );
    // the block stands like the track (R44): the road's surface is held at its top, 0.558 m above the rail's profile, and the
    // barriers stand at the block's height
    let surface = block.4 + naves_core::rail::CROSSING_BLOCK_TOP_Y;
    assert!(
        found[1..3].iter().all(|f| (f.4 - block.4).abs() < 1e-3),
        "{found:?}"
    );
    let road = on
        .objects
        .iter()
        .zip(&on.heights)
        .filter(|(o, _)| {
            o.id.as_ref()
                .is_some_and(|id| id.feature.starts_with("40:"))
                && (o.x - block.2).abs() < 13.0
                && (o.y - block.3).abs() < 13.0
        })
        .map(|(_, h)| f64::from(*h))
        .collect::<Vec<_>>();
    assert_ne!(road.len(), 0);
    assert!(
        road.iter().all(|h| (h - surface).abs() < 0.2),
        "road {road:?} against the rail {surface}"
    );
    // the same build twice gives the same objects
    let again = generate_with(&proj, &p, &env.tools(), stages(true), &quiet).unwrap();
    assert_eq!(found, crossing_objects(&again));
    // and with the stage off none of this exists
    let off = generate_with(&proj, &p, &env.tools(), stages(false), &quiet).unwrap();
    assert_eq!(crossing_objects(&off).len(), 0);
    assert!(
        off.objects
            .iter()
            .all(|o| !o.model.to_lowercase().contains("\\rail\\"))
    );
}

/// The ways of the crossing project: the double track of way 20 and the roads across it.
fn crossing_ways() -> Ways {
    rails_and(|w| {
        w.road = false;
        w.crossing = true;
    })
}

#[test]
fn a_crossing_block_is_drivable_the_road_is_tied_to_its_top_and_the_rails_are_below_it() {
    let (_dir, env, proj) = setup();
    let p = project_full(&proj, crossing_ways());
    let on = generate_with(&proj, &p, &env.tools(), stages(true), &quiet).unwrap();
    check_crossing(&on);
    // the same with the grid solve
    let mut p = p;
    p.roads.height_solve = naves_core::project::HeightSolve::Grid;
    let on = generate_with(&proj, &p, &env.tools(), stages(true), &quiet).unwrap();
    check_crossing(&on);
}

fn check_crossing(on: &naves_export::generate::Generated) {
    let found = crossing_objects(on);
    let block = found
        .iter()
        .find(|f| f.0 == naves_core::rail::CROSSING_BLOCK_10)
        .unwrap();
    let top = block.4 + naves_core::rail::CROSSING_BLOCK_TOP_Y;
    // the ground at the crossing (the road's surface) is the block's top to 2 cm; the rail heads (0.945 m above the origin) are
    // below it
    let ground = f64::from(on.heightmap.sample(block.2, block.3).height);
    assert!(
        (top - ground).abs() < 0.02,
        "block top {top} against the road {ground}"
    );
    assert!(block.4 + 0.945 < top);
    // the barriers stand with the block
    let barrier = found
        .iter()
        .find(|f| f.0 == naves_core::rail::CROSSING_BARRIER)
        .unwrap();
    assert!((barrier.4 - block.4).abs() < 1e-3);
}

#[test]
fn a_level_crossing_bends_no_track_piece_and_the_road_rises_to_the_block() {
    check_crossing_track(false);
}

#[test]
fn a_level_crossing_bends_no_track_piece_and_the_road_rises_to_the_block_in_the_grid_solve() {
    check_crossing_track(true);
}

/// R50: a rigid piece cannot dip under a crossing block. Every piece of the double track within 60 m of the block of the tertiary
/// road keeps the rail grade, the road's surface meets the block's top, and the bed, raised under the block, is back at the rail's
/// profile a few metres beyond the raised part and its ramp.
fn check_crossing_track(grid: bool) {
    let (_dir, env, proj) = setup();
    let mut p = project_full(&proj, crossing_ways());
    if grid {
        p.roads.height_solve = naves_core::project::HeightSolve::Grid;
    }
    let on = generate_with(&proj, &p, &env.tools(), stages(true), &quiet).unwrap();
    let block = on
        .objects
        .iter()
        .zip(&on.heights)
        .find(|(o, _)| o.model == naves_core::rail::CROSSING_BLOCK_10)
        .map(|(o, h)| (o.x, o.y, o.yaw, f64::from(*h)))
        .unwrap();
    let pieces = stretch_objects(&on, "20:");
    let near: Vec<_> = pieces
        .iter()
        .filter(|q| (q.2 - block.0).hypot(q.3 - block.1) < 60.0)
        .collect();
    assert!(near.len() >= 3, "{pieces:?}");
    // the nearest joint between two pieces lies this far from the crossing
    let joint = pieces
        .windows(2)
        .filter_map(|w| match w {
            [a, b] => {
                Some((f64::midpoint(a.2, b.2) - block.0).hypot(f64::midpoint(a.3, b.3) - block.1))
            }
            _ => None,
        })
        .fold(f64::INFINITY, f64::min);
    for q in &near {
        assert!(
            q.5.tan().abs() <= naves_core::rail::RAIL_MAX_GRADE + 0.005,
            "a piece {:.0} m from the crossing (the nearest joint {joint:.2} m from it) pitched {:.3}: {near:?}",
            (q.2 - block.0).hypot(q.3 - block.1),
            q.5.tan()
        );
    }
    // the road and the rail meet at the block in both solves, and no piece is steeper than the rail grade
    assert!(
        findings(&on, "rail_level_crossing_step").is_empty()
            && findings(&on, "rail_grade").is_empty(),
        "{:?}",
        on.violations
    );
    // the road's surface (the ground at the crossing) is the block's top
    let top = block.3 + naves_core::rail::CROSSING_BLOCK_TOP_Y;
    let ground = f64::from(on.heightmap.sample(block.0, block.1).height);
    assert!(
        (top - ground).abs() < 0.02,
        "block top {top} against the road {ground}"
    );
    // along the rail, beyond the raised part (half the road's width and a metre), its ramp and 4 m more, the ground is the rail's
    // profile: the height of the piece there plus its sink, along its pitch
    let sink = naves_core::rail::RAIL_SINK_M;
    for side in [1.0, -1.0] {
        let d = 14.0;
        let at = (
            block.0 + side * d * block.2.sin(),
            block.1 + side * d * block.2.cos(),
        );
        // the straight piece nearest to it: x, y, yaw, height, pitch (the pitch along its own yaw)
        let piece = pitched_pieces(&on, "20:")
            .into_iter()
            .min_by(|a, b| {
                (a.0 - at.0)
                    .hypot(a.1 - at.1)
                    .total_cmp(&(b.0 - at.0).hypot(b.1 - at.1))
            })
            .unwrap();
        let along = (at.0 - piece.0) * piece.2.sin() + (at.1 - piece.1) * piece.2.cos();
        let profile = piece.3 + sink + along * piece.4.tan();
        let ground = f64::from(on.heightmap.sample(at.0, at.1).height);
        assert!(
            (ground - profile).abs() < 0.03,
            "{d} m from the crossing on side {side}: ground {ground} against the profile {profile} (piece {piece:?}, block {block:?})"
        );
    }
}

#[test]
fn track_pieces_sink_into_the_bed_by_the_sink_of_their_set() {
    let (_dir, env, proj) = setup();
    let p = project_full(&proj, rails_and(|w| w.road = false));
    let on = generate_with(&proj, &p, &env.tools(), stages(true), &quiet).unwrap();
    // the double track (way 20) stands RAIL_SINK_M below the bed, the narrow gauge line (way 22) RAIL_SINK_SMALL_M
    let mut checked = (0, 0);
    for (way, sink, counter) in [
        ("20:", naves_core::rail::RAIL_SINK_M, 0),
        ("22:", naves_core::rail::RAIL_SINK_SMALL_M, 1),
    ] {
        let pieces: Vec<_> = stretch_objects(&on, way);
        assert!(!pieces.is_empty(), "{way}");
        for piece in &pieces {
            let ground = f64::from(on.heightmap.sample(piece.2, piece.3).height);
            // the small set stands on level ground within 3 cm, the double track's pieces follow a grade within a piece
            let tolerance = if counter == 1 { 0.03 } else { 0.3 };
            assert!(
                (piece.4 + sink - ground).abs() < tolerance,
                "{way} {piece:?}: height + sink {} against the bed {ground}",
                piece.4 + sink
            );
            if counter == 0 {
                checked.0 += 1;
            } else {
                checked.1 += 1;
            }
        }
    }
    assert!(checked.0 > 3 && checked.1 > 3, "{checked:?}");
}

#[test]
fn the_ground_beside_the_track_stands_at_the_models_ground_line_to_the_edge_of_the_ballast() {
    let _ = check_ballast_ground(rails_and(|w| w.road = false), false);
}

#[test]
fn the_ground_beside_the_track_stands_at_the_ground_line_in_deep_cuts_and_fills() {
    // R55: the same on the hollow whose lines need cuts and fills of more than 10 m, and on the slope with a bridge, both solves
    for grid in [false, true] {
        let (cut, fill) = check_ballast_ground(
            rails_and(|w| {
                w.road = false;
                w.deep = true;
            }),
            grid,
        );
        assert!(cut < -10.0 && fill > 10.0, "{cut} .. {fill}");
        let (cut, fill) = check_ballast_ground(
            rails_and(|w| {
                w.road = false;
                w.grade = true;
            }),
            grid,
        );
        assert!(cut < -2.0 && fill > 2.0, "{cut} .. {fill}");
    }
}

/// The flank of the model reaches its ground line (the bed's height) about 1.8 m from the centre: the terrain there must be at that
/// height or above, or the ground would cut into the ballast (R49). Checked on the double track (way 20) of `ways`; the deepest cut
/// and the highest fill under it (the bed's height less the ground's before the build), in metres.
fn check_ballast_ground(ways: Ways, grid: bool) -> (f64, f64) {
    let (_dir, env, proj) = setup();
    let mut p = project_full(&proj, ways);
    if grid {
        p.roads.height_solve = naves_core::project::HeightSolve::Grid;
    }
    let on = generate_with(&proj, &p, &env.tools(), stages(true), &quiet).unwrap();
    let mut checked = 0;
    let (mut lowest, mut highest) = (f64::INFINITY, f64::NEG_INFINITY);
    for piece in stretch_objects(&on, "20:") {
        let level = piece.4 + naves_core::rail::RAIL_SINK_M;
        // the model's front is along its yaw (the pitch tilts it, the yaw stays the line's)
        let yaw = pitched_pieces(&on, "20:")
            .iter()
            .find(|q| (q.0 - piece.2).abs() < 1e-6 && (q.1 - piece.3).abs() < 1e-6)
            .map(|q| q.2);
        let Some(yaw) = yaw else { continue };
        for side in [1.8, -1.8] {
            let (x, y) = (piece.2 + side * yaw.cos(), piece.3 - side * yaw.sin());
            let ground = f64::from(on.heightmap.sample(x, y).height);
            assert!(
                ground >= level - 0.03,
                "grid {grid}: {piece:?}: {ground} at {side} m, bed {level}"
            );
        }
        // how deep the line lies in the ground it was given (a cut below it, a fill above)
        let natural = f64::from(on.base.sample(piece.2, piece.3).height);
        lowest = lowest.min(level - natural);
        highest = highest.max(level - natural);
        checked += 1;
    }
    assert!(checked > 3, "{checked}");
    (lowest, highest)
}

#[test]
fn a_road_across_an_abandoned_line_gets_no_crossing_block_and_no_barriers() {
    // R41: the trackbed is a gravel path, there is no track to block
    let (_dir, env, proj) = setup();
    let p = project_full(
        &proj,
        rails_and(|w| {
            w.road = false;
            w.trackbed_crossed = true;
        }),
    );
    let on = generate_with(&proj, &p, &env.tools(), stages(true), &quiet).unwrap();
    let near = |o: &naves_core::objects::PlacedObject| {
        (o.x - 300.0).abs() < 60.0 && (o.y - 300.0).abs() < 60.0
    };
    let built: Vec<_> = on
        .objects
        .iter()
        .filter(|o| near(o) && o.model.to_lowercase().contains("crossing"))
        .collect();
    assert!(built.is_empty(), "{built:?}");
}

#[test]
fn with_the_grid_solve_the_crossing_objects_are_made_too() {
    let (_dir, env, proj) = setup();
    let mut p = project_full(
        &proj,
        Ways {
            rail: true,
            short: false,
            beside: false,
            road: false,
            crossing: true,
            bridges: false,
            grade: false,
            lake: false,
            tunnel: false,
            edge: None,
            deep: false,
            kinked: false,
            trackbed_crossed: false,
            hillside: None,
            station: None,
            tilt: None,
        },
    );
    p.roads.height_solve = naves_core::project::HeightSolve::Grid;
    let on = generate_with(&proj, &p, &env.tools(), stages(true), &quiet).unwrap();
    assert_eq!(crossing_objects(&on).len(), 4);
}

fn bridge_project(proj: &Path) -> Project {
    project_full(
        proj,
        Ways {
            rail: false,
            short: false,
            beside: false,
            road: false,
            crossing: false,
            bridges: true,
            grade: false,
            lake: false,
            tunnel: false,
            edge: None,
            deep: false,
            kinked: false,
            trackbed_crossed: false,
            hillside: None,
            station: None,
            tilt: None,
        },
    )
}

#[test]
fn a_rail_bridge_at_the_foot_of_a_slope_has_a_continuous_deck_and_pitched_ends() {
    let (_dir, env, proj) = setup();
    let p = project_full(
        &proj,
        Ways {
            rail: false,
            short: false,
            beside: false,
            road: false,
            crossing: false,
            bridges: false,
            grade: true,
            lake: false,
            tunnel: false,
            edge: None,
            deep: false,
            kinked: false,
            trackbed_crossed: false,
            hillside: None,
            station: None,
            tilt: None,
        },
    );
    let on = generate_with(&proj, &p, &env.tools(), stages(true), &quiet).unwrap();
    let bridge = stretch_objects(&on, "68:");
    assert!(bridge.len() >= 3, "{bridge:?}");
    let catalog = naves_core::catalog::testing::synthetic_catalog();
    let stem = |b: &(String, u32, f64, f64, f64, f64)| {
        b.0.rsplit('\\')
            .next()
            .unwrap_or_default()
            .trim_end_matches(".p3d")
            .to_string()
    };
    let piece = |b: &(String, u32, f64, f64, f64, f64)| {
        catalog
            .rail(naves_core::catalog::Family::Rail)
            .iter()
            .find(|p| {
                p.model.to_lowercase().replace('\\', "/") == b.0.to_lowercase().replace('\\', "/")
            })
            .unwrap()
            .clone()
    };
    let deck = |b: &(String, u32, f64, f64, f64, f64)| {
        b.4 + naves_core::rail::bridge_deck_y(&piece(b)).unwrap()
    };
    let first = &bridge[0];
    let last = bridge.last().unwrap();
    assert_eq!(stem(first), "rail_bridge_15_end");
    assert_eq!(stem(last), "rail_bridge_15_end");
    // the last end stands turned round (its origin is at the far end), so the same grade pitches it the other way
    assert!((last.5 + first.5).abs() < 1e-6, "{bridge:?}");
    assert!(
        bridge[1..bridge.len() - 1]
            .iter()
            .all(|b| (b.5 - first.5).abs() < 1e-6),
        "{bridge:?}"
    );
    // the deck surface is continuous at each joint: a piece's end is the next piece's start, along the pitch
    let slope = first.5.tan();
    for pair in bridge.windows(2) {
        let (a, b) = (&pair[0], &pair[1]);
        let end_of_a = deck(a) + slope * piece(a).length_m;
        let start_of_b = if std::ptr::eq(b, last) {
            deck(b) - slope * piece(b).length_m
        } else {
            deck(b)
        };
        assert!(
            (end_of_a - start_of_b).abs() < 0.05,
            "{a:?} -> {b:?}: {end_of_a} vs {start_of_b}"
        );
    }
}

/// The rail top of a bridge and of the track before and after it meet: a step of a few decimetres at each end was the sink of the
/// track, which a bridge does not have. Checked as the height at the bridge's end of both the bridge piece and the track piece
/// next to it, the track piece's extended along its own pitch to the place.
fn check_bridge_ends_meet(grid: bool) {
    // R55: at both ends of the bridge, at the joint of its end model with the track next to it (from the end poses of the catalog),
    // the rail top of the track and the one on the deck meet within a centimetre, in both solves
    let (_dir, env, proj) = setup();
    let mut p = bridge_project(&proj);
    if grid {
        p.roads.height_solve = naves_core::project::HeightSolve::Grid;
    }
    let on = generate_with(&proj, &p, &env.tools(), stages(true), &quiet).unwrap();
    let bridge = stretch_objects(&on, "38:");
    assert!(bridge.len() >= 3, "{bridge:?}");
    let ends: Vec<_> = ["28:", "38:", "48:"]
        .iter()
        .flat_map(|prefix| rail_ends(&on, prefix).0)
        .collect();
    let at_bridge: Vec<_> = rail_joints(&ends)
        .into_iter()
        .filter(|(a, b)| a.0.starts_with("38:") != b.0.starts_with("38:"))
        .collect();
    assert_eq!(
        at_bridge.len(),
        2,
        "the two ends of the bridge: {at_bridge:?}"
    );
    for ((a, pa), (b, pb)) in at_bridge {
        assert!(
            (pa.2 - pb.2).abs() < 0.01,
            "grid {grid}: the joint of {a} and {b} at ({:.1}, {:.1}): rail tops {:.3} and {:.3}",
            pa.0,
            pa.1,
            pa.2,
            pb.2
        );
    }
}

#[test]
fn the_track_next_to_a_bridge_stands_on_its_bed() {
    // R55, the bridge-end piece without ballast of the game report: the first piece of track beyond each end of the bridge has its
    // bed under it, the ground at its middle and 1.8 m to each side at the bed's height, in both solves
    for grid in [false, true] {
        let (_dir, env, proj) = setup();
        let mut p = bridge_project(&proj);
        if grid {
            p.roads.height_solve = naves_core::project::HeightSolve::Grid;
        }
        let on = generate_with(&proj, &p, &env.tools(), stages(true), &quiet).unwrap();
        // the pieces that meet the bridge's end models
        let ends: Vec<_> = ["28:", "38:", "48:"]
            .iter()
            .flat_map(|prefix| rail_ends(&on, prefix).0)
            .collect();
        let next: Vec<String> = rail_joints(&ends)
            .into_iter()
            .filter(|(a, b)| a.0.starts_with("38:") != b.0.starts_with("38:"))
            .map(|(a, b)| {
                if a.0.starts_with("38:") {
                    b.0.clone()
                } else {
                    a.0.clone()
                }
            })
            .collect();
        assert_eq!(next.len(), 2, "{next:?}");
        for (o, h) in on.objects.iter().zip(&on.heights) {
            let Some(id) = o.id.as_ref() else { continue };
            if !next.contains(&format!("{}/{}", id.feature, id.slot)) {
                continue;
            }
            let level = f64::from(*h) + naves_core::rail::RAIL_SINK_M;
            for side in [0.0, 1.8, -1.8] {
                let (x, y) = (o.x + side * o.yaw.cos(), o.y - side * o.yaw.sin());
                let ground = f64::from(on.heightmap.sample(x, y).height);
                assert!(
                    (ground - level).abs() < 0.1,
                    "grid {grid}: {} at ({:.1}, {:.1}): the ground {ground} at {side} m, the bed {level}",
                    o.model,
                    o.x,
                    o.y
                );
            }
        }
    }
}

#[test]
fn the_rail_top_is_continuous_between_a_bridge_and_the_track_next_to_it() {
    check_bridge_ends_meet(false);
}

#[test]
fn the_rail_top_is_continuous_between_a_bridge_and_the_track_next_to_it_in_the_grid_solve() {
    check_bridge_ends_meet(true);
}

#[test]
fn a_rail_bridge_on_a_slope_keeps_the_rail_grade_in_the_grid_solve() {
    // the deck of a rail bridge that starts in a ravine stays level in the grid solve, so the pitch of its pieces stays within the
    // rail grade. This does NOT guard R33b (grid rows for rail bridge decks): it is green with and without them, the synthetic
    // bridge does not reproduce the steep pieces of the real example; it only guards the grade of a bridge in the grid solve
    let (_dir, env, proj) = setup();
    let mut p = project_full(
        &proj,
        Ways {
            rail: false,
            short: false,
            beside: false,
            road: false,
            crossing: false,
            bridges: false,
            grade: true,
            lake: false,
            tunnel: false,
            edge: None,
            deep: true,
            kinked: false,
            trackbed_crossed: false,
            hillside: None,
            station: None,
            tilt: None,
        },
    );
    p.roads.height_solve = naves_core::project::HeightSolve::Grid;
    let on = generate_with(&proj, &p, &env.tools(), stages(true), &quiet).unwrap();
    let bridge = stretch_objects(&on, "68:");
    assert!(bridge.len() >= 3, "{bridge:?}");
    for piece in &bridge {
        let grade = piece.5.tan().abs();
        assert!(
            grade <= naves_core::rail::RAIL_MAX_GRADE + 5e-3,
            "a rail bridge piece at {grade}: {bridge:?}"
        );
    }
    assert!(
        on.violations.iter().all(|v| v.rule.id() != "rail_grade"),
        "{:?}",
        on.violations
    );
}

#[test]
fn the_track_after_a_bridge_it_cannot_continue_restarts_where_the_bridge_ends() {
    // the bridge models overshoot their line by some metres and the line after the bridge leaves 8 degrees off the bridge's heading:
    // the track cannot continue the bridge's end pose and starts again. It starts at the foot of the bridge's end on its line, not at
    // the line's first point under the deck, so the join is reported with the small gap across the line, and no piece is held at
    // the ground under the deck (which made a 293 % piece in the grid solve)
    let (_dir, env, proj) = setup();
    let mut p = project_full(
        &proj,
        Ways {
            rail: false,
            short: false,
            beside: false,
            road: false,
            crossing: false,
            bridges: false,
            grade: true,
            lake: false,
            tunnel: false,
            edge: None,
            deep: true,
            kinked: true,
            trackbed_crossed: false,
            hillside: None,
            station: None,
            tilt: None,
        },
    );
    p.roads.height_solve = naves_core::project::HeightSolve::Grid;
    let on = generate_with(&proj, &p, &env.tools(), stages(true), &quiet).unwrap();
    let broken: Vec<_> = findings(&on, "rail_gap")
        .into_iter()
        .filter(|v| v.message.contains("cannot continue the track before it"))
        .collect();
    assert_eq!(broken.len(), 1, "{:?}", on.violations);
    let gap: f64 = broken[0]
        .message
        .split("starts ")
        .nth(1)
        .and_then(|m| m.split(" m from").next())
        .unwrap()
        .parse()
        .unwrap();
    // the bridge's models end about 7 m past their line, which the line after it leaves at 8 degrees: about 1 m across the line
    // (the line's first point, under the deck, was 7.2 m away)
    assert!(
        gap < 1.5,
        "the track starts again {gap} m from the bridge's end"
    );
    for piece in stretch_objects(&on, "78:") {
        let grade = piece.5.tan().abs();
        assert!(
            grade <= naves_core::rail::RAIL_MAX_GRADE + 5e-3,
            "a rail piece at {grade}: {piece:?}"
        );
    }
    assert!(
        findings(&on, "rail_grade").is_empty(),
        "{:?}",
        on.violations
    );
}

/// The objects of the stretch of way `way` with their heights: model, slot, x, y, height, pitch.
fn stretch_objects(
    on: &naves_export::generate::Generated,
    way: &str,
) -> Vec<(String, u32, f64, f64, f64, f64)> {
    let mut found: Vec<_> = on
        .objects
        .iter()
        .zip(on.heights.iter().zip(&on.pitches))
        .filter_map(|(o, (h, pitch))| {
            let id = o.id.as_ref()?;
            (id.preset == "rail" && id.feature.starts_with(way) && id.slot < 1_000_000)
                .then(|| (o.model.clone(), id.slot, o.x, o.y, f64::from(*h), *pitch))
        })
        .collect();
    found.sort_by_key(|f| f.1);
    found
}

/// The straight pieces of the stretches of way `way` of the standard set, in the order of their slots: x, y, yaw, height of the
/// origin, pitch and the length of the model along the track.
fn pitched_pieces(
    on: &naves_export::generate::Generated,
    way: &str,
) -> Vec<(f64, f64, f64, f64, f64, f64)> {
    let catalog = naves_core::catalog::testing::synthetic_catalog();
    let mut found: Vec<_> = on
        .objects
        .iter()
        .zip(on.heights.iter().zip(&on.pitches))
        .filter_map(|(o, (h, pitch))| {
            let id = o.id.as_ref()?;
            if id.preset != "rail" || !id.feature.starts_with(way) || id.slot >= 1_000_000 {
                return None;
            }
            let piece = catalog
                .rail(naves_core::catalog::Family::Rail)
                .iter()
                .find(|p| {
                    p.model.to_lowercase().replace('\\', "/")
                        == o.model.to_lowercase().replace('\\', "/")
                })?;
            (piece.part == naves_core::catalog::RailPart::Straight).then(|| {
                (
                    (id.feature.clone(), id.slot),
                    (o.x, o.y, o.yaw, f64::from(*h), *pitch, piece.length_m),
                )
            })
        })
        .collect();
    found.sort_by(|a, b| a.0.cmp(&b.0));
    found.into_iter().map(|(_, q)| q).collect()
}

#[test]
fn track_pieces_on_a_grade_are_pitched_and_their_joints_meet_to_a_centimetre() {
    check_pitched_joints(false);
}

#[test]
fn track_pieces_on_a_grade_are_pitched_and_their_joints_meet_in_the_grid_solve_too() {
    check_pitched_joints(true);
}

fn check_pitched_joints(grid: bool) {
    // a double track down the slope of a hollow: every piece leans with its own grade, and at each joint the rail top of the piece
    // before is the one of the piece after (the stairs of the draped track are gone)
    let (_dir, env, proj) = setup();
    let mut p = project_full(
        &proj,
        Ways {
            rail: true,
            short: false,
            beside: false,
            road: false,
            crossing: false,
            bridges: false,
            grade: true,
            lake: false,
            tunnel: false,
            edge: None,
            deep: false,
            kinked: false,
            trackbed_crossed: false,
            hillside: None,
            station: None,
            tilt: None,
        },
    );
    if grid {
        p.roads.height_solve = naves_core::project::HeightSolve::Grid;
    }
    let on = generate_with(&proj, &p, &env.tools(), stages(true), &quiet).unwrap();
    let pieces = pitched_pieces(&on, "20:");
    assert!(pieces.len() >= 6, "{pieces:?}");
    let leaning = pieces.iter().filter(|q| q.4.abs() > 0.004).count();
    assert!(
        leaning >= 4,
        "{leaning} of {} pieces lean: {pieces:?}",
        pieces.len()
    );
    // the height of a piece's rail top at the end that faces `towards`: the origin's height plus the rise along the model's axis
    let at_end = |q: &(f64, f64, f64, f64, f64, f64), towards: (f64, f64)| {
        let ahead = (q.2.sin(), q.2.cos());
        let side = (towards.0 - q.0) * ahead.0 + (towards.1 - q.1) * ahead.1;
        q.3 + side.signum() * q.5 / 2.0 * q.4.sin()
    };
    let mut joints = 0;
    for pair in pieces.windows(2) {
        let [a, b] = pair else { continue };
        if (a.0 - b.0).hypot(a.1 - b.1) > f64::midpoint(a.5, b.5) + 1.0 {
            continue;
        }
        joints += 1;
        let (end_a, start_b) = (at_end(a, (b.0, b.1)), at_end(b, (a.0, a.1)));
        assert!(
            (end_a - start_b).abs() < 0.01,
            "{a:?} -> {b:?}: {end_a} vs {start_b}"
        );
    }
    assert!(joints >= 4, "{joints} joints");
}

#[test]
fn with_rail_on_a_rail_bridge_is_a_chain_of_bridge_models_at_the_profile() {
    let (_dir, env, proj) = setup();
    let p = bridge_project(&proj);
    let on = generate_with(&proj, &p, &env.tools(), stages(true), &quiet).unwrap();
    let bridge = stretch_objects(&on, "38:");
    assert!(bridge.len() >= 3, "{bridge:?}");
    // an end at each side, bridges between, in the stable slots 0, 1, ...
    let name = |b: &(String, u32, f64, f64, f64, f64)| {
        b.0.rsplit('\\')
            .next()
            .unwrap_or_default()
            .trim_end_matches(".p3d")
            .to_string()
    };
    assert_eq!(name(&bridge[0]), "rail_bridge_15_end", "{bridge:?}");
    assert_eq!(name(bridge.last().unwrap()), "rail_bridge_15_end");
    assert!(
        bridge[1..bridge.len() - 1]
            .iter()
            .all(|b| matches!(name(b).as_str(), "rail_bridge_40" | "rail_bridge_15"))
    );
    assert_eq!(
        bridge.iter().map(|b| b.1).collect::<Vec<_>>(),
        (0..u32::try_from(bridge.len()).unwrap()).collect::<Vec<_>>()
    );
    // the track surface (the origin height plus the model's deck) follows one profile with the rail's grade limit: the
    // chain is pitched with it, and no step lies between neighbours
    let catalog = naves_core::catalog::testing::synthetic_catalog();
    let deck = |b: &(String, u32, f64, f64, f64, f64)| {
        let piece = catalog
            .rail(naves_core::catalog::Family::Rail)
            .iter()
            .find(|p| {
                p.model.to_lowercase().replace('\\', "/") == b.0.to_lowercase().replace('\\', "/")
            })
            .unwrap();
        b.4 + naves_core::rail::bridge_deck_y(piece).unwrap()
    };
    for pair in bridge.windows(2) {
        let run = (pair[1].2 - pair[0].2).hypot(pair[1].3 - pair[0].3);
        assert!(
            (deck(&pair[1]) - deck(&pair[0])).abs() <= 0.04 * run + 0.05,
            "{pair:?}"
        );
    }
    // the track before and after meets the bridge's decks (the same profile)
    let before = stretch_objects(&on, "28:");
    let last = before.last().unwrap();
    let step = (last.4 - deck(&bridge[0])).abs();
    assert!(step <= 0.04 * 40.0 + 0.1, "{step}");
    // the bridge's whole chain is the track's: 28, 38 and 48 are one line, so the next track starts at the bridge's end
    let after = stretch_objects(&on, "48:");
    assert_ne!(after.len(), 0);
    assert!(
        (after[0].2 - bridge.last().unwrap().2).hypot(after[0].3 - bridge.last().unwrap().3) < 40.0
    );
    // the same build twice gives the same objects
    let again = generate_with(&proj, &p, &env.tools(), stages(true), &quiet).unwrap();
    assert_eq!(bridge, stretch_objects(&again, "38:"));
    // the rail over the tertiary road (way 49) clears it by 4.5 m, the deck's thickness below the track: the road is the
    // terrain under it where the rail's line crosses it
    let crossing = bridge
        .iter()
        .min_by(|a, b| (a.2 - 350.0).abs().total_cmp(&(b.2 - 350.0).abs()))
        .unwrap();
    let road_x = on
        .objects
        .iter()
        .filter(|o| {
            o.id.as_ref()
                .is_some_and(|id| id.feature.starts_with("49:"))
                && (o.y - crossing.3).abs() < 15.0
        })
        .map(|o| o.x)
        .sum::<f64>()
        / 2.0;
    let road = at(&on, road_x, crossing.3);
    // the rail's profile at the road: the deck's height (the bridge is a straight deck)
    assert!(
        deck(crossing) - naves_core::rail::RAIL_BRIDGE_THICKNESS_M - road
            >= naves_core::profile::BRIDGE_CLEARANCE_M - 0.1,
        "deck {} over the road {road}",
        deck(crossing)
    );
    assert!(
        !on.violations
            .iter()
            .any(|v| v.rule == naves_core::validate::Rule::RailClearance),
        "{:?}",
        on.violations
    );
    // with the stage off there is none of it
    let off = generate_with(&proj, &p, &env.tools(), stages(false), &quiet).unwrap();
    assert!(
        off.objects
            .iter()
            .all(|o| !o.model.to_lowercase().contains("\\rail\\"))
    );
}

#[test]
fn a_trackbed_stops_at_a_bridge_gap() {
    let (_dir, env, proj) = setup();
    let p = bridge_project(&proj);
    let off = generate_with(&proj, &p, &env.tools(), stages(false), &quiet).unwrap();
    let on = generate_with(&proj, &p, &env.tools(), stages(true), &quiet).unwrap();
    // one finding for the gap, with the stretch's id, and no object for it
    let found: Vec<_> = on
        .violations
        .iter()
        .filter(|v| v.rule == naves_core::validate::Rule::RailBridgeNotBuilt)
        .collect();
    assert_eq!(found.len(), 1, "{found:?}");
    assert!(found[0].message.contains("39:"), "{}", found[0].message);
    assert!(
        (found[0].at.1 - 70.0).abs() < 20.0 && found[0].at.0 > 400.0 && found[0].at.0 < 560.0,
        "{:?}",
        found[0].at
    );
    assert!(on.objects.iter().all(|o| {
        o.id.as_ref()
            .is_none_or(|id| !id.feature.starts_with("39:") && !id.feature.starts_with("29:"))
    }));
    // the gravel path covers the two trackbeds and not the bridge
    let paths: Vec<_> = on
        .features
        .iter()
        .filter(|f| matches!(f.kind, FeatureKind::Path { trackbed: true, .. }))
        .map(|f| f.way_id)
        .collect();
    assert_eq!(paths, [29, 59], "{paths:?}");
    // the ground in the gap is not shaped for a bed, the ground at the ends of the trackbed is
    let y = 70.0;
    for x in [480.0, 500.0, 520.0] {
        assert!(
            (at(&on, x, y) - at(&off, x, y)).abs() < 0.02,
            "{x}: {} {}",
            at(&on, x, y),
            at(&off, x, y)
        );
    }
    let shaped = (400..=450)
        .step_by(5)
        .chain((550..=600).step_by(5))
        .map(|x| (at(&on, f64::from(x), y) - at(&off, f64::from(x), y)).abs())
        .fold(0.0_f64, f64::max);
    assert!(shaped > 0.02, "the trackbed ends are not shaped: {shaped}");
    // with the stage off the finding does not exist
    assert!(
        off.violations
            .iter()
            .all(|v| v.rule != naves_core::validate::Rule::RailBridgeNotBuilt)
    );
}

// --- the checks and the measures of the rail stage ---------------------------------------------------------------------

/// The ways of a project with the rails and one more feature switched on.
fn rails_and(more: impl FnOnce(&mut Ways)) -> Ways {
    let mut ways = Ways {
        rail: true,
        short: false,
        beside: false,
        road: true,
        crossing: false,
        bridges: false,
        grade: false,
        lake: false,
        tunnel: false,
        edge: None,
        deep: false,
        kinked: false,
        trackbed_crossed: false,
        hillside: None,
        station: None,
        tilt: None,
    };
    more(&mut ways);
    ways
}

fn findings<'a>(
    on: &'a naves_export::generate::Generated,
    rule: &str,
) -> Vec<&'a naves_core::validate::Violation> {
    on.violations
        .iter()
        .filter(|v| v.rule.id() == rule)
        .collect()
}

#[test]
fn a_rail_in_a_lake_is_reported_once_for_the_run() {
    let (_dir, env, proj) = setup();
    let p = project_full(&proj, rails_and(|w| w.lake = true));
    let on = generate_with(&proj, &p, &env.tools(), stages(true), &quiet).unwrap();
    let wet = findings(&on, "rail_in_water");
    assert_eq!(wet.len(), 1, "{wet:?}");
    assert!(wet[0].message.contains("20:"), "{}", wet[0].message);
    // the lake lies between x = 440 and 560 at the line of way 20 (y = 200 from the north edge, 800 on the map)
    assert!(
        wet[0].at.0 > 400.0 && wet[0].at.0 < 560.0 && (wet[0].at.1 - 800.0).abs() < 15.0,
        "{:?}",
        wet[0].at
    );
    // with no lake there is no finding
    let (_dir2, env2, proj2) = setup();
    let p2 = project_full(&proj2, rails_and(|_| {}));
    let dry = generate_with(&proj2, &p2, &env2.tools(), stages(true), &quiet).unwrap();
    assert_eq!(findings(&dry, "rail_in_water").len(), 0);
}

#[test]
fn a_tunnel_is_omitted_and_reported_with_its_stretch() {
    let (_dir, env, proj) = setup();
    let p = project_full(&proj, rails_and(|w| w.tunnel = true));
    let on = generate_with(&proj, &p, &env.tools(), stages(true), &quiet).unwrap();
    let omitted = findings(&on, "rail_tunnel_omitted");
    assert_eq!(omitted.len(), 1, "{omitted:?}");
    assert!(omitted[0].message.contains("24:"), "{}", omitted[0].message);
    assert!(
        (omitted[0].at.1 - 400.0).abs() < 15.0,
        "{:?}",
        omitted[0].at
    );
    // nothing is placed for it, and no other finding blames it
    assert!(!on.objects.iter().any(|o| {
        o.id.as_ref()
            .is_some_and(|id| id.to_string().starts_with("rail/24:"))
    }));
    assert!(
        findings(&on, "rail_gap")
            .iter()
            .all(|v| !v.message.contains("24:"))
    );
}

/// The objects of the stretches that start with `prefix` and whether the stretch's findings say it reaches over the edge.
fn edge_case(x: f64, bridge: bool) -> (Vec<(f64, f64)>, Vec<String>) {
    let (_dir, env, proj) = setup();
    let p = project_full(&proj, rails_and(|w| w.edge = Some((x, bridge))));
    let on = generate_with(&proj, &p, &env.tools(), stages(true), &quiet).unwrap();
    let at: Vec<(f64, f64)> = on
        .objects
        .iter()
        .filter(|o| o.id.as_ref().is_some_and(|id| id.preset == "rail"))
        .map(|o| (o.x, o.y))
        .collect();
    let edge: Vec<String> = findings(&on, "rail_gap")
        .iter()
        .filter(|v| v.message.contains("edge of the map"))
        .map(|v| v.message.clone())
        .collect();
    (at, edge)
}

#[test]
fn a_bridge_cut_cleanly_at_the_map_edge_loses_no_piece_and_is_no_gap() {
    // the chain from x = 938 ends on the edge (the map is 1000 m, not one terrain cell less)
    let (at, edge) = edge_case(938.0, true);
    assert_eq!(edge.len(), 0, "{edge:?}");
    assert!(
        at.iter()
            .all(|p| (0.0..=MAP_M).contains(&p.0) && (0.0..=MAP_M).contains(&p.1))
    );
    // the pieces of the bridge reach the last 15 m of the map
    assert!(at.iter().any(|p| p.0 > 985.0), "{at:?}");
}

#[test]
fn a_bridge_chain_that_overshoots_the_map_edge_is_cut_and_reported() {
    // from x = 954 the chain of models reaches beyond x = 1000: the pieces past the edge are not placed
    let (at, edge) = edge_case(954.0, true);
    assert_eq!(edge.len(), 1, "{edge:?}");
    assert!(edge[0].contains("35:"), "{}", edge[0]);
    for p in &at {
        assert!(
            (0.0..=MAP_M).contains(&p.0) && (0.0..=MAP_M).contains(&p.1),
            "{p:?}"
        );
    }
}

#[test]
fn the_report_has_rail_measures() {
    let (_dir, env, proj) = setup();
    project_full(&proj, rails_and(|w| w.crossing = true));
    build_with(&proj, &env.tools(), stages(true), &quiet).unwrap();
    let report: serde_json::Value =
        serde_json::from_slice(&std::fs::read(proj.join("build/report.json")).unwrap()).unwrap();
    let rail = &report["rail"];
    assert!(rail.is_object(), "{report}");
    let number = |key: &str| {
        rail[key]
            .as_f64()
            .unwrap_or_else(|| panic!("{key}: {rail}"))
    };
    // the standard line of way 20 (800 m), the narrow gauge line (800 m); the abandoned line (800 m) is trackbed
    assert!(
        number("track_km") > 1.5 && number("track_km") < 1.7,
        "{rail}"
    );
    assert!((number("trackbed_km") - 0.8).abs() < 0.05, "{rail}");
    assert!(number("pieces") > 20.0, "{rail}");
    let per_km = number("pieces_per_km");
    assert!((per_km - number("pieces") / number("track_km")).abs() < 1e-6);
    assert!(
        number("max_grade") >= 0.0 && number("max_grade") <= 0.045,
        "{rail}"
    );
    assert!(number("max_grade_change") >= 0.0, "{rail}");
    assert!(
        number("cut_m3") >= 0.0 && number("fill_m3") >= 0.0,
        "{rail}"
    );
    assert!(
        number("cut_m3") + number("fill_m3") > 0.0,
        "the beds move earth: {rail}"
    );
    // the tertiary road and the residential street cross the standard line level
    assert!(rail["crossings"]["level"].as_u64().unwrap() >= 1, "{rail}");
    assert!(rail["crossings"]["separated"].is_u64());
    assert!(rail["crossings"]["level_blocks"].is_u64());
    assert!(rail["bridges"].is_u64() && rail["signals"].is_u64() && rail["platforms"].is_u64());
    // one standard and one small set stretch, each named
    assert_eq!(rail["sets"]["standard"], 1, "{rail}");
    assert_eq!(rail["sets"]["small"], 1, "{rail}");
    let stretch_sets = rail["stretch_sets"].as_object().unwrap();
    assert!(
        stretch_sets
            .iter()
            .any(|(k, v)| k.starts_with("20:") && v == "standard")
    );
    assert!(
        stretch_sets
            .iter()
            .any(|(k, v)| k.starts_with("22:") && v == "small")
    );
    // the same numbers are on the generated result
    let (_dir2, env2, proj2) = setup();
    let p2 = project_full(&proj2, rails_and(|w| w.crossing = true));
    let on = generate_with(&proj2, &p2, &env2.tools(), stages(true), &quiet).unwrap();
    let measures = on.rail.expect("a rail report with the stage on");
    assert!((measures.track_km - number("track_km")).abs() < 1e-9);
    // with the stage off there is no rail section at all
    let (_dir3, env3, proj3) = setup();
    let p3 = project_full(&proj3, rails_and(|_| {}));
    let off = generate_with(&proj3, &p3, &env3.tools(), stages(false), &quiet).unwrap();
    assert!(off.rail.is_none());
}

#[test]
fn a_cut_or_fill_over_the_limit_at_the_bed_is_a_rail_earthwork_large_finding() {
    let (_dir, env, proj) = setup();
    let p = project_full(&proj, rails_and(|w| w.deep = true));
    let on = generate_with(&proj, &p, &env.tools(), stages(true), &quiet).unwrap();
    let ids: Vec<_> = on.violations.iter().map(|v| v.rule.id()).collect();
    let large = findings(&on, "rail_earthwork_large");
    assert!(!large.is_empty(), "{ids:?}");
    assert!(
        large[0].message.contains("more than 10 m"),
        "{}",
        large[0].message
    );
}

#[test]
fn a_road_only_build_does_not_warn_about_missing_rail_archives() {
    let (_dir, env, proj) = setup();
    for pbo in ["structures_rail.pbo", "structures_rail_bliss.pbo"] {
        std::fs::remove_file(env.server.join("addons").join(pbo)).unwrap();
    }
    let p = project(&proj, true);
    // the rail stage off: the build uses no rail model, so the archives are no concern of it
    let off = generate_with(&proj, &p, &env.tools(), stages(false), &quiet).unwrap();
    assert!(
        !off.warnings.iter().any(|w| w.contains("structures_rail")),
        "{:?}",
        off.warnings
    );
    // the rail stage on: the build is told
    let on = generate_with(&proj, &p, &env.tools(), stages(true), &quiet).unwrap();
    for pbo in ["structures_rail.pbo", "structures_rail_bliss.pbo"] {
        assert!(
            on.warnings.iter().any(|w| w.contains(pbo)),
            "{pbo}: {:?}",
            on.warnings
        );
    }
}
