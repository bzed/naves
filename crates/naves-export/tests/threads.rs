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

use common::{copy_dir, project, quiet, setup, tree};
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

    // Zero or non-numeric values are rejected.
    assert!(threads(Some(0), &no_env).is_err());
    assert!(threads(None, &with_env("0")).is_err());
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
    tracing::subscriber::with_default(subscriber, || {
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
fn the_build_uses_no_more_threads_than_asked() {
    assert!(in_pool(0, || ()).is_err());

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
    p.save(proj).unwrap();
    naves_export::osm_import::import(proj, &p, false).unwrap();
    p
}

#[test]
fn a_build_is_the_same_bytes_with_one_and_with_four_threads() {
    let built_files = |dir: &Path| -> Vec<(String, Vec<u8>)> {
        tree(&dir.join("build"))
            .into_iter()
            .filter(|(name, _)| !name.starts_with("logs/"))
            .collect()
    };

    // 1. Rail-and-road synthetic fixture.
    {
        let (_d1, env1, proj1) = setup();
        let (_d4, env4, proj4) = setup();
        let p1 = project(&proj1, true);
        let p4 = project(&proj4, true);

        let s1 = Stages {
            rail: true,
            threads: Some(1),
            ..Stages::DEFAULT
        };
        let s4 = Stages {
            rail: true,
            threads: Some(4),
            ..Stages::DEFAULT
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

        let (b1, b4) = (built_files(&proj1), built_files(&proj4));
        assert_eq!(b1.len(), b4.len());
        for ((n1, f1), (n4, f4)) in b1.iter().zip(&b4) {
            assert_eq!(n1, n4);
            assert!(f1 == f4, "rail fixture file {n1} differs");
        }
    }

    // 2. Road fixture (real OSM highways around Königssee).
    {
        let (_d1, env1, proj1) = setup();
        let (_d4, env4, proj4) = setup();
        let p1 = setup_road_fixture(&proj1);
        let p4 = setup_road_fixture(&proj4);

        let s1 = Stages {
            threads: Some(1),
            ..Stages::DEFAULT
        };
        let s4 = Stages {
            threads: Some(4),
            ..Stages::DEFAULT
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

        let (b1, b4) = (built_files(&proj1), built_files(&proj4));
        assert_eq!(b1.len(), b4.len());
        for ((n1, f1), (n4, f4)) in b1.iter().zip(&b4) {
            assert_eq!(n1, n4);
            assert!(f1 == f4, "road fixture file {n1} differs");
        }
    }
}
