// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Tests for [`naves_export::timing::SpanTimes`]: summing span busy time, sorting the table, and not changing build output.

#[cfg(unix)]
mod common;

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use naves_export::timing::SpanTimes;
use tracing_subscriber::Registry;
use tracing_subscriber::layer::SubscriberExt;

#[test]
fn span_times_sum_calls_and_time() {
    let start = Instant::now();
    let offset_ms = Arc::new(AtomicU64::new(0));
    let clock_offset = Arc::clone(&offset_ms);
    let layer = SpanTimes::with_clock(Arc::new(move || {
        start + Duration::from_millis(clock_offset.load(Ordering::Relaxed))
    }));
    let subscriber = Registry::default().with(layer.clone());
    tracing::subscriber::with_default(subscriber, || {
        let s1 = tracing::debug_span!("fn.test.work").entered();
        offset_ms.store(2000, Ordering::Relaxed);
        drop(s1);
        offset_ms.store(10_000, Ordering::Relaxed);
        let s2 = tracing::debug_span!("fn.test.work").entered();
        offset_ms.store(13_000, Ordering::Relaxed);
        drop(s2);
    });
    assert_eq!(
        layer.table(),
        "TIME fn.test.work calls 2 total 5.000 max 3.000"
    );
}

#[test]
fn the_table_is_sorted_by_total() {
    let start = Instant::now();
    let offset_ms = Arc::new(AtomicU64::new(0));
    let clock_offset = Arc::clone(&offset_ms);
    let layer = SpanTimes::with_clock(Arc::new(move || {
        start + Duration::from_millis(clock_offset.load(Ordering::Relaxed))
    }));
    let subscriber = Registry::default().with(layer.clone());
    tracing::subscriber::with_default(subscriber, || {
        let s = tracing::debug_span!("short").entered();
        offset_ms.fetch_add(1000, Ordering::Relaxed);
        drop(s);

        let m1 = tracing::debug_span!("medium").entered();
        offset_ms.fetch_add(1000, Ordering::Relaxed);
        drop(m1);
        let m2 = tracing::debug_span!("medium").entered();
        offset_ms.fetch_add(2000, Ordering::Relaxed);
        drop(m2);

        let l = tracing::debug_span!("long").entered();
        offset_ms.fetch_add(4000, Ordering::Relaxed);
        drop(l);
    });
    assert_eq!(
        layer.table(),
        "\
TIME long calls 1 total 4.000 max 4.000
TIME medium calls 2 total 3.000 max 2.000
TIME short calls 1 total 1.000 max 1.000"
    );
}

#[cfg(unix)]
mod unix_build {
    use std::path::Path;

    use super::common::{project, quiet, setup, stages, tree};
    use naves_export::build::build_with;
    use naves_export::generate::Stages;
    use naves_export::timing::with_timings;

    #[test]
    fn a_build_with_timings_writes_the_same_files() {
        let (_dir, env, proj) = setup();
        project(&proj, true);
        let built = |dir: &Path| -> Vec<(String, Vec<u8>)> {
            tree(&dir.join("build"))
                .into_iter()
                .filter(|(name, _)| !name.starts_with("logs/"))
                .collect()
        };

        // both builds make their fits (the fits kept between builds are off): the second one has the fit spans the
        // table is read for, and the two write the same files
        let cold = Stages {
            cache: false,
            ..stages(true)
        };
        build_with(&proj, &env.tools(), cold, &quiet).unwrap();
        let without = built(&proj);

        let (res, timings) = with_timings(|| build_with(&proj, &env.tools(), cold, &quiet));
        res.unwrap();
        let with = built(&proj);

        let table = timings.table();
        assert!(
            table.lines().any(|l| l.starts_with("TIME stage.")),
            "expected stage spans in:\n{table}"
        );
        for required in [
            "TIME fn.roadfit.fit_line_with ",
            "TIME fn.roadfit.beam_search ",
            "TIME fn.roadfit.beam_step ",
            "TIME fn.roadfit.candidates ",
            "TIME fn.roadfit.beam_prune ",
            "TIME fn.roadfit.closure_loop ",
            "TIME fn.roadfit.closure ",
            "TIME fn.roadfit.score ",
            "TIME fn.roadfit.assemble ",
            "TIME fn.roadfit.lattice_new ",
        ] {
            assert!(
                table.lines().any(|l| l.starts_with(required)),
                "expected {required} in:\n{table}"
            );
        }

        let names = |t: &[(String, Vec<u8>)]| t.iter().map(|(n, _)| n.clone()).collect::<Vec<_>>();
        assert_eq!(names(&without), names(&with));
        for ((name, left), (_, right)) in without.iter().zip(&with) {
            assert!(left == right, "{name} differs");
        }
    }
}
