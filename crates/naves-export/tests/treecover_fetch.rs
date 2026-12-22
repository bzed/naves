// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! `naves treecover fetch`: the Hansen tiles a window needs, what a fetch downloads and what it writes. No
//! network: the answers come from a server on this machine that serves small synthetic tiles by range requests.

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

use std::collections::BTreeMap;
use std::io::{Cursor, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use naves_core::landcover::GeoWindow;
use naves_core::project::{Project, TreeCoverFile};
use naves_core::treecover::TreeCover;
use naves_export::dem_fetch::fetch_window;
use naves_export::imagery_fetch::FetchError;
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
        let file = std::fs::File::open(dir.join(FILE)).unwrap();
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

    fn centres(&self) -> impl Iterator<Item = (f64, f64, u8)> + '_ {
        let pixel = self.pixel_deg();
        self.data.iter().enumerate().map(move |(i, &v)| {
            let (row, col) = (i as u32 / self.width, i as u32 % self.width);
            (
                self.bounds.north - (f64::from(row) + 0.5) * pixel,
                self.bounds.west + (f64::from(col) + 0.5) * pixel,
                v,
            )
        })
    }

    fn at(&self, lat: f64, lon: f64) -> u8 {
        let pixel = self.pixel_deg();
        let row = ((self.bounds.north - lat) / pixel).floor() as u32;
        let col = ((lon - self.bounds.west) / pixel).floor() as u32;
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
    run(dir.path(), &server, 400, false).0.unwrap();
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
