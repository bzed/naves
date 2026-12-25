// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Thread pool cap, tracing propagation into pool workers, and byte-identical builds across thread counts.

#![cfg(unix)]
#![expect(
    clippy::unwrap_used,
    reason = "test helper code; failing loudly is the point"
)]

mod common;

use std::collections::HashSet;
use std::ffi::OsString;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::thread::ThreadId;

use common::{copy_dir, pin_time, project, quiet, setup, tree, with_subscriber};
use naves_core::project::Project;
use naves_export::build::build_with;
use naves_export::generate::{Stages, generate_with};
use naves_export::threads::{in_pool, threads};
use naves_export::timing::SpanTimes;
use rayon::prelude::*;
use tracing_subscriber::Registry;
use tracing_subscriber::layer::SubscriberExt;

#[test]
fn the_cap_comes_from_the_option_then_the_variable_then_half_the_cores() {
    let no_env = |_: &str| None;
    let with_env = |value: &'static str| {
        move |key: &str| (key == "NAVES_THREADS").then(|| OsString::from(value))
    };

    // `--threads` wins over `NAVES_THREADS`.
    assert_eq!(threads(Some(3), &with_env("2")).unwrap(), 3);
    assert_eq!(threads(Some(1), &with_env("invalid")).unwrap(), 1);

    // `NAVES_THREADS` wins over the core-based default.
    assert_eq!(threads(None, &with_env("2")).unwrap(), 2);
    assert_eq!(threads(None, &with_env(" 4 ")).unwrap(), 4);

    // Without either, half the cores, at least 1.
    let cores = std::thread::available_parallelism().map_or(1, std::num::NonZeroUsize::get);
    assert_eq!(threads(None, &no_env).unwrap(), (cores / 2).max(1));

    // Values outside 1..=1024 or non-numeric strings are rejected.
    assert_eq!(threads(Some(1024), &no_env).unwrap(), 1024);
    assert!(threads(Some(0), &no_env).is_err());
    assert!(threads(Some(1025), &no_env).is_err());
    assert!(threads(None, &with_env("0")).is_err());
    assert!(threads(None, &with_env("1025")).is_err());
    assert!(threads(None, &with_env("abc")).is_err());
    assert!(threads(None, &with_env("")).is_err());
    assert!(threads(None, &with_env("-2")).is_err());

    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStringExt;
        let bad_utf8 = |key: &str| (key == "NAVES_THREADS").then(|| OsString::from_vec(vec![0xff]));
        assert!(threads(None, &bad_utf8).is_err());
    }
}

#[test]
fn spans_from_pool_threads_are_counted() {
    let layer = SpanTimes::new();
    let subscriber = Registry::default().with(layer.clone());
    with_subscriber(subscriber, || {
        in_pool(3, || {
            (0..30).into_par_iter().for_each(|_| {
                let _span = tracing::debug_span!("fn.test.pool_work").entered();
            });
        })
        .unwrap();
    });
    let stats = layer.stats();
    let stat = stats
        .get("fn.test.pool_work")
        .expect("pool spans must reach the thread-local subscriber");
    assert_eq!(stat.calls, 30);
    let table = layer.table();
    assert!(
        table.contains("TIME fn.test.pool_work calls 30 "),
        "{table}"
    );
}

#[test]
fn a_span_that_a_thread_without_a_subscriber_meets_first_is_counted() {
    let work = || {
        let _span = tracing::debug_span!("fn.test.met_elsewhere_first").entered();
    };
    let layer = SpanTimes::new();
    with_subscriber(Registry::default().with(layer.clone()), || {
        // what another test of this process does while this one listens
        std::thread::spawn(work).join().unwrap();
        work();
    });
    let calls = layer
        .stats()
        .get("fn.test.met_elsewhere_first")
        .map(|s| s.calls);
    assert_eq!(calls, Some(1));
}

#[test]
fn the_build_uses_no_more_threads_than_asked() {
    assert!(in_pool(0, || ()).is_err());
    assert!(in_pool(1025, || ()).is_err());

    for asked in [1_usize, 3] {
        let seen_ids = Arc::new(Mutex::new(HashSet::<ThreadId>::new()));
        let ids_ref = Arc::clone(&seen_ids);
        let counts = in_pool(asked, move || {
            let root_count = rayon::current_num_threads();
            let iter_counts: Vec<usize> = (0..64)
                .into_par_iter()
                .map(|_| {
                    ids_ref.lock().unwrap().insert(std::thread::current().id());
                    rayon::current_num_threads()
                })
                .collect();
            (root_count, iter_counts)
        })
        .unwrap();
        assert_eq!(counts.0, asked);
        assert!(counts.1.iter().all(|&c| c == asked), "{:?}", counts.1);
        let unique = seen_ids.lock().unwrap().len();
        assert!(unique <= asked, "saw {unique} threads for cap {asked}");
    }
}

fn setup_road_fixture(proj: &Path) -> Project {
    let mut p = Project::new("Roads", 47.55, 12.975, 1500.0);
    p.grid.terrain_size = 256;
    p.grid.land_size = 32;
    p.sources.dem = vec!["dem/koenigssee.tif".into()];
    p.sources.osm = vec!["osm/koenigssee_roads.osm.pbf".into()];
    let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures");
    std::fs::create_dir_all(proj.join("dem")).unwrap();
    std::fs::create_dir_all(proj.join("osm")).unwrap();
    std::fs::copy(
        fixtures.join("dem/koenigssee.tif"),
        proj.join("dem/koenigssee.tif"),
    )
    .unwrap();
    std::fs::copy(
        fixtures.join("osm/koenigssee_roads.osm.pbf"),
        proj.join("osm/koenigssee_roads.osm.pbf"),
    )
    .unwrap();
    pin_time(&proj.join("osm/koenigssee_roads.osm.pbf"));
    p.save(proj).unwrap();
    naves_export::osm_import::import(proj, &p, false).unwrap();
    p
}

fn setup_imagery_fixture(proj: &Path) -> Project {
    let mut p = project(proj, false);
    p.area.center_lat = 47.5570;
    p.area.center_lon = 12.9743;
    p.area.real_extent_m = 500.0;
    p.imagery.brightness = 1.0;
    let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures");
    std::fs::create_dir_all(proj.join("imagery")).unwrap();
    std::fs::copy(
        fixtures.join("imagery/sentinel2_crop.tif"),
        proj.join("imagery/s2.tif"),
    )
    .unwrap();
    p.sources.imagery.push(naves_core::project::ImageryFile {
        path: "imagery/s2.tif".into(),
        attribution: "Sentinel-2".to_string(),
        licence: "open".to_string(),
        non_commercial: false,
    });
    p.save(proj).unwrap();
    p
}

/// Sets the modification time of every file under `dir` to one fixed time.
fn same_times(dir: &Path) {
    let fixed = std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_hours(500_000);
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            same_times(&path);
        } else {
            std::fs::File::options()
                .write(true)
                .open(&path)
                .unwrap()
                .set_times(std::fs::FileTimes::new().set_modified(fixed))
                .unwrap();
        }
    }
}

fn assert_same_build_across_thread_counts(
    label: &str,
    prepare: impl Fn(&Path) -> Project,
    rail: bool,
) {
    let (_d1, env1, proj1) = setup();
    let (_d4, env4, proj4) = setup();
    let p1 = prepare(&proj1);
    let p4 = prepare(&proj4);
    // `report.json` tells the newest modification time of the sources: both copies must have the same, or a second
    // boundary between writing them makes the reports differ
    same_times(&proj1);
    same_times(&proj4);
    let s1 = Stages {
        rail,
        threads: Some(1),
        ..Stages::NO_PLANTS
    };
    let s4 = Stages {
        rail,
        threads: Some(4),
        ..Stages::NO_PLANTS
    };

    let g1 = generate_with(&proj1, &p1, &env1.tools(), s1, &quiet).unwrap();
    let g4 = generate_with(&proj4, &p4, &env4.tools(), s4, &quiet).unwrap();
    assert_eq!(g1.objects, g4.objects);
    assert_eq!(g1.violations, g4.violations);
    assert_eq!(g1.warnings, g4.warnings);
    assert_eq!(g1.heightmap.h, g4.heightmap.h);
    assert_eq!(g1.surfaces, g4.surfaces);

    build_with(&proj1, &env1.tools(), s1, &quiet).unwrap();
    copy_dir(&proj1.join("secrets"), &proj4.join("secrets"));
    build_with(&proj4, &env4.tools(), s4, &quiet).unwrap();

    let built_files = |dir: &Path| -> Vec<(String, Vec<u8>)> {
        tree(&dir.join("build"))
            .into_iter()
            .filter(|(name, _)| !name.starts_with("logs/"))
            .collect()
    };
    let (b1, b4) = (built_files(&proj1), built_files(&proj4));
    assert_eq!(b1.len(), b4.len());
    for ((n1, f1), (n4, f4)) in b1.iter().zip(&b4) {
        assert_eq!(n1, n4);
        let first_difference = || {
            let (t1, t4) = (String::from_utf8_lossy(f1), String::from_utf8_lossy(f4));
            t1.lines()
                .zip(t4.lines())
                .enumerate()
                .find(|(_, (a, b))| a != b)
                .map_or_else(
                    || "none in the common lines".to_owned(),
                    |(i, (a, b))| format!("line {}: 1 thread {a:?}, 4 threads {b:?}", i + 1),
                )
        };
        assert!(
            f1 == f4,
            "{label} fixture file {n1} differs ({} and {} bytes); first difference: {}",
            f1.len(),
            f4.len(),
            first_difference()
        );
    }
}

#[test]
fn a_build_is_the_same_bytes_with_one_and_with_four_threads() {
    assert_same_build_across_thread_counts("rail", |p| project(p, true), true);
    assert_same_build_across_thread_counts("road", setup_road_fixture, false);
    assert_same_build_across_thread_counts("imagery", setup_imagery_fixture, false);
}

#[derive(Debug)]
struct SpanThreadInfo {
    stage: &'static str,
    pool_threads: usize,
    in_pool: bool,
    thread_name: Option<String>,
}

#[derive(Clone, Default)]
struct PoolProbe(Arc<Mutex<Vec<SpanThreadInfo>>>);

impl<S: tracing::Subscriber + for<'lookup> tracing_subscriber::registry::LookupSpan<'lookup>>
    tracing_subscriber::Layer<S> for PoolProbe
{
    fn on_enter(&self, id: &tracing::span::Id, ctx: tracing_subscriber::layer::Context<'_, S>) {
        if let Some(span) = ctx.span(id) {
            let stage = span.name();
            if matches!(
                stage,
                "stage.heightmap" | "stage.load_imagery" | "stage.build_layers"
            ) {
                self.0.lock().unwrap().push(SpanThreadInfo {
                    stage,
                    pool_threads: rayon::current_num_threads(),
                    in_pool: rayon::current_thread_index().is_some(),
                    thread_name: std::thread::current().name().map(str::to_owned),
                });
            }
        }
    }
}

fn assert_stage_in_pool(seen: &[SpanThreadInfo], stage: &str, asked: usize) {
    let entry = seen.iter().find(|info| info.stage == stage);
    assert!(entry.is_some(), "missing span {stage} in {seen:?}");
    let entry = entry.unwrap();
    assert_eq!(entry.pool_threads, asked, "{stage} pool size: {seen:?}");
    assert!(
        entry.in_pool,
        "{stage} must run inside rayon pool: {seen:?}"
    );
    assert!(
        entry
            .thread_name
            .as_deref()
            .is_some_and(|n| n.starts_with("naves-")),
        "{stage} must run on naves-* worker: {seen:?}"
    );
}

#[test]
fn the_build_runs_inside_the_capped_pool() {
    let (_dir, env, proj) = setup();
    let p = setup_imagery_fixture(&proj);

    for asked in [1_usize, 2] {
        let gen_probe = PoolProbe::default();
        let gen_subscriber = Registry::default().with(gen_probe.clone());
        with_subscriber(gen_subscriber, || {
            generate_with(
                &proj,
                &p,
                &env.tools(),
                Stages {
                    threads: Some(asked),
                    ..Stages::NO_PLANTS
                },
                &quiet,
            )
            .unwrap();
        });
        assert_stage_in_pool(&gen_probe.0.lock().unwrap(), "stage.heightmap", asked);

        let probe = PoolProbe::default();
        let times = SpanTimes::new();
        let subscriber = Registry::default().with(probe.clone()).with(times.clone());
        with_subscriber(subscriber, || {
            build_with(
                &proj,
                &env.tools(),
                Stages {
                    threads: Some(asked),
                    ..Stages::NO_PLANTS
                },
                &quiet,
            )
            .unwrap();
        });

        let seen = probe.0.lock().unwrap();
        let stats = times.stats();
        for stage in [
            "stage.heightmap",
            "stage.load_imagery",
            "stage.build_layers",
        ] {
            assert_stage_in_pool(&seen, stage, asked);
            assert!(stats.contains_key(stage), "{stage} missing from SpanTimes");
        }
    }
}
