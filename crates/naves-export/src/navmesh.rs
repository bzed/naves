// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The navmesh of a project: generated with dayzmake-core from `DayZDiag`'s navmesh data server, or
//! replayed from a capture (`.dzgeo`) that was recorded from one.
//!
//! The mesh goes to [`navmesh_path`], `<project>/navmesh/<world>.nm`, which is where the packed mod
//! looks for it. A run with failed tiles writes `<world>.partial.nm` instead and leaves the old mesh
//! alone, so a broken run never replaces a working navmesh.
//!
//! A capture makes a run repeatable and needs neither the game nor a server: `dayzmake navmesh generate
//! --record` saves the geometry a data server sent, and [`generate_navmesh`] replays it. Both sources
//! produce the same bytes for the same tiles.

use std::io;
use std::path::{Path, PathBuf};

use dayzmake_core::navmesh::capture::{CaptureFile, CaptureFileOptions};
use dayzmake_core::navmesh::client::{Host, RetryPolicy};
use dayzmake_core::navmesh::generate::{GenerateOptions, Progress, Source, generate, probe};
use dayzmake_core::warning::{Warning, WarningKind, WarningSink};

/// How many failed tiles an [`NavmeshError::Incomplete`] names.
const NAMED_TILES: usize = 5;

/// Where the geometry of a navmesh run comes from.
#[derive(Debug, Clone)]
pub enum NavmeshSource {
    /// The navmesh data server of a running `DayZDiag`.
    Server(Host),
    /// A capture (`.dzgeo`) recorded from a data server.
    Capture(PathBuf),
}

/// Options of a navmesh run.
#[derive(Debug, Clone, Default)]
pub struct NavmeshOptions {
    /// Builder threads; `None`: the cores minus one, at least one. The result does not depend on it.
    pub threads: Option<usize>,
    /// Connect and retry rules of the data server client; `None`: five attempts one second apart, ten
    /// seconds to connect, ten minutes per answer.
    pub retry: Option<RetryPolicy>,
    /// The seed of the island filter, `[x, y, z]`; `None`: the `seedPosition` the data server or the capture
    /// reports.
    ///
    /// `DayZDiag` reports the seed at height 0, and the filter only looks 30 m around it, so a map whose
    /// ground is far from the water line needs the seed of its config: `naves build` records it in
    /// `build/report.json` and `naves navmesh` passes it here (see `crate::config`).
    pub seed: Option<[f32; 3]>,
}

/// What a finished run produced.
#[derive(Debug, Clone)]
pub struct NavmeshReport {
    /// The mesh that was written.
    pub path: PathBuf,
    /// Tiles with walkable surface.
    pub built: usize,
    /// Tiles without walkable surface.
    pub empty: usize,
    /// Wall time of the run in seconds.
    pub seconds: f64,
    /// Whether the island filter found a polygon near the seed.
    ///
    /// A run without it leaves every isolated polygon unflagged: the filter did not run (the world turns it
    /// off) or it found nothing near the seed, which is what a seed that does not lie on the ground does.
    pub islands_found: bool,
    /// The seed the island filter used: [`NavmeshOptions::seed`], else the one the data server or the capture
    /// reported. Present also when the filter did not run.
    pub seed: Option<[f32; 3]>,
}

/// Why a navmesh run failed.
///
/// The messages name the run and the file or host; the cause is the [`source`](std::error::Error::source) of the
/// error, so a caller that prints the whole chain (`{:#}` with `anyhow`) shows it once and not twice.
#[derive(Debug, thiserror::Error)]
pub enum NavmeshError {
    /// The navmesh data server could not be reached; nothing was written.
    #[error("cannot reach the navmesh data server at {host}")]
    Server {
        /// The host that was asked.
        host: String,
        /// Why it failed.
        source: io::Error,
    },
    /// Some tiles could not be built: the rest is in a partial mesh, the old one is untouched.
    #[error(
        "{} tile(s) could not be built; the rest is in {} (first: {})",
        failed,
        partial.display(),
        tiles(first)
    )]
    Incomplete {
        /// The partial mesh next to the old one.
        partial: PathBuf,
        /// How many tiles failed, including the ones that could not be fetched.
        failed: usize,
        /// The first five of them (at most): tile x, tile z and the message.
        first: Vec<(i32, i32, String)>,
    },
    /// The generator refused the run, or stopped before it finished.
    #[error("generating the navmesh")]
    Generate(#[source] io::Error),
    /// Reading a capture or writing the mesh failed.
    #[error("{}", path.display())]
    Io {
        /// The file.
        path: PathBuf,
        /// Why it failed.
        source: io::Error,
    },
    /// Starting the `DayZDiag` data server failed. Raised by the launcher (`navmesh_server`), not by
    /// [`generate_navmesh`], which is handed an address of a server that already runs.
    #[error("{0}")]
    Start(String),
}

/// `value` as an `f32`, or `None` when it does not fit one.
#[expect(
    clippy::cast_possible_truncation,
    reason = "the value is checked to be finite and inside the range of f32 first"
)]
fn fitting_f32(value: f64) -> Option<f32> {
    if !value.is_finite() || value.abs() > f64::from(f32::MAX) {
        return None;
    }
    Some(value as f32)
}

/// The seed of the island filter in the text of a `build/report.json`, if it holds a usable one.
///
/// `naves build` writes `{"navmesh": {"seed": [x, y, z]}}` there: the ground at the middle of the map, which is
/// what [`NavmeshOptions::seed`] wants (the data server reports the seed at height 0 instead).
///
/// The file is untrusted input: text that is not JSON, has no `navmesh.seed`, or holds something that is not
/// three finite numbers that fit an `f32` gives `None`.
#[must_use]
pub fn seed_of_report(report: &str) -> Option<[f32; 3]> {
    let report: serde_json::Value = serde_json::from_str(report).ok()?;
    let numbers = report.get("navmesh")?.get("seed")?.as_array()?;
    if numbers.len() != 3 {
        return None;
    }
    let mut seed = [0.0_f32; 3];
    for (slot, value) in seed.iter_mut().zip(numbers) {
        *slot = fitting_f32(value.as_f64()?)?;
    }
    Some(seed)
}

/// The `navmesh` folder of a project.
fn navmesh_dir(project_dir: &Path) -> PathBuf {
    project_dir.join("navmesh")
}

/// `<project>/navmesh/<world>.nm`: the navmesh of a project's world, where the packed mod finds it.
#[must_use]
pub fn navmesh_path(project_dir: &Path, world: &str) -> PathBuf {
    navmesh_dir(project_dir).join(format!("{world}.nm"))
}

/// `<project>/navmesh/<world>.partial.nm`: the mesh of a run that had failed tiles.
fn partial_path(project_dir: &Path, world: &str) -> PathBuf {
    navmesh_dir(project_dir).join(format!("{world}.partial.nm"))
}

/// Refuses a `world` that cannot be a file name: ASCII letters, digits, `_` and `-`, not empty.
pub(crate) fn check_world(world: &str) -> Result<(), NavmeshError> {
    let ok = !world.is_empty()
        && world
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-'));
    if !ok {
        return Err(NavmeshError::Generate(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("invalid world name {world:?}: use ASCII letters, digits, '_' and '-'"),
        )));
    }
    Ok(())
}

/// The tiles of an [`NavmeshError::Incomplete`] message: `x,z: message`, separated by `; `.
fn tiles(first: &[(i32, i32, String)]) -> String {
    first
        .iter()
        .map(|(x, z, why)| format!("tile {x},{z}: {why}"))
        .collect::<Vec<_>>()
        .join("; ")
}

/// Forwards the warnings of a run to `tracing`: a library never prints.
struct LogWarnings;

impl WarningSink for LogWarnings {
    fn warn(&mut self, warning: Warning) {
        if warning.kind == WarningKind::Note {
            tracing::info!("navmesh: {warning}");
        } else {
            tracing::warn!("navmesh: {warning}");
        }
    }
}

/// Runs `step` until it succeeds, the way dayzmake-core retries a tile request: at most `retry.attempts`
/// times (at least once), waiting `delay_unit * (n + 1)` after failed attempt `n`. Only the last error is
/// handed on.
///
/// `DayZDiag`'s data server refuses a connection that comes right after a finished one (seen 2026-12-04:
/// the generator's first connect, straight after a probe, got `Connection refused` from a running server),
/// and dayzmake-core retries refused connects of tile requests only (bzed/dayzmake#150).
fn retrying<T>(retry: &RetryPolicy, mut step: impl FnMut() -> io::Result<T>) -> io::Result<T> {
    let attempts = retry.attempts.max(1);
    let mut attempt = 0;
    loop {
        match step() {
            Ok(value) => return Ok(value),
            Err(error) => {
                attempt += 1;
                if attempt >= attempts {
                    return Err(error);
                }
                tracing::debug!("navmesh: attempt {attempt} of {attempts} failed: {error}");
                std::thread::sleep(retry.delay_unit * attempt);
            }
        }
    }
}

/// Generates the navmesh of `world` and writes it to [`navmesh_path`].
///
/// A [`NavmeshSource::Server`] is probed first, so an unreachable data server fails before the first
/// tile and nothing is written; the probe and the generator's own first connect are retried with the
/// rules of the [`RetryPolicy`], because `DayZDiag` refuses a connection right after a finished one. A run whose tiles fail does not touch an
/// existing `<world>.nm`: it writes `<world>.partial.nm` and reports it in [`NavmeshError::Incomplete`],
/// and a later successful run removes the stale partial mesh.
///
/// `progress` is called on the calling thread after every finished tile and once at the end, with
/// the number of tiles dealt with and the number planned.
///
/// The island filter floods the mesh from [`NavmeshOptions::seed`], or from the seed the data server or the
/// capture reports when that is `None`; [`NavmeshReport::islands_found`] says whether it found a polygon there.
///
/// # Errors
///
/// [`NavmeshError::Server`] when the data server cannot be reached, [`NavmeshError::Generate`] when
/// the generator refuses the run (or `world` is not a usable name, or the run was stopped),
/// [`NavmeshError::Io`] when the capture cannot be read or the mesh cannot be written, and
/// [`NavmeshError::Incomplete`] when some tiles failed.
pub fn generate_navmesh(
    project_dir: &Path,
    world: &str,
    source: NavmeshSource,
    options: &NavmeshOptions,
    progress: &mut dyn FnMut(usize, usize),
) -> Result<NavmeshReport, NavmeshError> {
    check_world(world)?;
    let retry = options.retry.clone().unwrap_or_default();
    let mut warnings = LogWarnings;
    let mut generator = GenerateOptions::default();
    generator.threads = options.threads;
    generator.retry = retry.clone();
    generator.seed = options.seed;
    let mut report_progress = |p: &Progress| progress(p.done, p.total);
    let report = match source {
        NavmeshSource::Server(host) => {
            retrying(&retry, || probe(&host, &retry)).map_err(|source| NavmeshError::Server {
                host: host.to_string(),
                source,
            })?;
            // `generate` connects again for the world params, straight after the probe: retried as well. An
            // error of `generate` before the first tile is a setup error, so a repeat costs nothing.
            retrying(&retry, || {
                generate(
                    Source::Servers(vec![host.clone()]),
                    &generator,
                    &mut report_progress,
                    &mut warnings,
                )
            })
        }
        NavmeshSource::Capture(path) => {
            let capture = CaptureFile::open(&path, &CaptureFileOptions::new(), &mut warnings)
                .map_err(|source| NavmeshError::Io { path, source })?;
            generate(
                Source::CaptureFile(capture),
                &generator,
                &mut report_progress,
                &mut warnings,
            )
        }
    }
    .map_err(NavmeshError::Generate)?;
    if let Some(message) = &report.stopped {
        return Err(NavmeshError::Generate(io::Error::other(message.clone())));
    }

    let dir = navmesh_dir(project_dir);
    std::fs::create_dir_all(&dir).map_err(|source| NavmeshError::Io {
        path: dir.clone(),
        source,
    })?;
    let failed = report
        .failed
        .len()
        .saturating_add(report.fetch_errors.len());
    if failed > 0 {
        let partial = partial_path(project_dir, world);
        report
            .set
            .write_atomic(&partial)
            .map_err(|source| NavmeshError::Io {
                path: partial.clone(),
                source,
            })?;
        let first = report
            .failed
            .iter()
            .chain(report.fetch_errors.iter())
            .take(NAMED_TILES)
            .map(|(x, z, why)| (*x, *z, why.clone()))
            .collect();
        return Err(NavmeshError::Incomplete {
            partial,
            failed,
            first,
        });
    }

    let path = navmesh_path(project_dir, world);
    report
        .set
        .write_atomic(&path)
        .map_err(|source| NavmeshError::Io {
            path: path.clone(),
            source,
        })?;
    let stale = partial_path(project_dir, world);
    match std::fs::remove_file(&stale) {
        // No partial mesh from an earlier run is the normal case: there is nothing to remove.
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(source) => {
            return Err(NavmeshError::Io {
                path: stale.clone(),
                source,
            });
        }
        Ok(()) => tracing::debug!("navmesh: removed the stale {}", stale.display()),
    }
    Ok(NavmeshReport {
        path,
        built: report.built,
        empty: report.empty,
        seconds: report.seconds,
        islands_found: report.islands.is_some(),
        seed: report.seed,
    })
}
