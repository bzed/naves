// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Generating a project's navmesh from a capture or from a data server, with `DayZDiag`'s navmesh data
//! server faked on `127.0.0.1`. Everything lives under a temporary directory; the synthetic world is
//! generated, not read from a game install.

#![expect(clippy::unwrap_used, reason = "test code; failing loudly is the point")]

use std::fs::File;
use std::io::BufReader;
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::time::Duration;

use dayzmake_core::navmesh::capture::CaptureWriter;
use dayzmake_core::navmesh::client::{Host, RetryPolicy};
use dayzmake_core::navmesh::detour::NavMeshSet;
use dayzmake_core::navmesh::testing::{FakeServer, Fault, Faults, synthetic_world};
use naves_export::navmesh::{
    NavmeshError, NavmeshOptions, NavmeshSource, generate_navmesh, navmesh_path, seed_of_report,
};
use tempfile::TempDir;

/// The world name the tests build.
const WORLD: &str = "naves_navmesh";

/// Tiles of the synthetic world (3 x 3).
const TILES: usize = 9;

/// A temporary project directory and the synthetic capture written next to it.
fn project() -> (TempDir, PathBuf) {
    let dir = TempDir::new().unwrap();
    let capture = dir.path().join("world.dzgeo");
    synthetic_capture(&capture).unwrap();
    (dir, capture)
}

/// The data server as a host to connect to.
fn host(server: &FakeServer) -> Host {
    Host::parse(&server.addr().to_string()).unwrap()
}

/// One attempt, so an unreachable or broken server fails at once: a closed port is refused, and the fake server answers
/// or closes the connection. The timeouts are generous because nothing waits for them, and a busy CI runner has needed
/// more than 250 ms.
fn short_retry() -> RetryPolicy {
    let mut retry = RetryPolicy::default();
    retry.attempts = 1;
    retry.delay_unit = Duration::from_millis(1);
    retry.connect_timeout = Duration::from_secs(30);
    retry.recv_timeout = Duration::from_secs(30);
    retry
}

/// Options with the short retry rules.
fn short_options() -> NavmeshOptions {
    NavmeshOptions {
        threads: None,
        retry: Some(short_retry()),
        seed: None,
    }
}

/// A file under the project's `navmesh` folder.
fn in_navmesh(dir: &TempDir, name: &str) -> PathBuf {
    dir.path().join("navmesh").join(name)
}

/// Writes the synthetic world as a capture. A copy of `naves_export::testing::synthetic_capture`: that module
/// holds the Unix fake tools and is not built on Windows, and these tests run there too.
fn synthetic_capture(path: &Path) -> std::io::Result<()> {
    let (params, tiles) = synthetic_world();
    let mut writer = CaptureWriter::new(File::create(path)?, &params)?;
    for tile in &tiles {
        writer.add(tile)?;
    }
    Ok(())
}

#[test]
fn a_capture_becomes_the_project_navmesh() {
    let (dir, capture) = project();
    let mut steps = Vec::new();
    let report = generate_navmesh(
        dir.path(),
        WORLD,
        NavmeshSource::Capture(capture),
        &NavmeshOptions::default(),
        &mut |done, total| steps.push((done, total)),
    )
    .unwrap();

    assert_eq!(report.path, navmesh_path(dir.path(), WORLD));
    assert_eq!(report.path, in_navmesh(&dir, &format!("{WORLD}.nm")));
    let mut reader = BufReader::new(File::open(&report.path).unwrap());
    let set = NavMeshSet::read(&mut reader).unwrap();
    assert_eq!(set.tiles.len(), report.built);
    assert!(report.built > 0, "no tile of the capture was built");
    assert_eq!(report.built + report.empty, TILES);
    assert_eq!(steps.last(), Some(&(TILES, TILES)));
    assert!(!in_navmesh(&dir, &format!("{WORLD}.partial.nm")).exists());
}

#[test]
fn a_server_run_gives_the_same_mesh_as_the_capture() {
    let (dir, capture) = project();
    let from_capture = generate_navmesh(
        dir.path(),
        WORLD,
        NavmeshSource::Capture(capture),
        &NavmeshOptions::default(),
        &mut |_, _| {},
    )
    .unwrap();
    let capture_bytes = std::fs::read(&from_capture.path).unwrap();

    let (params, tiles) = synthetic_world();
    let server = FakeServer::start(params, tiles, Faults::none()).unwrap();
    let report = generate_navmesh(
        dir.path(),
        WORLD,
        NavmeshSource::Server(host(&server)),
        &NavmeshOptions::default(),
        &mut |_, _| {},
    )
    .unwrap();

    assert_eq!(report.built, from_capture.built);
    assert_eq!(report.empty, from_capture.empty);
    assert_eq!(std::fs::read(&report.path).unwrap(), capture_bytes);
}

#[test]
fn the_mesh_does_not_depend_on_threads() {
    let (dir, capture) = project();
    let mut bytes = Vec::new();
    for threads in [1usize, 3] {
        let options = NavmeshOptions {
            threads: Some(threads),
            retry: None,
            seed: None,
        };
        let report = generate_navmesh(
            dir.path(),
            WORLD,
            NavmeshSource::Capture(capture.clone()),
            &options,
            &mut |_, _| {},
        )
        .unwrap();
        bytes.push(std::fs::read(&report.path).unwrap());
    }
    assert_eq!(bytes.first(), bytes.last());
}

/// `build/report.json` is untrusted input: a seed is found in it or there is none, and neither panics.
#[test]
fn a_report_seed_is_found_only_in_a_sane_report() {
    assert_eq!(
        seed_of_report(r#"{"roads":{},"navmesh":{"seed":[60.0,10.0,60.0]}}"#),
        Some([60.0, 10.0, 60.0])
    );
    for text in [
        "",
        "not json at all",
        r#"{"roads": {}}"#,
        r#"{"navmesh": {}}"#,
        r#"{"navmesh": {"seed": []}}"#,
        r#"{"navmesh": {"seed": [60.0, 10.0]}}"#,
        r#"{"navmesh": {"seed": [60.0, 10.0, 60.0, 70.0]}}"#,
        r#"{"navmesh": {"seed": ["a", 10.0, 60.0]}}"#,
        r#"{"navmesh": {"seed": [60.0, 10.0, null]}}"#,
        r#"{"navmesh": {"seed": [60.0, 1e40, 60.0]}}"#,
        r#"{"navmesh": {"seed": "60,10,60"}}"#,
        r#"{"navmesh": {"seed": [60.0, 10.0, 60.0]"#,
    ] {
        assert_eq!(seed_of_report(text), None, "for {text:?}");
    }
}

/// The seed of a run is the one the caller passes: on the ground the island filter finds the polygons of the
/// world, far above it there is none near the seed and the filter is skipped.
#[test]
fn the_seed_option_reaches_the_generator() {
    let (dir, capture) = project();
    let (params, _tiles) = synthetic_world();
    let world_seed = params.world.seed_position;
    let run = |seed: Option<[f32; 3]>| {
        let options = NavmeshOptions {
            seed,
            ..NavmeshOptions::default()
        };
        let report = generate_navmesh(
            dir.path(),
            WORLD,
            NavmeshSource::Capture(capture.clone()),
            &options,
            &mut |_, _| {},
        )
        .unwrap();
        let bytes = std::fs::read(&report.path).unwrap();
        (report, bytes)
    };

    // Without an option the capture's own seed is used, and it lies on the ground of the synthetic world.
    let (own, own_bytes) = run(None);
    assert_eq!(own.seed, Some(world_seed), "the world's own seed");
    assert!(
        own.islands_found,
        "the island filter found no polygon near the world's own seed {world_seed:?}"
    );

    // The same point as an option: the same mesh, byte for byte.
    let (same, same_bytes) = run(Some(world_seed));
    assert_eq!(same.seed, Some(world_seed));
    assert!(same.islands_found);
    assert_eq!(same_bytes, own_bytes, "the same seed gives another mesh");

    // A seed 1000 m above the ground: no polygon near it, so the filter is skipped and the flags differ.
    let above = [world_seed[0], world_seed[1] + 1000.0, world_seed[2]];
    let (skipped, skipped_bytes) = run(Some(above));
    assert_eq!(skipped.seed, Some(above));
    assert!(
        !skipped.islands_found,
        "a seed {above:?} far above the ground should not find a polygon"
    );
    assert_eq!(skipped.built, own.built, "the tiles are the same");
    assert_ne!(
        skipped_bytes, own_bytes,
        "without the island filter the polygons should not be flagged"
    );
}

#[test]
fn an_unreachable_server_fails_and_keeps_the_old_mesh() {
    let dir = TempDir::new().unwrap();
    let old = in_navmesh(&dir, &format!("{WORLD}.nm"));
    std::fs::create_dir_all(old.parent().unwrap()).unwrap();
    std::fs::write(&old, b"OLD").unwrap();

    // A port nothing listens on: bind, note the port, drop the listener again.
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    drop(listener);
    let host = Host::parse(&addr.to_string()).unwrap();

    let error = generate_navmesh(
        dir.path(),
        WORLD,
        NavmeshSource::Server(host),
        &short_options(),
        &mut |_, _| {},
    )
    .unwrap_err();

    assert!(
        matches!(&error, NavmeshError::Server { host, .. } if host == &addr.to_string()),
        "unexpected error: {error}"
    );
    assert!(
        error
            .to_string()
            .starts_with("cannot reach the navmesh data server at"),
        "the message does not name the server: {error}"
    );
    assert_eq!(std::fs::read(&old).unwrap(), b"OLD");
    assert!(!in_navmesh(&dir, &format!("{WORLD}.partial.nm")).exists());
}

/// During the load the data port opens, answers and closes again: the first connect of the generator is
/// retried with the schedule of the tile retries.
#[test]
fn a_refused_connect_right_after_the_probe_is_retried() {
    // DayZDiag refuses a connection that follows a finished one at once (seen 2026-12-04): the probe gets
    // its answer, and the generator's own first connection, right after it, is refused.
    let dir = TempDir::new().unwrap();
    let (params, tiles) = synthetic_world();
    let faults = Faults::none().refuse_connections(1, 1);
    let server = FakeServer::start(params, tiles, faults).unwrap();
    let mut retry = short_retry();
    retry.attempts = 3;
    retry.delay_unit = Duration::from_millis(1);

    let report = generate_navmesh(
        dir.path(),
        WORLD,
        NavmeshSource::Server(host(&server)),
        &NavmeshOptions {
            threads: None,
            retry: Some(retry),
            seed: None,
        },
        &mut |_, _| {},
    )
    .unwrap();

    assert!(
        report.path.is_file(),
        "{} is missing",
        report.path.display()
    );
}

#[test]
fn the_first_connect_is_retried() {
    let dir = TempDir::new().unwrap();
    let (params, tiles) = synthetic_world();
    // The port accepts and closes the first two connections; the third gets an answer.
    let faults = Faults::none().refuse_connections(0, 2);
    let server = FakeServer::start(params, tiles, faults).unwrap();
    let mut retry = short_retry();
    retry.attempts = 3;
    retry.delay_unit = Duration::from_millis(1);

    let report = generate_navmesh(
        dir.path(),
        WORLD,
        NavmeshSource::Server(host(&server)),
        &NavmeshOptions {
            threads: None,
            retry: Some(retry),
            seed: None,
        },
        &mut |_, _| {},
    )
    .unwrap();

    assert!(
        report.path.is_file(),
        "{} is missing",
        report.path.display()
    );
    assert!(report.built > 0, "no tile of the server was built");
}

#[test]
fn failed_tiles_write_a_partial_mesh_and_keep_the_old_one() {
    let dir = TempDir::new().unwrap();
    let old = in_navmesh(&dir, &format!("{WORLD}.nm"));
    std::fs::create_dir_all(old.parent().unwrap()).unwrap();
    std::fs::write(&old, b"OLD").unwrap();

    // Tile (0, 0) always answers with a malformed tile: a tile that fails for good.
    let (params, tiles) = synthetic_world();
    let faults = Faults::none().fault_tile((0, 0), Fault::Malformed);
    let server = FakeServer::start(params, tiles, faults).unwrap();

    let error = generate_navmesh(
        dir.path(),
        WORLD,
        NavmeshSource::Server(host(&server)),
        &short_options(),
        &mut |_, _| {},
    )
    .unwrap_err();

    let NavmeshError::Incomplete {
        partial,
        failed,
        first,
    } = &error
    else {
        panic!("unexpected error: {error}");
    };
    assert_eq!(*partial, in_navmesh(&dir, &format!("{WORLD}.partial.nm")));
    assert!(*failed >= 1, "no failure counted: {error}");
    assert!(first.len() <= 5, "more than five tiles named: {error}");
    assert!(
        first.iter().any(|(x, z, _)| (*x, *z) == (0, 0)),
        "the failed tile is not named: {error}"
    );
    let message = error.to_string();
    assert!(
        message.contains(&partial.display().to_string()),
        "the message does not name the partial mesh: {message}"
    );
    assert!(
        message.contains("tile 0,0:"),
        "the message does not name the first failed tile: {message}"
    );
    // The failed tiles are missing from the partial mesh (tiles without walkable surface never were in
    // it), and it is still a mesh.
    let mut reader = BufReader::new(File::open(partial).unwrap());
    let set = NavMeshSet::read(&mut reader).unwrap();
    assert!(!set.tiles.is_empty(), "the partial mesh is empty");
    assert!(set.tiles.len() + *failed <= TILES);
    assert_eq!(std::fs::read(&old).unwrap(), b"OLD");
}

#[test]
fn a_bad_capture_is_an_error_not_a_panic() {
    let dir = TempDir::new().unwrap();
    let capture = dir.path().join("broken.dzgeo");
    std::fs::write(&capture, pseudo_random(100)).unwrap();

    let result = generate_navmesh(
        dir.path(),
        WORLD,
        NavmeshSource::Capture(capture.clone()),
        &NavmeshOptions::default(),
        &mut |_, _| {},
    );

    assert!(result.is_err(), "a broken capture was accepted");
    assert!(!navmesh_path(dir.path(), WORLD).exists());
    assert!(!in_navmesh(&dir, &format!("{WORLD}.partial.nm")).exists());
    assert!(capture.exists());
}

#[test]
fn a_bad_world_name_is_rejected() {
    let (dir, capture) = project();
    for world in ["../x", "", "a/b", "a b", "wörld"] {
        let result = generate_navmesh(
            dir.path(),
            world,
            NavmeshSource::Capture(capture.clone()),
            &NavmeshOptions::default(),
            &mut |_, _| {},
        );
        assert!(result.is_err(), "the world name {world:?} was accepted");
    }
    assert!(!dir.path().join("navmesh").exists());
    assert!(!dir.path().join("x.nm").exists());
}

/// `n` pseudo-random bytes from a fixed seed (a linear congruential generator, so the test repeats).
fn pseudo_random(n: usize) -> Vec<u8> {
    let mut state: u32 = 0x1234_5678;
    (0..n)
        .map(|_| {
            state = state.wrapping_mul(1_103_515_245).wrapping_add(12_345);
            u8::try_from((state >> 16) & 0xff).unwrap()
        })
        .collect()
}
