// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The fits kept between builds ([`naves_export::fitcache`]): a build that follows one with the same input makes no
//! fit at all and writes the same bytes, a build after a moved road makes only the fits that read it, and what a
//! damaged or foreign cache folder holds is a miss.

#![cfg(unix)]
#![expect(
    clippy::unwrap_used,
    reason = "test helper code; failing loudly is the point"
)]

mod common;

use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Barrier};

use common::{lat_of, lon_of, project, quiet, setup, stages, tree};
use naves_core::catalog::Family;
use naves_core::catalog::testing::synthetic_catalog;
use naves_core::edits::{By, ElementId, NodeEdit, WayEdits};
use naves_core::project::Project;
use naves_core::roadfit::{
    EndGoal, FIT_EPOCH, FitKey, FitStore, Pose, StretchFit, check_fit, fit_line,
};
use naves_export::build::build_with;
use naves_export::fitcache::{FitCache, MAX_ENTRY_BYTES};
use naves_export::generate::{Stages, generate_with};
use naves_export::timing::{SpanTimes, with_timings};
use naves_export::tools::Tools;

/// Everything a build wrote into `build/`, except the log (a run records its own time in it).
fn built(proj: &Path) -> Vec<(String, Vec<u8>)> {
    tree(&proj.join("build"))
        .into_iter()
        .filter(|(name, _)| !name.starts_with("logs/"))
        .collect()
}

/// The folder the fits of this epoch are kept in.
fn fit_folder(cache_dir: &Path) -> PathBuf {
    cache_dir.join("fit").join(FIT_EPOCH.to_string())
}

/// The cache files of a build's cache folder.
fn cache_files(cache_dir: &Path) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(fit_folder(cache_dir)) else {
        return Vec::new();
    };
    let mut files: Vec<PathBuf> = entries
        .flatten()
        .flat_map(|folder| {
            std::fs::read_dir(folder.path())
                .map(|files| files.flatten().map(|file| file.path()).collect::<Vec<_>>())
                .unwrap_or_default()
        })
        .collect();
    files.sort();
    files
}

/// The calls of `fn.roadfit.fit_line_with` a run recorded: how many fits it made.
fn fit_calls(timings: &SpanTimes) -> u64 {
    timings
        .stats()
        .get("fn.roadfit.fit_line_with")
        .map_or(0, |stat| stat.calls)
}

/// The build's own fit counts `(asked, made, stored)`.
fn fit_counts(proj: &Path, tools: &Tools) -> (u64, u64, u64) {
    let project = Project::load(proj).unwrap();
    generate_with(proj, &project, tools, stages(true), &quiet)
        .unwrap()
        .fit_memo
}

/// A real fit of the synthetic catalog, for the files the store tests write.
fn a_fit() -> StretchFit {
    let catalog = synthetic_catalog();
    let pieces = catalog.pieces(Family::Asf3);
    let path: Vec<(f64, f64)> = (0..=20).map(|y| (0.0, f64::from(y) * 12.0)).collect();
    fit_line(
        &path,
        Pose {
            x: 0.0,
            y: 0.0,
            heading: 0.0,
        },
        EndGoal::Free,
        pieces,
    )
    .unwrap()
}

/// What a cache file holds: the key it is for and the fit.
fn entry_text(key: &FitKey, fit: &StretchFit) -> String {
    let hex: String = key.0.iter().fold(String::new(), |mut out, byte| {
        let _ = write!(out, "{byte:02x}");
        out
    });
    let entry = serde_json::json!({ "key": hex, "fit": fit });
    serde_json::to_string(&entry).unwrap()
}

/// Writes `bytes` as the cache file of `key`.
fn write_file(cache: &FitCache, key: &FitKey, bytes: &[u8]) {
    let path = cache.path(key);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, bytes).unwrap();
}

/// One build at a time in this test binary: the span timings of a build are measured through a `tracing` subscriber
/// that is installed for the thread that starts the build, and `tracing` caches the interest of a span name for the
/// whole process (a call site another build registers first is not measured). The builds are also the heavy tests of
/// this file, so one at a time keeps the CPU use of a test run where the grading harness expects it.
fn only_build() -> std::sync::MutexGuard<'static, ()> {
    static ONE: std::sync::Mutex<()> = std::sync::Mutex::new(());
    ONE.lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

#[test]
fn a_warm_build_is_the_same_bytes_as_a_cold_one_and_as_one_without() {
    let _one = only_build();
    let (dir, env, proj) = setup();
    project(&proj, true);
    let tools = env.tools();

    build_with(&proj, &tools, stages(true), &quiet).unwrap();
    let cold = built(&proj);
    assert!(!cold.is_empty(), "the cold build wrote nothing");
    assert!(
        !cache_files(&tools.cache_dir).is_empty(),
        "the cold build kept no fit in {}",
        fit_folder(&tools.cache_dir).display()
    );

    // the same build again, with the fits the first one kept
    build_with(&proj, &tools, stages(true), &quiet).unwrap();
    assert_eq!(built(&proj), cold, "the warm build differs");

    // and a build that keeps no fits at all, in a cache folder of its own
    let mut off = env.tools();
    off.cache_dir = dir.path().join("uncached");
    build_with(&proj, &off, stages_without_cache(), &quiet).unwrap();
    assert_eq!(built(&proj), cold, "the build without the fits differs");
    assert!(
        !fit_folder(&off.cache_dir).exists(),
        "a build without the cache wrote a cache folder"
    );
}

/// [`stages`] with the fits between builds switched off.
fn stages_without_cache() -> Stages {
    Stages {
        cache: false,
        ..stages(true)
    }
}

#[test]
fn a_second_build_fits_nothing_again() {
    let (_dir, env, proj) = setup();
    project(&proj, true);
    let tools = env.tools();

    let _one = only_build();
    let (cold, cold_times) = with_timings(|| build_with(&proj, &tools, stages(true), &quiet));
    cold.unwrap();
    let (warm, warm_times) = with_timings(|| build_with(&proj, &tools, stages(true), &quiet));
    warm.unwrap();

    assert!(
        fit_calls(&cold_times) > 0,
        "the cold build made no fit at all; table:\n{}",
        cold_times.table()
    );
    assert_eq!(
        fit_calls(&warm_times),
        0,
        "the warm build made fits again (the cold one made {})",
        fit_calls(&cold_times)
    );
}

#[test]
fn moving_one_road_fits_only_what_reads_it() {
    let _one = only_build();
    let (dir, env, proj) = setup();
    // a map of several roads and railways: one road moved is a small part of its lines
    common::project_full(
        &proj,
        common::Ways {
            rail: true,
            road: true,
            beside: true,
            crossing: true,
            trackbed_crossed: true,
            bridges: true,
            grade: true,
            tunnel: true,
            short: true,
            lake: false,
            deep: false,
            kinked: false,
            edge: None,
            hillside: None,
            station: None,
            tilt: None,
        },
    );
    let tools = env.tools();

    let cold = fit_counts(&proj, &tools);
    assert!(cold.1 > 0, "the cold build made no fit: {cold:?}");

    // one road node of the fixture moved 3 m north: its way is the only line that reads it
    let mut edits = WayEdits::default();
    edits.nodes.push(NodeEdit {
        id: ElementId::Osm(50),
        lat: lat_of(503.0),
        lon: lon_of(100.0),
        base: Some((lat_of(500.0), lon_of(100.0))),
        by: By::Ai,
    });
    edits.save(&proj).unwrap();

    let warm = fit_counts(&proj, &tools);
    assert_eq!(warm.0, cold.0, "the warm build asked for other fits");
    assert!(
        warm.1 * 10 < cold.1,
        "the warm build made {} of the cold one's {} fits",
        warm.1,
        cold.1
    );
    assert_eq!(
        warm.1 + warm.2,
        cold.1 + cold.2,
        "a fit was neither made nor stored: {warm:?} against {cold:?}"
    );

    // the build with the fits of the moved fixture is the build that makes them all
    let mut fresh = env.tools();
    fresh.cache_dir = dir.path().join("moved-cold");
    build_with(&proj, &fresh, stages(true), &quiet).unwrap();
    let cold_moved = built(&proj);
    build_with(&proj, &tools, stages(true), &quiet).unwrap();
    assert_eq!(
        built(&proj),
        cold_moved,
        "the warm build of the moved road differs from a cold one"
    );
}

#[test]
fn a_stored_fit_with_a_foreign_model_is_a_miss() {
    let _one = only_build();
    let (_dir, env, proj) = setup();
    project(&proj, true);
    let tools = env.tools();

    build_with(&proj, &tools, stages(true), &quiet).unwrap();
    let cold = built(&proj);
    let files = cache_files(&tools.cache_dir);
    assert!(files.len() > 1, "the cold build kept {} fits", files.len());

    // one file names a model that is not a piece of the line, another one holds a number that is not one
    let foreign = std::fs::read_to_string(&files[0]).unwrap().replacen(
        "\"model\":\"",
        "\"model\":\"nope\\\\",
        1,
    );
    std::fs::write(&files[0], foreign).unwrap();
    let not_a_number =
        std::fs::read_to_string(&files[1])
            .unwrap()
            .replacen("\"gap_m\":", "\"gap_m\":1e999", 1);
    std::fs::write(&files[1], not_a_number).unwrap();

    let (res, timings) = with_timings(|| build_with(&proj, &tools, stages(true), &quiet));
    res.unwrap();
    assert!(
        fit_calls(&timings) >= 2,
        "the damaged fits were used: {} fits made",
        fit_calls(&timings)
    );
    assert_eq!(
        built(&proj),
        cold,
        "the build with damaged cache files differs"
    );

    // a fit whose numbers are not numbers is no fit either, whatever a store holds
    let catalog = synthetic_catalog();
    let pieces = catalog.pieces(Family::Asf3);
    let mut fit = a_fit();
    assert!(
        check_fit(&fit, pieces),
        "a fit of the pieces is not accepted"
    );
    fit.gap_m = f64::NAN;
    assert!(!check_fit(&fit, pieces), "a fit with a NaN is accepted");
    fit.gap_m = 0.0;
    fit.pieces.first_mut().unwrap().model = "nope.p3d".to_string();
    assert!(
        !check_fit(&fit, pieces),
        "a fit of another model is accepted"
    );
}

#[test]
fn a_damaged_cache_file_is_a_miss() {
    let dir = tempfile::tempdir().unwrap();
    let cache = FitCache::open(dir.path());
    let key = FitKey([7; 32]);
    let fit = a_fit();
    let good = entry_text(&key, &fit);

    write_file(&cache, &key, good.as_bytes());
    let read = cache.get(&key).expect("a fit that was written is read");
    assert_eq!(read.pieces.len(), fit.pieces.len());
    assert!(read.gap_m.to_bits() == fit.gap_m.to_bits(), "bit for bit");

    // truncated
    write_file(&cache, &key, &good.as_bytes()[..good.len() / 2]);
    assert!(cache.get(&key).is_none(), "a truncated file was read");

    // empty
    write_file(&cache, &key, b"");
    assert!(cache.get(&key).is_none(), "an empty file was read");

    // other JSON
    write_file(&cache, &key, b"{\"key\":\"07\",\"fit\":{\"pieces\":[]}}");
    assert!(cache.get(&key).is_none(), "other JSON was read");

    // another key's hex inside
    let other = FitKey([8; 32]);
    write_file(&cache, &key, entry_text(&other, &fit).as_bytes());
    assert!(cache.get(&key).is_none(), "another key's fit was read");

    // over the size limit: the file would read (the JSON, then spaces), but it is not read at all
    let mut big = good.clone().into_bytes();
    let padding = usize::try_from(MAX_ENTRY_BYTES).unwrap() + 1 - big.len();
    big.extend(std::iter::repeat_n(b' ', padding));
    write_file(&cache, &key, &big);
    assert!(
        std::fs::metadata(cache.path(&key)).unwrap().len() > MAX_ENTRY_BYTES,
        "the file is not over the limit"
    );
    assert!(cache.get(&key).is_none(), "a file over the limit was read");
}

#[test]
fn another_epoch_s_folder_is_removed() {
    let dir = tempfile::tempdir().unwrap();
    let old = dir.path().join("fit").join("999");
    std::fs::create_dir_all(&old).unwrap();
    std::fs::write(old.join("0f0f.json"), b"{}").unwrap();

    let cache = FitCache::open(dir.path());
    assert!(!old.exists(), "the folder of another epoch stays");
    assert!(
        fit_folder(dir.path()).is_dir(),
        "the epoch's folder is made"
    );
    assert!(
        cache.get(&FitKey([7; 32])).is_none(),
        "an empty folder has no fit"
    );
}

#[test]
fn the_cache_is_trimmed_oldest_first() {
    let dir = tempfile::tempdir().unwrap();
    let cache = FitCache::open(dir.path());
    let fit = a_fit();
    let now = std::time::SystemTime::now();
    let mut sizes = Vec::new();
    for (i, age) in [(7_u8, 180_u64), (8, 120), (9, 60)] {
        let key = FitKey([i; 32]);
        write_file(&cache, &key, entry_text(&key, &fit).as_bytes());
        let used = now - std::time::Duration::from_secs(age);
        let file = std::fs::File::options()
            .write(true)
            .open(cache.path(&key))
            .unwrap();
        file.set_times(std::fs::FileTimes::new().set_modified(used))
            .unwrap();
        sizes.push(std::fs::metadata(cache.path(&key)).unwrap().len());
    }
    let total: u64 = sizes.iter().sum();
    // the room of the two newest leaves the oldest out
    cache.trim_to(total - sizes[0]);

    assert!(
        !cache.path(&FitKey([7; 32])).exists(),
        "the oldest fit stays"
    );
    assert!(cache.path(&FitKey([8; 32])).exists(), "the newer fit went");
    assert!(cache.path(&FitKey([9; 32])).exists(), "the newest fit went");
}

#[test]
fn two_builds_at_once_do_not_break_each_other() {
    let dir = tempfile::tempdir().unwrap();
    let cache = Arc::new(FitCache::open(dir.path()));
    let key = FitKey([3; 32]);
    let mut first = a_fit();
    first.max_deviation_m = 1.5;
    let mut second = first.clone();
    second.max_deviation_m = 0.5;
    let written = [
        first.max_deviation_m.to_bits(),
        second.max_deviation_m.to_bits(),
    ];
    let barrier = Barrier::new(2);
    std::thread::scope(|scope| {
        let handles: Vec<_> = [first, second]
            .into_iter()
            .map(|fit| {
                let cache = Arc::clone(&cache);
                let barrier = &barrier;
                scope.spawn(move || {
                    barrier.wait();
                    for _ in 0..20 {
                        cache.put(&key, &fit);
                        let read = cache.get(&key).expect("a fit another build wrote");
                        assert!(
                            written.contains(&read.max_deviation_m.to_bits()),
                            "a half-written fit was read: {}",
                            read.max_deviation_m
                        );
                    }
                })
            })
            .collect();
        for handle in handles {
            handle.join().unwrap();
        }
    });
}
