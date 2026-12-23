// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! `naves landcover fetch`: which ESA `WorldCover` tiles a window needs and what a fetch writes. No network: the
//! answers come from a server on this machine, everything else lives under a temporary directory.

#![expect(
    clippy::unwrap_used,
    reason = "test helper code; failing loudly is the point"
)]

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use naves_core::landcover::GeoWindow;
use naves_core::project::Project;
use naves_export::dem_fetch::fetch_window;
use naves_export::imagery_fetch::FetchError;
use naves_export::landcover_fetch::{
    MAX_TILE_BYTES, WORLDCOVER_BASE, fetch_landcover, worldcover_tiles, worldcover_url,
};

/// The example project of the spike: Berchtesgaden, 16 km of real ground, half a map metre per metre.
fn example_project() -> Project {
    let mut p = Project::new("T", 47.571_769, 12.946_451, 16384.0);
    p.scale.horizontal = 0.5;
    p
}

/// Where the one tile of [`example_project`] goes: the name a fetch gives it, inside the project.
fn example_file() -> PathBuf {
    PathBuf::from("landcover/ESA_WorldCover_10m_2021_v200_N45E012_Map.tif")
}

/// A box in degrees.
fn window(south: f64, west: f64, north: f64, east: f64) -> GeoWindow {
    GeoWindow {
        south,
        west,
        north,
        east,
    }
}

#[test]
fn the_example_window_needs_one_tile() {
    let w = fetch_window(&example_project()).unwrap();
    assert_eq!(worldcover_tiles(&w), vec!["N45E012".to_string()]);
}

#[test]
fn a_window_across_the_equator_and_meridian() {
    let tiles = worldcover_tiles(&window(-1.0, -1.0, 1.0, 1.0));
    assert_eq!(
        tiles,
        vec![
            "N00E000".to_string(),
            "N00W003".to_string(),
            "S03E000".to_string(),
            "S03W003".to_string()
        ]
    );
}

#[test]
fn a_window_on_a_tile_border_needs_the_tile_east_and_north_of_it() {
    // 3..6 N and 0..3 E is the tile whose south-west corner is N03E000; one that ends exactly on the border
    // needs the tile beyond it, because its last row and column lie in that tile
    assert_eq!(
        worldcover_tiles(&window(0.0, 0.0, 3.0, 3.0)),
        vec![
            "N00E000".to_string(),
            "N00E003".to_string(),
            "N03E000".to_string(),
            "N03E003".to_string()
        ]
    );
}

#[test]
fn a_window_that_is_not_a_box_needs_no_tile() {
    let none = Vec::<String>::new();
    assert_eq!(worldcover_tiles(&window(10.0, 10.0, 10.0, 10.0)), none);
    assert_eq!(worldcover_tiles(&window(f64::NAN, 10.0, 11.0, 11.0)), none);
    assert_eq!(worldcover_tiles(&window(11.0, 11.0, 10.0, 10.0)), none);
}

#[test]
fn the_url_is_the_2021_v200_map_file_of_the_tile() {
    assert_eq!(
        worldcover_url(WORLDCOVER_BASE, "N45E012"),
        "https://esa-worldcover.s3.eu-central-1.amazonaws.com/v200/2021/map/\
         ESA_WorldCover_10m_2021_v200_N45E012_Map.tif"
    );
}

/// A world cover tile as the server sends it: a GeoTIFF header and some bytes behind it.
fn tile_answer() -> Vec<u8> {
    let mut bytes = b"II*\0\x08\0\0\0".to_vec();
    bytes.extend((0..1024).map(|i| u8::try_from(i % 251).unwrap_or(0)));
    bytes
}

/// A server on this machine that answers every request with `200` and the same body, recording the paths it was
/// asked for.
struct Server {
    base: String,
    asked: Arc<Mutex<Vec<String>>>,
}

impl Server {
    fn serve(body: Vec<u8>) -> Server {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let asked = Arc::new(Mutex::new(Vec::new()));
        let seen = Arc::clone(&asked);
        std::thread::spawn(move || {
            use std::io::{Read, Write};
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
                let head = String::from_utf8_lossy(&request).into_owned();
                let path = head
                    .lines()
                    .next()
                    .and_then(|line| line.split_whitespace().nth(1))
                    .unwrap_or_default()
                    .to_string();
                seen.lock().unwrap().push(path);
                let header = format!(
                    "HTTP/1.1 200 OK\r\ncontent-length: {}\r\nconnection: close\r\n\r\n",
                    body.len()
                );
                stream.write_all(header.as_bytes()).unwrap();
                // the client may have stopped reading already
                let _ = stream.write_all(&body);
            }
        });
        Server {
            base: format!("http://{addr}"),
            asked,
        }
    }

    fn asked(&self) -> Vec<String> {
        self.asked.lock().unwrap().clone()
    }
}

/// A project saved in a fresh folder.
fn project_dir() -> (tempfile::TempDir, Project) {
    let dir = tempfile::tempdir().unwrap();
    let project = example_project();
    project.save(dir.path()).unwrap();
    (dir, project)
}

/// [`fetch_landcover`] with the progress lines collected.
fn run(
    dir: &Path,
    project: &Project,
    base: &str,
) -> (Result<Vec<PathBuf>, FetchError>, Vec<String>) {
    let lines = Mutex::new(Vec::new());
    let result = fetch_landcover(dir, project, base, &|line| {
        lines.lock().unwrap().push(line.to_string());
    });
    (result, lines.into_inner().unwrap())
}

#[test]
fn fetch_writes_and_lists_the_tile() {
    let (dir, project) = project_dir();
    let body = tile_answer();
    let server = Server::serve(body.clone());
    let (result, lines) = run(dir.path(), &project, &server.base);

    let listed = result.unwrap();
    assert_eq!(listed, vec![example_file()]);
    assert_eq!(
        std::fs::read(dir.path().join(example_file())).unwrap(),
        body
    );
    assert_eq!(
        Project::load(dir.path()).unwrap().sources.land_cover,
        vec![example_file()]
    );
    assert_eq!(
        server.asked(),
        vec!["/v200/2021/map/ESA_WorldCover_10m_2021_v200_N45E012_Map.tif".to_string()]
    );
    assert!(
        lines.iter().any(|line| line.contains("N45E012")),
        "{lines:?}"
    );
}

#[test]
fn an_existing_tile_is_not_fetched_again() {
    let (dir, project) = project_dir();
    std::fs::create_dir_all(dir.path().join("landcover")).unwrap();
    std::fs::write(dir.path().join(example_file()), b"mine already").unwrap();
    let server = Server::serve(tile_answer());

    let (result, _) = run(dir.path(), &project, &server.base);
    assert_eq!(result.unwrap(), vec![example_file()]);
    assert!(server.asked().is_empty(), "{:?}", server.asked());
    assert_eq!(
        std::fs::read(dir.path().join(example_file())).unwrap(),
        b"mine already"
    );
    assert_eq!(
        Project::load(dir.path()).unwrap().sources.land_cover,
        vec![example_file()]
    );
}

#[test]
fn the_tile_is_listed_once_and_other_files_stay() {
    let (dir, mut project) = project_dir();
    project.sources.land_cover = vec![
        PathBuf::from("landcover/ESA_WorldCover_10m_2021_v200_N45E012_Map.tif"),
        PathBuf::from("landcover/mine.tif"),
    ];
    project.save(dir.path()).unwrap();
    let server = Server::serve(tile_answer());

    let (first, _) = run(dir.path(), &project, &server.base);
    assert_eq!(first.unwrap().len(), 1);
    let (second, _) = run(dir.path(), &project, &server.base);
    second.unwrap();

    assert_eq!(
        Project::load(dir.path()).unwrap().sources.land_cover,
        vec![
            PathBuf::from("landcover/ESA_WorldCover_10m_2021_v200_N45E012_Map.tif"),
            PathBuf::from("landcover/mine.tif"),
        ]
    );
    assert_eq!(server.asked().len(), 1, "the second run asks nothing");
}

#[test]
fn an_answer_that_is_not_a_geotiff_is_not_written() {
    let (dir, project) = project_dir();
    let server = Server::serve(b"<Error><Code>AccessDenied</Code></Error>".to_vec());
    let err = run(dir.path(), &project, &server.base).0.unwrap_err();

    assert!(err.to_string().contains("GeoTIFF"), "{err}");
    assert!(!dir.path().join(example_file()).exists());
    assert!(
        Project::load(dir.path())
            .unwrap()
            .sources
            .land_cover
            .is_empty(),
        "a failed fetch leaves naves.toml as it was"
    );
}

#[test]
fn an_answer_above_the_limit_is_refused() {
    let (dir, project) = project_dir();
    let server = Server::serve(vec![0_u8; usize::try_from(MAX_TILE_BYTES).unwrap() + 1024]);
    let err = run(dir.path(), &project, &server.base).0.unwrap_err();

    assert!(err.to_string().contains("larger than"), "{err}");
    assert!(!dir.path().join(example_file()).exists());
}

#[test]
fn a_setting_changed_during_the_download_is_kept() {
    let (dir, project) = project_dir();
    let server = Server::serve(tile_answer());
    // the editor saves at once, while the fetch still holds the project it was given
    fetch_landcover(dir.path(), &project, &server.base, &|line| {
        if line.starts_with("wrote ") {
            let mut edited = Project::load(dir.path()).unwrap();
            edited.name = "Renamed".to_string();
            edited.save(dir.path()).unwrap();
        }
    })
    .unwrap();
    let saved = Project::load(dir.path()).unwrap();
    assert_eq!(saved.name, "Renamed");
    assert_eq!(saved.sources.land_cover, vec![example_file()]);
    // paths have a slash on every system, so that the project moves between Windows and Linux
    let toml = std::fs::read_to_string(dir.path().join("naves.toml")).unwrap();
    assert!(!toml.contains('\\'), "{toml}");
}
