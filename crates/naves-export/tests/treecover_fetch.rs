// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! `naves treecover fetch`: the Hansen tiles a window needs, what a fetch downloads and what it writes, and the same
//! for the EU tree cover density. No network: the answers come from servers on this machine, one that serves small
//! synthetic tiles by range requests and a stand-in for the EU's image service.

#![expect(
    clippy::unwrap_used,
    clippy::panic,
    clippy::indexing_slicing,
    reason = "test helper code; failing loudly is the point"
)]
#![expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "test values are small and positive"
)]

mod eu_fake;

use std::collections::BTreeMap;
use std::io::{Cursor, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use eu_fake::{Answer, Eu, tables_at, tiled};
use naves_core::landcover::GeoWindow;
use naves_core::project::{Project, TreeCoverFile};
use naves_core::treecover::TreeCover;
use naves_export::dem_fetch::fetch_window;
use naves_export::imagery_fetch::FetchError;
use naves_export::treecover_fetch::eu::read_picture;
use naves_export::treecover_fetch::hansen::read_tile;
use naves_export::treecover_fetch::{
    Endpoints, HANSEN_BASE, Source, TileShape, TreeCoverRequest, fetch_treecover_with_tiles,
    hansen_tiles, hansen_url,
};
use tiff::decoder::{Decoder, DecodingResult};
use tiff::encoder::{Compression, TiffEncoder, colortype};
use tiff::tags::Tag;

/// Where the fetched file goes, inside the project.
const FILE: &str = "treecover/hansen_gfc_v1.13.tif";
const EU_FILE: &str = "treecover/eu_tcd_2018.tif";
/// Nothing answers here.
const NOWHERE: &str = "http://127.0.0.1:1";

/// The example project of the spike: Berchtesgaden.
fn example_project() -> Project {
    let mut p = Project::new("T", 47.571_769, 12.946_451, 16384.0);
    p.scale.horizontal = 0.5;
    p
}

/// A project whose map lies across the 20th meridian, the border of two tiles.
fn two_tile_project() -> Project {
    let mut p = example_project();
    p.area.center_lon = 20.0;
    p
}

fn window(south: f64, west: f64, north: f64, east: f64) -> GeoWindow {
    GeoWindow {
        south,
        west,
        north,
        east,
    }
}

/// What the layers of the served tiles hold, as a function of the pixel centre.
type Values = Arc<dyn Fn(f64, f64) -> u8 + Send + Sync>;

#[derive(Clone)]
struct World {
    side: u32,
    cover: Values,
    lost: Values,
    /// Tiles that do not exist (404).
    missing: Vec<&'static str>,
}

impl World {
    fn new(side: u32, cover: impl Fn(f64, f64) -> u8 + Send + Sync + 'static) -> World {
        World {
            side,
            cover: Arc::new(cover),
            lost: Arc::new(|_, _| 0),
            missing: Vec::new(),
        }
    }
}

/// A tile like Hansen's: `side` x `side` pixels over 10 x 10 degrees, LZW, one row per strip.
fn tile_bytes(side: u32, north: f64, west: f64, values: &Values) -> Vec<u8> {
    let pixel = 10.0 / f64::from(side);
    let mut data = Vec::with_capacity((side * side) as usize);
    for row in 0..side {
        let lat = north - (f64::from(row) + 0.5) * pixel;
        for col in 0..side {
            data.push(values(lat, west + (f64::from(col) + 0.5) * pixel));
        }
    }
    let mut cursor = Cursor::new(Vec::new());
    let mut encoder = TiffEncoder::new(&mut cursor)
        .unwrap()
        .with_compression(Compression::Lzw);
    let mut image = encoder.new_image::<colortype::Gray8>(side, side).unwrap();
    image.rows_per_strip(1).unwrap();
    image.write_data(&data).unwrap();
    cursor.into_inner()
}

/// The north-west corner of a tile name like `50N_010E`.
fn corner(name: &str) -> (f64, f64) {
    let lat: f64 = name[0..2].parse().unwrap();
    let lon: f64 = name[4..7].parse().unwrap();
    let lat = if name[2..3] == *"S" { -lat } else { lat };
    let lon = if name[7..8] == *"W" { -lon } else { lon };
    (lat, lon)
}

#[derive(Clone, Copy, PartialEq)]
enum Behaviour {
    Ranges,
    NoRanges,
    ErrorPage,
    /// A `Content-Range` one byte further than asked.
    ShiftedRange,
    /// A body one byte shorter than its `Content-Range` says.
    ShortBody,
}

struct Server {
    base: String,
    /// The path, the first byte and the byte count of every request.
    asked: Arc<Mutex<Vec<(String, usize, u64)>>>,
    tiles: Arc<Mutex<BTreeMap<String, Arc<Vec<u8>>>>>,
}

impl Server {
    fn serve(world: World, behaviour: Behaviour) -> Server {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let asked = Arc::new(Mutex::new(Vec::new()));
        let tiles = Arc::new(Mutex::new(BTreeMap::new()));
        let (seen, made) = (Arc::clone(&asked), Arc::clone(&tiles));
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { continue };
                let mut request = Vec::new();
                let mut buf = [0_u8; 4096];
                while !request.windows(4).any(|w| w == b"\r\n\r\n") {
                    let Ok(n) = stream.read(&mut buf) else { break };
                    if n == 0 {
                        break;
                    }
                    request.extend(buf.iter().take(n));
                }
                let head = String::from_utf8_lossy(&request).to_ascii_lowercase();
                let path = String::from_utf8_lossy(&request)
                    .split_whitespace()
                    .nth(1)
                    .unwrap_or_default()
                    .to_string();
                let range = head
                    .lines()
                    .find_map(|l| l.strip_prefix("range: bytes="))
                    .and_then(|r| r.trim().split_once('-'))
                    .map(|(a, b)| (a.parse::<usize>().unwrap(), b.parse::<usize>().unwrap()));
                let (status, extra, body): (&str, String, Vec<u8>) = match behaviour {
                    Behaviour::ErrorPage => (
                        "200 OK",
                        String::new(),
                        b"<html>no such thing</html>".to_vec(),
                    ),
                    _ => match find_tile(&world, &made, &path) {
                        None => ("404 Not Found", String::new(), Vec::new()),
                        Some(tile) => match range {
                            Some((a, b)) if behaviour != Behaviour::NoRanges => {
                                let b = b.min(tile.len() - 1);
                                let shift = usize::from(behaviour == Behaviour::ShiftedRange);
                                let short = usize::from(behaviour == Behaviour::ShortBody);
                                (
                                    "206 Partial Content",
                                    format!(
                                        "content-range: bytes {}-{}/{}\r\n",
                                        a + shift,
                                        b + shift,
                                        tile.len()
                                    ),
                                    tile[a..=b - short].to_vec(),
                                )
                            }
                            _ => ("200 OK", String::new(), tile.to_vec()),
                        },
                    },
                };
                let first = range.map_or(0, |(a, _)| a);
                seen.lock().unwrap().push((path, first, body.len() as u64));
                let header = format!(
                    "HTTP/1.1 {status}\r\n{extra}content-length: {}\r\nconnection: close\r\n\r\n",
                    body.len()
                );
                // the client may have stopped reading already
                let _ = stream.write_all(header.as_bytes());
                let _ = stream.write_all(&body);
            }
        });
        Server {
            base: format!("http://{addr}"),
            asked,
            tiles,
        }
    }

    fn asked(&self) -> usize {
        self.asked.lock().unwrap().len()
    }

    fn served(&self, layer: &str) -> u64 {
        let asked = self.asked.lock().unwrap();
        asked
            .iter()
            .filter(|(path, ..)| path.contains(layer))
            .map(|(.., n)| n)
            .sum()
    }

    /// Whether some block of some file was asked for more than once.
    fn asked_twice(&self) -> bool {
        let asked = self.asked.lock().unwrap();
        let mut seen = std::collections::BTreeSet::new();
        !asked
            .iter()
            .all(|(path, first, _)| seen.insert((path.clone(), *first)))
    }

    fn tile_len(&self, layer: &str) -> u64 {
        let tiles = self.tiles.lock().unwrap();
        let (_, tile) = tiles.iter().find(|(path, _)| path.contains(layer)).unwrap();
        tile.len() as u64
    }
}

/// The tile of a path `/Hansen_GFC-2025-v1.13_{layer}_{tile}.tif`, made when first asked for.
fn find_tile(
    world: &World,
    made: &Mutex<BTreeMap<String, Arc<Vec<u8>>>>,
    path: &str,
) -> Option<Arc<Vec<u8>>> {
    let name = path.strip_prefix("/Hansen_GFC-2025-v1.13_")?;
    let name = name.strip_suffix(".tif")?;
    let (layer, tile) = name.split_once('_')?;
    if world.missing.contains(&tile) {
        return None;
    }
    let values = match layer {
        "treecover2000" => &world.cover,
        "lossyear" => &world.lost,
        _ => return None,
    };
    let (north, west) = corner(tile);
    let mut made = made.lock().unwrap();
    Some(Arc::clone(made.entry(path.to_string()).or_insert_with(
        || Arc::new(tile_bytes(world.side, north, west, values)),
    )))
}

fn project_dir(project: Project) -> (tempfile::TempDir, Project) {
    let dir = tempfile::tempdir().unwrap();
    project.save(dir.path()).unwrap();
    (dir, project)
}

/// A fetch with tiles of `side` pixels and range blocks of 4 kB, its progress lines collected.
fn run(
    dir: &Path,
    server: &Server,
    side: u32,
    refresh: bool,
) -> (Result<Vec<PathBuf>, FetchError>, Vec<String>) {
    let shape = TileShape {
        side,
        block: 4096,
        max_bytes: 1 << 30,
    };
    run_shaped(dir, server, shape, refresh)
}

fn run_shaped(
    dir: &Path,
    server: &Server,
    shape: TileShape,
    refresh: bool,
) -> (Result<Vec<PathBuf>, FetchError>, Vec<String>) {
    let project = Project::load(dir).unwrap();
    let lines = Mutex::new(Vec::new());
    let result = fetch_treecover_with_tiles(
        dir,
        &project,
        &Endpoints {
            eu: NOWHERE,
            hansen: &server.base,
        },
        &TreeCoverRequest {
            source: Some(Source::Hansen),
            refresh,
        },
        &|line| lines.lock().unwrap().push(line.to_string()),
        shape,
    );
    (result, lines.into_inner().unwrap())
}

/// The fetched file: its bounds, size and pixels, rows from the north.
struct Mosaic {
    bounds: GeoWindow,
    width: u32,
    height: u32,
    data: Vec<u8>,
}

impl Mosaic {
    fn read(dir: &Path) -> Mosaic {
        Mosaic::read_at(dir, FILE)
    }

    fn read_at(dir: &Path, name: &str) -> Mosaic {
        let file = std::fs::File::open(dir.join(name)).unwrap();
        let mut decoder = Decoder::new(std::io::BufReader::new(file)).unwrap();
        let (width, height) = decoder.dimensions().unwrap();
        let scale = decoder.get_tag_f64_vec(Tag::ModelPixelScaleTag).unwrap();
        let tie = decoder.get_tag_f64_vec(Tag::ModelTiepointTag).unwrap();
        assert_eq!(
            decoder.get_tag_ascii_string(Tag::Unknown(42113)).unwrap(),
            "255"
        );
        let DecodingResult::U8(data) = decoder.read_image().unwrap() else {
            panic!("not 8 bit")
        };
        let (west, north) = (tie[3], tie[4]);
        Mosaic {
            bounds: window(
                north - scale[1] * f64::from(height),
                west,
                north,
                west + scale[0] * f64::from(width),
            ),
            width,
            height,
            data,
        }
    }

    fn pixel_deg(&self) -> f64 {
        (self.bounds.north - self.bounds.south) / f64::from(self.height)
    }

    /// The pixel size east, which is not the one north on the EU's grid.
    fn pixel_east(&self) -> f64 {
        (self.bounds.east - self.bounds.west) / f64::from(self.width)
    }

    fn centres(&self) -> impl Iterator<Item = (f64, f64, u8)> + '_ {
        let (pixel, east) = (self.pixel_deg(), self.pixel_east());
        self.data.iter().enumerate().map(move |(i, &v)| {
            let (row, col) = (i as u32 / self.width, i as u32 % self.width);
            (
                self.bounds.north - (f64::from(row) + 0.5) * pixel,
                self.bounds.west + (f64::from(col) + 0.5) * east,
                v,
            )
        })
    }

    fn at(&self, lat: f64, lon: f64) -> u8 {
        let pixel = self.pixel_deg();
        let row = ((self.bounds.north - lat) / pixel).floor() as u32;
        let col = ((lon - self.bounds.west) / self.pixel_east()).floor() as u32;
        self.data[(row * self.width + col) as usize]
    }
}

#[test]
fn the_example_needs_one_hansen_tile() {
    let w = fetch_window(&example_project()).unwrap();
    assert_eq!(hansen_tiles(&w), vec!["50N_010E".to_string()]);
}

#[test]
fn tiles_across_the_equator_and_meridian() {
    assert_eq!(
        hansen_tiles(&window(-1.0, -1.0, 1.0, 1.0)),
        vec!["00N_000E", "00N_010W", "10N_000E", "10N_010W"]
    );
    assert_eq!(
        hansen_tiles(&window(f64::NAN, 0.0, 1.0, 1.0)),
        Vec::<String>::new()
    );
}

#[test]
fn the_url_names_the_layer_and_the_tile() {
    assert_eq!(
        hansen_url(HANSEN_BASE, "lossyear", "50N_010E"),
        "https://storage.googleapis.com/earthenginepartners-hansen/GFC-2025-v1.13/\
         Hansen_GFC-2025-v1.13_lossyear_50N_010E.tif"
    );
}

#[test]
fn only_the_rows_of_the_window_are_asked() {
    // noise, so that the tile does not compress to nothing
    let world = World::new(1000, |lat, lon| {
        let n = ((lat * 100.0) as u32)
            .wrapping_mul(2_654_435_761)
            .wrapping_add((lon * 100.0) as u32)
            .wrapping_mul(2_246_822_519);
        (1 + (n >> 8) % 100) as u8
    });
    let server = Server::serve(world, Behaviour::Ranges);
    let (dir, _) = project_dir(example_project());
    run(dir.path(), &server, 1000, false).0.unwrap();
    let asked = server.served("treecover2000");
    let whole = server.tile_len("treecover2000");
    assert!(asked < whole / 10, "{asked} of {whole} bytes");
    assert!(!server.asked_twice());
}

#[test]
fn a_window_over_two_tiles_has_no_seam() {
    fn value(lat: f64, lon: f64) -> u8 {
        (1 + ((lat * 40.0).floor() as i64 * 7 + (lon * 40.0).floor() as i64).rem_euclid(100)) as u8
    }
    let server = Server::serve(World::new(400, value), Behaviour::Ranges);
    let (dir, project) = project_dir(two_tile_project());
    run(dir.path(), &server, 400, false).0.unwrap();
    let mosaic = Mosaic::read(dir.path());
    let w = fetch_window(&project).unwrap();
    assert!(mosaic.bounds.west < w.west && mosaic.bounds.east > w.east);
    assert!(mosaic.bounds.south < w.south && mosaic.bounds.north > w.north);
    assert!(mosaic.bounds.west < 20.0 && mosaic.bounds.east > 20.0);
    for (lat, lon, v) in mosaic.centres() {
        assert_eq!(v, value(lat, lon), "at {lat} {lon}");
    }
}

#[test]
fn lost_forest_is_no_measurement() {
    let mut world = World::new(400, |lat, _| if lat > 47.6 { 200 } else { 80 });
    world.lost = Arc::new(|_, lon| if lon < 12.95 { 7 } else { 0 });
    let server = Server::serve(world, Behaviour::Ranges);
    let (dir, _) = project_dir(example_project());
    run(dir.path(), &server, 400, false).0.unwrap();
    for (lat, lon, v) in Mosaic::read(dir.path()).centres() {
        let expected = if lon < 12.95 || lat > 47.6 { 255 } else { 80 };
        assert_eq!(v, expected, "at {lat} {lon}");
    }
}

#[test]
fn a_zero_far_from_trees_is_no_measurement() {
    // pixels of 0.0025 degrees: 278 m north, 188 m east at this latitude. One pixel of trees.
    const TREE: (f64, f64) = (47.571_25, 12.946_25);
    let world = World::new(4000, |lat, lon| {
        u8::from((lat - TREE.0).abs() < 0.001 && (lon - TREE.1).abs() < 0.001) * 60
    });
    let server = Server::serve(world, Behaviour::Ranges);
    let (dir, _) = project_dir(example_project());
    run(dir.path(), &server, 4000, false).0.unwrap();
    let mosaic = Mosaic::read(dir.path());
    let px = 0.0025;
    assert_eq!(mosaic.at(TREE.0, TREE.1), 60);
    assert_eq!(mosaic.at(TREE.0 + 3.0 * px, TREE.1), 0, "834 m north");
    assert_eq!(mosaic.at(TREE.0 + 5.0 * px, TREE.1), 255, "1391 m north");
    assert_eq!(mosaic.at(TREE.0, TREE.1 - 5.0 * px), 0, "939 m west");
    assert_eq!(mosaic.at(TREE.0, TREE.1 + 6.0 * px), 255, "1127 m east");
}

#[test]
fn a_missing_tile_is_no_measurement() {
    let mut world = World::new(400, |_, _| 80);
    world.missing = vec!["50N_020E"];
    let server = Server::serve(world, Behaviour::Ranges);
    let (dir, _) = project_dir(two_tile_project());
    let (result, lines) = run(dir.path(), &server, 400, false);
    result.unwrap();
    assert!(
        !lines.iter().any(|l| l.contains("may have moved")),
        "{lines:?}"
    );
    for (lat, lon, v) in Mosaic::read(dir.path()).centres() {
        assert_eq!(v, if lon < 20.0 { 80 } else { 255 }, "at {lat} {lon}");
    }
}

#[test]
fn nothing_measured_writes_no_file() {
    let mut world = World::new(400, |_, _| 80);
    world.missing = vec!["50N_010E"];
    let server = Server::serve(world, Behaviour::Ranges);
    let (dir, _) = project_dir(example_project());
    let before = std::fs::read(dir.path().join("naves.toml")).unwrap();
    let (result, lines) = run(dir.path(), &server, 400, false);
    assert_eq!(result.unwrap(), Vec::<PathBuf>::new());
    assert!(!dir.path().join(FILE).exists());
    assert_eq!(
        std::fs::read(dir.path().join("naves.toml")).unwrap(),
        before
    );
    assert!(
        lines.iter().any(|l| l.contains("no measurement")),
        "{lines:?}"
    );
    // no tile at all may also mean that the source is not where it was
    assert!(
        lines.iter().any(|l| l.contains("may have moved")),
        "{lines:?}"
    );
}

#[test]
fn a_server_without_ranges_is_an_error() {
    let server = Server::serve(World::new(400, |_, _| 80), Behaviour::NoRanges);
    let (dir, _) = project_dir(example_project());
    let error = run(dir.path(), &server, 400, false).0.unwrap_err();
    let text = error.to_string();
    assert!(text.contains("does not answer range requests"), "{text}");
    assert!(!dir.path().join(FILE).exists());
}

#[test]
fn an_error_page_is_an_error_and_changes_nothing() {
    let server = Server::serve(World::new(400, |_, _| 80), Behaviour::ErrorPage);
    let (dir, _) = project_dir(example_project());
    let before = std::fs::read(dir.path().join("naves.toml")).unwrap();
    let error = run(dir.path(), &server, 400, false).0.unwrap_err();
    assert!(error.to_string().contains("Hansen"), "{error}");
    assert_eq!(
        std::fs::read(dir.path().join("naves.toml")).unwrap(),
        before
    );
    assert!(!dir.path().join(FILE).exists());
}

#[test]
fn a_tile_of_another_size_is_refused() {
    let server = Server::serve(World::new(200, |_, _| 80), Behaviour::Ranges);
    let (dir, _) = project_dir(example_project());
    let error = run(dir.path(), &server, 400, false).0.unwrap_err();
    assert!(error.to_string().contains("200 x 200"), "{error}");
}

#[test]
fn a_second_fetch_asks_nothing() {
    let server = Server::serve(World::new(400, |_, _| 80), Behaviour::Ranges);
    let (dir, _) = project_dir(example_project());
    let first = run(dir.path(), &server, 400, false).0.unwrap();
    let asked = server.asked();
    let toml = std::fs::read(dir.path().join("naves.toml")).unwrap();
    let second = run(dir.path(), &server, 400, false).0.unwrap();
    assert_eq!(first, second);
    assert_eq!(first, vec![PathBuf::from(FILE)]);
    assert_eq!(server.asked(), asked);
    assert_eq!(std::fs::read(dir.path().join("naves.toml")).unwrap(), toml);
}

#[test]
fn refresh_fetches_again() {
    let server = Server::serve(World::new(400, |_, _| 80), Behaviour::Ranges);
    let (dir, _) = project_dir(example_project());
    run(dir.path(), &server, 400, false).0.unwrap();
    let asked = server.asked();
    run(dir.path(), &server, 400, true).0.unwrap();
    assert!(server.asked() > asked);
}

#[test]
fn a_moved_area_is_fetched_again() {
    let server = Server::serve(World::new(400, |_, _| 80), Behaviour::Ranges);
    let (dir, _) = project_dir(example_project());
    run(dir.path(), &server, 400, false).0.unwrap();
    let asked = server.asked();
    let mut project = Project::load(dir.path()).unwrap();
    project.area.center_lon += 0.5;
    project.save(dir.path()).unwrap();
    run(dir.path(), &server, 400, false).0.unwrap();
    assert!(server.asked() > asked);
    let w = fetch_window(&project).unwrap();
    assert!(Mosaic::read(dir.path()).bounds.east > w.east);
}

#[test]
fn the_file_reads_back_through_tree_cover() {
    let server = Server::serve(World::new(400, |_, _| 80), Behaviour::Ranges);
    let own = TreeCoverFile {
        path: "treecover/own.tif".into(),
        attribution: "Mine".into(),
        licence: "CC0-1.0".into(),
        non_commercial: false,
        low_growth: false,
    };
    let mut old = own.clone();
    old.path = FILE.into();
    let mut after = own.clone();
    after.path = "treecover/after.tif".into();
    let mut project = example_project();
    project.sources.tree_cover = vec![own.clone(), old, after.clone()];
    let (dir, _) = project_dir(project);
    run(dir.path(), &server, 400, false).0.unwrap();

    let listed = Project::load(dir.path()).unwrap().sources.tree_cover;
    let hansen = TreeCoverFile {
        path: FILE.into(),
        attribution: "Hansen/UMD/Google/USGS/NASA, Global Forest Change v1.13, \
                      https://glad.earthengine.app/view/global-forest-change; changed by Náves"
            .into(),
        licence: "CC BY 4.0".into(),
        non_commercial: false,
        low_growth: false,
    };
    assert_eq!(listed, vec![own, hansen.clone(), after]);
    let w = fetch_window(&Project::load(dir.path()).unwrap()).unwrap();
    let cover = TreeCover::open(dir.path(), &[hansen], w).unwrap();
    assert_eq!(cover.at(47.571_769, 12.946_451).unwrap().percent, 80);
}

#[test]
fn a_window_over_four_tiles_around_the_origin() {
    fn value(lat: f64, lon: f64) -> u8 {
        (1 + ((lat * 40.0).floor() as i64 * 7 + (lon * 40.0).floor() as i64).rem_euclid(100)) as u8
    }
    let mut project = example_project();
    project.area.center_lat = 0.0;
    project.area.center_lon = 0.0;
    let server = Server::serve(World::new(400, value), Behaviour::Ranges);
    let (dir, _) = project_dir(project);
    run(dir.path(), &server, 400, false).0.unwrap();
    let mosaic = Mosaic::read(dir.path());
    let b = mosaic.bounds;
    assert!(b.south < 0.0 && b.north > 0.0 && b.west < 0.0 && b.east > 0.0);
    for (lat, lon, v) in mosaic.centres() {
        assert_eq!(v, value(lat, lon), "at {lat} {lon}");
    }
}

#[test]
fn a_moved_area_without_measurement_says_that_the_old_file_stays() {
    let mut world = World::new(400, |_, _| 80);
    world.missing = vec!["50N_020E"];
    let server = Server::serve(world, Behaviour::Ranges);
    let (dir, _) = project_dir(example_project());
    run(dir.path(), &server, 400, false).0.unwrap();
    let mut project = Project::load(dir.path()).unwrap();
    project.area.center_lon += 10.0;
    project.save(dir.path()).unwrap();
    let toml = std::fs::read(dir.path().join("naves.toml")).unwrap();
    let (result, lines) = run(dir.path(), &server, 400, false);
    assert_eq!(result.unwrap(), Vec::<PathBuf>::new());
    assert!(dir.path().join(FILE).exists());
    assert_eq!(std::fs::read(dir.path().join("naves.toml")).unwrap(), toml);
    assert!(
        lines.iter().any(|l| l.contains(FILE) && l.contains("stay")),
        "{lines:?}"
    );
}

/// The error of a fetch from a server that answers wrongly; nothing is written.
fn refused(behaviour: Behaviour) -> String {
    let server = Server::serve(World::new(400, |_, _| 80), behaviour);
    let (dir, _) = project_dir(example_project());
    let error = run(dir.path(), &server, 400, false).0.unwrap_err();
    assert!(!dir.path().join(FILE).exists());
    error.to_string()
}

#[test]
fn a_shifted_content_range_is_refused() {
    let text = refused(Behaviour::ShiftedRange);
    assert!(text.contains("Content-Range \"bytes 1-"), "{text}");
}

#[test]
fn a_body_of_the_wrong_length_is_refused() {
    let text = refused(Behaviour::ShortBody);
    assert!(text.contains("4095 bytes for a range of 4096"), "{text}");
}

#[test]
fn a_fetch_stops_at_its_byte_limit() {
    let server = Server::serve(World::new(400, |_, _| 80), Behaviour::Ranges);
    let (dir, _) = project_dir(example_project());
    let shape = TileShape {
        side: 400,
        block: 4096,
        max_bytes: 4096,
    };
    let error = run_shaped(dir.path(), &server, shape, false).0.unwrap_err();
    let text = error.to_string();
    assert!(text.contains("more than 4096 bytes"), "{text}");
    assert!(server.served("Hansen") <= 4096);
    assert!(!dir.path().join(FILE).exists());
}

/// A tile of 16 x 16 pixels, LZW with one row per strip, of the sample type `C`.
fn small_tile<C: colortype::ColorType>(samples: usize) -> Vec<u8>
where
    C::Inner: Default + Clone,
    [C::Inner]: tiff::encoder::TiffValue,
{
    let mut cursor = Cursor::new(Vec::new());
    let mut encoder = TiffEncoder::new(&mut cursor)
        .unwrap()
        .with_compression(Compression::Lzw);
    let mut image = encoder.new_image::<C>(16, 16).unwrap();
    image.rows_per_strip(1).unwrap();
    image
        .write_data(&vec![C::Inner::default(); 16 * 16 * samples])
        .unwrap();
    cursor.into_inner()
}

#[test]
fn a_tile_of_another_sample_type_or_band_count_is_refused() {
    let read = |tile: Vec<u8>| read_tile(Cursor::new(tile), 16, 0..16, 0..16);
    assert_eq!(read(small_tile::<colortype::Gray8>(1)).unwrap().len(), 256);
    for tile in [
        small_tile::<colortype::RGB8>(3),
        small_tile::<colortype::Gray16>(1),
        small_tile::<colortype::GrayI8>(1),
    ] {
        let why = read(tile).unwrap_err();
        assert!(why.contains("one band of unsigned 8-bit"), "{why}");
    }
}

// ---- the EU tree cover density ----

/// A fetch of the given sources, with Hansen tiles of 400 pixels.
fn run_sources(
    dir: &Path,
    eu: &str,
    hansen: &str,
    source: Option<Source>,
) -> (Result<Vec<PathBuf>, FetchError>, Vec<String>) {
    let project = Project::load(dir).unwrap();
    let lines = Mutex::new(Vec::new());
    let shape = TileShape {
        side: 400,
        block: 4096,
        max_bytes: 1 << 30,
    };
    let result = fetch_treecover_with_tiles(
        dir,
        &project,
        &Endpoints { eu, hansen },
        &TreeCoverRequest {
            source,
            refresh: false,
        },
        &|line| lines.lock().unwrap().push(line.to_string()),
        shape,
    );
    (result, lines.into_inner().unwrap())
}

fn hansen_server() -> Server {
    Server::serve(World::new(400, |_, _| 80), Behaviour::Ranges)
}

/// A map of 2 km real ground, so that the EU pictures are small.
fn small_project() -> Project {
    Project::new("T", 47.571_769, 12.946_451, 2048.0)
}

fn listed(dir: &Path) -> Vec<PathBuf> {
    let files = Project::load(dir).unwrap().sources.tree_cover;
    files.into_iter().map(|f| f.path).collect()
}

fn paths<const N: usize>(names: [&str; N]) -> Vec<PathBuf> {
    names.map(PathBuf::from).to_vec()
}

#[test]
fn the_eu_map_is_listed_before_hansen() {
    let (eu, hansen) = (Eu::values(|_, _| 40), hansen_server());
    let (dir, _) = project_dir(small_project());
    let files = run_sources(dir.path(), &eu.base, &hansen.base, None)
        .0
        .unwrap();
    assert_eq!(files, paths([EU_FILE, FILE]));
    assert_eq!(listed(dir.path()), paths([EU_FILE, FILE]));
    let entry = Project::load(dir.path()).unwrap().sources.tree_cover[0].clone();
    assert_eq!(
        entry,
        TreeCoverFile {
            path: EU_FILE.into(),
            attribution: "Generated using European Union's Copernicus Land Monitoring Service information, \
                          https://doi.org/10.2909/486f77da-d605-423e-93a9-680760ab6791; © European Union, \
                          Copernicus Land Monitoring Service 2018, European Environment Agency (EEA); changed by \
                          Náves"
                .into(),
            licence: "Copernicus Land Monitoring Service data policy: full, open and free access \
                      (https://land.copernicus.eu/en/data-policy)"
                .into(),
            non_commercial: false,
            low_growth: true,
        }
    );
    let w = fetch_window(&Project::load(dir.path()).unwrap()).unwrap();
    let cover = TreeCover::open(dir.path(), &[entry], w).unwrap();
    assert_eq!(cover.at(47.571_769, 12.946_451).unwrap().percent, 40);
    let asked = eu.asked();
    for part in [
        "bboxSR=4326",
        "imageSR=4326",
        "format=tiff",
        "pixelType=U8",
        "interpolation=RSP_NearestNeighbor",
        "adjustAspectRatio=false",
        "f=image",
    ] {
        assert!(asked[0].query.contains(part), "{part}: {}", asked[0].query);
    }
}

#[test]
fn eu_is_added_before_a_listed_hansen_file() {
    let own = "treecover/own.tif";
    for (before, after) in [
        (vec![own, FILE], vec![own, EU_FILE, FILE]),
        (vec![FILE, own], vec![EU_FILE, FILE, own]),
        (vec![own], vec![own, EU_FILE, FILE]),
    ] {
        let mut project = small_project();
        project.sources.tree_cover = before
            .iter()
            .map(|path| TreeCoverFile {
                path: (*path).into(),
                attribution: "Mine".into(),
                licence: "CC0-1.0".into(),
                non_commercial: false,
                low_growth: false,
            })
            .collect();
        let (dir, _) = project_dir(project);
        let (eu, hansen) = (Eu::values(|_, _| 40), hansen_server());
        run_sources(dir.path(), &eu.base, &hansen.base, None)
            .0
            .unwrap();
        let after: Vec<PathBuf> = after.into_iter().map(PathBuf::from).collect();
        assert_eq!(listed(dir.path()), after, "{before:?}");
    }
}

#[test]
fn pieces_join_without_a_seam() {
    fn value(lat: f64, lon: f64) -> u8 {
        (1 + ((lat * 400.0).floor() as i64 * 7 + (lon * 400.0).floor() as i64).rem_euclid(100))
            as u8
    }
    // more than 4000 pixels of 10 m each way
    let mut project = example_project();
    project.area.real_extent_m = 40_000.0;
    let eu = Eu::values(value);
    let (dir, _) = project_dir(project);
    run_sources(dir.path(), &eu.base, NOWHERE, Some(Source::Eu))
        .0
        .unwrap();
    let mosaic = Mosaic::read_at(dir.path(), EU_FILE);
    assert!(
        mosaic.width > 4000 && mosaic.height > 4000,
        "{}",
        mosaic.width
    );
    let asked = eu.asked();
    assert_eq!(asked.len(), 4);
    assert!(asked.iter().all(|a| a.size.0 <= 4000 && a.size.1 <= 4000));
    // pixels of 10 m real both ways
    let dx = mosaic.pixel_east();
    assert!((mosaic.pixel_deg() * 111_319.49 - 10.0).abs() < 0.01);
    assert!((dx * 111_319.49 * 47.571_769_f64.to_radians().cos() - 10.0).abs() < 0.01);
    let wrong = mosaic
        .centres()
        .filter(|&(lat, lon, v)| v != value(lat, lon));
    assert_eq!(wrong.count(), 0);
}

#[test]
fn values_above_100_and_far_zeros_are_no_measurement() {
    // west of the line unclassifiable, then trees, then nothing
    let eu = Eu::values(|_, lon| {
        if lon < 12.93 {
            254
        } else if lon < 12.94 {
            100
        } else {
            0
        }
    });
    let (dir, _) = project_dir(small_project());
    run_sources(dir.path(), &eu.base, NOWHERE, Some(Source::Eu))
        .0
        .unwrap();
    let mosaic = Mosaic::read_at(dir.path(), EU_FILE);
    assert_eq!(mosaic.at(47.571_769, 12.925), 255);
    assert_eq!(mosaic.at(47.571_769, 12.935), 100);
    assert_eq!(mosaic.at(47.571_769, 12.945), 0, "377 m east of the trees");
    assert_eq!(
        mosaic.at(47.571_769, 12.960),
        255,
        "1500 m east of the trees"
    );
}

#[test]
fn tiles_the_service_leaves_out_are_zeros() {
    // trees in the west only: the tiles far east of them are all zeros and are not in the answer
    let eu = Eu::values(|_, lon| u8::from(lon < 12.93) * 60);
    let (dir, _) = project_dir(small_project());
    run_sources(dir.path(), &eu.base, NOWHERE, Some(Source::Eu))
        .0
        .unwrap();
    for (lat, lon, v) in Mosaic::read_at(dir.path(), EU_FILE).centres() {
        // 1 km east of the line, give or take two pixels
        let expected = match lon {
            l if l < 12.93 => 60,
            l if l < 12.9431 => 0,
            l if l > 12.9436 => 255,
            _ => continue,
        };
        assert_eq!(v, expected, "at {lat} {lon}");
    }
}

/// The error text of a fetch for the EU only whose service answers `answer`; nothing is written or listed.
fn eu_refused(answer: Answer) -> String {
    let (eu, hansen) = (Eu::serve(answer), hansen_server());
    let (dir, _) = project_dir(small_project());
    let before = std::fs::read(dir.path().join("naves.toml")).unwrap();
    let error = run_sources(dir.path(), &eu.base, &hansen.base, Some(Source::Eu))
        .0
        .unwrap_err();
    assert!(!dir.path().join(EU_FILE).exists());
    assert_eq!(
        std::fs::read(dir.path().join("naves.toml")).unwrap(),
        before
    );
    let text = error.to_string();
    assert_eq!(text.matches("EU").count(), 1, "{text}");
    assert!(text.contains("--source hansen"), "{text}");
    text
}

#[test]
fn a_json_error_with_status_200_is_an_error() {
    let body = br#"{"error":{"code":400,"message":"Invalid or missing input parameters."}}"#;
    let text = eu_refused(Answer::Body(body.to_vec()));
    assert!(
        text.contains("Invalid or missing input parameters"),
        "{text}"
    );
}

#[test]
fn an_error_page_of_the_eu_is_an_error() {
    let text = eu_refused(Answer::Body(b"<html>down</html>".to_vec()));
    assert!(text.contains("not a GeoTIFF"), "{text}");
}

#[test]
fn an_answer_of_another_size_is_an_error() {
    let text = eu_refused(Answer::Wider);
    assert!(text.contains("pixels, not"), "{text}");
}

#[test]
fn an_answer_of_another_sample_type_is_an_error() {
    let text = eu_refused(Answer::Colour);
    assert!(text.contains("one band of unsigned 8-bit"), "{text}");
}

#[test]
fn an_answer_too_large_is_an_error() {
    let mut body = b"II*\0".to_vec();
    body.resize(8 << 20, 0);
    let text = eu_refused(Answer::Body(body));
    assert!(text.contains("larger than"), "{text}");
}

#[test]
fn outside_europe_the_eu_is_not_asked() {
    let mut project = small_project();
    project.area.center_lat = 39.0;
    project.area.center_lon = -105.5;
    let (eu, hansen) = (Eu::values(|_, _| 40), hansen_server());
    let (dir, _) = project_dir(project);
    let (files, lines) = run_sources(dir.path(), &eu.base, &hansen.base, None);
    assert_eq!(files.unwrap(), paths([FILE]));
    assert_eq!(listed(dir.path()), paths([FILE]));
    assert!(eu.asked().is_empty());
    assert!(
        lines
            .iter()
            .any(|l| l.starts_with("EU:") && l.contains("outside")),
        "{lines:?}"
    );
    // it was not asked, so it did not measure nothing
    assert!(
        !lines.iter().any(|l| l.contains("no measurement")),
        "{lines:?}"
    );
}

#[test]
fn an_eu_answer_of_zeros_lists_only_hansen() {
    let (eu, hansen) = (Eu::values(|_, _| 0), hansen_server());
    let (dir, _) = project_dir(small_project());
    let (files, lines) = run_sources(dir.path(), &eu.base, &hansen.base, None);
    assert_eq!(files.unwrap(), paths([FILE]));
    assert_eq!(listed(dir.path()), paths([FILE]));
    assert!(!dir.path().join(EU_FILE).exists());
    assert!(
        lines
            .iter()
            .any(|l| l.starts_with("EU:") && l.contains("no measurement")),
        "{lines:?}"
    );
}

#[test]
fn an_old_eu_file_stays_when_the_eu_has_nothing_for_the_new_area() {
    let (dir, _) = project_dir(small_project());
    let (eu, hansen) = (
        Eu::values(|_, lon| u8::from(lon < 14.0) * 40),
        hansen_server(),
    );
    run_sources(dir.path(), &eu.base, &hansen.base, None)
        .0
        .unwrap();
    let mut project = Project::load(dir.path()).unwrap();
    project.area.center_lon = 15.0;
    project.save(dir.path()).unwrap();
    let (files, lines) = run_sources(dir.path(), &eu.base, &hansen.base, None);
    assert_eq!(files.unwrap(), paths([FILE]));
    assert_eq!(listed(dir.path()), paths([EU_FILE, FILE]));
    assert!(
        lines
            .iter()
            .any(|l| l.contains(EU_FILE) && l.contains("stay")),
        "{lines:?}"
    );
}

#[test]
fn source_eu_ends_with_the_error_and_names_the_way_around_it() {
    let hansen = hansen_server();
    let (dir, _) = project_dir(small_project());
    let before = std::fs::read(dir.path().join("naves.toml")).unwrap();
    let error = run_sources(dir.path(), NOWHERE, &hansen.base, Some(Source::Eu))
        .0
        .unwrap_err();
    let text = error.to_string();
    assert!(
        text.contains("EU") && text.contains("--source hansen"),
        "{text}"
    );
    assert_eq!(
        std::fs::read(dir.path().join("naves.toml")).unwrap(),
        before
    );
    // an explicit source does not take the other one
    assert_eq!(hansen.asked(), 0);
}

/// The one warning a line list has, which must say what failed, what stands in, and how to get the EU back.
fn one_warning(lines: &[String]) -> String {
    let warnings: Vec<&String> = lines.iter().filter(|l| l.starts_with("warning")).collect();
    assert_eq!(warnings.len(), 1, "{lines:?}");
    warnings[0].clone()
}

#[test]
fn a_default_run_goes_on_with_hansen_and_warns_once() {
    let hansen = hansen_server();
    let (dir, _) = project_dir(small_project());
    let (files, lines) = run_sources(dir.path(), NOWHERE, &hansen.base, None);
    assert_eq!(files.unwrap(), paths([FILE]));
    assert_eq!(listed(dir.path()), paths([FILE]));
    let warning = one_warning(&lines);
    assert!(
        warning.contains("EU") && warning.contains("failed"),
        "{warning}"
    );
    assert!(warning.contains("Hansen"), "{warning}");
    assert!(warning.contains("--source eu"), "{warning}");
}

#[test]
fn a_failed_eu_try_keeps_the_earlier_eu_file_and_its_entry() {
    let (eu, hansen) = (Eu::values(|_, _| 40), hansen_server());
    let (dir, _) = project_dir(small_project());
    run_sources(dir.path(), &eu.base, &hansen.base, None)
        .0
        .unwrap();
    let before = std::fs::read(dir.path().join(EU_FILE)).unwrap();
    // the area moves, so the file of that run no longer covers the map
    let mut project = Project::load(dir.path()).unwrap();
    project.area.center_lon = 8.0;
    project.save(dir.path()).unwrap();
    let (files, lines) = run_sources(dir.path(), NOWHERE, &hansen.base, None);
    assert_eq!(files.unwrap(), paths([FILE]));
    assert_eq!(listed(dir.path()), paths([EU_FILE, FILE]));
    assert_eq!(std::fs::read(dir.path().join(EU_FILE)).unwrap(), before);
    let warning = one_warning(&lines);
    assert!(warning.contains("EU"), "{warning}");
    assert!(
        lines
            .iter()
            .any(|l| l.contains(EU_FILE) && l.contains("stay")),
        "{lines:?}"
    );
}

#[test]
fn both_sources_failing_name_both() {
    let (dir, _) = project_dir(small_project());
    let before = std::fs::read(dir.path().join("naves.toml")).unwrap();
    let error = run_sources(dir.path(), NOWHERE, NOWHERE, None)
        .0
        .unwrap_err();
    let text = error.to_string();
    assert!(text.contains("the EU source failed"), "{text}");
    assert!(text.contains("the Hansen source failed"), "{text}");
    assert_eq!(
        std::fs::read(dir.path().join("naves.toml")).unwrap(),
        before
    );
}

#[test]
fn a_failing_hansen_keeps_the_whole_eu_file_and_the_list() {
    let eu = Eu::values(|_, _| 40);
    let (dir, _) = project_dir(small_project());
    let before = std::fs::read(dir.path().join("naves.toml")).unwrap();
    let error = run_sources(dir.path(), &eu.base, NOWHERE, None)
        .0
        .unwrap_err();
    let text = error.to_string();
    assert!(
        text.contains("Hansen") && text.contains("--source eu"),
        "{text}"
    );
    assert!(dir.path().join(EU_FILE).exists());
    assert_eq!(
        std::fs::read(dir.path().join("naves.toml")).unwrap(),
        before
    );
}

#[test]
fn source_eu_asks_only_the_eu() {
    let (eu, hansen) = (Eu::values(|_, _| 40), hansen_server());
    let (dir, _) = project_dir(small_project());
    let files = run_sources(dir.path(), &eu.base, &hansen.base, Some(Source::Eu))
        .0
        .unwrap();
    assert_eq!(files, paths([EU_FILE]));
    assert_eq!(listed(dir.path()), paths([EU_FILE]));
    assert_eq!(hansen.asked(), 0);
    // a second run keeps the file
    let requests = eu.asked().len();
    run_sources(dir.path(), &eu.base, &hansen.base, Some(Source::Eu))
        .0
        .unwrap();
    assert_eq!(eu.asked().len(), requests);
}

#[test]
fn an_answer_of_a_wider_box_is_refused() {
    // what the real service does when it is not told otherwise
    let text = eu_refused(Answer::Moved(|[west, south, east, north]| {
        [west, south - 0.01, east, north + 0.01]
    }));
    assert!(text.contains("another box"), "{text}");
}

#[test]
fn an_answer_of_a_shifted_box_is_refused() {
    // one pixel east
    let text = eu_refused(Answer::Moved(|[west, south, east, north]| {
        [west + 0.000_133, south, east + 0.000_133, north]
    }));
    assert!(text.contains("another box"), "{text}");
}

#[test]
fn an_answer_that_does_not_say_where_it_lies_is_refused() {
    let text = eu_refused(Answer::Untagged);
    assert!(text.contains("where it lies"), "{text}");
}

/// The box of [`picture`]: pixels of 0.01 degrees.
const BOX: GeoWindow = GeoWindow {
    south: 47.0,
    west: 12.0,
    north: 47.32,
    east: 12.32,
};

/// 32 x 32 pixels in four tiles of 16, the north-east one left out.
fn picture(shift: f64) -> Vec<u8> {
    let data: Vec<u8> = (0..32 * 32)
        .map(|i| if i % 32 >= 16 && i < 16 * 32 { 0 } else { 7 })
        .collect();
    let place = [BOX.west + shift * 0.01, BOX.north, 0.01, 0.01];
    tiled(32, 32, 16, &data, Some(place))
}

/// [`picture`] with entry `index` of its table of offsets (`table` 0) or byte counts (1) set to `value`.
fn patched(table: usize, index: usize, value: u32) -> Vec<u8> {
    let mut bytes = picture(0.0);
    let at = tables_at(true) + 4 * (4 * table + index);
    bytes[at..at + 4].copy_from_slice(&value.to_le_bytes());
    bytes
}

#[test]
fn a_box_off_by_less_than_half_a_pixel_is_taken() {
    assert!(read_picture(&picture(0.4), BOX, (32, 32)).is_ok());
    assert!(read_picture(&picture(0.6), BOX, (32, 32)).is_err());
    assert!(read_picture(&picture(f64::NAN), BOX, (32, 32)).is_err());
}

#[test]
fn only_a_tile_without_offset_and_count_is_zeros() {
    let data = read_picture(&picture(0.0), BOX, (32, 32)).unwrap();
    assert_eq!((data[0], data[16], data[31 * 32 + 31]), (7, 0, 7));
    for (what, bytes) in [
        ("no count", patched(1, 0, 0)),
        ("no offset", patched(0, 0, 0)),
        ("a count where nothing is", patched(1, 1, 256)),
        ("an offset without a count", patched(0, 1, 8)),
        ("a short tile", patched(1, 0, 255)),
    ] {
        let why = read_picture(&bytes, BOX, (32, 32)).unwrap_err();
        assert!(why.contains("tile"), "{what}: {why}");
    }
}

#[test]
fn a_file_that_cannot_be_written_is_not_blamed_on_the_source() {
    for source in [Source::Eu, Source::Hansen] {
        let (eu, hansen) = (Eu::values(|_, _| 40), hansen_server());
        let (dir, _) = project_dir(small_project());
        // a file where the folder belongs
        std::fs::write(dir.path().join("treecover"), b"x").unwrap();
        let error = run_sources(dir.path(), &eu.base, &hansen.base, Some(source))
            .0
            .unwrap_err();
        assert!(matches!(error, FetchError::Io { .. }), "{error}");
        assert!(!error.to_string().contains("--source"), "{error}");
    }
}

#[test]
fn a_setting_changed_during_the_download_is_kept() {
    let server = Server::serve(World::new(400, |_, _| 80), Behaviour::Ranges);
    let (dir, project) = project_dir(example_project());
    // the editor saves at once, while the fetch still holds the project it was given
    let change = |line: &str| {
        if line.starts_with("wrote ") {
            let mut edited = Project::load(dir.path()).unwrap();
            edited.name = "Renamed".to_string();
            edited.save(dir.path()).unwrap();
        }
    };
    fetch_treecover_with_tiles(
        dir.path(),
        &project,
        &Endpoints {
            eu: NOWHERE,
            hansen: &server.base,
        },
        &TreeCoverRequest {
            source: Some(Source::Hansen),
            refresh: false,
        },
        &change,
        TileShape {
            side: 400,
            block: 4096,
            max_bytes: 1 << 30,
        },
    )
    .unwrap();
    let saved = Project::load(dir.path()).unwrap();
    assert_eq!(saved.name, "Renamed");
    assert_eq!(saved.sources.tree_cover.len(), 1);
    // paths have a slash on every system, so that the project moves between Windows and Linux
    let toml = std::fs::read_to_string(dir.path().join("naves.toml")).unwrap();
    assert!(!toml.contains('\\'), "{toml}");
}

#[test]
fn a_small_piece_is_read() {
    // the tag values of the answer (where it lies) take more room than the pixels of such a piece
    for side in [1_u32, 13] {
        let data = vec![7_u8; (side * side) as usize];
        let step = 0.32 / f64::from(side);
        let place = [BOX.west, BOX.north, step, step];
        let bytes = tiled(side, side, 16, &data, Some(place));
        let read = read_picture(&bytes, BOX, (side, side));
        assert_eq!(read.as_deref(), Ok(data.as_slice()), "{side} x {side}");
    }
}
