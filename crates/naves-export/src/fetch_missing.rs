// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Every input a project lacks, fetched in one run: `naves fetch` and the editor's **Get missing data**.
//!
//! For each kind of input (elevation, land cover, tree cover, OpenStreetMap, imagery) a kind with no listed file
//! on disk is fetched with the same code that `naves dem fetch` and its siblings use; a kind with at least one file
//! on disk is left alone. Tree cover is the exception: it needs a file that covers the map, so it is fetched also
//! when the listed files are for another area or cannot be read. A listed file that is gone is reported by name;
//! when its kind is fetched anyway, the file that fetch writes takes its place and the gone entry comes off the
//! list. A kind whose fetch fails loses nothing, and the gone file of a kind that has another file on disk stays
//! where it is: only the user knows where it went. One kind that fails does not stop the others; the report says
//! what each kind did.
//!
//! The last input has no file: the real monthly weather of the project's place, `[weather.real]`. A project that
//! has the table is left alone; one without it gets it from Open-Meteo ([`fetch_weather`]) after the kinds, and a
//! failed weather fetch also leaves the other kinds their work.

use std::path::{Path, PathBuf};

use naves_core::imagery::catalog::{catalog, find_source};
use naves_core::project::Project;

use crate::dem_fetch::{
    DemFetchRequest, MAPTERHORN, TerrariumSource, TileGet, fetch_dem, fetch_window,
};
use crate::imagery_fetch::{FetchError, FetchRequest, Http, fetch};
use crate::landcover_fetch::{WORLDCOVER_BASE, fetch_landcover};
use crate::osm_fetch::{OVERPASS_ENDPOINT, fetch_osm};
use crate::treecover_fetch::{self, TreeCoverRequest, fetch_treecover};
use crate::weather_fetch::{OPEN_METEO_ARCHIVE, fetch_weather};

/// The imagery source a run gets when a project lists none: single Sentinel-2 scenes, 10 m, the whole world.
pub const IMAGERY_ID: &str = "sentinel2-scenes";

/// One kind of input a project lists in `naves.toml`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// The height models, `sources.dem`.
    Elevation,
    /// The ground classes, `sources.land_cover`.
    LandCover,
    /// The measured tree cover, `sources.tree_cover`.
    TreeCover,
    /// The OpenStreetMap extracts, `sources.osm`.
    OpenStreetMap,
    /// The satellite images, `sources.imagery`.
    Imagery,
}

impl Kind {
    /// All five, in the order a run fetches them.
    pub const ALL: [Kind; 5] = [
        Kind::Elevation,
        Kind::LandCover,
        Kind::TreeCover,
        Kind::OpenStreetMap,
        Kind::Imagery,
    ];

    /// The name of this kind in a report, the log and the panel.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Kind::Elevation => "elevation",
            Kind::LandCover => "land cover",
            Kind::TreeCover => "tree cover",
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
            Kind::TreeCover => "sources.tree_cover",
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
            Kind::TreeCover => "naves treecover fetch",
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
            Kind::TreeCover => project
                .sources
                .tree_cover
                .iter()
                .map(|file| &file.path)
                .collect(),
            Kind::OpenStreetMap => project.sources.osm.iter().collect(),
            Kind::Imagery => project
                .sources
                .imagery
                .iter()
                .map(|file| &file.path)
                .collect(),
        }
    }

    /// Takes `files` off the list of this kind, whatever else the list holds.
    fn unlist(self, project: &mut Project, files: &[PathBuf]) {
        match self {
            Kind::Elevation => project.sources.dem.retain(|path| !files.contains(path)),
            Kind::LandCover => project
                .sources
                .land_cover
                .retain(|path| !files.contains(path)),
            Kind::TreeCover => project
                .sources
                .tree_cover
                .retain(|file| !files.contains(&file.path)),
            Kind::OpenStreetMap => project.sources.osm.retain(|path| !files.contains(path)),
            Kind::Imagery => project
                .sources
                .imagery
                .retain(|file| !files.contains(&file.path)),
        }
    }
}

/// What a run finds for one kind before it fetches anything.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KindState {
    /// Which kind of input this is.
    pub kind: Kind,
    /// The listed files that are on disk. A kind with one is left alone, except tree cover, which needs one that
    /// covers the map.
    pub kept: Vec<PathBuf>,
    /// The listed files that are not on disk; a run names them, and a successful fetch of the kind replaces them.
    pub gone: Vec<PathBuf>,
    /// No listed file is on disk (for tree cover: none on disk covers the map), so a run fetches this kind.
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
            let fetch = match kind {
                Kind::TreeCover => !any_covers(dir, project, &kept),
                _ => kept.is_empty(),
            };
            KindState {
                kind,
                kept,
                gone,
                fetch,
            }
        })
        .collect()
}

/// Whether one of `files` covers the window of the map. A project whose window cannot be computed has none; the
/// fetch then says why.
fn any_covers(dir: &Path, project: &Project, files: &[PathBuf]) -> bool {
    fetch_window(project).is_ok_and(|window| {
        files
            .iter()
            .any(|file| treecover_fetch::covers(&dir.join(file), &window))
    })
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
    /// Where the tree cover sources live.
    pub tree_cover: treecover_fetch::Endpoints<'a>,
    /// The Overpass endpoint, [`OVERPASS_ENDPOINT`] in production.
    pub overpass: &'a str,
    /// The id of the imagery source to fetch, [`IMAGERY_ID`] in production.
    pub imagery_id: &'a str,
    /// The user's own imagery catalogue; [`None`] is the built-in list.
    pub imagery_catalog: Option<&'a Path>,
    /// Where the archive API of Open-Meteo answers, [`OPEN_METEO_ARCHIVE`] in production;
    /// [`archive_base`](crate::weather_fetch::archive_base) picks the paid host when there is a key.
    pub weather_base: &'a str,
    /// The Open-Meteo API key, when the user has one: `naves` reads it from
    /// [`API_KEY_ENV`](crate::weather_fetch::API_KEY_ENV) and nowhere else. It never reaches a file or a message.
    pub weather_key: Option<&'a str>,
}

impl Default for Endpoints<'_> {
    fn default() -> Self {
        Self {
            dem: &MAPTERHORN,
            dem_request: DemFetchRequest::default(),
            land_cover_base: WORLDCOVER_BASE,
            tree_cover: treecover_fetch::Endpoints::default(),
            overpass: OVERPASS_ENDPOINT,
            imagery_id: IMAGERY_ID,
            imagery_catalog: None,
            weather_base: OPEN_METEO_ARCHIVE,
            weather_key: None,
        }
    }
}

/// What a run did for one kind of input.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KindOutcome {
    /// Which kind of input this is.
    pub kind: Kind,
    /// The run asked the kind's source for it.
    pub fetched: bool,
    /// The listed files that were on disk: the run left them alone.
    pub kept: Vec<PathBuf>,
    /// The listed files that are not on disk and stayed on the list: their kind was left alone, or its fetch
    /// failed.
    pub gone: Vec<PathBuf>,
    /// The listed files that are not on disk and that a successful fetch took off the list, its own file taking
    /// their place.
    pub replaced: Vec<PathBuf>,
    /// The files the run added to the project.
    pub added: Vec<PathBuf>,
    /// Why the fetch failed, if it did.
    pub failed: Option<String>,
}

impl KindOutcome {
    /// The run asked for this kind, nothing failed and no file came of it: only the tree cover can end so, where
    /// none is measured on the whole map.
    #[must_use]
    pub fn nothing_measured(&self) -> bool {
        self.kind == Kind::TreeCover
            && self.fetched
            && self.failed.is_none()
            && self.added.is_empty()
    }

    /// The line a report shows for a kind that the run added nothing to without failing: it was left alone, or
    /// [nothing was measured](Self::nothing_measured). [`None`] when there is nothing to say.
    #[must_use]
    pub fn state_line(&self) -> Option<String> {
        if self.nothing_measured() {
            return Some(format!(
                "{}: nothing measured here, no file written",
                self.kind.name()
            ));
        }
        if self.fetched || self.kept.is_empty() {
            return None;
        }
        let files: Vec<String> = self
            .kept
            .iter()
            .map(|file| file.display().to_string())
            .collect();
        Some(format!(
            "{}: left alone ({} on disk)",
            self.kind.name(),
            files.join(", ")
        ))
    }

    /// One line per listed file that is not on disk and stayed on the list, with the command that writes a new one
    /// unless the run has just found that there is nothing to write.
    #[must_use]
    pub fn gone_lines(&self) -> Vec<String> {
        self.gone
            .iter()
            .map(|file| {
                let missing = format!(
                    "{}: {} is missing (listed in {})",
                    self.kind.name(),
                    file.display(),
                    self.kind.field()
                );
                if self.nothing_measured() {
                    missing
                } else {
                    format!("{missing}; `{}` writes a new one", self.kind.command())
                }
            })
            .collect()
    }

    /// The line a report shows for the listed files that a successful fetch replaced, e.g. `elevation: replaced
    /// dem/a.tif, dem/b.tif (not on disk)`; [`None`] when nothing was replaced.
    #[must_use]
    pub fn replaced_line(&self) -> Option<String> {
        if self.replaced.is_empty() {
            return None;
        }
        let files: Vec<String> = self
            .replaced
            .iter()
            .map(|file| file.display().to_string())
            .collect();
        Some(format!(
            "{}: replaced {} (not on disk)",
            self.kind.name(),
            files.join(", ")
        ))
    }
}

/// What one run did, one entry per [`Kind`] in the order of [`Kind::ALL`], and what it did about the weather.
#[derive(Debug, Clone, PartialEq)]
pub struct FetchReport {
    /// One entry per kind of input, whatever became of it.
    pub kinds: Vec<KindOutcome>,
    /// The real weather of the project's place: [`None`] when `[weather.real]` was there already, `Ok` with the
    /// reference height of the table a run wrote, and `Err` with the reason it could not be fetched. The reason
    /// never holds the API key.
    pub weather: Option<Result<f64, String>>,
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

    /// How many listed files a successful fetch took off the list.
    #[must_use]
    pub fn replaced(&self) -> usize {
        self.kinds
            .iter()
            .map(|outcome| outcome.replaced.len())
            .sum()
    }

    /// Whether the run had nothing to fetch at all: it asked for no kind and the real weather table was there.
    #[must_use]
    pub fn nothing_to_fetch(&self) -> bool {
        self.weather.is_none() && !self.kinds.iter().any(|outcome| outcome.fetched)
    }
}

/// Fetches every input of the project in `dir` that is missing, and leaves the kinds that have a file on disk
/// alone (tree cover: a file that covers the map). `tiles` and `http` are the network; `note` gets the progress
/// lines of every kind. A kind that fails is reported in the [`FetchReport`] and the remaining kinds are fetched
/// anyway, so the error here is only the project file itself, read before anything is fetched.
///
/// When a kind was fetched and wrote a file, the listed files of it that are not on disk come off the list and the
/// report names them in [`KindOutcome::replaced`]. A kind whose fetch failed keeps its list as it was.
///
/// After the kinds, a project without `[weather.real]` gets the real monthly weather of its place, with
/// `fetched_year` as the year the table records; one that has the table is left alone. A weather fetch that fails
/// is reported in [`FetchReport::weather`] and changes nothing else.
///
/// # Errors
///
/// [`FetchError`] if the project cannot be read.
pub fn fetch_missing(
    dir: &Path,
    endpoints: &Endpoints<'_>,
    fetched_year: u16,
    tiles: &dyn TileGet,
    http: &dyn Http,
    note: &dyn Fn(&str),
) -> Result<FetchReport, FetchError> {
    let project = Project::load(dir)?;
    let mut kinds = Vec::new();
    for state in plan(dir, &project) {
        let fetched = if state.fetch {
            // read again: an earlier kind has saved the project, and a fetch saves what it is given
            Project::load(dir)
                .map_err(|error| error.to_string())
                .and_then(|project| match state.kind {
                    Kind::Elevation => {
                        fetch_dem(dir, endpoints.dem, &endpoints.dem_request, tiles, note)
                            .map_err(|error| error.to_string())
                    }
                    Kind::LandCover => {
                        fetch_landcover(dir, &project, endpoints.land_cover_base, note)
                            .map_err(|error| error.to_string())
                    }
                    Kind::TreeCover => fetch_treecover(
                        dir,
                        &project,
                        &endpoints.tree_cover,
                        &TreeCoverRequest::default(),
                        note,
                    )
                    .map_err(|error| error.to_string()),
                    Kind::OpenStreetMap => fetch_osm(dir, &project, endpoints.overpass, note)
                        .map(|file| vec![file])
                        .map_err(|error| error.to_string()),
                    Kind::Imagery => imagery(dir, endpoints, http, note),
                })
        } else {
            Ok(Vec::new())
        };
        let (added, mut failed) = match fetched {
            Ok(added) => (added, None),
            Err(error) => (Vec::new(), Some(error)),
        };
        let mut gone = state.gone;
        let mut replaced = Vec::new();
        // a fetch that worked takes the place of the listed files that are gone, so they come off the list; a
        // fetch that failed leaves the list as it was
        if failed.is_none() && state.fetch {
            // a file the fetch wrote under the name of a listed one is on disk now: it is not gone any more, and
            // it must not come off the list either
            gone.retain(|file| !added.contains(file));
            // a fetch may work and write no file (no tree cover measured): then nothing takes their place
            if !added.is_empty() && !gone.is_empty() {
                match replace_listed(dir, state.kind, &gone) {
                    Ok(()) => replaced = std::mem::take(&mut gone),
                    Err(error) => failed = Some(error.to_string()),
                }
            }
        }
        kinds.push(KindOutcome {
            kind: state.kind,
            fetched: state.fetch,
            kept: state.kept,
            gone,
            replaced,
            added,
            failed,
        });
    }
    let weather = weather(dir, &project, endpoints, fetched_year, http, note);
    Ok(FetchReport { kinds, weather })
}

/// The real weather of the project's place, or [`None`] when `[weather.real]` is there already.
///
/// `project` is the project as the run read it: a fetch of a kind may have saved it again, but never with a weather
/// table, so it is not read a second time.
fn weather(
    dir: &Path,
    project: &Project,
    endpoints: &Endpoints<'_>,
    fetched_year: u16,
    http: &dyn Http,
    note: &dyn Fn(&str),
) -> Option<Result<f64, String>> {
    let there = project
        .weather
        .as_ref()
        .is_some_and(|settings| settings.real.is_some());
    if there {
        return None;
    }
    Some(
        fetch_weather(
            dir,
            endpoints.weather_base,
            endpoints.weather_key,
            fetched_year,
            http,
            note,
        )
        .map(|real| real.ref_elevation_m)
        .map_err(|error| error.to_string()),
    )
}

/// Takes `files` off the list of `kind` in the project of `dir` and saves it, as the fetchers save it.
///
/// # Errors
///
/// [`FetchError`] if the project cannot be read or saved.
fn replace_listed(dir: &Path, kind: Kind, files: &[PathBuf]) -> Result<(), FetchError> {
    let mut project = Project::load(dir)?;
    kind.unlist(&mut project, files);
    project.save(dir)?;
    Ok(())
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
