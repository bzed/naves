// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Shared synthetic rail-and-road test fixture and build helpers for `naves-export` integration tests.

#![cfg(unix)]
// `#[allow]` rather than `#[expect]` because binaries that call every helper would fail clippy on an unfulfilled `#[expect]`.
#![allow(
    dead_code,
    reason = "shared test helpers; each integration test binary uses a subset"
)]
#![expect(
    clippy::unwrap_used,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "test helper code; failing loudly is the point, and the protobuf helpers are one-off"
)]

use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex};

use naves_core::edits::{By, ElementId, WayAction, WayEdit, WayEdits};
use naves_core::heightmap::Heightmap;
use naves_core::project::Project;
use naves_export::generate::{Generated, Stages};
pub use naves_export::testing::FakeEnv;
use tiff::encoder::{TiffEncoder, colortype};
use tiff::tags::Tag;
use tracing::field::{Field, Visit};
use tracing::subscriber::NoSubscriber;
use tracing::{Dispatch, Event, Subscriber};
use tracing_subscriber::layer::{Context, SubscriberExt};
use tracing_subscriber::{Layer, Registry};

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
pub fn pbf_tagged(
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
pub const MAP_M: f64 = 1000.0;

/// Degrees of longitude and latitude per map metre around [`CENTRE`].
pub fn lon_of(x: f64) -> f64 {
    CENTRE.1 + (x - MAP_M / 2.0) / 75_100.0
}

pub fn lat_of(y: f64) -> f64 {
    CENTRE.0 - (y - MAP_M / 2.0) / 111_000.0
}

/// The map metres of a latitude and a longitude around [`CENTRE`]: the inverse of [`lat_of`] and [`lon_of`], for a test
/// that reads a place of the fixture from the line the build placed there.
pub fn doc_of(lat: f64, lon: f64) -> (f64, f64) {
    (
        (lon - CENTRE.1) * 75_100.0 + MAP_M / 2.0,
        (CENTRE.0 - lat) * 111_000.0 + MAP_M / 2.0,
    )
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
pub fn project(proj: &Path, with_rail: bool) -> Project {
    project_with(proj, with_rail, false)
}

/// [`project`], and with `short` also a line of 100.3 m (way 23): not a sum of the synthetic straights.
pub fn project_with(proj: &Path, with_rail: bool, short: bool) -> Project {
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
            corridor: false,
            water: false,
        },
    )
}

/// [`project`] with the water of the map as well: the fixture the golden `rail_on_golden.txt` holds, and the one a build
/// with the water stage off has to leave byte for byte as it is (`with_water_off_the_build_is_unchanged`).
///
/// It has every kind of water OpenStreetMap draws, from the classes of `docs/superpowers/specs/2026-11-28-rail-and-water-design.md`
/// 5.4: a river (way 400) with the area of a river around it (way 401), a stream (way 402) with a waterfall on it (node
/// 411), an intermittent stream (way 403), a ditch (way 404) that lies inside the river's area for most of its length, a
/// lake (way 405, `natural=water`), a wetland (way 406), a stream under the road (way 407), a culvert under the road (way
/// 408), a track across the river with a ford on it (way 409, node 425) and a tributary that ends inside the river's area
/// and stays a stream (way 410).
/// The golden water fixture without any road: a map of water only, for the water stage's own work on a map no road
/// stage runs on (review finding I8).
pub fn project_water_no_roads(proj: &Path) -> Project {
    project_full(
        proj,
        Ways {
            rail: true,
            road: false,
            water: true,
            short: false,
            beside: false,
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
            corridor: false,
        },
    )
}

/// A map of water and nothing to place on it: a river down the map and a lake beside it, with no road and no railway.
///
/// The water stage hangs its beds and its visible water on the corridor step's placement, and a map that has none of it
/// still gets its pieces and its lake planes (water plan Task 6, item 2).
pub fn project_water_lake_no_roads(proj: &Path) -> Project {
    let nodes: Vec<(i64, f64, f64)> = vec![
        // the river, north to south
        (230, 500.0, 250.0),
        (231, 500.0, 600.0),
        (232, 500.0, 750.0),
        // the lake, 80 m across, east of the river
        (220, 560.0, 400.0),
        (221, 640.0, 400.0),
        (222, 640.0, 480.0),
        (223, 560.0, 480.0),
    ];
    let ways: Vec<DrawnWay<'_>> = vec![
        (630, vec![230, 231, 232], vec![("waterway", "river")]),
        (
            620,
            vec![220, 221, 222, 223, 220],
            vec![("natural", "water")],
        ),
    ];
    write_project(proj, dem_sloped(0.0, 0.0), &by_place(&nodes), &[], &ways)
}

pub fn project_water(proj: &Path) -> Project {
    project_full(
        proj,
        Ways {
            rail: true,
            road: true,
            water: true,
            short: false,
            beside: false,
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
            corridor: false,
        },
    )
}

/// Which ways [`project_full`] writes.
#[derive(Clone, Copy)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "one switch for each way the test project may have"
)]
pub struct Ways {
    pub rail: bool,
    pub short: bool,
    pub beside: bool,
    pub road: bool,
    /// Two roads across the standard gauge line: a tertiary road (way 40) and a residential street (way 41).
    pub crossing: bool,
    /// A standard gauge line of three ways with a bridge in the middle over a tertiary road (ways 28, 38, 48 and 49), and
    /// an abandoned line of three ways whose middle one is a bridge (ways 29, 39 and 59).
    pub bridges: bool,
    /// A standard gauge line of three ways (58, 68 and 78) whose middle one is a bridge on the slope of a steep hollow.
    pub grade: bool,
    /// A lake (way 90, `natural=water`) of 120 m by 60 m around the standard gauge line of way 20 at x = 500.
    pub lake: bool,
    /// A standard gauge line in a tunnel (way 24) from x = 100 to x = 400 at y = 600.
    pub tunnel: bool,
    /// A standard gauge line (way 25) from x = 700 to the given x (way 35 goes on from there, out of the map at its east
    /// edge, as a bridge when the flag is set).
    pub edge: Option<(f64, bool)>,
    /// A hollow of 120 m in 1600 m, so that the lines across it need a cut or fill of more than 10 m.
    pub deep: bool,
    /// With `grade`: the line after the bridge (way 78) leaves the bridge's line 8 degrees off its heading, so that the track after
    /// the bridge, which overshoots its line, cannot follow it from the bridge's end.
    pub kinked: bool,
    /// A tertiary road (way 42) across the abandoned line of way 21 at x = 300 (a trackbed: no track there).
    pub trackbed_crossed: bool,
    /// A single track (way 26) from x = 200 to 800 at y = 500 and a tertiary road (way 36) beside it, its edge 6 m from the
    /// track's centre (its centre at y = 490.5), on ground that rises across them by the given metres from the track to the road
    /// (falls where it is negative); no hollow.
    pub hillside: Option<f64>,
    /// A station (node 186, x = 500) on a single track (way 27) along y = 500 from x = 100 to 900, and a loop (way 37) beside it
    /// at the given spacing (centre to centre), joined to it at both ends: from x = 250 to 750 when the flag is set, else a short
    /// one from x = 420 to 580 (too short to be moved far).
    pub station: Option<(f64, bool)>,
    /// Ground that rises by the given metres for each metre to the east, no hollow; and with `station` a tertiary
    /// road (way 47) at x = 300 across the station's track and its loop when the flag is set.
    pub tilt: Option<(f64, bool)>,
    /// The corridor: a primary road (way 50) 2 m from the double track of way 20 from x = 200 to 390, a residential
    /// street (way 51) at a T junction on it at x = 300, a tertiary road (way 52) across the track at x = 400 (a level
    /// crossing) and a track (way 53) that ends under the road beside the track at x = 230, overlaid on it with no node
    /// shared (its end cap has to stay hidden under the road as it moves). Needs `rail`, and is not
    /// combined with `bridges`: way 49 of that one runs along x = 350.
    pub corridor: bool,
    /// The water of the map, every kind OpenStreetMap draws (see [`project_water`]): a river with its area, a stream
    /// with a waterfall on it, an intermittent stream, a ditch that runs mostly inside the river's area, a lake, a
    /// wetland, a stream and a culvert under the road of way 10 at y = 500, a track across the river with a ford on it
    /// and a tributary that ends inside the river's area. The lines at y = 100..190 lie north of the railway (y = 200)
    /// and away from every road; the stream, the culvert and the track are the crossings a water stage has to know
    /// about.
    pub water: bool,
}

/// [`project_with`], and with `beside` also a road (way 30) 4 m from the double track, inside its bed (way 20), the length of the map.
#[expect(
    clippy::too_many_lines,
    reason = "the node and way tables of the fixture"
)]
pub fn project_full(proj: &Path, ways: Ways) -> Project {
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
        corridor,
        water,
    } = ways;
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
        // the corridor: the road beside the double track, its T junction, the level crossing and the track that ends
        // over the road
        (190, lat_of(198.0), lon_of(200.0)),
        (191, lat_of(198.0), lon_of(300.0)),
        (192, lat_of(198.0), lon_of(390.0)),
        (193, lat_of(170.0), lon_of(300.0)),
        (194, lat_of(170.0), lon_of(400.0)),
        (195, lat_of(230.0), lon_of(400.0)),
        (196, lat_of(160.0), lon_of(230.0)),
        // the track road that ends under the road beside the track, drawn with a point every 3.8 m as a road of
        // OpenStreetMap is (nodes 198..206 are the points between its two ends)
        (198, lat_of(163.8), lon_of(230.0)),
        (199, lat_of(167.6), lon_of(230.0)),
        (200, lat_of(171.4), lon_of(230.0)),
        (201, lat_of(175.2), lon_of(230.0)),
        (202, lat_of(179.0), lon_of(230.0)),
        (203, lat_of(182.8), lon_of(230.0)),
        (204, lat_of(186.6), lon_of(230.0)),
        (205, lat_of(190.4), lon_of(230.0)),
        (206, lat_of(194.2), lon_of(230.0)),
        (197, lat_of(198.0), lon_of(230.0)),
    ];
    let mut nodes = nodes;
    let mut node_tags: Vec<(i64, Vec<(&str, &str)>)> = Vec::new();
    if water {
        // The water of the map: a river (way 400) with the area of a river around it (way 401), a stream with a
        // waterfall on it (way 402), an intermittent stream (403), a ditch (404) that runs through most of the river's
        // area, a lake (405), a wetland (406), a stream under the road (407), a culvert under the road (408), a track
        // across the river with a ford on it (409, node 425) and a tributary that ends inside the river's area (410)
        nodes.extend([
            (400, lat_of(120.0), lon_of(600.0)),
            (401, lat_of(120.0), lon_of(950.0)),
            (402, lat_of(100.0), lon_of(700.0)),
            (403, lat_of(100.0), lon_of(760.0)),
            (404, lat_of(140.0), lon_of(760.0)),
            (405, lat_of(140.0), lon_of(700.0)),
            (410, lat_of(100.0), lon_of(640.0)),
            (411, lat_of(140.0), lon_of(640.0)),
            (412, lat_of(180.0), lon_of(640.0)),
            (413, lat_of(100.0), lon_of(690.0)),
            (414, lat_of(180.0), lon_of(690.0)),
            (415, lat_of(100.0), lon_of(740.0)),
            // the ditch runs 50 m, 40 of them inside the river's area (y = 100..140)
            (416, lat_of(150.0), lon_of(740.0)),
            (417, lat_of(560.0), lon_of(850.0)),
            (418, lat_of(560.0), lon_of(960.0)),
            (419, lat_of(660.0), lon_of(960.0)),
            (420, lat_of(660.0), lon_of(850.0)),
            (421, lat_of(560.0), lon_of(100.0)),
            (422, lat_of(560.0), lon_of(200.0)),
            (423, lat_of(660.0), lon_of(200.0)),
            (424, lat_of(660.0), lon_of(100.0)),
            // the ford, on the track (way 409) that crosses the river at y = 120
            (425, lat_of(120.0), lon_of(900.0)),
            (426, lat_of(100.0), lon_of(900.0)),
            (427, lat_of(140.0), lon_of(900.0)),
            // the stream (way 407) and the culvert (way 408) under the road of way 10 at y = 500
            (428, lat_of(450.0), lon_of(250.0)),
            (429, lat_of(550.0), lon_of(250.0)),
            (430, lat_of(450.0), lon_of(350.0)),
            (431, lat_of(550.0), lon_of(350.0)),
            // the tributary (way 410), from outside the river's area to its end inside it
            (432, lat_of(130.0), lon_of(800.0)),
            (433, lat_of(130.0), lon_of(750.0)),
        ]);
        node_tags.push((411, vec![("waterway", "waterfall"), ("height", "4")]));
        node_tags.push((425, vec![("ford", "yes")]));
    }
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
    if corridor {
        ways.push((50, vec![190, 191, 192], vec![("highway", "primary")]));
        ways.push((51, vec![191, 193], vec![("highway", "residential")]));
        ways.push((52, vec![194, 195], vec![("highway", "tertiary")]));
        ways.push((
            53,
            vec![196, 198, 199, 200, 201, 202, 203, 204, 205, 206, 197],
            vec![("highway", "track")],
        ));
    }
    if water {
        ways.push((400, vec![400, 401], vec![("waterway", "river")]));
        ways.push((401, vec![402, 403, 404, 405, 402], vec![("water", "river")]));
        ways.push((402, vec![410, 411, 412], vec![("waterway", "stream")]));
        ways.push((
            403,
            vec![413, 414],
            vec![("waterway", "stream"), ("intermittent", "yes")],
        ));
        ways.push((404, vec![415, 416], vec![("waterway", "ditch")]));
        ways.push((
            405,
            vec![417, 418, 419, 420, 417],
            vec![("natural", "water")],
        ));
        ways.push((
            406,
            vec![421, 422, 423, 424, 421],
            vec![("natural", "wetland")],
        ));
        // a stream that crosses the road of way 10 at (250, 500) with no bridge and no shared node, its water below
        // the surface of the road
        ways.push((407, vec![428, 429], vec![("waterway", "stream")]));
        // a ditch in a culvert under the same road
        ways.push((
            408,
            vec![430, 431],
            vec![("waterway", "ditch"), ("tunnel", "culvert")],
        ));
        // a track across the river at (900, 120) with a ford on it (only where a road stage runs at all)
        if road {
            ways.push((409, vec![426, 425, 427], vec![("highway", "track")]));
        }
        // a tributary that ends inside the river's area: 10 m of its 50 m lie in it, so it stays a stream
        ways.push((410, vec![432, 433], vec![("waterway", "stream")]));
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
    write_project(proj, dem, &nodes, &node_tags, &ways)
}

/// A way of a hand-drawn fixture: its id, its nodes' places in map metres and its tags.
type DrawnWay<'a> = (i64, Vec<i64>, Vec<(&'a str, &'a str)>);

/// The project of `proj` with the DEM `dem` and the OpenStreetMap data of `nodes`, `node_tags` and `ways`, imported: what
/// [`project_full`] ends with, for a fixture that draws its own ways.
fn write_project(
    proj: &Path,
    dem: Vec<u8>,
    nodes: &[(i64, f64, f64)],
    node_tags: &[(i64, Vec<(&str, &str)>)],
    ways: &[DrawnWay<'_>],
) -> Project {
    std::fs::create_dir_all(proj.join("dem")).unwrap();
    std::fs::create_dir_all(proj.join("osm")).unwrap();
    std::fs::write(proj.join("dem/hollow.tif"), dem).unwrap();
    std::fs::write(
        proj.join("osm/rail.osm.pbf"),
        pbf_tagged(nodes, node_tags, ways),
    )
    .unwrap();
    pin_time(&proj.join("osm/rail.osm.pbf"));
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

/// A village of 21 houses at (500, 500): a tertiary road (way 700) runs through it from west to east, a residential
/// street (way 701) from it to the south, and another one (way 702) lies far outside.
pub fn project_village(proj: &Path) -> Project {
    let mut nodes: Vec<(i64, f64, f64)> = vec![
        (500, 50.0, 500.0),
        (501, 500.0, 500.0),
        (502, 950.0, 500.0),
        (503, 500.0, 300.0),
        (504, 100.0, 900.0),
        (505, 300.0, 900.0),
    ];
    let mut ways: Vec<DrawnWay<'_>> = vec![
        (
            700,
            vec![500, 501, 502],
            vec![("highway", "tertiary"), ("name", "Dorfstraße")],
        ),
        (701, vec![501, 503], vec![("highway", "residential")]),
        (702, vec![504, 505], vec![("highway", "residential")]),
    ];
    let north = (0..12).map(|k| (400.0 + 20.0 * f64::from(k), 520.0));
    let south = (0..9).map(|k| (520.0, 470.0 - 20.0 * f64::from(k)));
    for ((x, y), way) in north.chain(south).zip(800..) {
        let first = way * 10;
        let corners = [(-5.0, -4.0), (5.0, -4.0), (5.0, 4.0), (-5.0, 4.0)];
        nodes.extend(
            corners
                .iter()
                .zip(first..)
                .map(|(d, node)| (node, x + d.0, y + d.1)),
        );
        let ring = vec![first, first + 1, first + 2, first + 3, first];
        ways.push((way, ring, vec![("building", "yes")]));
    }
    write_project(proj, dem_sloped(0.0, 0.0), &by_place(&nodes), &[], &ways)
}

/// Two rivers 45 m apart, the eastern one 25 m higher than the western, and a road fording both: no road can come down
/// to the beds of both.
pub fn project_water_fords_apart(proj: &Path) -> Project {
    let (west, north, pixel) = (12.96, 47.56, 0.00002);
    let (columns, rows) = (1500_u32, 1000_u32);
    let mut data = Vec::new();
    for _ in 0..rows {
        for c in 0..columns {
            let lon = west + (f64::from(c) + 0.5) * pixel;
            let x = (lon - CENTRE.1) * 75_100.0 + MAP_M / 2.0;
            let rise = ((x - 510.0) / 20.0).clamp(0.0, 1.0) * 25.0;
            data.push((f64::from(FLAT_M) + rise) as f32);
        }
    }
    let nodes: Vec<(i64, f64, f64)> = vec![
        (500, 300.0, 500.0),
        (501, 700.0, 500.0),
        (510, 498.0, 300.0),
        (511, 498.0, 700.0),
        (520, 543.0, 300.0),
        (521, 543.0, 700.0),
    ];
    let ways: Vec<DrawnWay<'_>> = vec![
        (
            600,
            vec![500, 501],
            vec![("highway", "tertiary"), ("ford", "yes")],
        ),
        (610, vec![510, 511], vec![("waterway", "river")]),
        (620, vec![520, 521], vec![("waterway", "river")]),
    ];
    write_project(
        proj,
        tiff_of(&data, columns, rows, west, north, pixel),
        &by_place(&nodes),
        &[],
        &ways,
    )
}

/// A road that fords a river at a slant of little more than a degree: it runs inside the channel well past the crossing.
pub fn project_water_ford_slant(proj: &Path) -> Project {
    let nodes: Vec<(i64, f64, f64)> = vec![
        (500, 505.0, 280.0),
        (501, 495.0, 720.0),
        (510, 500.0, 200.0),
        (511, 500.0, 800.0),
    ];
    let ways: Vec<DrawnWay<'_>> = vec![
        (
            600,
            vec![500, 501],
            vec![("highway", "tertiary"), ("ford", "yes")],
        ),
        (610, vec![510, 511], vec![("waterway", "river")]),
    ];
    write_project(proj, dem_sloped(0.0, 0.0), &by_place(&nodes), &[], &ways)
}

/// A trench of [`dem_with`] 4 m deep and 40 m wide around x = 500, on ground that is 500 m elsewhere:
///
/// - a lake in the trench at (500, 500), 30 m across, whose outline is drawn where the ground is 499 m, so its level is
///   499 m: the stream that ends in it starts on the 500 m of the flat ground, so the lake backs its water up to 499.3 m
///   and the water stands more than 3 m above the ground where the road crosses the trench at (500, 600). Without the
///   water tie the road lies in that bed, and without the water's level in the grid solve the road is shaped into it,
/// - a stream at x = 800 that the road crosses on the flat ground, whose bed is dug 0.6 m below it: the grid solve has to
///   keep that bed rather than raise it to the road,
/// - a pond at (700, 300), 10 m across, too small to swim in.
///
/// This is the fixture where a water tie is what keeps a road out of a bed, and where the water stage has findings of its
/// own (`waterway_uphill` from the backed-up stream, `lake_too_shallow` from the pond).
pub fn project_water_dip(proj: &Path) -> Project {
    dip_project(proj, "stream")
}

/// [`project_water_dip`] with a river instead of the stream at x = 800: a road with no bridge over a river, whose added
/// bridge is not built yet, so that the bed stays dug under the road.
pub fn project_water_dip_river(proj: &Path) -> Project {
    dip_project(proj, "river")
}

fn dip_project(proj: &Path, crossed: &str) -> Project {
    let nodes: Vec<(i64, f64, f64)> = vec![
        // the road, east to west across the trench at y = 600
        (300, 300.0, 600.0),
        (301, 470.0, 600.0),
        (302, 490.0, 600.0),
        (303, 510.0, 600.0),
        (304, 530.0, 600.0),
        (305, 700.0, 600.0),
        (306, 830.0, 600.0),
        (307, 870.0, 600.0),
        // the lake across the trench, 400 by 60 m: less than a tenth of its outline lies in the trench, the rest on the
        // 500 m of the flat ground beside it, and
        // its water is lowered 2 m to the 496 m the stream arrives with, so its level is 498 m. Its northern edge
        // carries the node the stream ends at
        (320, 300.0, 470.0),
        (321, 700.0, 470.0),
        (322, 700.0, 530.0),
        (323, 500.0, 530.0),
        (324, 300.0, 530.0),
        // the stream from the flat ground in the west, down into the trench and into the lake at node 323, across the road
        // on its way: it starts above the lake's level and ends below it, so the lake backs its water up
        (310, 400.0, 700.0),
        (311, 500.0, 700.0),
        (312, 500.0, 640.0),
        (323, 500.0, 530.0),
        // the stream the road crosses on the flat ground at x = 800
        (330, 800.0, 450.0),
        (331, 800.0, 750.0),
        // the pond on the flat ground south of the road, 10 m across
        (340, 700.0, 300.0),
        (341, 710.0, 300.0),
        (342, 710.0, 310.0),
        (343, 700.0, 310.0),
    ];
    let ways: Vec<DrawnWay<'_>> = vec![
        (
            400,
            vec![300, 301, 302, 303, 304, 305, 306, 307],
            vec![("highway", "tertiary")],
        ),
        (410, vec![310, 311, 312, 323], vec![("waterway", "stream")]),
        (412, vec![330, 331], vec![("waterway", crossed)]),
        (
            420,
            vec![320, 321, 322, 323, 324, 320],
            vec![("natural", "water")],
        ),
        (
            430,
            vec![340, 341, 342, 343, 340],
            vec![("natural", "water")],
        ),
    ];
    write_project(
        proj,
        dem_with(DIP_DEPTH_M, 40.0),
        &by_place(&nodes),
        &[],
        &ways,
    )
}

/// A waterway to the south at x = 500 on flat ground with the tags `water`, and to the east of it, `off` metres away from
/// y = 300 to y = 700, a line with the tags `beside`. A road lies far off.
pub fn project_water_along(
    proj: &Path,
    water: &[(&'static str, &'static str)],
    beside: &[(&'static str, &'static str)],
    off: f64,
) -> Project {
    project_water_along_slope(proj, water, beside, off, 0.0)
}

/// [`project_water_along`] on a hillside that rises by `slope` to the east.
pub fn project_water_along_slope(
    proj: &Path,
    water: &[(&'static str, &'static str)],
    beside: &[(&'static str, &'static str)],
    off: f64,
    slope: f64,
) -> Project {
    let nodes: Vec<(i64, f64, f64)> = vec![
        (500, 500.0, 150.0),
        (501, 500.0, 850.0),
        (510, 500.0 + off, 300.0),
        (511, 500.0 + off, 700.0),
        (700, 100.0, 100.0),
        (701, 100.0, 900.0),
    ];
    let ways: Vec<DrawnWay<'_>> = vec![
        (600, vec![500, 501], water.to_vec()),
        (610, vec![510, 511], beside.to_vec()),
        (700, vec![700, 701], vec![("highway", "tertiary")]),
    ];
    write_project(proj, dem_sloped(0.0, slope), &by_place(&nodes), &[], &ways)
}

/// A stream to the south at x = 500 at the bottom of a hollow `depth` m deep and 30 m wide, and a road over it at y = 600.
pub fn project_water_fill(proj: &Path, depth: f64) -> Project {
    let nodes: Vec<(i64, f64, f64)> = vec![
        (500, 500.0, 300.0),
        (501, 500.0, 850.0),
        (510, 300.0, 600.0),
        (511, 700.0, 600.0),
    ];
    let ways: Vec<DrawnWay<'_>> = vec![
        (600, vec![500, 501], vec![("waterway", "stream")]),
        (610, vec![510, 511], vec![("highway", "tertiary")]),
    ];
    write_project(proj, dem_with(depth, 30.0), &by_place(&nodes), &[], &ways)
}

/// Crossings on flat ground: a river at x = 300 and a stream at x = 700, both north to south. With `roads`, a road
/// along y = 500 that fords the river (`ford=yes`) and crosses the stream untagged; a railway along y = 800 crosses
/// both.
pub fn project_water_crossings(proj: &Path, roads: bool) -> Project {
    let nodes: Vec<(i64, f64, f64)> = vec![
        (500, 300.0, 300.0),
        (501, 300.0, 900.0),
        (510, 700.0, 300.0),
        (511, 700.0, 900.0),
        (520, 100.0, 500.0),
        (521, 500.0, 500.0),
        (522, 900.0, 500.0),
        (530, 100.0, 800.0),
        (531, 900.0, 800.0),
    ];
    let mut ways: Vec<DrawnWay<'_>> = vec![
        (700, vec![500, 501], vec![("waterway", "river")]),
        (701, vec![510, 511], vec![("waterway", "stream")]),
        (712, vec![530, 531], vec![("railway", "rail")]),
    ];
    if roads {
        ways.push((
            710,
            vec![520, 521],
            vec![("highway", "tertiary"), ("ford", "yes")],
        ));
        ways.push((711, vec![521, 522], vec![("highway", "tertiary")]));
    }
    write_project(proj, dem_sloped(0.0, 0.0), &by_place(&nodes), &[], &ways)
}

/// A river down the map at x = 300, 500 m ground everywhere, and crossings of it that OpenStreetMap gives no bridge or one:
/// a tertiary road at y = 500 (untagged), with `short` ending 5 m past the river's middle, inside its bed (no room for a bridge),
/// with `osm` a road at y = 650 on an OpenStreetMap bridge, and with `rail` a standard gauge line at y = 800.
/// `road` is the `highway` of the roads, tertiary where it is empty.
#[derive(Debug, Clone, Copy, Default)]
pub struct Bridges {
    pub short: bool,
    pub osm: bool,
    pub rail: bool,
    pub road: &'static str,
}

pub fn project_water_bridges(proj: &Path, what: Bridges) -> Project {
    let nodes: Vec<(i64, f64, f64)> = vec![
        (500, 300.0, 200.0),
        (501, 300.0, 900.0),
        (520, 100.0, 500.0),
        (521, 290.0, 500.0),
        (522, if what.short { 305.0 } else { 500.0 }, 500.0),
        (530, 100.0, 650.0),
        (531, 280.0, 650.0),
        (532, 320.0, 650.0),
        (533, 500.0, 650.0),
        (540, 100.0, 800.0),
        (541, 500.0, 800.0),
    ];
    let tertiary = || {
        vec![(
            "highway",
            if what.road.is_empty() {
                "tertiary"
            } else {
                what.road
            },
        )]
    };
    let mut ways: Vec<DrawnWay<'_>> = vec![
        (700, vec![500, 501], vec![("waterway", "river")]),
        (710, vec![520, 521, 522], tertiary()),
    ];
    if what.osm {
        ways.push((712, vec![530, 531], tertiary()));
        ways.push((
            713,
            vec![531, 532],
            vec![
                (
                    "highway",
                    if what.road.is_empty() {
                        "tertiary"
                    } else {
                        what.road
                    },
                ),
                ("bridge", "yes"),
                ("layer", "1"),
            ],
        ));
        ways.push((714, vec![532, 533], tertiary()));
    }
    if what.rail {
        ways.push((720, vec![540, 541], vec![("railway", "rail")]));
    }
    write_project(proj, dem_sloped(0.0, 0.0), &by_place(&nodes), &[], &ways)
}

/// Two roads along y = 500 and y = 430 that do not meet, a car park (way 720) between them and an aisle through it from the one
/// to the other, whose middle (way 713) is tagged as a bridge.
pub fn project_bridge_in_car_park(proj: &Path) -> Project {
    let nodes = vec![
        (510, 200.0, 500.0),
        (511, 500.0, 500.0),
        (512, 800.0, 500.0),
        (520, 200.0, 430.0),
        (521, 500.0, 430.0),
        (522, 800.0, 430.0),
        (530, 500.0, 480.0),
        (531, 500.0, 450.0),
        (540, 450.0, 490.0),
        (541, 550.0, 490.0),
        (542, 550.0, 440.0),
        (543, 450.0, 440.0),
    ];
    let aisle = || vec![("highway", "service"), ("service", "parking_aisle")];
    let mut bridge = aisle();
    bridge.push(("bridge", "yes"));
    let ways: Vec<DrawnWay<'_>> = vec![
        (710, vec![510, 511, 512], vec![("highway", "service")]),
        (711, vec![520, 521, 522], vec![("highway", "service")]),
        (712, vec![511, 530], aisle()),
        (713, vec![530, 531], bridge),
        (714, vec![531, 521], aisle()),
        (
            720,
            vec![540, 541, 542, 543, 540],
            vec![("amenity", "parking")],
        ),
    ];
    write_project(proj, dem_sloped(0.0, 0.0), &by_place(&nodes), &[], &ways)
}

/// A river to the south at x = 300 on level ground, and a road across it at an angle, with an OpenStreetMap bridge 22 m long
/// over it: the bed takes the ground from under the road beside the slanting ends of the deck.
pub fn project_water_slanting_bridge(proj: &Path) -> Project {
    let along = |id: i64, x: f64| (id, 300.0 + x, 500.0 + 0.7 * x);
    let nodes = vec![
        (500, 300.0, 200.0),
        (501, 300.0, 900.0),
        along(530, -180.0),
        along(531, -9.0),
        along(532, 9.0),
        along(533, 180.0),
    ];
    let road = || vec![("highway", "tertiary")];
    let ways: Vec<DrawnWay<'_>> = vec![
        (700, vec![500, 501], vec![("waterway", "river")]),
        (712, vec![530, 531], road()),
        (
            713,
            vec![531, 532],
            vec![("highway", "tertiary"), ("bridge", "yes"), ("layer", "1")],
        ),
        (714, vec![532, 533], road()),
    ];
    write_project(proj, dem_sloped(0.0, 0.0), &by_place(&nodes), &[], &ways)
}

/// [`project_water_fill`] with an OpenStreetMap bridge 20 m long over the stream: a low one is built as a fill with pipes.
pub fn project_water_culvert(proj: &Path) -> Project {
    let nodes: Vec<(i64, f64, f64)> = vec![
        (500, 500.0, 300.0),
        (501, 500.0, 850.0),
        (510, 300.0, 600.0),
        (511, 490.0, 600.0),
        (512, 510.0, 600.0),
        (513, 700.0, 600.0),
    ];
    let road = || vec![("highway", "tertiary")];
    let ways: Vec<DrawnWay<'_>> = vec![
        (600, vec![500, 501], vec![("waterway", "stream")]),
        (610, vec![510, 511], road()),
        (
            611,
            vec![511, 512],
            vec![("highway", "tertiary"), ("bridge", "yes"), ("layer", "1")],
        ),
        (612, vec![512, 513], road()),
    ];
    write_project(proj, dem_with(4.0, 30.0), &by_place(&nodes), &[], &ways)
}

/// A river to the south at x = 300 on level ground, a street across it at y = 500 whose bridge is 8 m long and tagged as a
/// driveway (way 713), and another driveway with a bridge over the river to a yard at y = 700 (way 716).
pub fn project_water_driveway_bridge(proj: &Path) -> Project {
    let nodes = vec![
        (500, 300.0, 200.0),
        (501, 300.0, 900.0),
        (530, 100.0, 500.0),
        (531, 296.0, 500.0),
        (532, 304.0, 500.0),
        (533, 500.0, 500.0),
        (540, 100.0, 700.0),
        (541, 290.0, 700.0),
        (542, 310.0, 700.0),
    ];
    let road = || vec![("highway", "service")];
    let driveway = || {
        vec![
            ("highway", "service"),
            ("service", "driveway"),
            ("bridge", "yes"),
            ("layer", "1"),
        ]
    };
    let ways: Vec<DrawnWay<'_>> = vec![
        (700, vec![500, 501], vec![("waterway", "river")]),
        (712, vec![530, 531], road()),
        (713, vec![531, 532], driveway()),
        (714, vec![532, 533], road()),
        (715, vec![540, 541], road()),
        (716, vec![541, 542], driveway()),
    ];
    write_project(proj, dem_sloped(0.0, 0.0), &by_place(&nodes), &[], &ways)
}

/// A lake 390 m long and 40 m wide on level ground whose east end lies in a hollow 80 cm deep, half a metre under the rest
/// of its shore, and a road far off.
pub fn project_water_lake_low_end(proj: &Path) -> Project {
    let nodes = vec![
        (220, 100.0, 480.0),
        (221, 490.0, 480.0),
        (222, 490.0, 520.0),
        (223, 100.0, 520.0),
        (700, 100.0, 100.0),
        (701, 400.0, 100.0),
    ];
    let ways: Vec<DrawnWay<'_>> = vec![
        (
            620,
            vec![220, 221, 222, 223, 220],
            vec![("natural", "water")],
        ),
        (700, vec![700, 701], vec![("highway", "tertiary")]),
    ];
    write_project(proj, dem_with(0.8, 60.0), &by_place(&nodes), &[], &ways)
}

/// How deep the trench of [`project_water_dip`] is, in metres.
pub const DIP_DEPTH_M: f64 = 4.0;

/// How high the crest of [`project_water_crest`] stands above the flat ground around it, in metres.
pub const CREST_M: f64 = 5.0;

/// How far from the middle of the crest of [`project_water_crest`] the ground is still at the crest, in metres: wider
/// than half the top of a stream's channel (2.1 m), so that the lower of the stream's two banks is the crest itself.
pub const CREST_FLAT_HALF_M: f64 = 6.0;

/// How far from the middle of the crest of [`project_water_crest`] the rise meets the flat ground, in metres: the rise is
/// 50 m across at its foot.
pub const CREST_FOOT_HALF_M: f64 = 25.0;

/// How far the crest of [`project_water_crest`] falls for each metre along the stream, in metres (2 m over the map).
pub const CREST_FALL: f64 = 0.002;

/// A lake 80 m across at (500, 500) on ground that is 500 m everywhere, a road across it at y = 500 and a road beside
/// it at y = 445, 15 m from its outline (review finding N2, fix round 2).
///
/// The flat ground makes the lake's level 500 m, so its bed is the project's `water.lake_depth_m` below that, and the
/// roads meet a bed 3 m below the ground they come from. The road across the lake fills the bed back up unless the water's
/// dug vertices are held, and the road beside it shapes the lake's shore.
pub fn project_water_lake(proj: &Path) -> Project {
    let nodes: Vec<(i64, f64, f64)> = vec![
        // the road across the lake, west to east
        (200, 250.0, 500.0),
        (201, 400.0, 500.0),
        (202, 460.0, 500.0),
        (203, 540.0, 500.0),
        (204, 600.0, 500.0),
        (205, 750.0, 500.0),
        // the road beside the lake, 15 m from its outline
        (210, 250.0, 445.0),
        (211, 400.0, 445.0),
        (212, 600.0, 445.0),
        (213, 750.0, 445.0),
        // the lake, 80 m across
        (220, 460.0, 460.0),
        (221, 540.0, 460.0),
        (222, 540.0, 540.0),
        (223, 460.0, 540.0),
    ];
    let ways: Vec<DrawnWay<'_>> = vec![
        (
            600,
            vec![200, 201, 202, 203, 204, 205],
            vec![("highway", "tertiary")],
        ),
        (610, vec![210, 211, 212, 213], vec![("highway", "tertiary")]),
        (
            620,
            vec![220, 221, 222, 223, 220],
            vec![("natural", "water")],
        ),
    ];
    write_project(proj, dem_sloped(0.0, 0.0), &by_place(&nodes), &[], &ways)
}

/// A lake 700 m long and 80 m across over a hollow 4 m deep and 60 m across, with a road along y = 500 through it:
/// most of the lake's shore is on the 500 m beside the hollow, so its level lies metres above the road in it.
pub fn project_water_lake_pit(proj: &Path) -> Project {
    let nodes: Vec<(i64, f64, f64)> = vec![
        (200, 250.0, 500.0),
        (201, 400.0, 500.0),
        (202, 460.0, 500.0),
        (203, 540.0, 500.0),
        (204, 600.0, 500.0),
        (205, 750.0, 500.0),
        (220, 150.0, 460.0),
        (221, 850.0, 460.0),
        (222, 850.0, 540.0),
        (223, 150.0, 540.0),
    ];
    let ways: Vec<DrawnWay<'_>> = vec![
        (
            600,
            vec![200, 201, 202, 203, 204, 205],
            vec![("highway", "tertiary")],
        ),
        (
            620,
            vec![220, 221, 222, 223, 220],
            vec![("natural", "water")],
        ),
    ];
    write_project(proj, dem_with(4.0, 60.0), &by_place(&nodes), &[], &ways)
}

/// A pond 28 m wide at (500, 500) (way 620) on level ground, with a stream (way 630) that runs into it from the north, and no road.
pub fn project_water_pond_stream(proj: &Path) -> Project {
    let nodes: Vec<(i64, f64, f64)> = vec![
        (220, 486.0, 486.0),
        (221, 514.0, 486.0),
        (222, 514.0, 514.0),
        (223, 486.0, 514.0),
        (230, 500.0, 300.0),
        (231, 500.0, 495.0),
    ];
    let ways: Vec<DrawnWay<'_>> = vec![
        (
            620,
            vec![220, 221, 222, 223, 220],
            vec![("natural", "water")],
        ),
        (630, vec![230, 231], vec![("waterway", "stream")]),
    ];
    write_project(proj, dem_sloped(0.0, 0.0), &by_place(&nodes), &[], &ways)
}

/// [`project_water_lake_pit`] with a railway in the place of the road, and with `road` a road far from both.
pub fn project_water_lake_pit_rail(proj: &Path, road: bool) -> Project {
    let nodes: Vec<(i64, f64, f64)> = vec![
        (700, 100.0, 100.0),
        (701, 100.0, 900.0),
        (200, 150.0, 500.0),
        (201, 850.0, 500.0),
        (220, 150.0, 460.0),
        (221, 850.0, 460.0),
        (222, 850.0, 540.0),
        (223, 150.0, 540.0),
    ];
    let mut ways: Vec<DrawnWay<'_>> = vec![
        (600, vec![200, 201], vec![("railway", "rail")]),
        (
            620,
            vec![220, 221, 222, 223, 220],
            vec![("natural", "water")],
        ),
    ];
    if road {
        ways.push((700, vec![700, 701], vec![("highway", "tertiary")]));
    }
    write_project(proj, dem_with(4.0, 200.0), &by_place(&nodes), &[], &ways)
}

/// The nodes of a car park of 40 by 40 m with its north-west corner at (`x`, `y`), from node `first` on, and its way.
fn car_park(way: i64, x: f64, y: f64) -> (Vec<(i64, f64, f64)>, DrawnWay<'static>) {
    let first = way * 10;
    let nodes = vec![
        (first, x, y),
        (first + 1, x + 40.0, y),
        (first + 2, x + 40.0, y + 40.0),
        (first + 3, x, y + 40.0),
    ];
    let ring = vec![first, first + 1, first + 2, first + 3, first];
    (nodes, (way, ring, vec![("amenity", "parking")]))
}

/// A river to the south at x = 500 on level ground and beside it, from x = 506 on, a car park (way 610, y = 300 to 340) on
/// ground 60 cm lower, with a road far off.
pub fn project_water_lot(proj: &Path) -> Project {
    let (west, top, pixel) = (12.96, 47.56, 0.00002);
    let (columns, rows) = (1500_u32, 1000_u32);
    let mut data = Vec::new();
    for r in 0..rows {
        let lat = top - (f64::from(r) + 0.5) * pixel;
        let y = (CENTRE.0 - lat) * 111_000.0 + MAP_M / 2.0;
        for c in 0..columns {
            let lon = west + (f64::from(c) + 0.5) * pixel;
            let x = (lon - CENTRE.1) * 75_100.0 + MAP_M / 2.0;
            let low = (503.0..=560.0).contains(&x) && (290.0..=350.0).contains(&y);
            data.push(FLAT_M - if low { 0.6 } else { 0.0 });
        }
    }
    let (mut nodes, park) = car_park(610, 506.0, 300.0);
    nodes.extend([
        (500, 500.0, 200.0),
        (501, 500.0, 850.0),
        (700, 100.0, 100.0),
        (701, 100.0, 900.0),
    ]);
    let ways: Vec<DrawnWay<'_>> = vec![
        (600, vec![500, 501], vec![("waterway", "river")]),
        park,
        (700, vec![700, 701], vec![("highway", "tertiary")]),
    ];
    write_project(
        proj,
        tiff_of(&data, columns, rows, west, top, pixel),
        &by_place(&nodes),
        &[],
        &ways,
    )
}

/// What lies beside the waterway in the hollow of [`project_water_backed_up`], south of it from this y on.
#[derive(Debug, Clone, Copy)]
pub enum InTheHollow {
    /// A road (way 630) that comes down from the south and ends there.
    RoadTo(f64),
    /// The car park (way 610), with an abandoned railway along the other side of the waterway: it gives way to a river, which
    /// does not get across it and so cannot go aside.
    LotFrom(f64),
    /// The car park (way 610) and another as far to the north of the waterway (way 611): between them it cannot go aside.
    BetweenLotsFrom(f64),
}

/// A waterway with the tags `waterway` to the east along y = 500 through a hollow 10 m deep and 100 m wide into a lake from
/// x = 600 on, which backs it up to its own level there, metres over the ground, with `beside` it in the hollow.
pub fn project_water_backed_up(
    proj: &Path,
    beside: InTheHollow,
    waterway: &[(&'static str, &'static str)],
) -> Project {
    let mut nodes = vec![
        (500, 150.0, 500.0),
        (501, 600.0, 500.0),
        (220, 600.0, 420.0),
        (221, 850.0, 420.0),
        (222, 850.0, 580.0),
        (223, 600.0, 580.0),
        (700, 100.0, 100.0),
        (701, 100.0, 900.0),
    ];
    let mut ways: Vec<DrawnWay<'_>> = vec![
        (600, vec![500, 501], waterway.to_vec()),
        (
            620,
            vec![220, 221, 222, 223, 501, 220],
            vec![("natural", "water")],
        ),
        (700, vec![700, 701], vec![("highway", "tertiary")]),
    ];
    match beside {
        InTheHollow::RoadTo(y) => {
            nodes.extend([(630, 500.0, y), (631, 500.0, 800.0)]);
            ways.push((630, vec![630, 631], vec![("highway", "tertiary")]));
        }
        InTheHollow::LotFrom(y) => {
            let (corners, park) = car_park(610, 480.0, y);
            nodes.extend(corners);
            ways.push(park);
            nodes.extend([(640, 420.0, 499.0), (641, 580.0, 499.0)]);
            ways.push((640, vec![640, 641], vec![("railway", "abandoned")]));
        }
        InTheHollow::BetweenLotsFrom(y) => {
            for (way, y) in [(610, y), (611, 960.0 - y)] {
                let (corners, park) = car_park(way, 480.0, y);
                nodes.extend(corners);
                ways.push(park);
            }
        }
    }
    write_project(proj, dem_with(10.0, 100.0), &by_place(&nodes), &[], &ways)
}

/// A stream along a hillside that rises 30 % to the north, with a road 9 m south of it, downhill, and one 40 m south
/// (review finding N9, fix round 3).
///
/// The stream runs west to east along the contour at y = 500; its channel is 2.1 m to each side, so the crest of its banks
/// stands beyond the channel's own top width, where the water does not hold the ground. The road 9 m away has its edge
/// where that crest ring is, and the one 40 m away is far from every bank.
pub fn project_water_hillside(proj: &Path) -> Project {
    project_water_beside(proj, 0.3, true)
}

/// [`project_water_hillside`] on a hillside that rises by `slope` to the north, with its two roads only with `roads`.
pub fn project_water_beside(proj: &Path, slope: f64, roads: bool) -> Project {
    let mut nodes: Vec<(i64, f64, f64)> = vec![(800, 150.0, 500.0), (801, 850.0, 500.0)];
    let mut ways: Vec<DrawnWay<'_>> = vec![(800, vec![800, 801], vec![("waterway", "stream")])];
    if roads {
        nodes.extend([
            (810, 250.0, 509.0),
            (811, 750.0, 509.0),
            (820, 250.0, 540.0),
            (821, 750.0, 540.0),
        ]);
        ways.push((810, vec![810, 811], vec![("highway", "tertiary")]));
        ways.push((820, vec![820, 821], vec![("highway", "tertiary")]));
    }
    write_project(proj, dem_sloped(slope, 0.0), &by_place(&nodes), &[], &ways)
}

/// A river from west to east with a road beside it 15 m to the north up to x = 460, over it on a bridge to x = 540 and
/// beside it 15 m to the south from there, drawn in three ways.
pub fn project_water_bridge_beside(proj: &Path) -> Project {
    let nodes: Vec<(i64, f64, f64)> = vec![
        (800, 150.0, 500.0),
        (801, 850.0, 500.0),
        (810, 250.0, 515.0),
        (812, 460.0, 515.0),
        (813, 540.0, 485.0),
        (811, 750.0, 485.0),
    ];
    let tertiary = || vec![("highway", "tertiary")];
    let ways: Vec<DrawnWay<'_>> = vec![
        (800, vec![800, 801], vec![("waterway", "river")]),
        (810, vec![810, 812], tertiary()),
        (
            811,
            vec![812, 813],
            vec![("highway", "tertiary"), ("bridge", "yes"), ("layer", "1")],
        ),
        (812, vec![813, 811], tertiary()),
    ];
    write_project(proj, dem_sloped(0.1, 0.0), &by_place(&nodes), &[], &ways)
}

/// A stream through the ridge of [`project_water_deep_cut`] with a road beside it, so close that the corridor step moves
/// the two apart in the cut.
pub fn project_water_moved_cut(proj: &Path) -> Project {
    let nodes: Vec<(i64, f64, f64)> = vec![
        (300, 200.0, 600.0),
        (301, 800.0, 600.0),
        (310, 250.0, 604.0),
        (311, 750.0, 604.0),
    ];
    let ways: Vec<DrawnWay<'_>> = vec![
        (730, vec![300, 301], vec![("waterway", "stream")]),
        (740, vec![310, 311], vec![("highway", "tertiary")]),
    ];
    write_project(
        proj,
        dem_with(-DEEP_RIDGE_M, 100.0),
        &by_place(&nodes),
        &[],
        &ways,
    )
}

/// A river across a railway and the road beside it, on ground that is 500 m everywhere (review finding I4, fix round
/// 2). The track runs west to east at y = 300 and a tertiary road 15 m south of it at y = 315, so the build shapes one
/// slope between the track's bed and the road after the solve
/// ([`naves_export::generate::RailTrack::earthwork_between`]); the river, 12 m wide, runs north to south at x = 500,
/// across both.
///
/// The water's own figures on this ground: the river's bank top is the 500 m of it, its surface 499.7 m and its bed
/// 498 m, while the slope between the track and the road stands at the same 500 m. A bed vertex that slope shapes
/// without the water holding it is lifted 2 m back into the ground, and the river is buried where it crosses the
/// corridor.
pub fn project_water_rail_pair(proj: &Path) -> Project {
    let nodes: Vec<(i64, f64, f64)> = vec![
        // the track, west to east
        (700, 200.0, 300.0),
        (701, 800.0, 300.0),
        // the road 15 m south of it
        (710, 200.0, 315.0),
        (711, 800.0, 315.0),
        // the stream, north to south, across both
        (720, 500.0, 200.0),
        (721, 500.0, 400.0),
    ];
    let ways: Vec<DrawnWay<'_>> = vec![
        (700, vec![700, 701], vec![("railway", "rail")]),
        (710, vec![710, 711], vec![("highway", "tertiary")]),
        (
            720,
            vec![720, 721],
            vec![("waterway", "river"), ("width", "12")],
        ),
    ];
    write_project(proj, dem_sloped(0.0, 0.0), &by_place(&nodes), &[], &ways)
}

/// A stream that ends at x = 500 and a tertiary road that starts there, 2 m north of it, on level ground: short of each
/// other where both end, a place where neither line has a neighbour to ask room of, so that the corridor step has no cause
/// for the run.
pub fn project_water_end_to_end(proj: &Path) -> Project {
    let nodes: Vec<(i64, f64, f64)> = vec![
        (800, 150.0, 500.0),
        (801, 500.0, 500.0),
        (810, 500.0, 502.0),
        (811, 850.0, 502.0),
    ];
    let ways: Vec<DrawnWay<'_>> = vec![
        (800, vec![800, 801], vec![("waterway", "stream")]),
        (810, vec![810, 811], vec![("highway", "tertiary")]),
    ];
    write_project(proj, dem_sloped(0.0, 0.0), &by_place(&nodes), &[], &ways)
}

/// [`project_water_rail_pair`] with both lines ending at x = 497, inside the river's bed: a track and a road that stand
/// in a bed without crossing the river, so that no bridge is built for them (water plan Task 7).
pub fn project_water_rail_pair_dead_end(proj: &Path) -> Project {
    rail_pair_dead_end(proj, false)
}

/// [`project_water_rail_pair_dead_end`] with its river held where it is drawn by weirs every 16 m, so that the corridor
/// step cannot move it: for tests of what the height solves do with a bed that lies under a track.
pub fn project_water_rail_pair_dead_end_held(proj: &Path) -> Project {
    rail_pair_dead_end(proj, true)
}

fn rail_pair_dead_end(proj: &Path, held: bool) -> Project {
    let mut nodes: Vec<(i64, f64, f64)> = vec![
        (700, 200.0, 300.0),
        (701, 497.0, 300.0),
        (710, 200.0, 315.0),
        (711, 497.0, 315.0),
        (720, 500.0, 200.0),
        (721, 500.0, 400.0),
    ];
    let mut river = vec![720, 721];
    let weirs = if held {
        with_weirs(&mut nodes, &mut river, 500.0, (200.0, 400.0))
    } else {
        Vec::new()
    };
    let ways: Vec<DrawnWay<'_>> = vec![
        (700, vec![700, 701], vec![("railway", "rail")]),
        (710, vec![710, 711], vec![("highway", "tertiary")]),
        (720, river, vec![("waterway", "river"), ("width", "12")]),
    ];
    write_project(proj, dem_sloped(0.0, 0.0), &by_place(&nodes), &weirs, &ways)
}

/// Adds a weir node every 16 m between the two ends of `river`, which runs straight at `x` over `span` of y, and returns the
/// node tags: the corridor step holds 10 m of the reach each side of each.
fn with_weirs(
    nodes: &mut Vec<(i64, f64, f64)>,
    river: &mut Vec<i64>,
    x: f64,
    span: (f64, f64),
) -> Vec<(i64, Vec<(&'static str, &'static str)>)> {
    let mut inner: Vec<(f64, i64)> = river
        .iter()
        .filter_map(|id| nodes.iter().find(|n| n.0 == *id).map(|n| (n.2, *id)))
        .collect();
    let mut tags = Vec::new();
    let mut y = span.0 + 16.0;
    let mut id = 9000;
    while y < span.1 - 1.0 {
        if inner.iter().all(|(other, _)| (other - y).abs() > 4.0) {
            nodes.push((id, x, y));
            inner.push((y, id));
            tags.push((id, vec![("waterway", "weir")]));
            id += 1;
        }
        y += 16.0;
    }
    inner.sort_by(|a, b| a.0.total_cmp(&b.0));
    *river = inner.into_iter().map(|(_, id)| id).collect();
    tags
}

/// [`project_water_crest_river`] with the road ending 8 m past the river: no bridge fits, and the road goes over the
/// river on a causeway (water plan Task 7).
pub fn project_water_crest_river_short_end(proj: &Path) -> Project {
    let nodes: Vec<(i64, f64, f64)> = vec![
        (200, 200.0, 600.0),
        (201, 400.0, 600.0),
        (202, 470.0, 600.0),
        (203, 497.0, 600.0),
        (204, 503.0, 600.0),
        (205, 508.0, 600.0),
        (210, 500.0, 250.0),
        (211, 500.0, 450.0),
        (212, 500.0, 650.0),
        (213, 500.0, 850.0),
    ];
    let ways: Vec<DrawnWay<'_>> = vec![
        (
            500,
            vec![200, 201, 202, 203, 204, 205],
            vec![("highway", "tertiary")],
        ),
        (510, vec![210, 211, 212, 213], vec![("waterway", "river")]),
    ];
    write_project(proj, dem_ridge(), &by_place(&nodes), &[], &ways)
}

/// A stream along the crest of a rise [`CREST_M`] high and 50 m across at its foot, and a road across the rise at right
/// angles at y = 600 (review finding I2, fix round 1).
///
/// The road cuts through the crest: the ground at the crossing is `CREST_M` above the flat ground the road comes from,
/// and a road that keeps to a 12 % aim and a 250 m vertical radius cannot follow a crest 12 m wide. Its joint at the
/// crossing then lies below the stream's bank top, which is the crest itself: the water's tie is what holds it there, and
/// measured on this fixture the joint is 2.77 m under the bank top without the tie and 0.03 m above it with the tie.
///
/// The crest falls [`CREST_FALL`] a metre to the south, so the stream has a fall and the reach has a level at the crossing
/// rather than a flat one.
///
/// No railway: the tie has to reach the joint solve with the rail stage off as well (review finding N0, fix round 2), so
/// a test of it wants the plainest build there is.
pub fn project_water_crest(proj: &Path) -> Project {
    let nodes: Vec<(i64, f64, f64)> = vec![
        // the road, west to east across the rise at y = 600, with vertices either side of the stream's line so that a
        // joint lies inside the channel: the crossing itself is where the lines meet, and no node is shared
        (200, 200.0, 600.0),
        (201, 400.0, 600.0),
        (202, 470.0, 600.0),
        (203, 497.0, 600.0),
        (204, 503.0, 600.0),
        (205, 530.0, 600.0),
        (206, 600.0, 600.0),
        (207, 800.0, 600.0),
        // the stream along the crest, from the north down to the south
        (210, 500.0, 250.0),
        (211, 500.0, 450.0),
        (212, 500.0, 650.0),
        (213, 500.0, 850.0),
    ];
    let ways: Vec<DrawnWay<'_>> = vec![
        (
            500,
            vec![200, 201, 202, 203, 204, 205, 206, 207],
            vec![("highway", "tertiary")],
        ),
        (510, vec![210, 211, 212, 213], vec![("waterway", "stream")]),
    ];
    write_project(proj, dem_ridge(), &by_place(&nodes), &[], &ways)
}

/// A river (way 730) from west to east at y = 600, through a ridge [`DEEP_RIDGE_M`] high and 100 m wide: it is held at the
/// level of the ground before the ridge and cut through it (water plan Task 8).
pub fn project_water_deep_cut(proj: &Path) -> Project {
    let nodes: Vec<(i64, f64, f64)> = vec![(300, 200.0, 600.0), (301, 800.0, 600.0)];
    let ways: Vec<DrawnWay<'_>> = vec![(730, vec![300, 301], vec![("waterway", "river")])];
    write_project(
        proj,
        dem_with(-DEEP_RIDGE_M, 100.0),
        &by_place(&nodes),
        &[],
        &ways,
    )
}

/// How high the ridge of [`project_water_deep_cut`] is, in metres.
pub const DEEP_RIDGE_M: f64 = 20.0;

/// A river across the rise of [`dem_ridge`] at right angles, on the crest's own line (review finding N1, fix round 2):
/// the same ground as [`project_water_crest`], with a river 15 m across instead of a stream.
///
/// The river's channel is wider than the crest is flat ([`CREST_FLAT_HALF_M`]), so its water comes down to the lower
/// bank, the flat ground beside the rise, and the carve cuts a trench through it. The trench is the water's ground but
/// not one it holds: it is the cutting a grid build must take from the dug ground.
pub fn project_water_crest_river(proj: &Path) -> Project {
    let nodes: Vec<(i64, f64, f64)> = vec![
        (200, 200.0, 600.0),
        (201, 400.0, 600.0),
        (202, 470.0, 600.0),
        (203, 497.0, 600.0),
        (204, 503.0, 600.0),
        (205, 530.0, 600.0),
        (206, 600.0, 600.0),
        (207, 800.0, 600.0),
        (210, 500.0, 250.0),
        (211, 500.0, 450.0),
        (212, 500.0, 650.0),
        (213, 500.0, 850.0),
    ];
    let ways: Vec<DrawnWay<'_>> = vec![
        (
            500,
            vec![200, 201, 202, 203, 204, 205, 206, 207],
            vec![("highway", "tertiary")],
        ),
        (510, vec![210, 211, 212, 213], vec![("waterway", "river")]),
    ];
    write_project(proj, dem_ridge(), &by_place(&nodes), &[], &ways)
}

/// [`project_water_crest_river`] with the road ending at x = 497, inside the river's bed: a road that stands in a bed
/// without crossing the river, so that no bridge and no causeway is built for it (water plan Task 7).
pub fn project_water_crest_river_dead_end(proj: &Path) -> Project {
    crest_river_dead_end(proj, false)
}

/// [`project_water_crest_river_dead_end`] with its river held by weirs, as [`project_water_rail_pair_dead_end_held`].
pub fn project_water_crest_river_dead_end_held(proj: &Path) -> Project {
    crest_river_dead_end(proj, true)
}

fn crest_river_dead_end(proj: &Path, held: bool) -> Project {
    let mut nodes: Vec<(i64, f64, f64)> = vec![
        (200, 200.0, 600.0),
        (201, 400.0, 600.0),
        (202, 470.0, 600.0),
        (203, 497.0, 600.0),
        (210, 500.0, 250.0),
        (211, 500.0, 450.0),
        (212, 500.0, 650.0),
        (213, 500.0, 850.0),
    ];
    let mut river = vec![210, 211, 212, 213];
    let weirs = if held {
        with_weirs(&mut nodes, &mut river, 500.0, (250.0, 850.0))
    } else {
        Vec::new()
    };
    let ways: Vec<DrawnWay<'_>> = vec![
        (500, vec![200, 201, 202, 203], vec![("highway", "tertiary")]),
        (510, river, vec![("waterway", "river")]),
    ];
    write_project(proj, dem_ridge(), &by_place(&nodes), &weirs, &ways)
}

/// A GeoTIFF of the flat ground of [`dem`] with a rise along x = 500: the crest, [`CREST_M`] above the flat ground and
/// falling [`CREST_FALL`] a metre to the south, flat for [`CREST_FLAT_HALF_M`] m either side of x = 500 and down to the
/// flat ground [`CREST_FOOT_HALF_M`] m from it.
fn dem_ridge() -> Vec<u8> {
    let (west, top, pixel) = (12.96, 47.56, 0.00005);
    let (columns, rows) = (600_u32, 400_u32);
    let mut data = Vec::new();
    for r in 0..rows {
        let lat = top - (f64::from(r) + 0.5) * pixel;
        let y = (CENTRE.0 - lat) * 111_000.0 + MAP_M / 2.0;
        let crest = CREST_M - CREST_FALL * (y - 200.0);
        for c in 0..columns {
            let lon = west + (f64::from(c) + 0.5) * pixel;
            let x = (lon - CENTRE.1) * 75_100.0 + MAP_M / 2.0;
            let from_crest = (x - 500.0).abs();
            let rise = if from_crest <= CREST_FLAT_HALF_M {
                crest
            } else if from_crest <= CREST_FOOT_HALF_M {
                crest
                    * (1.0
                        - (from_crest - CREST_FLAT_HALF_M)
                            / (CREST_FOOT_HALF_M - CREST_FLAT_HALF_M))
            } else {
                0.0
            };
            data.push(FLAT_M + rise as f32);
        }
    }
    tiff_of(&data, columns, rows, west, top, pixel)
}

/// How far the held road of [`kept_road_project`] is drawn from the track, in metres.
pub const KEPT_ROAD_GAP_M: f64 = 3.0;

/// A fixture of the corridor step's rail pass: a straight single track from (200, 150) to (200, 750), and [`KEPT_ROAD_GAP_M`]
/// beside it a road held by `naves:keep=yes` through `edits/ways.toml` (the way reader keeps a fixed list of the extract's
/// tags, so a hand-made road reaches the graph through the edits, as the editor writes it).
///
/// With `both` a second held road runs as far on the other side of the track: the track has no room to move into and what
/// the run lacks stays reported.
pub fn kept_road_project(proj: &Path, both: bool) -> Project {
    let mut nodes: Vec<(i64, f64, f64)> = vec![(100, 200.0, 150.0), (110, 200.0, 750.0)];
    let mut ways: Vec<DrawnWay<'_>> = vec![(100, vec![100, 110], vec![("railway", "rail")])];
    let mut kept: Vec<(i64, Vec<i64>)> = Vec::new();
    for (way, x) in [
        (101, 200.0 + KEPT_ROAD_GAP_M),
        (102, 200.0 - KEPT_ROAD_GAP_M),
    ] {
        if way == 102 && !both {
            continue;
        }
        let [from, to] = [way * 10, way * 10 + 1];
        nodes.extend([(from, x, 150.0), (to, x, 750.0)]);
        let refs = vec![from, to];
        ways.push((
            way,
            refs.clone(),
            vec![("highway", "track"), ("tracktype", "grade1")],
        ));
        kept.push((way, refs));
    }
    let p = write_project(proj, dem(), &by_place(&nodes), &[], &ways);
    keep_ways(proj, &kept);
    p
}

/// A map with no track in use: two roads (ways 110 and 111) drawn side by side, closer than their room, and
/// with `trackbed` an abandoned railway (way 112) between them.
pub fn unrailed_project(proj: &Path, trackbed: bool) -> Project {
    let nodes = [
        (1100, 200.0, 150.0),
        (1101, 200.0, 750.0),
        (1110, 209.0, 150.0),
        (1111, 209.0, 750.0),
        (1120, 204.5, 150.0),
        (1121, 204.5, 750.0),
    ];
    let mut ways: Vec<DrawnWay<'_>> = vec![
        (110, vec![1100, 1101], vec![("highway", "secondary")]),
        (111, vec![1110, 1111], vec![("highway", "secondary")]),
    ];
    if trackbed {
        ways.push((112, vec![1120, 1121], vec![("railway", "abandoned")]));
    }
    write_project(proj, dem(), &by_place(&nodes), &[], &ways)
}

/// A track (way 180) that runs 200 m of its line 6 m from the centre of a river 46 m wide (way 181): a channel that wide
/// needs 29.8 m of room to a 6 m track's edge, and a road is moved 20 m at most, so the track can never be got out of the
/// bed. The corridor step cuts it out of the bed (spec 5.5, plan Task 15). A second track (way 182) round it keeps the road
/// network in one piece.
pub fn bed_track_project(proj: &Path) -> Project {
    let nodes: Vec<(i64, f64, f64)> = vec![
        // the river, 46 m wide, along y = 300
        (1700, 50.0, 300.0),
        (1701, 950.0, 300.0),
        // the track: down to 6 m from the river's centre, 200 m along it, and up again
        (1710, 300.0, 400.0),
        (1711, 300.0, 306.0),
        (1712, 500.0, 306.0),
        (1713, 500.0, 400.0),
        // the way round: from its one end to its other, far from the river
        (1720, 300.0, 500.0),
        (1721, 500.0, 500.0),
    ];
    let ways: Vec<DrawnWay<'_>> = vec![
        (
            180,
            vec![1710, 1711, 1712, 1713],
            vec![("highway", "track"), ("tracktype", "grade1")],
        ),
        (
            181,
            vec![1700, 1701],
            vec![("waterway", "river"), ("width", "46")],
        ),
        (
            182,
            vec![1710, 1720, 1721, 1713],
            vec![("highway", "track"), ("tracktype", "grade2")],
        ),
    ];
    write_project(proj, dem(), &by_place(&nodes), &[], &ways)
}

/// A straight single track from (200, 150) to (200, 750) and a 12 m road (way 191) 5 m from it, on ground that rises by a
/// metre for each metre to the east: the road gives the track its room and is moved onto ground far above it, so the cut
/// the move costs is large (spec 5.5, `corridor_earthwork_large`).
pub fn sloped_corridor_project(proj: &Path) -> Project {
    let nodes: Vec<(i64, f64, f64)> = vec![
        (1800, 200.0, 150.0),
        (1801, 200.0, 750.0),
        (1810, 205.0, 150.0),
        (1811, 205.0, 750.0),
    ];
    let ways: Vec<DrawnWay<'_>> = vec![
        (190, vec![1800, 1801], vec![("railway", "rail")]),
        (191, vec![1810, 1811], vec![("highway", "primary")]),
    ];
    write_project(proj, dem_sloped(0.0, 1.0), &by_place(&nodes), &[], &ways)
}

/// [`kept_road_project`] with a chain of roads that leads away from the end of the held road: way 104 goes on from its end
/// (node 1011) to (600, 360), way 105 from there to (900, 360) and way 106 on to (900, 700). Way 104 starts beside the
/// track, so it and the road that shares its far node (105) are in the track's neighbourhood; 106 is one road further. All of
/// them are in one group of the corridor step.
pub fn far_road_project(proj: &Path) -> Project {
    let nodes: Vec<(i64, f64, f64)> = vec![
        (100, 200.0, 150.0),
        (110, 200.0, 750.0),
        (1010, 200.0 + KEPT_ROAD_GAP_M, 150.0),
        (1011, 200.0 + KEPT_ROAD_GAP_M, 360.0),
        (1040, 600.0, 360.0),
        (1050, 900.0, 360.0),
        (1060, 900.0, 700.0),
    ];
    let ways: Vec<DrawnWay<'_>> = vec![
        (100, vec![100, 110], vec![("railway", "rail")]),
        (
            101,
            vec![1010, 1011],
            vec![("highway", "track"), ("tracktype", "grade1")],
        ),
        (
            104,
            vec![1011, 1040],
            vec![("highway", "track"), ("tracktype", "grade2")],
        ),
        (105, vec![1040, 1050], vec![("highway", "residential")]),
        (106, vec![1050, 1060], vec![("highway", "primary")]),
    ];
    let p = write_project(proj, dem(), &by_place(&nodes), &[], &ways);
    keep_ways(proj, &[(101, vec![1010, 1011])]);
    p
}

/// A fixture of the corridor step's rail pass where the railway is two stretches: a straight track from (200, 150) to
/// (200, 450) and on from there to (200, 750) as double track (a degree-2 node where an attribute changes ends a stretch),
/// with one held road [`KEPT_ROAD_GAP_M`] beside the first stretch only (it ends at y = 360, 90 m short of the join). The railway
/// moves as a whole: the second stretch, which has no neighbour of its own, goes with the first, and the join at (200, 450)
/// stays closed.
pub fn rail_chain_project(proj: &Path) -> Project {
    let nodes: Vec<(i64, f64, f64)> = vec![
        (100, 200.0, 150.0),
        (101, 200.0, 450.0),
        (102, 200.0, 750.0),
        (110, 200.0 + KEPT_ROAD_GAP_M, 150.0),
        (111, 200.0 + KEPT_ROAD_GAP_M, 360.0),
    ];
    let ways: Vec<DrawnWay<'_>> = vec![
        (100, vec![100, 101], vec![("railway", "rail")]),
        (
            101,
            vec![101, 102],
            vec![("railway", "rail"), ("tracks", "2")],
        ),
        (
            103,
            vec![110, 111],
            vec![("highway", "track"), ("tracktype", "grade1")],
        ),
    ];
    let p = write_project(proj, dem(), &by_place(&nodes), &[], &ways);
    keep_ways(proj, &[(103, vec![110, 111])]);
    p
}

/// The x of the second track of [`two_kept_roads_project`], in map metres: far enough from the first that the two are no
/// neighbours and their groups are solved on their own.
pub const SECOND_TRACK_X_M: f64 = 700.0;

/// [`kept_road_project`] twice: the single track at x = 200 with its held road, and the same again at [`SECOND_TRACK_X_M`]
/// (ways 200 and 201). Two groups of the corridor step both need their railway to move.
pub fn two_kept_roads_project(proj: &Path) -> Project {
    let mut nodes: Vec<(i64, f64, f64)> = Vec::new();
    let mut ways: Vec<DrawnWay<'_>> = Vec::new();
    let mut kept: Vec<(i64, Vec<i64>)> = Vec::new();
    for (rail_way, x) in [(100_i64, 200.0), (200, SECOND_TRACK_X_M)] {
        let road_way = rail_way + 1;
        let [rail_from, rail_to] = [rail_way * 10, rail_way * 10 + 1];
        let [road_from, road_to] = [road_way * 10, road_way * 10 + 1];
        nodes.extend([
            (rail_from, x, 150.0),
            (rail_to, x, 750.0),
            (road_from, x + KEPT_ROAD_GAP_M, 150.0),
            (road_to, x + KEPT_ROAD_GAP_M, 750.0),
        ]);
        let road = vec![road_from, road_to];
        ways.push((
            rail_way,
            vec![rail_from, rail_to],
            vec![("railway", "rail")],
        ));
        ways.push((
            road_way,
            road.clone(),
            vec![("highway", "track"), ("tracktype", "grade1")],
        ));
        kept.push((road_way, road));
    }
    let p = write_project(proj, dem(), &by_place(&nodes), &[], &ways);
    keep_ways(proj, &kept);
    p
}

/// A single track from (200, 150) to (200, 750) whose inner node 1001 at (200, 300) is tagged `railway=level_crossing`, the
/// road of that crossing (way 122) through that very node from (194, 300) to (208, 300), and a primary road (way 121) 6 m
/// beside the track from (206, 330) to (206, 700): the road is moved away from the track, and the run it is moved over ends
/// 30 m from the crossing.
pub fn level_crossing_project(proj: &Path) -> Project {
    let nodes: Vec<(i64, f64, f64)> = vec![
        (1000, 200.0, 150.0),
        (1001, 200.0, 300.0),
        (1002, 200.0, 750.0),
        (1010, 206.0, 330.0),
        (1011, 206.0, 700.0),
        (1020, 194.0, 300.0),
        (1021, 208.0, 300.0),
    ];
    let node_tags: Vec<(i64, Vec<(&str, &str)>)> =
        vec![(1001, vec![("railway", "level_crossing")])];
    let ways: Vec<DrawnWay<'_>> = vec![
        (120, vec![1000, 1001, 1002], vec![("railway", "rail")]),
        (121, vec![1010, 1011], vec![("highway", "primary")]),
        (
            122,
            vec![1020, 1001, 1021],
            vec![("highway", "residential")],
        ),
    ];
    write_project(proj, dem(), &by_place(&nodes), &node_tags, &ways)
}

/// A single track from (200, 150) to (200, 750) with a signal on its inner node 1101 at (200, 450), and the held road of
/// [`kept_road_project`] beside it: the corridor step's second pass moves the track, so the signal is only found on the line
/// of OpenStreetMap.
pub fn signal_project(proj: &Path) -> Project {
    let nodes: Vec<(i64, f64, f64)> = vec![
        (1100, 200.0, 150.0),
        (1101, 200.0, 450.0),
        (1102, 200.0, 750.0),
        (1110, 200.0 + KEPT_ROAD_GAP_M, 150.0),
        (1111, 200.0 + KEPT_ROAD_GAP_M, 750.0),
    ];
    let node_tags: Vec<(i64, Vec<(&str, &str)>)> = vec![(1101, vec![("railway", "signal")])];
    let ways: Vec<DrawnWay<'_>> = vec![
        (130, vec![1100, 1101, 1102], vec![("railway", "rail")]),
        (
            131,
            vec![1110, 1111],
            vec![("highway", "track"), ("tracktype", "grade1")],
        ),
    ];
    let p = write_project(proj, dem(), &by_place(&nodes), &node_tags, &ways);
    keep_ways(proj, &[(131, vec![1110, 1111])]);
    p
}

/// Adds the ways and nodes of one layout of [`two_tracks_project`] to `nodes` and `ways`, with the track at `x` and the ways
/// and nodes numbered from `n`: the single track (way `140 + n`), the held road beside it (way `141 + n`), a bridge's track
/// 4 m on its other side (way `142 + n`) and the lane at the track's south end (way `143 + n`), which keeps that end where it
/// is drawn. The held road is returned, for `keep_ways`.
fn two_tracks_at(
    nodes: &mut Vec<(i64, f64, f64)>,
    ways: &mut Vec<DrawnWay<'static>>,
    x: f64,
    n: i64,
) -> (i64, Vec<i64>) {
    let at = |k: i64| 1200 + 10 * n + k;
    let [track, kept, bridge, lane] = [0, 1, 2, 3].map(|k| 140 + n + k);
    nodes.extend([
        (at(0), x, 150.0),
        (at(2), x, 750.0),
        (at(10), x + KEPT_ROAD_GAP_M, 150.0),
        (at(11), x + KEPT_ROAD_GAP_M, 750.0),
        (at(20), x - 4.0, 150.0),
        (at(21), x - 4.0, 750.0),
        (at(30), x - 50.0, 150.0),
    ]);
    let held = vec![at(10), at(11)];
    ways.extend([
        (track, vec![at(0), at(2)], vec![("railway", "rail")]),
        (
            kept,
            held.clone(),
            vec![("highway", "track"), ("tracktype", "grade1")],
        ),
        (
            bridge,
            vec![at(20), at(21)],
            vec![("railway", "rail"), ("bridge", "yes"), ("layer", "1")],
        ),
        (lane, vec![at(30), at(0)], vec![("highway", "residential")]),
    ]);
    (kept, held)
}

/// [`kept_road_project`] with a bridge's track 4 m on the other side of the first (way 142): a bridge is held where it is, the
/// railway is moved away from the held road and would cross that track on the way (spec 5.2: the step may not make a
/// crossing). The lane at the south end of the track (way 143) keeps that end where it is drawn, so the track is not moved as
/// one straight shift and really does lean across the bridge's track.
pub fn two_tracks_project(proj: &Path) -> Project {
    let mut nodes: Vec<(i64, f64, f64)> = Vec::new();
    let mut ways: Vec<DrawnWay<'static>> = Vec::new();
    let kept = two_tracks_at(&mut nodes, &mut ways, 200.0, 0);
    let p = write_project(proj, dem(), &by_place(&nodes), &[], &ways);
    keep_ways(proj, &[kept]);
    p
}

/// [`two_tracks_project`] twice, the second at [`SECOND_TRACK_X_M`] (ways 150 to 153): two groups whose move would each make a
/// crossing, so that the build has two moves to give back.
pub fn two_reverted_groups_project(proj: &Path) -> Project {
    let mut nodes: Vec<(i64, f64, f64)> = Vec::new();
    let mut ways: Vec<DrawnWay<'static>> = Vec::new();
    let mut kept: Vec<(i64, Vec<i64>)> = Vec::new();
    for (x, n) in [(200.0, 0_i64), (SECOND_TRACK_X_M, 10)] {
        kept.push(two_tracks_at(&mut nodes, &mut ways, x, n));
    }
    let p = write_project(proj, dem(), &by_place(&nodes), &[], &ways);
    keep_ways(proj, &kept);
    p
}

/// [`two_tracks_project`] with the parts of the mover and of the obstacle swapped, so that the first pass moves it: a road (way
/// 161) with the held road of [`kept_road_project`] beside it (way 162) and a bridge's track 4 m on its other side (way 160),
/// and a railway stub (way 163) that shares the road's south end, so that the road cannot shift as one straight line and really
/// leans across the bridge's track. A railway is held in the first pass and a road is not, so the crossing is made there.
pub fn leaning_road_project(proj: &Path) -> Project {
    let nodes: Vec<(i64, f64, f64)> = vec![
        (1600, 200.0, 150.0),
        (1602, 200.0, 750.0),
        (1610, 200.0 + KEPT_ROAD_GAP_M, 150.0),
        (1611, 200.0 + KEPT_ROAD_GAP_M, 750.0),
        (1620, 196.0, 150.0),
        (1621, 196.0, 750.0),
        (1630, 150.0, 150.0),
    ];
    let ways: Vec<DrawnWay<'_>> = vec![
        (
            160,
            vec![1620, 1621],
            vec![("railway", "rail"), ("bridge", "yes"), ("layer", "1")],
        ),
        (161, vec![1600, 1602], vec![("highway", "secondary")]),
        (
            162,
            vec![1610, 1611],
            vec![("highway", "track"), ("tracktype", "grade1")],
        ),
        (163, vec![1630, 1600], vec![("railway", "rail")]),
    ];
    let p = write_project(proj, dem(), &by_place(&nodes), &[], &ways);
    keep_ways(proj, &[(162, vec![1610, 1611])]);
    p
}

/// A straight single track from (200, 150) to (200, 750), a primary road (way 211) 5 m from it, and an abandoned line (way
/// 212, a trackbed) that runs from (230, 150) to (209, 750): on the far side of the road, 9 m from the track at its near end.
///
/// The track needs more room than the road has, so the road is moved east; where it goes it must not go across the trackbed,
/// which lies east of it at the start and at x = 214 at y = 607. A step that does not see the trackbed makes the crossing.
pub fn trackbed_beside_road_project(proj: &Path) -> Project {
    let nodes: Vec<(i64, f64, f64)> = vec![
        (2100, 200.0, 150.0),
        (2101, 200.0, 750.0),
        (2110, 205.0, 150.0),
        (2111, 205.0, 750.0),
        (2120, 230.0, 150.0),
        (2121, 209.0, 750.0),
    ];
    let ways: Vec<DrawnWay<'_>> = vec![
        (210, vec![2100, 2101], vec![("railway", "rail")]),
        (211, vec![2110, 2111], vec![("highway", "primary")]),
        (212, vec![2120, 2121], vec![("railway", "abandoned")]),
    ];
    write_project(proj, dem(), &by_place(&nodes), &[], &ways)
}

/// A single track from (200, 150) to (200, 750) and an abandoned line (way 222, a trackbed) 4 m beside it, with no road: a trackbed
/// asks nothing of a track (spec 5.2), so the step has nothing to do. A road far away (way 223) is what makes the step run.
pub fn trackbed_beside_track_project(proj: &Path) -> Project {
    let nodes: Vec<(i64, f64, f64)> = vec![
        (2200, 200.0, 150.0),
        (2201, 200.0, 750.0),
        (2210, 204.0, 150.0),
        (2211, 204.0, 750.0),
        (2220, 600.0, 150.0),
        (2221, 600.0, 750.0),
    ];
    let ways: Vec<DrawnWay<'_>> = vec![
        (221, vec![2200, 2201], vec![("railway", "rail")]),
        (222, vec![2210, 2211], vec![("railway", "abandoned")]),
        (223, vec![2220, 2221], vec![("highway", "primary")]),
    ];
    write_project(proj, dem(), &by_place(&nodes), &[], &ways)
}

/// An abandoned line of two ways, the second (way 232) a bridge (`bridge=yes`) that goes on from the end of the first (way
/// 231) at (200, 450), and a primary road (way 233) across the first 20 m before that end: no bridge is built over a trackbed
/// (`rail_bridge_not_built`), so nothing leads up to one.
pub fn trackbed_bridge_project(proj: &Path) -> Project {
    let nodes: Vec<(i64, f64, f64)> = vec![
        (2300, 200.0, 150.0),
        (2301, 200.0, 450.0),
        (2302, 200.0, 600.0),
        (2310, 201.0, 350.0),
        (2311, 201.0, 445.0),
        (2312, 120.0, 445.0),
        (2320, 330.0, 150.0),
        (2321, 330.0, 600.0),
    ];
    let ways: Vec<DrawnWay<'_>> = vec![
        (231, vec![2300, 2301], vec![("railway", "abandoned")]),
        (
            232,
            vec![2301, 2302],
            vec![("railway", "abandoned"), ("bridge", "yes")],
        ),
        (233, vec![2310, 2311, 2312], vec![("highway", "primary")]),
        // a track far off: the corridor step runs only where there is one
        (234, vec![2320, 2321], vec![("railway", "rail")]),
    ];
    write_project(proj, dem(), &by_place(&nodes), &[], &ways)
}

/// `nodes` with their places in map metres turned into a latitude and a longitude around [`CENTRE`].
fn by_place(nodes: &[(i64, f64, f64)]) -> Vec<(i64, f64, f64)> {
    nodes
        .iter()
        .map(|&(id, x, y)| (id, lat_of(y), lon_of(x)))
        .collect()
}

/// Writes `edits/ways.toml` of `proj`, tagging each of `ways` `naves:keep=yes` as the editor would: the tags and the nodes of
/// the way as the edit leaves them, the road staying where it is drawn (spec 5.2).
fn keep_ways(proj: &Path, ways: &[(i64, Vec<i64>)]) {
    let mut edits = WayEdits::default();
    for (way, nodes) in ways {
        edits.ways.push(WayEdit {
            id: ElementId::Osm(*way),
            action: WayAction::Modify,
            tags: [
                ("highway", "track"),
                ("tracktype", "grade1"),
                ("naves:keep", "yes"),
            ]
            .into_iter()
            .map(|(key, value)| (key.to_owned(), value.to_owned()))
            .collect(),
            nodes: nodes.iter().map(|&n| ElementId::Osm(n)).collect(),
            base: None,
            by: By::User,
        });
    }
    edits.save(proj).unwrap();
}

/// Sets the modification time of `path` to one fixed time: the import records an extract's time in the project, and
/// `build/report.json` tells it, so two copies of a fixture written a second apart would build differently.
pub fn pin_time(path: &Path) {
    let fixed = std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_hours(500_000);
    std::fs::File::options()
        .write(true)
        .open(path)
        .unwrap()
        .set_times(std::fs::FileTimes::new().set_modified(fixed))
        .unwrap();
}

/// The rail fixture of [`project_full`] with the corridor's ways: a tertiary road 2 m from the double track, a T
/// junction on it, a level crossing at its far end and a track that ends under it.
pub fn corridor_project(proj: &Path) -> Project {
    project_full(
        proj,
        Ways {
            rail: true,
            corridor: true,
            water: false,
            road: true,
            short: false,
            beside: false,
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

/// [`corridor_project`] with its road beside the track made by hand: a way tagged `naves:keep=yes`, which is written in
/// `edits/ways.toml` — the way reader keeps a fixed list of the extract's tags, so a hand-made road reaches the graph through
/// the edits, as the editor writes it. Every member that is short of the track is then held.
pub fn corridor_kept_project(proj: &Path) -> Project {
    let p = corridor_project(proj);
    let mut edits = WayEdits::default();
    edits.ways.push(WayEdit {
        id: ElementId::Osm(50),
        action: WayAction::Modify,
        tags: [("highway", "primary"), ("naves:keep", "yes")]
            .into_iter()
            .map(|(key, value)| (key.to_owned(), value.to_owned()))
            .collect(),
        nodes: [190, 191, 192].into_iter().map(ElementId::Osm).collect(),
        base: None,
        by: By::User,
    });
    edits.save(proj).unwrap();
    p
}

pub fn quiet(_: &str) {}

pub fn setup() -> (tempfile::TempDir, FakeEnv, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let env = FakeEnv::new(&dir.path().join("fake")).unwrap();
    let proj = dir.path().join("proj");
    std::fs::create_dir_all(&proj).unwrap();
    (dir, env, proj)
}

pub fn stages(rail: bool) -> Stages {
    Stages {
        rail,
        ..Stages::NO_PLANTS
    }
}

/// The golden text of a generation: one line per object (`id model x y z yaw pitch scale`, the position and the height in
/// map metres to the millimetre, the yaw and the pitch as degrees to 0.001 with the pitch nose up), then one line per
/// finding (`rule id message`: the rule's variant, its id and the message), then the warnings, sorted, so that a change
/// to what a build makes, where it stands or what it finds shows line by line.
pub fn golden_text(out: &Generated) -> String {
    use std::fmt::Write as _;
    let mut text = String::new();
    for ((object, height), pitch) in out.objects.iter().zip(&out.heights).zip(&out.pitches) {
        let id = object
            .id
            .as_ref()
            .map_or_else(|| "-".to_string(), ToString::to_string);
        writeln!(
            text,
            "{id} {} {} {} {} {} {} {}",
            object.model,
            fixed3(object.x),
            fixed3(object.y),
            fixed3(f64::from(*height)),
            fixed3(object.yaw.to_degrees()),
            fixed3(pitch.to_degrees()),
            fixed3(object.scale)
        )
        .unwrap();
    }
    for violation in &out.violations {
        writeln!(
            text,
            "{:?} {} {}",
            violation.rule,
            violation.rule.id(),
            violation.message
        )
        .unwrap();
    }
    let mut warnings: Vec<&str> = out.warnings.iter().map(String::as_str).collect();
    warnings.sort_unstable();
    for warning in warnings {
        writeln!(text, "{warning}").unwrap();
    }
    text
}

/// `value` to three decimals, with a value that rounds to zero written `0.000` whatever its sign.
fn fixed3(value: f64) -> String {
    let text = format!("{value:.3}");
    if text == "-0.000" {
        "0.000".to_owned()
    } else {
        text
    }
}

/// Asserts that `text` is what the golden `tests/data/<file>` holds. `NAVES_BLESS=1` writes it instead; the diff that
/// leaves is the build's output, so read it.
pub fn assert_golden(file: &str, text: &str) {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/data")
        .join(file);
    if std::env::var_os("NAVES_BLESS").is_some_and(|v| v == "1") {
        std::fs::write(&path, text).unwrap();
        return;
    }
    let want = std::fs::read_to_string(&path).unwrap_or_default();
    assert!(
        !want.is_empty(),
        "{}: no golden there; NAVES_BLESS=1 writes it from this build",
        path.display()
    );
    let difference = golden_difference(&want, text);
    assert!(
        difference.is_none(),
        "{}: {} (NAVES_BLESS=1 rewrites the golden)",
        path.display(),
        difference.unwrap_or_default()
    );
}

/// Where the text `built` differs from the golden `want`, or `None`: the lines are compared piece by piece, and a figure
/// with decimals may be one unit of its last decimal away, since one on a rounding edge rounds the other way with another
/// libm. Words, whole numbers and the number of decimals are compared exactly.
pub fn golden_difference(want: &str, built: &str) -> Option<String> {
    let line = want
        .lines()
        .zip(built.lines())
        .position(|(golden, build)| !same_line(golden, build));
    match line {
        Some(line) => Some(format!(
            "line {} differs\n  golden: {:?}\n  build:  {:?}",
            line + 1,
            want.lines().nth(line).unwrap_or(""),
            built.lines().nth(line).unwrap_or("")
        )),
        None => (want.lines().count() != built.lines().count()).then(|| {
            format!(
                "the golden has {} lines, the build {}",
                want.lines().count(),
                built.lines().count()
            )
        }),
    }
}

fn same_line(golden: &str, built: &str) -> bool {
    let (mut golden, mut built) = (golden, built);
    loop {
        // the words up to the next figure, with a figure's sign
        let (words, rest) = golden.split_at(figure_start(golden));
        let (built_words, built_rest) = built.split_at(figure_start(built));
        if words != built_words {
            return false;
        }
        let (figure, after) = rest.split_at(figure_len(rest));
        let (built_figure, built_after) = built_rest.split_at(figure_len(built_rest));
        if !same_figure(figure, built_figure) {
            return false;
        }
        if after.is_empty() && built_after.is_empty() {
            return true;
        }
        (golden, built) = (after, built_after);
    }
}

/// Where the next figure of `text` starts: its first digit, or the minus sign in front of it that follows no digit.
fn figure_start(text: &str) -> usize {
    let bytes = text.as_bytes();
    let Some(digit) = bytes.iter().position(u8::is_ascii_digit) else {
        return text.len();
    };
    let at = |index: Option<usize>| index.and_then(|i| bytes.get(i)).copied();
    let sign = digit.checked_sub(1);
    let before = sign.and_then(|s| s.checked_sub(1));
    match sign {
        Some(sign)
            if at(Some(sign)) == Some(b'-')
                && !at(before).is_some_and(|b| b.is_ascii_alphanumeric()) =>
        {
            sign
        }
        _ => digit,
    }
}

/// The length of the figure at the start of `text`: a sign, digits and one point followed by digits.
fn figure_len(text: &str) -> usize {
    let bytes = text.as_bytes();
    let digits = |from: usize| {
        bytes
            .iter()
            .skip(from)
            .take_while(|b| b.is_ascii_digit())
            .count()
    };
    let mut end = usize::from(bytes.first() == Some(&b'-'));
    end += digits(end);
    if bytes.get(end) == Some(&b'.') && bytes.get(end + 1).is_some_and(u8::is_ascii_digit) {
        end += 1;
        end += digits(end);
    }
    end
}

fn same_figure(golden: &str, built: &str) -> bool {
    let decimals = |figure: &str| figure.split_once('.').map(|(_, after)| after.len());
    let unit = match (decimals(golden), decimals(built)) {
        (Some(a), Some(b)) if a == b => 10f64.powi(-i32::try_from(a).unwrap_or(0)),
        _ => return golden == built,
    };
    golden
        .parse::<f64>()
        .ok()
        .zip(built.parse::<f64>().ok())
        .is_some_and(|(a, b)| (a - b).abs() <= unit * 1.5)
}

/// Every file under `root`, relative path and bytes, sorted by path.
pub fn tree(root: &Path) -> Vec<(String, Vec<u8>)> {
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

pub fn copy_dir(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for entry in std::fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        std::fs::copy(entry.path(), to.join(entry.file_name())).unwrap();
    }
}

/// The side of a block of [`height_sums`], in samples.
const HEIGHT_BLOCK: usize = 32;

/// The terrain heights by value: the sum of each block of [`HEIGHT_BLOCK`] samples squared, in metres, one line for each. A
/// digest says only that a height differs; this says where and by how much, and its one unit of tolerance
/// ([`golden_difference`]) is a centimetre over a block, more than the rounding of its samples adds up to.
pub fn height_sums(map: &Heightmap) -> String {
    use std::fmt::Write as _;
    let size = usize::try_from(map.size).unwrap();
    let mut text = String::new();
    for row in (0..size).step_by(HEIGHT_BLOCK) {
        for col in (0..size).step_by(HEIGHT_BLOCK) {
            let sum: f64 = (row..(row + HEIGHT_BLOCK).min(size))
                .flat_map(|r| (col..(col + HEIGHT_BLOCK).min(size)).map(move |c| r * size + c))
                .filter_map(|index| map.h.get(index).copied().map(f64::from))
                .sum();
            writeln!(text, "heights {col} {row} {sum:.2}").unwrap();
        }
    }
    text
}

/// The digests of everything a generation and a build of it make, as one text of `what sha256` lines: the heightmap's
/// samples, the surface grid's classes, edges and edited bits, and every file the build writes, in name order. What a
/// stage that is off must leave byte for byte as it is, where the objects, the findings and the warnings of
/// [`golden_text`] are not enough (review finding I1: a channel carved or a lake flattened with the water stage off
/// moves no object and changes no warning, and a golden of the objects would not see it).
///
/// The build's `report.json` is hashed whole, its `osm` key — the input inventory — included: it is the same on the
/// commit the goldens were blessed on and on this one, so it says something about the build (the rail identity test
/// leaves it out, because its two projects have different inputs). The signing keys and the tools' own logs are left
/// out: they differ per run and are not the build's own work. `build` runs the build of `proj` itself, so the caller
/// gives the generation it already made and the stages both were made with.
pub fn build_digests(out: &Generated, proj: &Path, env: &FakeEnv, build_stages: Stages) -> String {
    use std::fmt::Write as _;

    use sha2::{Digest, Sha256};
    let mut text = String::new();
    let hex = |digest: &[u8]| {
        digest.iter().fold(String::new(), |mut s, byte| {
            write!(s, "{byte:02x}").unwrap();
            s
        })
    };
    let mut heights = Sha256::new();
    for sample in &out.heightmap.h {
        heights.update(sample.to_le_bytes());
    }
    writeln!(text, "heightmap {}", hex(&heights.finalize())).unwrap();
    let mut surfaces = Sha256::new();
    let cells = usize::try_from(out.surfaces.size).unwrap_or(0).pow(2);
    for index in 0..cells {
        let class = out.surfaces.class_of(index).map_or("", |c| c.id());
        surfaces.update(class.as_bytes());
        surfaces.update([
            out.surfaces.edge_of(index),
            u8::from(out.surfaces.is_edited(index)),
        ]);
    }
    writeln!(text, "surfaces {}", hex(&surfaces.finalize())).unwrap();
    naves_export::build::build_with(proj, &env.tools(), build_stages, &quiet).unwrap();
    for (name, bytes) in tree(&proj.join("build")) {
        let signed = Path::new(&name).extension().is_some_and(|extension| {
            extension.eq_ignore_ascii_case("bisign") || extension.eq_ignore_ascii_case("bikey")
        });
        if name.starts_with("logs/") || signed {
            continue;
        }
        let bytes = if name == "report.json" {
            // the report is hashed as it is written, with its keys in sorted order by this crate: the order the parsed
            // map happens to keep is another crate's choice (`serde_json`'s `preserve_order`, which a whole-workspace
            // test build turns on), and it is not part of what the build wrote
            let report: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
            let mut canonical = Vec::new();
            sorted_json(&report, &mut canonical);
            canonical
        } else {
            bytes
        };
        let mut file = Sha256::new();
        file.update(&bytes);
        writeln!(text, "{name} {}", hex(&file.finalize())).unwrap();
    }
    text
}

/// `value` as JSON bytes with the keys of every object in sorted order.
///
/// The order the map `serde_json` parses into keeps depends on its `preserve_order` feature, which another crate of the
/// workspace turns on for the tests of the whole workspace: the same report would then hash differently under
/// `cargo test -p naves-export` and `cargo test --workspace`. Sorting the keys here makes the digest the bytes of the
/// build, not the order they happen to be kept in — the build writes them sorted in the first place (`sorted_keys` in
/// `build.rs`).
fn sorted_json(value: &serde_json::Value, out: &mut Vec<u8>) {
    use serde_json::Value;
    match value {
        Value::Object(map) => {
            let mut keys: Vec<&String> = map.keys().collect();
            keys.sort();
            out.push(b'{');
            for (i, key) in keys.into_iter().enumerate() {
                if i > 0 {
                    out.push(b',');
                }
                out.extend_from_slice(serde_json::to_string(key).unwrap().as_bytes());
                out.push(b':');
                if let Some(child) = map.get(key) {
                    sorted_json(child, out);
                }
            }
            out.push(b'}');
        }
        Value::Array(items) => {
            out.push(b'[');
            for (i, item) in items.iter().enumerate() {
                if i > 0 {
                    out.push(b',');
                }
                sorted_json(item, out);
            }
            out.push(b']');
        }
        other => out.extend_from_slice(&serde_json::to_vec(other).unwrap()),
    }
}

/// Two dispatchers that live as long as the test process (see [`with_subscriber`]).
static KEPT_DISPATCHERS: LazyLock<[Dispatch; 2]> =
    LazyLock::new(|| [(); 2].map(|()| Dispatch::new(NoSubscriber::default())));

/// Runs `f` under `subscriber`, which sees every span and event of `f` whatever the other tests of the process do.
///
/// With one dispatcher in the process, `tracing` asks only the thread that meets a span first whether anyone wants it: a
/// test that builds without a subscriber beside this one would switch the span off for all threads. With more than one it
/// asks them all, so two are kept.
pub fn with_subscriber<S, F, R>(subscriber: S, f: F) -> R
where
    S: Subscriber + Send + Sync + 'static,
    F: FnOnce() -> R,
{
    LazyLock::force(&KEPT_DISPATCHERS);
    tracing::subscriber::with_default(subscriber, f)
}

/// Runs `f` under a subscriber that keeps the message of every event it sees, and gives what `f` returned with those
/// messages in the order they were given: what a test that checks a warning was given, and how often, reads.
pub fn capture_events<F: FnOnce() -> R, R>(f: F) -> (R, Vec<String>) {
    let seen = Arc::new(Mutex::new(Vec::new()));
    let subscriber = Registry::default().with(KeepMessages(Arc::clone(&seen)));
    let out = with_subscriber(subscriber, f);
    let messages = seen.lock().map(|seen| seen.clone()).unwrap_or_default();
    (out, messages)
}

/// The layer of [`capture_events`]: the message of every event, its fields after it as `name=value`.
struct KeepMessages(Arc<Mutex<Vec<String>>>);

impl<S: Subscriber> Layer<S> for KeepMessages {
    fn on_event(&self, event: &Event<'_>, _: Context<'_, S>) {
        let mut text = String::new();
        event.record(&mut Message(&mut text));
        if let Ok(mut seen) = self.0.lock() {
            seen.push(text);
        }
    }
}

/// The visitor of [`KeepMessages`]: the `message` field of an event first, then its other fields.
struct Message<'a>(&'a mut String);

impl Visit for Message<'_> {
    fn record_str(&mut self, field: &Field, value: &str) {
        self.field(field.name(), value);
    }

    fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
        self.field(field.name(), &format!("{value:?}"));
    }
}

impl Message<'_> {
    /// Adds the field `name` with `value`: the message itself as it stands, every other field after it as `name=value`.
    fn field(&mut self, name: &str, value: &str) {
        if name == "message" {
            self.0.push_str(value);
        } else {
            self.0.push(' ');
            self.0.push_str(name);
            self.0.push('=');
            self.0.push_str(value);
        }
    }
}

/// A project on flat ground [`FLAT_M`] high with `f` of the map's x and y added, and the ways `ways` over the nodes
/// `nodes`, both in map metres.
pub fn project_on(
    proj: &Path,
    f: impl Fn(f64, f64) -> f64,
    nodes: &[(i64, f64, f64)],
    ways: &[DrawnWay<'_>],
) -> Project {
    let (west, top, pixel) = (12.96, 47.56, 0.00005);
    let (columns, rows) = (600_u32, 400_u32);
    let mut data = Vec::new();
    for r in 0..rows {
        let lat = top - (f64::from(r) + 0.5) * pixel;
        let y = (CENTRE.0 - lat) * 111_000.0 + MAP_M / 2.0;
        for c in 0..columns {
            let lon = west + (f64::from(c) + 0.5) * pixel;
            let x = (lon - CENTRE.1) * 75_100.0 + MAP_M / 2.0;
            data.push(FLAT_M + f(x, y) as f32);
        }
    }
    write_project(
        proj,
        tiff_of(&data, columns, rows, west, top, pixel),
        &by_place(nodes),
        &[],
        ways,
    )
}

/// How far a number of `report.json` may be from the golden's. The maths libraries of two machines differ in the last
/// bits of a sine or an arctangent, and a height kept as an `f32` makes of that up to some 1e-6 in a grade; no figure of
/// the report means anything below this.
pub const REPORT_TOLERANCE: f64 = 1e-5;

/// Where `built` differs from `golden`, two readings of `report.json`: `None` if they say the same. Every key, string,
/// boolean and whole number is exact; a number with a fraction may differ by [`REPORT_TOLERANCE`].
pub fn report_difference(golden: &serde_json::Value, built: &serde_json::Value) -> Option<String> {
    difference_at("report", golden, built)
}

fn difference_at(
    at: &str,
    golden: &serde_json::Value,
    built: &serde_json::Value,
) -> Option<String> {
    use serde_json::Value;
    let same = match (golden, built) {
        (Value::Number(a), Value::Number(b)) if a.is_f64() && b.is_f64() => a
            .as_f64()
            .zip(b.as_f64())
            .is_some_and(|(a, b)| (a - b).abs() <= REPORT_TOLERANCE),
        (Value::Array(a), Value::Array(b)) if a.len() == b.len() => {
            return a
                .iter()
                .zip(b)
                .enumerate()
                .find_map(|(i, (a, b))| difference_at(&format!("{at}[{i}]"), a, b));
        }
        (Value::Object(a), Value::Object(b)) if a.keys().eq(b.keys()) => {
            return a.iter().find_map(|(key, a)| {
                difference_at(
                    &format!("{at}.{key}"),
                    a,
                    b.get(key).unwrap_or(&Value::Null),
                )
            });
        }
        (Value::Object(a), Value::Object(b)) => {
            let only = |one: &serde_json::Map<String, Value>,
                        other: &serde_json::Map<String, Value>| {
                one.keys()
                    .filter(|key| !other.contains_key(*key))
                    .cloned()
                    .collect::<Vec<_>>()
            };
            return Some(format!(
                "{at} differs: keys only in the golden {:?}, only in the build {:?}",
                only(a, b),
                only(b, a)
            ));
        }
        _ => golden == built,
    };
    (!same).then(|| format!("{at} differs\n  golden: {golden}\n  build:  {built}"))
}

/// Compares `proj/build/report.json` with the golden report `tests/data/<file>` by [`report_difference`];
/// `NAVES_BLESS=1` writes the golden from this build.
pub fn assert_report_golden(file: &str, proj: &Path) {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/data")
        .join(file);
    let built = read_report(proj);
    if std::env::var_os("NAVES_BLESS").is_some_and(|v| v == "1") {
        let text = serde_json::to_string_pretty(&built).unwrap();
        std::fs::write(&path, text + "\n").unwrap();
        return;
    }
    let want = std::fs::read_to_string(&path).unwrap_or_default();
    assert!(
        !want.is_empty(),
        "{}: no golden there; NAVES_BLESS=1 writes it from this build",
        path.display()
    );
    let want: serde_json::Value = serde_json::from_str(&want).unwrap();
    let difference = report_difference(&want, &built);
    assert_eq!(difference, None, "{}", path.display());
}

/// `digests` of [`build_digests`] without the line of `report.json`, which holds numbers with a fraction and is compared by
/// value ([`assert_report_golden`]) where another machine blessed the golden.
pub fn without_report(digests: &str) -> String {
    digests
        .lines()
        .filter(|line| !line.starts_with("report.json "))
        .fold(String::new(), |text, line| text + line + "\n")
}

/// `proj/build/report.json` as the build wrote it.
pub fn read_report(proj: &Path) -> serde_json::Value {
    serde_json::from_slice(&std::fs::read(proj.join("build/report.json")).unwrap()).unwrap()
}
