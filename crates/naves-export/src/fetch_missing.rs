// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Every input a project lacks, fetched in one run: `naves fetch` and the editor's **Get missing data**.
//!
//! For each kind of input (elevation, land cover, OpenStreetMap, imagery) a kind with no listed file on disk is
//! fetched with the same code that `naves dem fetch` and its siblings use; a kind with at least one file on disk
//! is left alone. A listed file that is gone is reported by name and never taken off the list or replaced: only
//! the user knows where it went. One kind that fails does not stop the others; the report says what each kind did.

use std::path::{Path, PathBuf};

use naves_core::imagery::catalog::{catalog, find_source};
use naves_core::project::Project;

use crate::dem_fetch::{DemFetchRequest, MAPTERHORN, TerrariumSource, TileGet, fetch_dem};
use crate::imagery_fetch::{FetchError, FetchRequest, Http, fetch};
use crate::landcover_fetch::{WORLDCOVER_BASE, fetch_landcover};
use crate::osm_fetch::{OVERPASS_ENDPOINT, fetch_osm};

/// The imagery source a run gets when a project lists none: single Sentinel-2 scenes, 10 m, the whole world.
pub const IMAGERY_ID: &str = "sentinel2-scenes";

/// One kind of input a project lists in `naves.toml`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// The height models, `sources.dem`.
    Elevation,
    /// The ground classes, `sources.land_cover`.
    LandCover,
    /// The OpenStreetMap extracts, `sources.osm`.
    OpenStreetMap,
    /// The satellite images, `sources.imagery`.
    Imagery,
}

impl Kind {
    /// All four, in the order a run fetches them.
    pub const ALL: [Kind; 4] = [
        Kind::Elevation,
        Kind::LandCover,
        Kind::OpenStreetMap,
        Kind::Imagery,
    ];

    /// The name of this kind in a report, the log and the panel.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Kind::Elevation => "elevation",
            Kind::LandCover => "land cover",
            Kind::OpenStreetMap => "OpenStreetMap",
            Kind::Imagery => "imagery",
        }
    }

    /// The list in `naves.toml` that holds the files of this kind.
    #[must_use]
    pub fn field(self) -> &'static str {
        match self {
            Kind::Elevation => "sources.dem",
            Kind::LandCover => "sources.land_cover",
            Kind::OpenStreetMap => "sources.osm",
            Kind::Imagery => "sources.imagery",
        }
    }

    /// The command that fetches this kind on its own.
    #[must_use]
    pub fn command(self) -> &'static str {
        match self {
            Kind::Elevation => "naves dem fetch",
            Kind::LandCover => "naves landcover fetch",
            Kind::OpenStreetMap => "naves osm fetch",
            // the same id as [`IMAGERY_ID`], which the run fetches
            Kind::Imagery => "naves imagery fetch sentinel2-scenes",
        }
    }

    /// The listed files of this kind, in the order the project holds them.
    fn listed(self, project: &Project) -> Vec<&PathBuf> {
        match self {
            Kind::Elevation => project.sources.dem.iter().collect(),
            Kind::LandCover => project.sources.land_cover.iter().collect(),
            Kind::OpenStreetMap => project.sources.osm.iter().collect(),
            Kind::Imagery => project
                .sources
                .imagery
                .iter()
                .map(|file| &file.path)
                .collect(),
        }
    }
}

/// What a run finds for one kind before it fetches anything.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KindState {
    /// Which kind of input this is.
    pub kind: Kind,
    /// The listed files that are on disk. A kind with one is left alone.
    pub kept: Vec<PathBuf>,
    /// The listed files that are not on disk; a run names them and keeps them listed.
    pub gone: Vec<PathBuf>,
    /// No listed file is on disk, so a run fetches this kind.
    pub fetch: bool,
}

/// Which of the project's inputs are missing: one entry per [`Kind`], in the order of [`Kind::ALL`]. The files are
/// looked for relative to `dir`, the project folder.
#[must_use]
pub fn plan(dir: &Path, project: &Project) -> Vec<KindState> {
    Kind::ALL
        .into_iter()
        .map(|kind| {
            let (mut kept, mut gone) = (Vec::new(), Vec::new());
            for file in kind.listed(project) {
                if dir.join(file).is_file() {
                    kept.push(file.clone());
                } else {
                    gone.push(file.clone());
                }
            }
            KindState {
                kind,
                fetch: kept.is_empty(),
                kept,
                gone,
            }
        })
        .collect()
}

/// Where a run fetches from: the real servers in the command line and in the editor, local ones in the tests.
#[derive(Debug, Clone)]
pub struct Endpoints<'a> {
    /// The elevation source, [`MAPTERHORN`] in production.
    pub dem: &'static TerrariumSource,
    /// The request `naves dem fetch` makes when it has no options: the finest zoom the pixel allows.
    pub dem_request: DemFetchRequest,
    /// Where the `WorldCover` tiles live, [`WORLDCOVER_BASE`] in production.
    pub land_cover_base: &'a str,
    /// The Overpass endpoint, [`OVERPASS_ENDPOINT`] in production.
    pub overpass: &'a str,
    /// The id of the imagery source to fetch, [`IMAGERY_ID`] in production.
    pub imagery_id: &'a str,
    /// The user's own imagery catalogue; [`None`] is the built-in list.
    pub imagery_catalog: Option<&'a Path>,
}

impl Default for Endpoints<'_> {
    fn default() -> Self {
        Self {
            dem: &MAPTERHORN,
            dem_request: DemFetchRequest::default(),
            land_cover_base: WORLDCOVER_BASE,
            overpass: OVERPASS_ENDPOINT,
            imagery_id: IMAGERY_ID,
            imagery_catalog: None,
        }
    }
}

/// What a run did for one kind of input.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KindOutcome {
    /// Which kind of input this is.
    pub kind: Kind,
    /// The listed files that were on disk: the run left them alone.
    pub kept: Vec<PathBuf>,
    /// The listed files that are not on disk; a run only names them.
    pub gone: Vec<PathBuf>,
    /// The files the run added to the project.
    pub added: Vec<PathBuf>,
    /// Why the fetch failed, if it did.
    pub failed: Option<String>,
}

/// What one run did, one entry per [`Kind`] in the order of [`Kind::ALL`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FetchReport {
    /// One entry per kind of input, whatever became of it.
    pub kinds: Vec<KindOutcome>,
}

impl FetchReport {
    /// The kinds whose fetch failed, in the order they were tried.
    pub fn failures(&self) -> impl Iterator<Item = &KindOutcome> {
        self.kinds.iter().filter(|outcome| outcome.failed.is_some())
    }

    /// How many files the run added to the project.
    #[must_use]
    pub fn added(&self) -> usize {
        self.kinds.iter().map(|outcome| outcome.added.len()).sum()
    }
}

/// Fetches every input of the project in `dir` that is missing, and leaves the kinds that have a file on disk
/// alone. `tiles` and `http` are the network; `note` gets the progress lines of every kind. A kind that fails is
/// reported in the [`FetchReport`] and the remaining kinds are fetched anyway, so the error here is only the
/// project file itself.
///
/// # Errors
///
/// [`FetchError`] if the project cannot be read.
pub fn fetch_missing(
    dir: &Path,
    endpoints: &Endpoints<'_>,
    tiles: &dyn TileGet,
    http: &dyn Http,
    note: &dyn Fn(&str),
) -> Result<FetchReport, FetchError> {
    let project = Project::load(dir)?;
    let mut kinds = Vec::new();
    for state in plan(dir, &project) {
        let fetched = if state.fetch {
            match state.kind {
                Kind::Elevation => {
                    fetch_dem(dir, endpoints.dem, &endpoints.dem_request, tiles, note)
                        .map_err(|error| error.to_string())
                }
                Kind::LandCover => fetch_landcover(dir, &project, endpoints.land_cover_base, note)
                    .map_err(|error| error.to_string()),
                Kind::OpenStreetMap => fetch_osm(dir, &project, endpoints.overpass, note)
                    .map(|file| vec![file])
                    .map_err(|error| error.to_string()),
                Kind::Imagery => imagery(dir, endpoints, http, note),
            }
        } else {
            Ok(Vec::new())
        };
        let (added, failed) = match fetched {
            Ok(added) => (added, None),
            Err(error) => (Vec::new(), Some(error)),
        };
        kinds.push(KindOutcome {
            kind: state.kind,
            kept: state.kept,
            gone: state.gone,
            added,
            failed,
        });
    }
    Ok(FetchReport { kinds })
}

/// The imagery of [`Endpoints::imagery_id`] for the project in `dir`, from the catalogue of the user or from the
/// built-in one.
fn imagery(
    dir: &Path,
    endpoints: &Endpoints<'_>,
    http: &dyn Http,
    note: &dyn Fn(&str),
) -> Result<Vec<PathBuf>, String> {
    let sources = catalog(endpoints.imagery_catalog).map_err(|error| error.to_string())?;
    let source = find_source(&sources, endpoints.imagery_id).map_err(|error| error.to_string())?;
    note(&format!("{}: {}", source.name, source.licence));
    fetch(dir, source, &FetchRequest::default(), http, note)
        .map(|files| files.into_iter().map(|file| file.path).collect())
        .map_err(|error| error.to_string())
}
