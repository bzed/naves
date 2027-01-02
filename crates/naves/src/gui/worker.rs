// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Background jobs of the GUI: loading the heightmap for the map view and running a build.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::thread::JoinHandle;

use naves_core::catalog::PieceCatalog;
use naves_core::dem::Dem;
use naves_core::edits::{ElementId, Stage, TerrainEdits, apply_terrain_edits};
use naves_core::heightmap::{Heightmap, MapGeo, build_heightmap};
use naves_core::imagery::{LoadedImagery, load_imagery};
use naves_core::project::Project;
use naves_core::stop::Stop;
use naves_core::surface::{SurfaceGrid, project_surfaces_or_without_osm};
use naves_export::build::{BuildError, BuildOutput};
use naves_export::catalog_read::{CatalogReadError, road_catalog};
use naves_export::generate::{Generated, Source, Stages, generate_until, read_source};
use naves_export::model_catalog::{ModelCatalog, ResolvedMod};
use naves_export::tools::{GameDirs, ToolError, Tools};

use super::models;

/// What a build reports back.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BuildMsg {
    /// A progress line.
    Progress(String),
    /// The build finished. Boxed: the report is the largest message this channel carries by far.
    Done(Box<BuildOutput>),
    /// The build failed.
    Failed {
        /// Why.
        error: String,
        /// The project's copy of the OpenStreetMap data is missing, does not cover the map or is damaged: an
        /// import helps.
        needs_osm_copy: bool,
    },
}

/// A build running on its own thread.
pub struct BuildWorker {
    rx: Receiver<BuildMsg>,
    handle: Option<JoinHandle<()>>,
    finished: bool,
    stop: Stop,
}

impl BuildWorker {
    /// Starts building `dir`. `tools` is the result of locating the tools; an error is reported as a
    /// failed build.
    pub fn start(dir: &Path, tools: Result<Tools, String>) -> Self {
        let (tx, rx) = channel();
        let dir: PathBuf = dir.to_path_buf();
        let stop = Stop::new();
        let wanted = stop.clone();
        let handle = std::thread::spawn(move || {
            // A closed channel means the window is gone; there is nobody left to tell.
            let send = |msg: BuildMsg| tx.send(msg).is_ok();
            let tools = match tools {
                Ok(tools) => tools,
                Err(error) => {
                    send(BuildMsg::Failed {
                        error,
                        needs_osm_copy: false,
                    });
                    return;
                }
            };
            let result = crate::cli::build_world(&dir, &tools, &wanted, &|line| {
                send(BuildMsg::Progress(line.to_string()));
            });
            send(match result {
                Ok(out) => BuildMsg::Done(Box::new(out)),
                Err(error) => BuildMsg::Failed {
                    needs_osm_copy: matches!(
                        error.downcast_ref::<BuildError>(),
                        Some(BuildError::OsmCopy(_))
                    ),
                    error: error.to_string(),
                },
            });
        });
        Self {
            rx,
            handle: Some(handle),
            finished: false,
            stop,
        }
    }

    /// Asks the build to end. It does while the map is generated, with an error that says so; once it writes files it
    /// goes on to its end.
    pub fn stop(&self) {
        self.stop.ask();
    }

    /// Whether the build was asked to end.
    #[cfg(test)]
    pub fn stopped(&self) -> bool {
        self.stop.asked()
    }

    /// A build fed by the test through the other end of `rx`.
    #[cfg(test)]
    pub fn from_channel(rx: Receiver<BuildMsg>) -> Self {
        Self {
            rx,
            handle: None,
            finished: false,
            stop: Stop::new(),
        }
    }

    /// Collects the messages that arrived since the last call.
    pub fn poll(&mut self) -> Vec<BuildMsg> {
        let mut out = Vec::new();
        loop {
            match self.rx.try_recv() {
                Ok(msg) => {
                    if matches!(msg, BuildMsg::Done(_) | BuildMsg::Failed { .. }) {
                        self.finished = true;
                    }
                    out.push(msg);
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    self.finished = true;
                    break;
                }
            }
        }
        if self.finished
            && let Some(handle) = self.handle.take()
        {
            handle.join().ok(); // the thread has sent its last message; a panic was reported as Disconnected
        }
        out
    }

    /// Whether the build has ended (successfully or not).
    pub fn is_finished(&self) -> bool {
        self.finished
    }

    /// Blocks until the next message or the end (for tests and shutdown).
    #[cfg(all(test, unix))]
    pub fn wait(&mut self, timeout: std::time::Duration) -> Vec<BuildMsg> {
        let mut all = Vec::new();
        let deadline = std::time::Instant::now() + timeout;
        while !self.finished && std::time::Instant::now() < deadline {
            if let Ok(msg) = self.rx.recv_timeout(std::time::Duration::from_millis(50)) {
                if matches!(msg, BuildMsg::Done(_) | BuildMsg::Failed { .. }) {
                    self.finished = true;
                }
                all.push(msg);
            }
        }
        all
    }
}

/// What the map view draws: the heightmap and the ground surfaces decided from it and the sources.
pub struct MapData {
    /// The elevation data as sampled, before any edit.
    pub dem: std::sync::Arc<Heightmap>,
    /// The DEM with both stages of the terrain edits applied; no roads.
    pub heightmap: std::sync::Arc<Heightmap>,
    /// The ground class of every map cell.
    pub surfaces: std::sync::Arc<SurfaceGrid>,
    /// The merged imagery, if the project lists any.
    pub imagery: Option<std::sync::Arc<LoadedImagery>>,
    /// Why the project's OpenStreetMap copy could not be used (missing, not covering the map, damaged), when it
    /// could not. The surfaces are then decided without OpenStreetMap: no water, rock or built-up land from it.
    pub copy_problem: Option<String>,
    /// Why the project's imagery could not be read (a file that is missing or unreadable), when it could not. The
    /// map is then drawn without a satellite base, as a project without imagery.
    pub imagery_problem: Option<String>,
}

/// The state of the heightmap behind the map view.
pub enum HeightmapState {
    /// The project has no DEM files yet.
    NoDem,
    /// Being computed.
    Loading,
    /// Ready to draw.
    Ready(std::sync::Arc<MapData>),
    /// Could not be computed; the text says why.
    Failed(String),
}

/// A heightmap computation on its own thread.
pub struct HeightmapJob {
    rx: Receiver<Result<MapData, String>>,
    /// The job keeps the imagery of the map it replaces ([`HeightmapJob::start_surfaces`]): its warnings are
    /// known already.
    keeps_imagery: bool,
}

impl HeightmapJob {
    /// Computes the heightmap and the ground surfaces of the project in `dir` as saved on disk, in one go.
    pub fn start(dir: &Path) -> Self {
        let (tx, rx) = channel();
        let dir = dir.to_path_buf();
        std::thread::spawn(move || {
            let result = (|| {
                let project = Project::load(&dir).map_err(|e| e.to_string())?;
                let files: Vec<PathBuf> = project.sources.dem.iter().map(|p| dir.join(p)).collect();
                let dem = Dem::open(&files).map_err(|e| e.to_string())?;
                let dem = build_heightmap(&project, &dem).map_err(|e| e.to_string())?;
                // A terrain file that cannot be read leaves the map on the DEM: the map must not depend on an edit
                // file. The reason reaches the user through the source layer, which reads the same file
                // (`SourceJob`, "The map data for editing could not be read: ...").
                let heightmap = match TerrainEdits::load(&dir) {
                    Ok(terrain) => {
                        // the saved edits only: a shape of a way that is gone is not told apart here (the
                        // session's preview does)
                        edited_heightmap(&project, &dem, &terrain, &|_| true)?
                    }
                    Err(_) => dem.clone(),
                };
                let (surfaces, copy_error) =
                    project_surfaces_or_without_osm(&project, &dir, &heightmap)
                        .map_err(|e| e.to_string())?;
                // An imagery file that cannot be read leaves the map without a satellite base: the map must not
                // depend on one file. The reason reaches the user through the banner over the map.
                let (imagery, imagery_problem) = match load_imagery(&project, &dir, &|_| {}) {
                    Ok(imagery) => (imagery, None),
                    Err(error) => (None, Some(error.to_string())),
                };
                Ok(MapData {
                    dem: std::sync::Arc::new(dem),
                    heightmap: std::sync::Arc::new(heightmap),
                    surfaces: std::sync::Arc::new(surfaces),
                    imagery: imagery.map(std::sync::Arc::new),
                    copy_problem: copy_error.map(|e| e.to_string()),
                    imagery_problem,
                })
            })();
            tx.send(result).ok(); // the window may be gone already
        });
        Self {
            rx,
            keeps_imagery: false,
        }
    }

    /// Decides the ground surfaces again from the project's OpenStreetMap copy as saved on disk, keeping the
    /// heightmap and the imagery of `old`: what an import changes, without reading the elevation files again.
    pub fn start_surfaces(dir: &Path, old: std::sync::Arc<MapData>) -> Self {
        let (tx, rx) = channel();
        let dir = dir.to_path_buf();
        std::thread::spawn(move || {
            let result = (|| {
                let project = Project::load(&dir).map_err(|e| e.to_string())?;
                let (surfaces, copy_error) =
                    project_surfaces_or_without_osm(&project, &dir, &old.heightmap)
                        .map_err(|e| e.to_string())?;
                Ok(MapData {
                    dem: std::sync::Arc::clone(&old.dem),
                    heightmap: std::sync::Arc::clone(&old.heightmap),
                    surfaces: std::sync::Arc::new(surfaces),
                    imagery: old.imagery.clone(),
                    copy_problem: copy_error.map(|e| e.to_string()),
                    imagery_problem: old.imagery_problem.clone(),
                })
            })();
            tx.send(result).ok(); // the window may be gone already
        });
        Self {
            rx,
            keeps_imagery: true,
        }
    }

    /// The result, once it is there.
    pub fn poll(&self) -> Option<Result<MapData, String>> {
        poll_result(&self.rx)
    }

    /// Whether the result holds the imagery of the map it replaces, whose warnings were taken in already.
    pub fn keeps_imagery(&self) -> bool {
        self.keeps_imagery
    }
}

/// The DEM with the ground and the finish edits of `terrain` applied, in this order, and no roads.
fn edited_heightmap(
    project: &Project,
    dem: &Heightmap,
    terrain: &TerrainEdits,
    way_exists: &dyn Fn(ElementId) -> bool,
) -> Result<Heightmap, String> {
    let frame = MapGeo::new(project).map_err(|e| e.to_string())?;
    let mut heightmap = dem.clone();
    for stage in [Stage::Ground, Stage::Finish] {
        // what the edits report is the build's business; the preview only shows the ground
        apply_terrain_edits(
            &mut heightmap,
            dem,
            terrain,
            stage,
            &frame,
            &project.scale,
            way_exists,
        );
    }
    Ok(heightmap)
}

/// What a terrain edit makes: the heights, and the ground decided from them.
pub struct Preview {
    /// The DEM with both stages of the edits applied.
    pub heightmap: Heightmap,
    /// The ground class of every map cell of those heights.
    pub surfaces: SurfaceGrid,
}

/// The recomputing of the edited heightmap and the ground after a terrain edit, on its own thread.
pub struct TerrainPreviewJob {
    rx: Receiver<Result<Preview, String>>,
}

impl TerrainPreviewJob {
    /// Applies `edits` to the DEM of `data` and decides the ground from the new heights. `way_ids` are the raw ids
    /// of the ways that exist (a shape of another way is not applied, as in the build).
    pub fn start(
        data: std::sync::Arc<MapData>,
        edits: TerrainEdits,
        project: Project,
        dir: PathBuf,
        way_ids: std::collections::BTreeSet<i64>,
    ) -> Self {
        let (tx, rx) = channel();
        std::thread::spawn(move || {
            let way_exists = |id: ElementId| id.raw().is_some_and(|raw| way_ids.contains(&raw));
            let result = (|| {
                let heightmap = edited_heightmap(&project, &data.dem, &edits, &way_exists)?;
                // the ground follows the heights: what the sources give over the map, and rock on what the edit
                // made steep. A copy of the OpenStreetMap data that cannot be read is not the preview's business;
                // the map says so already.
                let (surfaces, _) = project_surfaces_or_without_osm(&project, &dir, &heightmap)
                    .map_err(|e| e.to_string())?;
                Ok(Preview {
                    heightmap,
                    surfaces,
                })
            })();
            tx.send(result).ok(); // the window may be gone already
        });
        Self { rx }
    }

    /// The result, once it is there.
    pub fn poll(&self) -> Option<Result<Preview, String>> {
        poll_result(&self.rx)
    }
}

/// The state of the roads behind the road layers.
#[derive(Clone)]
pub enum RoadsState {
    /// The project lists no elevation file: the roads are placed on it.
    NoDem,
    /// The project lists no OpenStreetMap file.
    NoOsm,
    /// Waiting for the map, or being generated.
    Generating,
    /// Ready to draw.
    Ready(std::sync::Arc<Generated>),
    /// The tools that the road pieces are read with cannot be found; the text says which.
    ToolsMissing(String),
    /// The roads could not be generated; the text says why.
    Failed(String),
}

/// What a road job reports.
pub enum RoadsMsg {
    /// A line about the step the generation is at.
    Progress(String),
    /// The roads, and the index of their trees by tile (made on the thread of the job, once).
    Ready(
        Box<Generated>,
        super::trees::TreeIndex,
        super::trees::TreeIndex,
    ),
    /// The tools are missing.
    ToolsMissing(String),
    /// The generation failed.
    Failed(String),
    /// The generation ended early, because it was asked to.
    Stopped,
}

/// The generation of the roads on its own thread. Dropping the job asks the generation to stop, but does not wait for it.
pub struct RoadJob {
    rx: Receiver<RoadsMsg>,
    stop: Stop,
}

impl Drop for RoadJob {
    fn drop(&mut self) {
        self.stop.ask();
    }
}

impl RoadJob {
    /// Generates the roads of the project in `dir` as saved on disk. `tools` is the result of locating them. With a
    /// `source` (the editor's) the extract and the edits are not read again. `stages` are those of the release,
    /// [`Stages::DEFAULT`]; tests choose others.
    pub fn start(
        dir: &Path,
        tools: Result<Tools, String>,
        source: Option<Source>,
        stages: Stages,
    ) -> Self {
        let (tx, rx) = channel();
        let dir = dir.to_path_buf();
        let stop = Stop::new();
        let wanted = stop.clone();
        std::thread::spawn(move || {
            let report = |line: &str| {
                // the window may be gone already
                tx.send(RoadsMsg::Progress(line.to_owned())).ok();
            };
            let msg = match tools {
                Err(error) => RoadsMsg::ToolsMissing(error),
                Ok(tools) => match Project::load(&dir) {
                    Err(error) => RoadsMsg::Failed(error.to_string()),
                    Ok(project) => {
                        match generate_until(
                            &dir, &project, &tools, stages, source, &wanted, &report,
                        ) {
                            Ok(generated) => {
                                let trees = super::trees::TreeIndex::new(&generated.vegetation);
                                let rocks =
                                    super::trees::TreeIndex::rocks(&generated.rocks.objects);
                                RoadsMsg::Ready(Box::new(generated), trees, rocks)
                            }
                            Err(BuildError::Stopped(_)) => RoadsMsg::Stopped,
                            Err(error) => RoadsMsg::Failed(error.to_string()),
                        }
                    }
                },
            };
            tx.send(msg).ok(); // the window may be gone already
        });
        Self { rx, stop }
    }

    /// A job fed by the test through the other end of `rx`.
    #[cfg(test)]
    pub fn from_channel(rx: Receiver<RoadsMsg>) -> Self {
        Self {
            rx,
            stop: Stop::new(),
        }
    }

    /// Asks the generation to end. It is over with the next message that is no progress line: a result that was made all
    /// the same, or [`RoadsMsg::Stopped`].
    pub fn stop(&self) {
        self.stop.ask();
    }

    /// Whether the generation was asked to end.
    #[cfg(test)]
    pub fn stopped(&self) -> bool {
        self.stop.asked()
    }

    /// Throws away what a stopped generation still says; `true` once it is over, also when its thread died.
    pub fn is_over(&self) -> bool {
        while let Some(msg) = self.poll() {
            if !matches!(msg, RoadsMsg::Progress(_)) {
                return true;
            }
        }
        false
    }

    /// The next message, once there is one: progress lines, then the result. A thread that ended without a result
    /// (it panicked) is a failure, so that the roads do not stay "generating" for good.
    pub fn poll(&self) -> Option<RoadsMsg> {
        match self.rx.try_recv() {
            Ok(msg) => Some(msg),
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => Some(RoadsMsg::Failed(
                "the road generation stopped without a result".to_string(),
            )),
        }
    }
}

/// The reading of the game's road pieces, junctions and bridges on its own thread.
pub struct CatalogJob {
    rx: Receiver<Result<PieceCatalog, String>>,
}

impl CatalogJob {
    /// Reads the catalogue with `tools`. A missing tool is an error, which the list answers by leaving the models
    /// out.
    pub fn start(tools: Result<Tools, String>) -> Self {
        let (tx, rx) = channel();
        std::thread::spawn(move || {
            let result = tools.and_then(|tools| {
                road_catalog(&tools, &tools.cache_dir).map_err(|e| e.to_string())
            });
            tx.send(result).ok(); // the window may be gone already
        });
        Self { rx }
    }

    /// The result, once it is there.
    pub fn poll(&self) -> Option<Result<PieceCatalog, String>> {
        poll_result(&self.rx)
    }
}

/// Why the models of the game are not there.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModelsError {
    /// What the panel shows.
    pub text: String,
    /// The game folder is the cause and the text does not say where to set it.
    pub check_folder: bool,
}

impl ModelsError {
    /// An error that the game folder is not the cause of, or that says itself what to change.
    pub fn other(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            check_folder: false,
        }
    }
}

impl From<ToolError> for ModelsError {
    fn from(error: ToolError) -> Self {
        Self {
            check_folder: matches!(error, ToolError::Missing { .. }),
            text: error.to_string(),
        }
    }
}

/// How the game folder and the cache folder are found.
pub type LocateGame = Box<dyn Fn() -> Result<GameDirs, ModelsError>>;

/// What the models are read with besides the game: the chosen mods that are on this machine, in load order, and
/// the language of the in-game names.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModelRequest {
    /// The mods.
    pub mods: Vec<ResolvedMod>,
    /// A column of the stringtables, such as `english`.
    pub language: String,
}

/// How the general catalogue is read: from the client install and the mods, a seam for the tests.
pub type LoadModels =
    Arc<dyn Fn(&GameDirs, &ModelRequest) -> Result<ModelCatalog, ModelsError> + Send + Sync>;

/// Reads the models of the client install and the mods, with the texts in the chosen language; the indexes are
/// cached in Náves' cache folder.
#[must_use]
pub fn load_models() -> LoadModels {
    Arc::new(|dirs, request| {
        ModelCatalog::open(
            &dirs.dayz,
            &request.mods,
            &request.language,
            &dirs.cache_dir.join("catalog"),
        )
        .map_err(|error| ModelsError {
            check_folder: matches!(
                &error,
                CatalogReadError::Dayzmake { path, .. } if path.starts_with(&dirs.dayz)
            ),
            text: error.to_string(),
        })
    })
}

/// The reading of the general model catalogue and the making of its items on their own thread. Dropping the job
/// does not wait for the thread.
pub struct ModelJob {
    rx: Receiver<Result<models::Read, ModelsError>>,
}

impl ModelJob {
    /// Reads the catalogue in `dirs` with `request` through `load`.
    pub fn start(
        dirs: Result<GameDirs, ModelsError>,
        request: ModelRequest,
        load: LoadModels,
    ) -> Self {
        let (tx, rx) = channel();
        std::thread::spawn(move || {
            let result = dirs
                .and_then(|dirs| load(&dirs, &request))
                .map(|catalog| models::Read {
                    items: models::items_of(&catalog),
                    catalog,
                });
            tx.send(result).ok(); // the window may be gone already
        });
        Self { rx }
    }

    /// The result, once it is there.
    pub fn poll(&self) -> Option<Result<models::Read, ModelsError>> {
        match self.rx.try_recv() {
            Ok(result) => Some(result),
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => Some(Err(ModelsError::other("the reading stopped"))),
        }
    }
}

/// The result of a worker thread, once it is there. A thread that ended without a result (it panicked) is an
/// error, so that the state does not stay "loading" for good.
fn poll_result<T>(rx: &Receiver<Result<T, String>>) -> Option<Result<T, String>> {
    match rx.try_recv() {
        Ok(result) => Some(result),
        Err(TryRecvError::Empty) => None,
        Err(TryRecvError::Disconnected) => Some(Err("the reading stopped".to_string())),
    }
}

/// The reading of the source layer (the OpenStreetMap ways and the edits) on its own thread.
pub struct SourceJob {
    rx: Receiver<Result<Source, String>>,
}

impl SourceJob {
    /// Reads the source layer of the project in `dir` as saved on disk.
    pub fn start(dir: &Path) -> Self {
        let (tx, rx) = channel();
        let dir = dir.to_path_buf();
        std::thread::spawn(move || {
            let result = Project::load(&dir)
                .map_err(|e| e.to_string())
                .and_then(|project| read_source(&dir, &project).map_err(|e| e.to_string()));
            tx.send(result).ok(); // the window may be gone already
        });
        Self { rx }
    }

    /// The result, once it is there.
    pub fn poll(&self) -> Option<Result<Source, String>> {
        poll_result(&self.rx)
    }
}

#[cfg(test)]
#[cfg(unix)]
mod tests {

    use naves_export::testing::FakeEnv;

    #[test]
    fn a_job_whose_thread_died_is_an_error() {
        let (tx, rx) = channel::<Result<Source, String>>();
        let job = SourceJob { rx };
        assert!(job.poll().is_none(), "nothing yet while the thread lives");
        drop(tx);
        let result = job.poll().expect("the end of the thread is reported");
        assert!(result.is_err());
    }

    use super::*;

    #[test]
    fn a_road_job_whose_thread_died_is_a_failure() {
        let (tx, rx) = channel::<RoadsMsg>();
        let job = RoadJob::from_channel(rx);
        assert!(job.poll().is_none(), "nothing yet while the thread lives");
        drop(tx);
        assert!(
            matches!(job.poll(), Some(RoadsMsg::Failed(_))),
            "a generation that panicked must not leave the roads generating for good"
        );
    }

    #[test]
    fn a_road_job_reports_its_stages_before_the_roads() {
        let root = tempfile::tempdir().unwrap();
        let fakes = FakeEnv::new(&root.path().join("fake")).unwrap();
        let proj = root.path().join("proj");
        std::fs::create_dir_all(proj.join("osm")).unwrap();
        project(&proj);
        let fixture = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../tests/fixtures/osm/koenigssee_roads.osm.pbf");
        std::fs::copy(fixture, proj.join("osm/roads.osm.pbf")).unwrap();
        let mut p = Project::load(&proj).unwrap();
        p.sources.osm = vec!["osm/roads.osm.pbf".into()];
        p.save(&proj).unwrap();
        naves_export::osm_import::import(&proj, &p, false).unwrap();
        let job = RoadJob::start(&proj, Ok(fakes.tools()), None, Stages::NO_PLANTS);
        let deadline = std::time::Instant::now() + crate::gui::testing::HANG_GUARD;
        let mut lines = Vec::new();
        let end = loop {
            match job.poll() {
                Some(RoadsMsg::Progress(line)) => lines.push(line),
                Some(msg) => break msg,
                None => {
                    assert!(std::time::Instant::now() < deadline, "timed out");
                    std::thread::yield_now();
                }
            }
        };
        assert!(matches!(end, RoadsMsg::Ready(..)), "{lines:?}");
        assert_eq!(
            lines.first().map(String::as_str),
            Some("Reading the elevation data")
        );
        assert!(lines.iter().any(|l| l == "Placing the roads"), "{lines:?}");
    }

    fn project(dir: &Path) {
        let mut p = Project::new("Test", 47.55, 12.975, 1500.0);
        p.grid.terrain_size = 256;
        p.grid.land_size = 32;
        // 1500 m on 256 vertices: terrain cells the game client can show (`Project::check_game_grid`)
        p.scale.horizontal = 1.0;
        p.sources.dem = vec!["dem/koenigssee.tif".into()];
        std::fs::create_dir_all(dir.join("dem")).unwrap();
        let fixture =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/dem/koenigssee.tif");
        std::fs::copy(fixture, dir.join("dem/koenigssee.tif")).unwrap();
        naves_export::testing::without_forest_objects_and_rocks(&mut p);
        p.save(dir).unwrap();
    }

    #[test]
    fn a_build_reports_progress_then_the_result() {
        let root = tempfile::tempdir().unwrap();
        let fakes = FakeEnv::new(&root.path().join("fake")).unwrap();
        let proj = root.path().join("proj");
        std::fs::create_dir_all(&proj).unwrap();
        project(&proj);
        let mut worker = BuildWorker::start(&proj, Ok(fakes.tools()));
        let msgs = worker.wait(crate::gui::testing::HANG_GUARD);
        assert!(
            msgs.iter().any(|m| matches!(m, BuildMsg::Progress(_))),
            "{msgs:?}"
        );
        assert!(matches!(msgs.last(), Some(BuildMsg::Done(_))), "{msgs:?}");
        assert!(worker.poll().is_empty() && worker.is_finished());
    }

    #[test]
    fn a_failed_build_is_reported() {
        let root = tempfile::tempdir().unwrap();
        let fakes = FakeEnv::new(&root.path().join("fake")).unwrap();
        let proj = root.path().join("proj");
        std::fs::create_dir_all(&proj).unwrap();
        Project::new("x", 47.55, 12.975, 2048.0)
            .save(&proj)
            .unwrap();
        let mut worker = BuildWorker::start(&proj, Ok(fakes.tools()));
        let msgs = worker.wait(crate::gui::testing::HANG_GUARD);
        match msgs.last() {
            Some(BuildMsg::Failed { error, .. }) => {
                assert!(error.contains("sources.dem"), "{error}");
            }
            other => panic!("expected Failed, got {other:?}"),
        }
    }

    #[test]
    fn missing_tools_are_a_failed_build() {
        let root = tempfile::tempdir().unwrap();
        let mut worker = BuildWorker::start(
            root.path(),
            Err("Steam not found; set STEAM_ROOT".to_string()),
        );
        let msgs = worker.wait(crate::gui::testing::HANG_GUARD);
        assert_eq!(
            msgs,
            vec![BuildMsg::Failed {
                error: "Steam not found; set STEAM_ROOT".to_string(),
                needs_osm_copy: false
            }]
        );
    }

    #[test]
    fn the_heightmap_job_delivers() {
        let root = tempfile::tempdir().unwrap();
        project(root.path());
        let job = HeightmapJob::start(root.path());
        let deadline = std::time::Instant::now() + crate::gui::testing::HANG_GUARD;
        let result = loop {
            if let Some(r) = job.poll() {
                break r;
            }
            assert!(std::time::Instant::now() < deadline, "timed out");
            std::thread::yield_now();
        };
        assert_eq!(result.unwrap().heightmap.size, 256);
    }
}
