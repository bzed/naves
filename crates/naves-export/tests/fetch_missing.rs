// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! `naves fetch`: which inputs of a project are missing, what a run fetches and what it leaves alone. No test
//! touches the network: the answers come from servers on this machine, from memory, or not at all.

#![expect(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "test helper code; failing loudly is the point"
)]

use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use image::ImageEncoder as _;
use naves_core::project::{ImageryFile, Project};
use naves_export::dem_fetch::{DemFetchRequest, TILE_PX, TileGet};
use naves_export::fetch_missing::{Endpoints, Kind, fetch_missing, plan};
use naves_export::imagery_fetch::{FetchError, Http};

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

// ---- a project that lists a file of every kind, all of them on disk ----

/// Writes a file that no test ever reads: the plan only asks whether it is there.
fn touch(dir: &Path, name: &str) {
    let path = dir.join(name);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, b"x").unwrap();
}

/// The project of [`small_project`], listing one file of every kind, each of them on disk.
fn project_with_every_input(project: &Project, dir: &Path) -> Project {
    let mut project = project.clone();
    project.sources.dem = vec!["dem/own.tif".into()];
    project.sources.land_cover = vec!["landcover/own.tif".into()];
    project.sources.osm = vec!["osm/own.osm.pbf".into()];
    project.sources.imagery = vec![own_imagery()];
    touch(dir, "dem/own.tif");
    touch(dir, "landcover/own.tif");
    touch(dir, "osm/own.osm.pbf");
    touch(dir, "imagery/own.tif");
    project.save(dir).unwrap();
    project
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
                    "HTTP/1.1 200 OK\r\ncontent-length: {}\r\nconnection: close\r\n\r\n",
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

/// A WMS that answers every `GetMap` with a picture of the size asked for, and records the requests.
#[derive(Default)]
struct Wms {
    urls: Mutex<Vec<String>>,
}

impl Http for Wms {
    fn get(&self, url: &str, _max: u64, out: &mut dyn std::io::Write) -> Result<(), FetchError> {
        self.urls.lock().unwrap().push(url.to_string());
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

/// The endpoints that no test may reach: port 1 of this machine refuses every connection at once.
fn unreachable() -> Endpoints<'static> {
    Endpoints {
        land_cover_base: "http://127.0.0.1:1",
        overpass: "http://127.0.0.1:1/api/interpreter",
        ..Endpoints::default()
    }
}

// ---- the tests ----

#[test]
fn fetch_skips_kinds_that_are_there() {
    let (dir, base) = small_project();
    project_with_every_input(&base, dir.path());
    let land_cover = Server::serve(std::fs::read(fixture("landcover/koenigssee.tif")).unwrap());
    let overpass = Server::serve(b"{}".to_vec());
    let catalog = catalog_at(dir.path());
    let endpoints = Endpoints {
        land_cover_base: land_cover.base.as_str(),
        overpass: overpass.base.as_str(),
        imagery_catalog: Some(&catalog),
        ..Endpoints::default()
    };
    let tiles = no_tiles();
    let wms = Wms::default();
    let (lines, note) = notes();
    let report = fetch_missing(dir.path(), &endpoints, &tiles, &wms, &note).unwrap();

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
    assert_eq!(report.kinds.len(), 4);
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
    project_with_every_input(&base, dir.path());
    let mut project = Project::load(dir.path()).unwrap();
    project.sources.dem.push("dem/gone.tif".into());
    project.save(dir.path()).unwrap();
    let catalog = catalog_at(dir.path());
    let endpoints = Endpoints {
        imagery_catalog: Some(&catalog),
        ..unreachable()
    };
    let tiles = no_tiles();
    let report = fetch_missing(dir.path(), &endpoints, &tiles, &Wms::default(), &|_| {}).unwrap();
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
    for kind in [Kind::LandCover, Kind::OpenStreetMap, Kind::Imagery] {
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
    let endpoints = Endpoints {
        dem_request: DemFetchRequest {
            zoom: Some(14),
            ..DemFetchRequest::default()
        },
        imagery_catalog: Some(&catalog),
        ..unreachable()
    };
    let tiles = tiles(|_, _, _| Ok(Some(flat(500.0))));
    let report = fetch_missing(dir.path(), &endpoints, &tiles, &Wms::default(), &|_| {}).unwrap();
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
    let report = fetch_missing(dir.path(), &endpoints, &tiles, &Wms::default(), &|_| {}).unwrap();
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
    let endpoints = Endpoints {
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
    let report = fetch_missing(dir.path(), &endpoints, &broken, &Wms::default(), &|_| {}).unwrap();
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
    // nothing is listed: all four kinds are fetched, and the elevation fails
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
        ..Endpoints::default()
    };
    let broken = tiles(|_, _, _| {
        Err(FetchError::Http {
            url: "http://tiles.test/0/0/0.webp".to_string(),
            why: "the server is down".to_string(),
        })
    });
    let wms = Wms::default();
    let report = fetch_missing(dir.path(), &endpoints, &broken, &wms, &|_| {}).unwrap();

    assert_eq!(report.kinds.len(), 4, "every kind is reported");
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
    let endpoints = Endpoints {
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
    let report = fetch_missing(dir.path(), &endpoints, &tiles, &Wms::default(), &|_| {}).unwrap();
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
