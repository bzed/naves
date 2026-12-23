// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! `naves fetch`: which inputs of a project are missing, what a run fetches and what it leaves alone. No test
//! touches the network: the answers come from servers on this machine, from memory, or not at all.

#![expect(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "test helper code; failing loudly is the point"
)]

#[expect(dead_code, reason = "the tree cover tests use the rest of the fake")]
mod eu_fake;

use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use eu_fake::Eu;
use image::ImageEncoder as _;
use naves_core::landcover::GeoWindow;
use naves_core::project::{ImageryFile, Project, TreeCoverFile};
use naves_core::weather::{Monthly, RealWeather, WeatherSettings};
use naves_export::dem_fetch::{DemFetchRequest, TILE_PX, TileGet};
use naves_export::fetch_missing::{Endpoints, FetchReport, Kind, KindOutcome, fetch_missing, plan};
use naves_export::geotiff_write::{CoverMosaic, write_cover};
use naves_export::imagery_fetch::{FetchError, Http};
use naves_export::treecover_fetch;

/// A project of 2 km real ground (a 1 km map) at the Königssee, saved in a fresh folder.
fn small_project() -> (tempfile::TempDir, Project) {
    let dir = tempfile::tempdir().unwrap();
    let project = Project::new("T", 47.571_769, 12.946_451, 2048.0);
    project.save(dir.path()).unwrap();
    (dir, project)
}

/// A path of the repository's fixtures.
fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures")
        .join(name)
}

/// What a run collects from its progress lines.
fn notes() -> (Arc<Mutex<Vec<String>>>, impl Fn(&str)) {
    let seen = Arc::new(Mutex::new(Vec::new()));
    let collect = Arc::clone(&seen);
    let note = move |line: &str| collect.lock().unwrap().push(line.to_string());
    (seen, note)
}

/// The year a run records in the weather table, so that the tests stay deterministic.
const FETCHED_YEAR: u16 = 2026;

// ---- a project that lists a file of every kind, all of them on disk ----

/// Writes a file that no test ever reads: the plan only asks whether it is there.
fn touch(dir: &Path, name: &str) {
    let path = dir.join(name);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, b"x").unwrap();
}

/// The project of [`small_project`], listing one file of every kind, each of them on disk. With `weather` it also
/// holds a valid `[weather.real]`, so that a run has nothing to ask Open-Meteo for.
fn project_with_every_input(project: &Project, dir: &Path, weather: bool) -> Project {
    let mut project = project.clone();
    project.sources.dem = vec!["dem/own.tif".into()];
    project.sources.land_cover = vec!["landcover/own.tif".into()];
    project.sources.osm = vec!["osm/own.osm.pbf".into()];
    project.sources.imagery = vec![own_imagery()];
    if weather {
        project.weather = Some(WeatherSettings {
            real: Some(real_weather()),
            ..WeatherSettings::default()
        });
    }
    touch(dir, "dem/own.tif");
    touch(dir, "landcover/own.tif");
    touch(dir, "osm/own.osm.pbf");
    touch(dir, "imagery/own.tif");
    project.sources.tree_cover = vec![tree_cover_entry("treecover/own.tif")];
    tree_cover_at(dir, "treecover/own.tif", 12.0);
    project.save(dir).unwrap();
    project
}

/// Where `naves treecover fetch` writes the Hansen data.
const HANSEN_FILE: &str = "treecover/hansen_gfc_v1.13.tif";

/// A tree cover file of 2° by 2° from `west` eastwards, 47° to 49° N: the map lies inside the one from 12° E.
fn tree_cover_at(dir: &Path, name: &str, west: f64) {
    let cover = CoverMosaic {
        width: 4,
        height: 4,
        data: vec![50; 16],
    };
    let bounds = GeoWindow {
        south: 47.0,
        west,
        north: 49.0,
        east: west + 2.0,
    };
    write_cover(&dir.join(name), &cover, bounds).unwrap();
}

/// A listed tree cover file of the user's own.
fn tree_cover_entry(path: &str) -> TreeCoverFile {
    TreeCoverFile {
        path: path.into(),
        attribution: "credit".to_string(),
        licence: "CC BY 4.0".to_string(),
        non_commercial: false,
        low_growth: false,
    }
}

/// The months as numbers, so that the table below reads as a year.
const MONTHS: [f64; 12] = [0.0, 1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 7.0, 8.0, 9.0, 10.0, 11.0];

/// One value per month, from a function of the month number, January first.
fn months(value: impl Fn(f64) -> f64) -> Monthly {
    MONTHS.map(value)
}

/// A real weather table with every value in range: a mild year around 480 m.
fn real_weather() -> RealWeather {
    RealWeather {
        source: "Open-Meteo ERA5-Land / ERA5, 1991-2020".to_string(),
        fetched_year: 2026,
        lat: 47.5718,
        lon: 12.9465,
        ref_elevation_m: 480.0,
        t_max_c: months(|m| 2.0 + m),
        t_min_c: months(|m| -6.0 + m),
        wet_days: months(|m| 0.3 + 0.02 * m),
        snow_share: months(|m| 0.01 * m),
        cloud_cover: months(|_m| 0.5),
        rel_humidity: months(|_m| 0.75),
        wind_dir_deg: months(|m| 15.0 * m),
        wind_speed_ms: months(|m| 2.5 + 0.1 * m),
    }
}

/// An imagery file of the user's own.
fn own_imagery() -> ImageryFile {
    ImageryFile {
        path: "imagery/own.tif".into(),
        attribution: "credit".to_string(),
        licence: "CC BY 4.0".to_string(),
        non_commercial: false,
    }
}

// ---- the seams: tiles, the network, servers on this machine ----

/// What a tile source answers: the bytes of a tile, or [`None`] where the source has none.
type Answer = Result<Option<Vec<u8>>, FetchError>;

/// A tile source that answers from memory and records every request.
struct Tiles<F> {
    answer: F,
    calls: Mutex<Vec<(u8, u32, u32)>>,
}

impl<F: Fn(u8, u32, u32) -> Answer + Sync> TileGet for Tiles<F> {
    fn tile(&self, z: u8, x: u32, y: u32) -> Result<Option<Vec<u8>>, FetchError> {
        self.calls.lock().unwrap().push((z, x, y));
        (self.answer)(z, x, y)
    }
}

fn tiles<F: Fn(u8, u32, u32) -> Answer + Sync>(answer: F) -> Tiles<F> {
    Tiles {
        answer,
        calls: Mutex::new(Vec::new()),
    }
}

/// A source that has no tile at all.
fn no_tiles() -> Tiles<impl Fn(u8, u32, u32) -> Answer + Sync> {
    tiles(|_, _, _| Ok(None))
}

/// A flat, lossless webp tile of `height` metres, as Mapterhorn serves it.
fn flat(height: f64) -> Vec<u8> {
    let mut rgb = Vec::new();
    for _ in 0..TILE_PX * TILE_PX {
        let v = height + 32768.0;
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "test data in range"
        )]
        rgb.extend([
            (v / 256.0).floor() as u8,
            (v.floor() % 256.0) as u8,
            (v.fract() * 256.0).floor() as u8,
        ]);
    }
    let mut out = Vec::new();
    image::codecs::webp::WebPEncoder::new_lossless(&mut out)
        .write_image(&rgb, TILE_PX, TILE_PX, image::ExtendedColorType::Rgb8)
        .unwrap();
    out
}

/// A server on this machine that answers every request with `body`.
struct Server {
    base: String,
    seen: Arc<Mutex<Vec<String>>>,
}

impl Server {
    fn serve(body: Vec<u8>) -> Server {
        Server::answer("200 OK", body)
    }

    /// Answers every request with 404, as the Hansen server does where it has no tile.
    fn missing() -> Server {
        Server::answer("404 Not Found", Vec::new())
    }

    fn answer(status: &'static str, body: Vec<u8>) -> Server {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let seen = Arc::new(Mutex::new(Vec::new()));
        let recorded = Arc::clone(&seen);
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { continue };
                let mut request = Vec::new();
                let mut buf = [0_u8; 4096];
                while !request.windows(4).any(|w| w == b"\r\n\r\n") {
                    let Ok(n) = std::io::Read::read(&mut stream, &mut buf) else {
                        break;
                    };
                    if n == 0 {
                        break;
                    }
                    request.extend_from_slice(&buf[..n]);
                }
                // read a POST body too: closing a socket with unread data resets the connection on
                // Windows, and the client then sees "Peer disconnected" instead of the answer
                let head_end = request
                    .windows(4)
                    .position(|w| w == b"\r\n\r\n")
                    .map_or(request.len(), |p| p + 4);
                let length = String::from_utf8_lossy(&request[..head_end])
                    .lines()
                    .find_map(|l| {
                        let (k, v) = l.split_once(':')?;
                        k.trim()
                            .eq_ignore_ascii_case("content-length")
                            .then(|| v.trim().parse::<usize>().ok())?
                    })
                    .unwrap_or(0);
                while request.len() < head_end + length {
                    let Ok(n) = std::io::Read::read(&mut stream, &mut buf) else {
                        break;
                    };
                    if n == 0 {
                        break;
                    }
                    request.extend_from_slice(&buf[..n]);
                }
                recorded
                    .lock()
                    .unwrap()
                    .push(String::from_utf8_lossy(&request).into_owned());
                let head = format!(
                    "HTTP/1.1 {status}\r\ncontent-length: {}\r\nconnection: close\r\n\r\n",
                    body.len()
                );
                stream.write_all(head.as_bytes()).unwrap();
                // the client may have stopped reading already
                let _ = stream.write_all(&body);
            }
        });
        Server {
            base: format!("http://{addr}"),
            seen,
        }
    }

    fn requests(&self) -> usize {
        self.seen.lock().unwrap().len()
    }
}

/// A WMS that answers every `GetMap` with a picture of the size asked for, an Open-Meteo archive query with the
/// synthetic reference period below, and records the requests.
#[derive(Default)]
struct Wms {
    urls: Mutex<Vec<String>>,
}

impl Http for Wms {
    fn get(&self, url: &str, _max: u64, out: &mut dyn std::io::Write) -> Result<(), FetchError> {
        self.urls.lock().unwrap().push(url.to_string());
        if url.contains("/v1/archive") {
            let answer = archive_answer_for(url)?;
            return out.write_all(&answer).map_err(|error| FetchError::Http {
                url: url.to_string(),
                why: error.to_string(),
            });
        }
        let value = |key: &str| -> u32 {
            url.split(['?', '&'])
                .find_map(|p| p.strip_prefix(&format!("{key}=")))
                .and_then(|v| v.parse().ok())
                .unwrap_or(8)
        };
        let image = image::RgbaImage::from_pixel(
            value("width"),
            value("height"),
            image::Rgba([90, 120, 60, 255]),
        );
        let mut png = std::io::Cursor::new(Vec::new());
        image.write_to(&mut png, image::ImageFormat::Png).unwrap();
        out.write_all(png.get_ref()).map_err(|e| FetchError::Http {
            url: url.to_string(),
            why: e.to_string(),
        })
    }

    fn post_json(&self, url: &str, _body: &str, _max: u64) -> Result<Vec<u8>, FetchError> {
        Err(FetchError::Http {
            url: url.to_string(),
            why: "no search in this test".to_string(),
        })
    }
}

impl Wms {
    fn requests(&self) -> usize {
        self.urls.lock().unwrap().len()
    }
}

/// The network of a run whose archive answers fail, and that is like [`Wms`] everywhere else.
struct DownArchive(Wms);

impl Http for DownArchive {
    fn get(&self, url: &str, max: u64, out: &mut dyn std::io::Write) -> Result<(), FetchError> {
        if url.contains("/v1/archive") {
            return Err(FetchError::Http {
                url: url.to_string(),
                why: "the archive is down".to_string(),
            });
        }
        self.0.get(url, max, out)
    }

    fn post_json(&self, url: &str, body: &str, max: u64) -> Result<Vec<u8>, FetchError> {
        self.0.post_json(url, body, max)
    }
}

/// The days of one month of `year`.
fn days_in_month(year: i32, month: u8) -> u8 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        _ if (year % 4 == 0 && year % 100 != 0) || year % 400 == 0 => 29,
        _ => 28,
    }
}

/// Every day of the reference period 1991 to 2020, as (year, month, day).
fn reference_days() -> Vec<(i32, u8, u8)> {
    let mut days = Vec::new();
    for year in 1991..=2020 {
        for month in 1..=12 {
            for day in 1..=days_in_month(year, month) {
                days.push((year, month, day));
            }
        }
    }
    days
}

/// An answer of the Open-Meteo archive for the whole reference period, one value per day from `value` of the month.
/// A month needs 300 valid days (`MIN_VALID_DAYS_PER_MONTH`), so a shorter series is not enough.
fn archive_answer(elevation: f64, columns: &[(&str, &dyn Fn(u8) -> f64)]) -> Vec<u8> {
    let days = reference_days();
    let time: Vec<String> = days
        .iter()
        .map(|(year, month, day)| format!("{year:04}-{month:02}-{day:02}"))
        .collect();
    let mut daily = serde_json::Map::new();
    daily.insert("time".to_string(), serde_json::json!(time));
    for (name, value) in columns {
        let values: Vec<f64> = days.iter().map(|(_, month, _)| value(*month)).collect();
        daily.insert((*name).to_string(), serde_json::json!(values));
    }
    serde_json::to_vec(&serde_json::json!({
        "latitude": 47.5718,
        "longitude": 12.9465,
        "elevation": elevation,
        "daily_units": {"time": "iso8601"},
        "daily": daily,
    }))
    .unwrap()
}

/// The answer of the archive query `url`: the two models the weather fetch asks, one answer each.
fn archive_answer_for(url: &str) -> Result<Vec<u8>, FetchError> {
    if url.contains("models=era5_land") {
        // the temperatures, downscaled to a height of their own
        Ok(archive_answer(
            523.0,
            &[
                ("temperature_2m_max", &|month: u8| 8.0 + f64::from(month)),
                ("temperature_2m_min", &|month: u8| f64::from(month) - 2.0),
            ],
        ))
    } else if url.contains("models=era5") {
        Ok(archive_answer(
            480.0,
            &[
                // every day of an even month is wet, none of an odd one
                ("precipitation_sum", &|month: u8| {
                    if month.is_multiple_of(2) { 5.0 } else { 0.0 }
                }),
                ("snowfall_sum", &|_: u8| 0.0),
                ("cloud_cover_mean", &|_: u8| 50.0),
                ("relative_humidity_2m_mean", &|_: u8| 70.0),
                ("wind_speed_10m_max", &|_: u8| 5.0),
                ("wind_direction_10m_dominant", &|_: u8| 180.0),
            ],
        ))
    } else {
        Err(FetchError::Other(format!(
            "not an Open-Meteo archive request: {url}"
        )))
    }
}

/// A user catalogue that makes `sentinel2-scenes` a WMS: the fetch then goes through the [`Http`] of the test.
fn catalog_at(dir: &Path) -> PathBuf {
    let path = dir.join("imagery-sources.toml");
    std::fs::write(
        &path,
        "[[source]]\nid = \"sentinel2-scenes\"\nname = \"WMS test\"\nkind = \"wms\"\n\
         url = \"https://example.org/wms\"\nlayer = \"ortho\"\nmax_px = 2000\nnative_m = 10.0\n\
         licence = \"CC BY 4.0\"\nattribution = \"Test credit\"\n",
    )
    .unwrap();
    path
}

/// The endpoints that no test may reach: port 1 of this machine refuses every connection at once. The weather host
/// is a name that only the fake `Http` of the test ever sees.
fn unreachable() -> Endpoints<'static> {
    Endpoints {
        land_cover_base: "http://127.0.0.1:1",
        tree_cover: treecover_fetch::Endpoints {
            eu: "http://127.0.0.1:1",
            hansen: "http://127.0.0.1:1",
        },
        overpass: "http://127.0.0.1:1/api/interpreter",
        weather_base: "https://weather.example",
        ..Endpoints::default()
    }
}

// ---- the tests ----

#[test]
fn fetch_skips_kinds_that_are_there() {
    let (dir, base) = small_project();
    project_with_every_input(&base, dir.path(), true);
    let land_cover = Server::serve(std::fs::read(fixture("landcover/koenigssee.tif")).unwrap());
    let overpass = Server::serve(b"{}".to_vec());
    let catalog = catalog_at(dir.path());
    let endpoints = Endpoints {
        land_cover_base: land_cover.base.as_str(),
        overpass: overpass.base.as_str(),
        imagery_catalog: Some(&catalog),
        ..unreachable()
    };
    let tiles = no_tiles();
    let wms = Wms::default();
    let (lines, note) = notes();
    let report = fetch_missing(dir.path(), &endpoints, FETCHED_YEAR, &tiles, &wms, &note).unwrap();

    for kind in Kind::ALL {
        let outcome = report
            .kinds
            .iter()
            .find(|k| k.kind == kind)
            .unwrap_or_else(|| panic!("no outcome for {kind:?}"));
        assert!(!outcome.kept.is_empty(), "{kind:?} was not kept");
        assert!(
            outcome.added.is_empty(),
            "{kind:?} was fetched: {outcome:?}"
        );
        assert!(outcome.failed.is_none(), "{kind:?} failed: {outcome:?}");
    }
    assert_eq!(report.kinds.len(), 5);
    // the weather table is there too, so the run had nothing to ask either
    assert_eq!(report.weather, None);
    // nothing asked the tiles, the servers or the imagery: a kind with a file that is there is left alone
    assert!(tiles.calls.lock().unwrap().is_empty());
    assert_eq!(wms.requests(), 0);
    assert_eq!(land_cover.requests(), 0);
    assert_eq!(overpass.requests(), 0);
    assert!(
        !lines.lock().unwrap().iter().any(|l| l.contains("asking")),
        "{:?}",
        lines.lock().unwrap()
    );
}

#[test]
fn fetch_reports_a_listed_file_that_is_missing() {
    // the kind has a file that is there, so it is left alone, and the file that is gone is still named
    let (dir, base) = small_project();
    project_with_every_input(&base, dir.path(), true);
    let mut project = Project::load(dir.path()).unwrap();
    project.sources.dem.push("dem/gone.tif".into());
    project.save(dir.path()).unwrap();
    let catalog = catalog_at(dir.path());
    let endpoints = Endpoints {
        imagery_catalog: Some(&catalog),
        ..unreachable()
    };
    let tiles = no_tiles();
    let report = fetch_missing(
        dir.path(),
        &endpoints,
        FETCHED_YEAR,
        &tiles,
        &Wms::default(),
        &|_| {},
    )
    .unwrap();
    let elevation = report
        .kinds
        .iter()
        .find(|k| k.kind == Kind::Elevation)
        .unwrap();
    assert_eq!(elevation.kept, vec![PathBuf::from("dem/own.tif")]);
    assert_eq!(elevation.gone, vec![PathBuf::from("dem/gone.tif")]);
    assert!(elevation.added.is_empty(), "{elevation:?}");
    assert!(elevation.failed.is_none());
    // the file stays listed: a run never takes a source off the list behind the user's back
    let listed = Project::load(dir.path()).unwrap();
    assert_eq!(
        listed.sources.dem,
        vec![PathBuf::from("dem/own.tif"), PathBuf::from("dem/gone.tif")]
    );
    // and one file of every other kind is there too
    for kind in [
        Kind::LandCover,
        Kind::TreeCover,
        Kind::OpenStreetMap,
        Kind::Imagery,
    ] {
        let outcome = report.kinds.iter().find(|k| k.kind == kind).unwrap();
        assert!(
            outcome.added.is_empty() && outcome.gone.is_empty(),
            "{outcome:?}"
        );
    }
    assert!(tiles.calls.lock().unwrap().is_empty());
}

#[test]
fn a_successful_fetch_replaces_listed_files_that_are_gone() {
    // the elevation lists two files that are gone and none that is there: the fetch takes their place
    let (dir, base) = small_project();
    let mut project = base;
    project.sources.dem = vec![
        "dem/Copernicus_E012_00_DEM.tif".into(),
        "dem/Copernicus_E013_00_DEM.tif".into(),
    ];
    project.save(dir.path()).unwrap();
    let catalog = catalog_at(dir.path());
    // the EU has nothing here
    let eu = Eu::values(|_, _| 0);
    let endpoints = Endpoints {
        tree_cover: treecover_fetch::Endpoints {
            eu: eu.base.as_str(),
            ..unreachable().tree_cover
        },
        dem_request: DemFetchRequest {
            zoom: Some(14),
            ..DemFetchRequest::default()
        },
        imagery_catalog: Some(&catalog),
        ..unreachable()
    };
    let tiles = tiles(|_, _, _| Ok(Some(flat(500.0))));
    let report = fetch_missing(
        dir.path(),
        &endpoints,
        FETCHED_YEAR,
        &tiles,
        &Wms::default(),
        &|_| {},
    )
    .unwrap();
    let elevation = report
        .kinds
        .iter()
        .find(|k| k.kind == Kind::Elevation)
        .unwrap();
    assert!(elevation.failed.is_none(), "{elevation:?}");
    assert_eq!(
        elevation.added,
        vec![PathBuf::from("dem/mapterhorn_dtm.tif")]
    );
    assert!(dir.path().join("dem/mapterhorn_dtm.tif").is_file());
    // the files that are gone were replaced, so they are not reported as missing any more
    assert_eq!(
        elevation.replaced,
        vec![
            PathBuf::from("dem/Copernicus_E012_00_DEM.tif"),
            PathBuf::from("dem/Copernicus_E013_00_DEM.tif")
        ]
    );
    assert!(elevation.gone.is_empty(), "{elevation:?}");
    assert_eq!(
        elevation.replaced_line().as_deref(),
        Some(
            "elevation: replaced dem/Copernicus_E012_00_DEM.tif, dem/Copernicus_E013_00_DEM.tif \
             (not on disk)"
        )
    );
    // the project lists the file the fetch wrote, and neither of the ones that were gone
    let listed = Project::load(dir.path()).unwrap();
    assert_eq!(
        listed.sources.dem,
        vec![PathBuf::from("dem/mapterhorn_dtm.tif")]
    );
    // and the kind is not fetched a second time
    let after = plan(dir.path(), &Project::load(dir.path()).unwrap());
    let elevation = after.iter().find(|s| s.kind == Kind::Elevation).unwrap();
    assert!(!elevation.fetch, "{elevation:?}");
}

#[test]
fn a_fetched_file_with_the_name_of_a_listed_one_stays_listed() {
    // the land cover lists the WorldCover tile that the fetch writes under that same name: afterwards the file is
    // on disk, so it is neither missing nor replaced
    let (dir, base) = small_project();
    let tile = "landcover/ESA_WorldCover_10m_2021_v200_N45E012_Map.tif";
    let mut project = base;
    project.sources.land_cover = vec![PathBuf::from(tile)];
    project.save(dir.path()).unwrap();
    let land_cover = Server::serve(std::fs::read(fixture("landcover/koenigssee.tif")).unwrap());
    let catalog = catalog_at(dir.path());
    let endpoints = Endpoints {
        land_cover_base: land_cover.base.as_str(),
        dem_request: DemFetchRequest {
            zoom: Some(14),
            ..DemFetchRequest::default()
        },
        imagery_catalog: Some(&catalog),
        ..unreachable()
    };
    let tiles = tiles(|_, _, _| Ok(Some(flat(500.0))));
    let report = fetch_missing(
        dir.path(),
        &endpoints,
        FETCHED_YEAR,
        &tiles,
        &Wms::default(),
        &|_| {},
    )
    .unwrap();
    let outcome = report
        .kinds
        .iter()
        .find(|k| k.kind == Kind::LandCover)
        .unwrap();
    assert!(outcome.failed.is_none(), "{outcome:?}");
    assert_eq!(outcome.added, vec![PathBuf::from(tile)]);
    assert!(outcome.gone.is_empty(), "{outcome:?}");
    assert!(outcome.replaced.is_empty(), "{outcome:?}");
    assert_eq!(
        Project::load(dir.path()).unwrap().sources.land_cover,
        vec![PathBuf::from(tile)]
    );
    assert!(dir.path().join(tile).is_file());
}

#[test]
fn a_failed_fetch_keeps_the_listed_files() {
    // the elevation lists a file that is gone, and the tiles cannot be had: the list is left as it was
    let (dir, base) = small_project();
    let mut project = base;
    project.sources.dem = vec!["dem/gone.tif".into()];
    project.save(dir.path()).unwrap();
    let catalog = catalog_at(dir.path());
    // the EU has nothing here
    let eu = Eu::values(|_, _| 0);
    let endpoints = Endpoints {
        tree_cover: treecover_fetch::Endpoints {
            eu: eu.base.as_str(),
            ..unreachable().tree_cover
        },
        dem_request: DemFetchRequest {
            zoom: Some(14),
            ..DemFetchRequest::default()
        },
        imagery_catalog: Some(&catalog),
        ..unreachable()
    };
    let broken = tiles(|_, _, _| {
        Err(FetchError::Http {
            url: "http://tiles.test/0/0/0.webp".to_string(),
            why: "the server is down".to_string(),
        })
    });
    let report = fetch_missing(
        dir.path(),
        &endpoints,
        FETCHED_YEAR,
        &broken,
        &Wms::default(),
        &|_| {},
    )
    .unwrap();
    let elevation = report
        .kinds
        .iter()
        .find(|k| k.kind == Kind::Elevation)
        .unwrap();
    assert!(elevation.failed.is_some(), "{elevation:?}");
    assert!(elevation.added.is_empty(), "{elevation:?}");
    // nothing was replaced: the file is still named as missing, with the command that writes a new one
    assert!(elevation.replaced.is_empty(), "{elevation:?}");
    assert_eq!(elevation.replaced_line(), None);
    assert_eq!(elevation.gone, vec![PathBuf::from("dem/gone.tif")]);
    let listed = Project::load(dir.path()).unwrap();
    assert_eq!(listed.sources.dem, vec![PathBuf::from("dem/gone.tif")]);
}

#[test]
fn one_failing_kind_does_not_stop_the_others() {
    // nothing is listed: all five kinds are fetched, and the elevation fails
    let (dir, _) = small_project();
    let land_cover = Server::serve(std::fs::read(fixture("landcover/koenigssee.tif")).unwrap());
    let overpass = Server::serve(
        std::fs::read(
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fuzz/corpus/osm_overpass_json/valid"),
        )
        .unwrap(),
    );
    let catalog = catalog_at(dir.path());
    let endpoints = Endpoints {
        land_cover_base: land_cover.base.as_str(),
        overpass: overpass.base.as_str(),
        imagery_catalog: Some(&catalog),
        ..unreachable()
    };
    let broken = tiles(|_, _, _| {
        Err(FetchError::Http {
            url: "http://tiles.test/0/0/0.webp".to_string(),
            why: "the server is down".to_string(),
        })
    });
    let wms = Wms::default();
    let report =
        fetch_missing(dir.path(), &endpoints, FETCHED_YEAR, &broken, &wms, &|_| {}).unwrap();

    assert_eq!(report.kinds.len(), 5, "every kind is reported");
    let elevation = report
        .kinds
        .iter()
        .find(|k| k.kind == Kind::Elevation)
        .unwrap();
    let reason = elevation.failed.clone().expect("the elevation failed");
    assert!(reason.contains("down"), "{reason}");
    assert_eq!(elevation.added, [] as [PathBuf; 0]);
    assert!(
        !broken.calls.lock().unwrap().is_empty(),
        "the tiles were asked"
    );

    let land_cover_out = report
        .kinds
        .iter()
        .find(|k| k.kind == Kind::LandCover)
        .unwrap();
    assert!(land_cover_out.failed.is_none(), "{land_cover_out:?}");
    assert_eq!(
        land_cover_out.added,
        vec![PathBuf::from(
            "landcover/ESA_WorldCover_10m_2021_v200_N45E012_Map.tif"
        )]
    );
    assert!(land_cover.requests() > 0);

    let osm = report
        .kinds
        .iter()
        .find(|k| k.kind == Kind::OpenStreetMap)
        .unwrap();
    assert!(osm.failed.is_none(), "{osm:?}");
    assert_eq!(osm.added, vec![PathBuf::from("osm/overpass.osm.pbf")]);
    assert!(dir.path().join("osm/copy.osm.pbf").is_file(), "imported");

    let imagery = report
        .kinds
        .iter()
        .find(|k| k.kind == Kind::Imagery)
        .unwrap();
    assert!(imagery.failed.is_none(), "{imagery:?}");
    assert_eq!(imagery.added.len(), 1, "{imagery:?}");
    let file = dir.path().join(&imagery.added[0]);
    assert!(file.is_file(), "{} is not there", file.display());
    assert!(wms.requests() > 0);
}

#[test]
fn a_kind_with_no_listed_file_is_fetched() {
    let (dir, _) = small_project();
    let catalog = catalog_at(dir.path());
    // the EU has nothing here
    let eu = Eu::values(|_, _| 0);
    let endpoints = Endpoints {
        tree_cover: treecover_fetch::Endpoints {
            eu: eu.base.as_str(),
            ..unreachable().tree_cover
        },
        dem_request: DemFetchRequest {
            zoom: Some(14),
            ..DemFetchRequest::default()
        },
        imagery_catalog: Some(&catalog),
        ..unreachable()
    };
    let tiles = tiles(|_, _, _| Ok(Some(flat(500.0))));
    let project = Project::load(dir.path()).unwrap();
    let before = plan(dir.path(), &project);
    assert!(before.iter().all(|state| state.fetch), "{before:?}");
    assert!(
        before
            .iter()
            .all(|state| state.kept.is_empty() && state.gone.is_empty()),
        "{before:?}"
    );
    let report = fetch_missing(
        dir.path(),
        &endpoints,
        FETCHED_YEAR,
        &tiles,
        &Wms::default(),
        &|_| {},
    )
    .unwrap();
    let elevation = report
        .kinds
        .iter()
        .find(|k| k.kind == Kind::Elevation)
        .unwrap();
    assert_eq!(
        elevation.added,
        vec![PathBuf::from("dem/mapterhorn_dtm.tif")]
    );
    // what a run added is on the list, so the next run leaves it alone
    let after = plan(dir.path(), &Project::load(dir.path()).unwrap());
    let elevation = after.iter().find(|s| s.kind == Kind::Elevation).unwrap();
    assert!(!elevation.fetch);
    assert_eq!(
        elevation.kept,
        vec![PathBuf::from("dem/mapterhorn_dtm.tif")]
    );
}

// ---- the weather: the one input a project has without a file ----

#[test]
fn fetch_missing_fetches_weather() {
    // every file is there, the weather table is not: the run asks Open-Meteo for it and writes it
    let (dir, base) = small_project();
    project_with_every_input(&base, dir.path(), false);
    let endpoints = unreachable();
    let wms = Wms::default();
    let (lines, note) = notes();
    let report = fetch_missing(
        dir.path(),
        &endpoints,
        FETCHED_YEAR,
        &no_tiles(),
        &wms,
        &note,
    )
    .unwrap();

    let height = report
        .weather
        .expect("the weather was fetched")
        .expect("the fetch worked");
    assert!((height - 523.0).abs() < 1e-9, "{height}");
    // both models were asked, one answer each
    assert_eq!(wms.requests(), 2, "{:?}", wms.urls.lock().unwrap());
    // the run does not count the table as a file it added
    assert!(report.kinds.iter().all(|kind| kind.added.is_empty()));
    assert!(
        lines.lock().unwrap().iter().any(|l| l.contains("era5")),
        "{:?}",
        lines.lock().unwrap()
    );

    // `naves.toml` holds the table now, for the place and the year of the run
    let real = Project::load(dir.path())
        .unwrap()
        .weather
        .expect("the [weather] section")
        .real
        .expect("the real weather in naves.toml");
    assert_eq!(real.fetched_year, FETCHED_YEAR);
    assert!((real.ref_elevation_m - 523.0).abs() < 1e-9);
    assert!((real.lat - 47.5718).abs() < 1e-9);
    assert!((real.lon - 12.9465).abs() < 1e-9);
    // and the next run leaves it alone
    let again = fetch_missing(
        dir.path(),
        &endpoints,
        FETCHED_YEAR,
        &no_tiles(),
        &wms,
        &|_| {},
    )
    .unwrap();
    assert_eq!(again.weather, None);
    assert_eq!(
        wms.requests(),
        2,
        "a table that is there is not fetched again"
    );
}

#[test]
fn fetch_missing_keeps_weather() {
    // the table is there already: no question to Open-Meteo, and nothing to report
    let (dir, base) = small_project();
    project_with_every_input(&base, dir.path(), true);
    let wms = Wms::default();
    let report = fetch_missing(
        dir.path(),
        &unreachable(),
        FETCHED_YEAR,
        &no_tiles(),
        &wms,
        &|_| {},
    )
    .unwrap();
    assert_eq!(report.weather, None);
    assert_eq!(wms.requests(), 0, "{:?}", wms.urls.lock().unwrap());
}

#[test]
fn fetch_missing_weather_failure_reported() {
    // the archive answers nothing, and the other kinds are fetched anyway
    let (dir, base) = small_project();
    let mut project = project_with_every_input(&base, dir.path(), false);
    project.sources.dem = Vec::new();
    project.save(dir.path()).unwrap();
    let endpoints = Endpoints {
        dem_request: DemFetchRequest {
            zoom: Some(14),
            ..DemFetchRequest::default()
        },
        ..unreachable()
    };
    let tiles = tiles(|_, _, _| Ok(Some(flat(500.0))));
    let (lines, note) = notes();
    let report = fetch_missing(
        dir.path(),
        &endpoints,
        FETCHED_YEAR,
        &tiles,
        &DownArchive(Wms::default()),
        &note,
    )
    .unwrap();

    let reason = report
        .weather
        .expect("the weather was tried")
        .expect_err("the archive is down");
    assert!(reason.contains("the archive is down"), "{reason}");
    // the elevation was fetched all the same
    let elevation = report
        .kinds
        .iter()
        .find(|k| k.kind == Kind::Elevation)
        .unwrap();
    assert!(elevation.failed.is_none(), "{elevation:?}");
    assert_eq!(
        elevation.added,
        vec![PathBuf::from("dem/mapterhorn_dtm.tif")]
    );
    // the run said what it asked for before the archive failed
    assert!(
        lines.lock().unwrap().iter().any(|l| l.contains("asking")),
        "{:?}",
        lines.lock().unwrap()
    );
    // a table that does not arrive is not written
    let after = Project::load(dir.path()).unwrap();
    assert!(after.weather.is_none(), "{:?}", after.weather);
}

#[test]
fn every_fetched_file_stays_listed() {
    // nothing is listed and every kind works: each fetch saves the project, and none may undo an earlier one
    let (dir, _) = small_project();
    // already there, so that the fetch of the tree cover lists it without the network
    tree_cover_at(dir.path(), HANSEN_FILE, 12.0);
    let land_cover = Server::serve(std::fs::read(fixture("landcover/koenigssee.tif")).unwrap());
    let overpass = Server::serve(
        std::fs::read(
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fuzz/corpus/osm_overpass_json/valid"),
        )
        .unwrap(),
    );
    let catalog = catalog_at(dir.path());
    // the EU has nothing here
    let eu = Eu::values(|_, _| 0);
    let endpoints = Endpoints {
        tree_cover: treecover_fetch::Endpoints {
            eu: eu.base.as_str(),
            ..unreachable().tree_cover
        },
        dem_request: DemFetchRequest {
            zoom: Some(14),
            ..DemFetchRequest::default()
        },
        land_cover_base: land_cover.base.as_str(),
        overpass: overpass.base.as_str(),
        imagery_catalog: Some(&catalog),
        ..unreachable()
    };
    let tiles = tiles(|_, _, _| Ok(Some(flat(500.0))));
    let report = fetch_missing(
        dir.path(),
        &endpoints,
        FETCHED_YEAR,
        &tiles,
        &Wms::default(),
        &|_| {},
    )
    .unwrap();
    assert_eq!(report.failures().count(), 0, "{report:?}");
    let sources = Project::load(dir.path()).unwrap().sources;
    assert_eq!(sources.dem.len(), 1, "{sources:?}");
    assert_eq!(sources.land_cover.len(), 1, "{sources:?}");
    assert_eq!(sources.tree_cover.len(), 1, "{sources:?}");
    assert_eq!(sources.osm.len(), 1, "{sources:?}");
    assert_eq!(sources.imagery.len(), 1, "{sources:?}");
}

/// The outcome of `kind` in `report`.
fn outcome(report: &FetchReport, kind: Kind) -> &KindOutcome {
    report.kinds.iter().find(|k| k.kind == kind).unwrap()
}

/// A run for a project whose kinds are all there except the tree cover, with Hansen at `hansen` and an EU service
/// that has nothing.
fn run_with_hansen(dir: &Path, hansen: &str) -> FetchReport {
    let eu = Eu::values(|_, _| 0);
    let endpoints = Endpoints {
        tree_cover: treecover_fetch::Endpoints {
            eu: eu.base.as_str(),
            hansen,
        },
        ..unreachable()
    };
    fetch_missing(
        dir,
        &endpoints,
        FETCHED_YEAR,
        &no_tiles(),
        &Wms::default(),
        &|_| {},
    )
    .unwrap()
}

#[test]
fn tree_cover_is_fetched_after_the_land_cover() {
    assert_eq!(Kind::ALL[1], Kind::LandCover);
    assert_eq!(Kind::ALL[2], Kind::TreeCover);
    assert_eq!(Kind::TreeCover.name(), "tree cover");
    assert_eq!(Kind::TreeCover.field(), "sources.tree_cover");
    assert_eq!(Kind::TreeCover.command(), "naves treecover fetch");
    let (dir, _) = small_project();
    let land_cover = Server::serve(std::fs::read(fixture("landcover/koenigssee.tif")).unwrap());
    let hansen = Server::missing();
    let eu = Eu::values(|_, _| 40);
    let catalog = catalog_at(dir.path());
    let endpoints = Endpoints {
        land_cover_base: land_cover.base.as_str(),
        tree_cover: treecover_fetch::Endpoints {
            eu: eu.base.as_str(),
            hansen: hansen.base.as_str(),
        },
        imagery_catalog: Some(&catalog),
        ..unreachable()
    };
    let (lines, note) = notes();
    let report = fetch_missing(
        dir.path(),
        &endpoints,
        FETCHED_YEAR,
        &no_tiles(),
        &Wms::default(),
        &note,
    )
    .unwrap();
    assert!(hansen.requests() > 0);
    let tree_cover = outcome(&report, Kind::TreeCover);
    assert!(tree_cover.failed.is_none(), "{tree_cover:?}");
    // the EU's data comes with the default request
    assert_eq!(
        tree_cover.added,
        vec![PathBuf::from("treecover/eu_tcd_2018.tif")]
    );
    let lines = lines.lock().unwrap();
    let at = |text: &str| lines.iter().position(|l| l.contains(text)).unwrap();
    assert!(at("wrote landcover/") < at("EU: "), "{lines:?}");
    assert!(at("EU: ") < at("Hansen: "), "{lines:?}");
}

#[test]
fn a_failed_tree_cover_does_not_stop_the_rest() {
    let (dir, base) = small_project();
    project_with_every_input(&base, dir.path(), true);
    let mut project = Project::load(dir.path()).unwrap();
    project.sources.tree_cover = Vec::new();
    project.sources.osm = Vec::new();
    project.save(dir.path()).unwrap();
    let overpass = Server::serve(
        std::fs::read(
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fuzz/corpus/osm_overpass_json/valid"),
        )
        .unwrap(),
    );
    let endpoints = Endpoints {
        overpass: overpass.base.as_str(),
        ..unreachable()
    };
    let report = fetch_missing(
        dir.path(),
        &endpoints,
        FETCHED_YEAR,
        &no_tiles(),
        &Wms::default(),
        &|_| {},
    )
    .unwrap();
    assert!(outcome(&report, Kind::TreeCover).failed.is_some());
    let osm = outcome(&report, Kind::OpenStreetMap);
    assert_eq!(osm.added, vec![PathBuf::from("osm/overpass.osm.pbf")]);
    assert_eq!(report.failures().count(), 1, "{report:?}");
}

#[test]
fn a_tree_cover_file_for_another_area_counts_as_missing() {
    let (dir, base) = small_project();
    project_with_every_input(&base, dir.path(), true);
    let mut project = Project::load(dir.path()).unwrap();
    project.sources.tree_cover = vec![
        tree_cover_entry("treecover/elsewhere.tif"),
        tree_cover_entry("treecover/unreadable.tif"),
    ];
    project.save(dir.path()).unwrap();
    tree_cover_at(dir.path(), "treecover/elsewhere.tif", 20.0);
    touch(dir.path(), "treecover/unreadable.tif");
    let state = |dir: &Path| {
        let project = Project::load(dir).unwrap();
        plan(dir, &project)
            .into_iter()
            .find(|s| s.kind == Kind::TreeCover)
            .unwrap()
    };
    let before = state(dir.path());
    assert!(before.fetch, "{before:?}");
    // both are on disk: they are the user's, and nothing is reported as gone
    assert_eq!(before.kept.len(), 2, "{before:?}");
    assert!(before.gone.is_empty(), "{before:?}");

    // the fetched file's own name is no proof either: the area may have moved
    let mut project = Project::load(dir.path()).unwrap();
    project
        .sources
        .tree_cover
        .push(tree_cover_entry(HANSEN_FILE));
    project.save(dir.path()).unwrap();
    tree_cover_at(dir.path(), HANSEN_FILE, 20.0);
    let moved = state(dir.path());
    assert!(moved.fetch, "{moved:?}");
    project.sources.tree_cover.pop();
    project.save(dir.path()).unwrap();

    // the fetched file is added at the end and the others stay
    tree_cover_at(dir.path(), HANSEN_FILE, 12.0);
    let report = run_with_hansen(dir.path(), "http://127.0.0.1:1");
    let tree_cover = outcome(&report, Kind::TreeCover);
    assert_eq!(tree_cover.added, vec![PathBuf::from(HANSEN_FILE)]);
    assert!(tree_cover.failed.is_none(), "{tree_cover:?}");
    let listed: Vec<PathBuf> = Project::load(dir.path())
        .unwrap()
        .sources
        .tree_cover
        .into_iter()
        .map(|file| file.path)
        .collect();
    assert_eq!(
        listed,
        [
            "treecover/elsewhere.tif",
            "treecover/unreadable.tif",
            HANSEN_FILE
        ]
        .map(PathBuf::from)
    );
    // one file that covers the map is enough
    assert!(!state(dir.path()).fetch);
}

#[test]
fn a_gone_tree_cover_file_stays_listed_when_nothing_is_measured() {
    // the fetch works and writes no file, so nothing takes the place of the gone one
    let (dir, base) = small_project();
    project_with_every_input(&base, dir.path(), true);
    let mut project = Project::load(dir.path()).unwrap();
    project.sources.tree_cover = vec![tree_cover_entry("treecover/gone.tif")];
    project.save(dir.path()).unwrap();
    let hansen = Server::missing();
    let report = run_with_hansen(dir.path(), &hansen.base);
    let tree_cover = outcome(&report, Kind::TreeCover);
    assert!(tree_cover.failed.is_none(), "{tree_cover:?}");
    assert!(tree_cover.added.is_empty(), "{tree_cover:?}");
    assert!(tree_cover.replaced.is_empty(), "{tree_cover:?}");
    assert_eq!(tree_cover.gone, vec![PathBuf::from("treecover/gone.tif")]);
    let listed = Project::load(dir.path()).unwrap().sources.tree_cover;
    assert_eq!(listed, vec![tree_cover_entry("treecover/gone.tif")]);
    assert!(!report.nothing_to_fetch(), "the tree cover was asked for");
    // the report says what happened, and does not send the user to the command that just wrote nothing
    assert_eq!(
        tree_cover.state_line().as_deref(),
        Some("tree cover: nothing measured here, no file written")
    );
    assert_eq!(
        tree_cover.gone_lines(),
        ["tree cover: treecover/gone.tif is missing (listed in sources.tree_cover)"]
    );
}

#[test]
fn a_project_file_that_breaks_during_a_run_fails_the_kinds_after_it() {
    // nothing is listed; the elevation fails and leaves a project file that cannot be read behind
    let (dir, _) = small_project();
    let project_file = dir.path().join("naves.toml");
    let broken = tiles(move |_, _, _| {
        std::fs::write(&project_file, "not a project [").unwrap();
        Err(FetchError::Other("the tiles are down".to_string()))
    });
    let endpoints = Endpoints {
        dem_request: DemFetchRequest {
            zoom: Some(14),
            ..DemFetchRequest::default()
        },
        ..unreachable()
    };
    let report = fetch_missing(
        dir.path(),
        &endpoints,
        FETCHED_YEAR,
        &broken,
        &Wms::default(),
        &|_| {},
    )
    .expect("the outcomes of the run are not thrown away");
    assert_eq!(report.failures().count(), 5, "{report:?}");
    assert!(report.weather.as_ref().is_some_and(Result::is_err));
}
