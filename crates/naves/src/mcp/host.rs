// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! What the MCP tools ask for: the project, the map data, imagery and the build. [`Host`] is the seam between
//! the tools and where the data lives; [`StandaloneHost`] reads and writes the project folder of `naves mcp`.
//! All errors are the message text that the tools hand to the client.

use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::Duration;

use naves_core::catalog::PieceCatalog;
use naves_core::dem::Dem;
use naves_core::edits::{
    Attached, EditsError, GROUND_FILE, GroundEdits, ObjectEdits, TerrainEdits, WayEdits,
};
use naves_core::heightmap::{Heightmap, build_heightmap};
use naves_core::imagery::catalog::{catalog, find_source, user_catalog_path};
use naves_core::imagery::{LoadedImagery, load_imagery};
use naves_core::osmcopy::{COPY_MANIFEST, load_copy_settled};
use naves_core::prefs::ModelPrefs;
use naves_core::project::{ImageryFile, Project};
use naves_core::stop::Stop;
use naves_core::surface::{SurfaceGrid, project_surfaces};
use naves_export::build::BuildOutput;
use naves_export::catalog_read::road_catalog;
use naves_export::generate::{Generated, Source, Stages, generate_until, read_source};
use naves_export::imagery_fetch::{FetchRequest, RealHttp, fetch};
use naves_export::model_catalog::{ModPlaces, resolve_mods};
use naves_export::osm_import::{ImportOutcome, ImportReport, import_with};
use naves_export::tools::{GameDirs, Tools};
use naves_export::tree_catalog::{PLANT_ARCHIVES, plant_archive};
use naves_formats::osm::OsmData;

use super::editor::{EditorHost, ViewState, ViewTarget};
use crate::gui::models::{Read, items_of};
use crate::gui::worker::{ModelRequest, load_models};

/// The answer of a tool that has no meaning without the editor.
const ONLY_IN_EDITOR: &str = "only in the editor";

/// Finds the build tools when they are needed.
pub type ToolLocator = Arc<dyn Fn() -> Result<Tools, String> + Send + Sync>;

/// What a host has of the roads of the last build, for a call that starts no generation itself.
#[derive(Debug, Clone)]
pub enum BuiltRoads {
    /// The roads.
    Ready(Arc<Generated>),
    /// They are being generated; the text says how far that is.
    BeingMade(String),
    /// There are none that fit the project and its road edits.
    None,
}

/// What a call hears that needs roads which are still being made: that they are, and what to do.
pub(super) fn still_made(what: &str) -> String {
    format!("{what}. They will be there in a while: call again")
}

/// Asks the work of a call to stop when the call is dropped, because its client gave it up. Dropped after the work it does
/// nothing.
struct StopOnDrop(Stop);

impl Drop for StopOnDrop {
    fn drop(&mut self) {
        self.0.ask();
    }
}

/// What a caller of [`Host::map`] needs besides the heightmap.
#[derive(Debug, Clone, Copy, Default)]
pub struct MapNeeds {
    /// The ground surfaces.
    pub surfaces: bool,
    /// The merged imagery.
    pub imagery: bool,
    /// The generated roads.
    pub roads: bool,
}

/// What [`Host::map`] hands out.
pub struct MapData {
    /// The project the data was made from.
    pub project: Project,
    /// The heightmap.
    pub heightmap: Arc<Heightmap>,
    /// The ground surfaces, when asked for.
    pub surfaces: Option<Arc<SurfaceGrid>>,
    /// The imagery, when asked for and the project lists some.
    pub imagery: Option<Arc<LoadedImagery>>,
    /// The generated roads, when asked for and the project lists an OpenStreetMap file.
    pub roads: Option<Arc<Generated>>,
}

/// How long one call waits for a read of the general models before it answers without them.
const MODELS_WAIT: Duration = Duration::from_secs(20);

/// The general models as an agent's search gets them.
pub struct ModelsAnswer {
    /// The catalogue and its items, when they are read.
    pub read: Option<Arc<Read>>,
    /// Why some or all of them are not there.
    pub missing: Vec<String>,
}

/// What the general models are read from and with.
#[derive(Clone, PartialEq, Eq)]
struct ModelsKey {
    dirs: GameDirs,
    request: ModelRequest,
}

/// The read of the general models of the standalone server.
#[derive(Default)]
enum ModelsCache {
    #[default]
    Empty,
    Reading(ModelsKey, tokio::task::JoinHandle<Result<Read, String>>),
    Ready(ModelsKey, Arc<Read>),
}

/// Reads the catalogue of `key` on a blocking thread.
fn read_models(key: &ModelsKey) -> tokio::task::JoinHandle<Result<Read, String>> {
    let key = key.clone();
    tokio::task::spawn_blocking(move || {
        let catalog = load_models()(&key.dirs, &key.request).map_err(|e| e.text)?;
        Ok(Read {
            items: items_of(&catalog),
            catalog,
        })
    })
}

/// Where the tools get the project and its data from.
pub enum Host {
    /// The project folder given to `naves mcp`.
    Standalone(Box<StandaloneHost>),
    /// The running editor, over a link to its GUI thread.
    Editor(EditorHost),
}

/// The guide every client can call up (spec 5.9): what the project is, where its data comes from, and which tool
/// to use when. It carries no host-specific text; the variants below fill in the two placeholders.
const GUIDE: &str = include_str!("guide.md");

/// The lines of the guide's "## Tools" section that only the editor serves, in its place there.
const EDITOR_TOOLS: &str = "\
- View (this editor only): `view_get` (what the editor shows; read it first when the user says \"here\" or \"the
  shown area\"), `view_go` (move the view so the user sees what you talk about).
";

/// What only the editor can say about looking and undo.
const EDITOR_PARAGRAPH: &str = "\
The user watches this in the editor: the map, the levels and the layers, and your change appears at once, a
changed road drawn in blue and a placed or moved model where you put it. The status line then says **Edited:
press Ctrl+R to rebuild.**, and **Ctrl+Z** takes your edit back, in the order it happened with the user's own
edits. Look before you change, and say that the change is on the map. A build is what puts it into the game.
";

/// The same for `naves mcp <dir>`, which has neither a view nor an undo.
const STANDALONE_PARAGRAPH: &str = "\
Nothing shows this: this server edits the project folder on its own, without the editor, so an edit is written
to its file at once (`edits/ways.toml`, `edits/terrain.toml` or `edits/objects.toml`) and stays, and there is no
undo. A build is what puts the change into the game.
";

/// The line where [`EDITOR_TOOLS`] goes: the standalone guide drops it, the editor's replaces it.
const TOOLS_LINE: &str = "<!-- the tools only the editor serves -->\n";

/// The line where the paragraph of the host goes: how the user sees an edit, and how it is taken back.
const HOST_LINE: &str = "<!-- how looking and undo work in this host -->\n";

/// The guide of one host: [`GUIDE`] with its two placeholder lines filled in. `tools` and `host` end with a
/// newline of their own, so that a replaced line leaves no blank one behind. A checkout with Windows line ends
/// (`core.autocrlf`) gives the file `\r\n`: the lines are made plain first, or the placeholders would not match.
fn guide_text(tools: &str, host: &str) -> String {
    fill_guide(GUIDE, tools, host)
}

/// [`guide_text`] for any source text.
fn fill_guide(guide: &str, tools: &str, host: &str) -> String {
    guide
        .replace("\r\n", "\n")
        .replace(TOOLS_LINE, tools)
        .replace(HOST_LINE, host)
}

/// What the server tells its clients on initialize: what Náves is, the coordinates (some clients show nothing but
/// this) and where the rest is.
fn instructions_for(guide: &str) -> String {
    // the first paragraph is the short answer to "what is this"; the guide wraps its lines, the instructions do
    // not
    let first = guide
        .split("\n\n")
        .next()
        .unwrap_or(guide)
        .replace('\n', " ");
    format!(
        "{first} Coordinates are map metres from the south-west corner of the map: x east, y north; \
render_topdown, roads_list, terrain_list, objects_list and the edit tools take them. Call the tool `guide` first: it explains the project, \
the data and which tool to use when."
    )
}

/// The guide of `naves mcp <dir>`: no view, no undo.
static STANDALONE_GUIDE: LazyLock<String> = LazyLock::new(|| guide_text("", STANDALONE_PARAGRAPH));

/// The guide of the editor: what the user sees, and the tools that read the view.
static EDITOR_GUIDE: LazyLock<String> =
    LazyLock::new(|| guide_text(EDITOR_TOOLS, EDITOR_PARAGRAPH));

/// The guide of the editor's host, for the editor itself when it starts an agent (spec 5.9): the same text the
/// `guide` tool returns there.
#[must_use]
pub fn editor_guide() -> &'static str {
    &EDITOR_GUIDE
}

/// What the standalone server tells its clients on initialize.
static STANDALONE_INSTRUCTIONS: LazyLock<String> =
    LazyLock::new(|| instructions_for(&STANDALONE_GUIDE));

/// What the editor tells its clients on initialize.
static EDITOR_INSTRUCTIONS: LazyLock<String> = LazyLock::new(|| instructions_for(&EDITOR_GUIDE));

impl Host {
    /// The text the server sends to its clients on initialize: shorter than the guide, which it points to.
    #[must_use]
    pub fn instructions(&self) -> &'static str {
        match self {
            Self::Standalone(_) => &STANDALONE_INSTRUCTIONS,
            Self::Editor(_) => &EDITOR_INSTRUCTIONS,
        }
    }

    /// The guide of this host, which the `guide` tool returns (spec 5.9).
    #[must_use]
    pub fn guide(&self) -> &'static str {
        match self {
            Self::Standalone(_) => &STANDALONE_GUIDE,
            Self::Editor(_) => &EDITOR_GUIDE,
        }
    }

    /// The saved project.
    ///
    /// # Errors
    ///
    /// The project cannot be loaded.
    pub async fn project(&self) -> Result<Project, String> {
        match self {
            Self::Standalone(host) => host.project().await,
            Self::Editor(host) => host.project().await,
        }
    }

    /// Sets one field of the project, saves it and returns the new project.
    ///
    /// # Errors
    ///
    /// The path or value is invalid, or the project cannot be loaded or saved.
    pub async fn set_project_value(
        &self,
        path: String,
        value: serde_json::Value,
    ) -> Result<Project, String> {
        match self {
            Self::Standalone(host) => host.set_project_value(path, value).await,
            Self::Editor(host) => host.set_project_value(path, value).await,
        }
    }

    /// The heightmap and what `needs` asks for, of the saved project.
    ///
    /// # Errors
    ///
    /// The data cannot be made.
    pub async fn map(&self, needs: MapNeeds) -> Result<MapData, String> {
        match self {
            Self::Standalone(host) => host.map(needs).await,
            Self::Editor(host) => host.map(needs).await,
        }
    }

    /// The OpenStreetMap extract of the saved project with the current road edits applied.
    ///
    /// # Errors
    ///
    /// The project, the extract or `edits/ways.toml` cannot be read; the message names the file.
    pub async fn source(&self) -> Result<Arc<Source>, String> {
        match self {
            Self::Standalone(host) => host.source().await,
            Self::Editor(host) => host.source().await,
        }
    }

    /// Changes the road edits: runs `op` on a copy of the edits of the saved project and, when it succeeds,
    /// saves them and returns what `op` returned with the source layer that has them applied. Nothing is
    /// written when `op` or the saving fails. Calls are made one at a time, so none is lost to another.
    ///
    /// `label` says what the edit changed, in the words of the tool ("Changed way 8421"); the editor's chat
    /// shows it as a row of its own. The standalone host has no chat and ignores it.
    ///
    /// # Errors
    ///
    /// The source cannot be read, `op` refuses the edit (the message starts with "The edit cannot be made: ")
    /// or the edits cannot be saved.
    pub async fn edit_ways<T: Send + 'static>(
        &self,
        label: String,
        op: impl FnOnce(&mut WayEdits, &Source) -> Result<T, EditsError> + Send + 'static,
    ) -> Result<(T, Arc<Source>), String> {
        match self {
            Self::Standalone(host) => host.edit_ways(op).await,
            Self::Editor(host) => host.edit_ways(label, op).await,
        }
    }

    /// Changes the terrain edits: runs `op` on a copy of `edits/terrain.toml` of the saved project and, when it
    /// succeeds, saves them. Nothing is written when `op` or the saving fails. Calls are made one at a time, so
    /// none is lost to another.
    ///
    /// `label` says what the edit changed, in the words of the tool ("Added a brush stroke"); the editor's chat
    /// shows it as a row of its own. The standalone host has no chat and ignores it.
    ///
    /// # Errors
    ///
    /// The edit files cannot be read, `op` refuses the edit (the message starts with "The edit cannot be made: ")
    /// or the file cannot be saved.
    pub async fn edit_terrain<T: Send + 'static>(
        &self,
        label: String,
        op: impl FnOnce(&mut TerrainEdits, &Source) -> Result<T, EditsError> + Send + 'static,
    ) -> Result<(T, Arc<Source>), String> {
        match self {
            Self::Standalone(host) => host.edit_terrain(op).await,
            Self::Editor(host) => host.edit_terrain(label, op).await,
        }
    }

    /// Changes the ground edits: like [`Host::edit_terrain`], for `edits/ground.toml`. The ground the views show
    /// is decided again by the next call that asks for it.
    ///
    /// # Errors
    ///
    /// As [`Host::edit_terrain`].
    pub async fn edit_ground<T: Send + 'static>(
        &self,
        label: String,
        op: impl FnOnce(&mut GroundEdits, &Source) -> Result<T, EditsError> + Send + 'static,
    ) -> Result<(T, Arc<Source>), String> {
        match self {
            Self::Standalone(host) => host.edit_ground(op).await,
            Self::Editor(host) => host.edit_ground(label, op).await,
        }
    }

    /// Changes the object edits: like [`Host::edit_terrain`], for `edits/objects.toml`.
    ///
    /// # Errors
    ///
    /// As [`Host::edit_terrain`].
    pub async fn edit_objects<T: Send + 'static>(
        &self,
        label: String,
        op: impl FnOnce(&mut ObjectEdits, &Source) -> Result<T, EditsError> + Send + 'static,
    ) -> Result<(T, Arc<Source>), String> {
        match self {
            Self::Standalone(host) => host.edit_objects(op).await,
            Self::Editor(host) => host.edit_objects(label, op).await,
        }
    }

    /// Deletes the placed model, object edit or bridge replacement `id` and the terrain shapes attached to it (the
    /// earthwork the build made for it), in one step.
    ///
    /// `label` says what the edit changed, in the words of the tool ("Deleted object 12"); the editor's chat shows
    /// it as a row of its own. The standalone host has no chat and ignores it.
    ///
    /// # Errors
    ///
    /// There is no such entry, or an edit file cannot be read or written (the messages start with "The edit cannot
    /// be made: " and "Could not save the edit: ").
    pub async fn delete_object(&self, label: String, id: u64) -> Result<(), String> {
        match self {
            Self::Standalone(host) => host.delete_object(id).await,
            Self::Editor(host) => host.delete_object(label, id).await,
        }
    }

    /// The roads of the last build, when the host has them, for the spans a bridge replacement takes: the standalone
    /// server and the editor do not generate them for this alone ([`Host::map`] does), so [`BuiltRoads::None`] means the
    /// roads have to be built first.
    ///
    /// # Errors
    ///
    /// The project cannot be read, or the editor does not answer.
    pub async fn built_roads(&self) -> Result<BuiltRoads, String> {
        match self {
            Self::Standalone(host) => host.built_roads().await,
            Self::Editor(host) => host.built_roads().await,
        }
    }

    /// The general models of the game and the project's mods, or why they are not there (yet).
    ///
    /// # Errors
    ///
    /// The project or the game folder cannot be found, or the editor does not answer.
    pub async fn models(&self) -> Result<ModelsAnswer, String> {
        match self {
            Self::Standalone(host) => host.models().await,
            Self::Editor(host) => host.models().await,
        }
    }

    /// The game's road pieces, junctions, bridges and panels.
    ///
    /// # Errors
    ///
    /// The game's files cannot be read: the DayZ Server install is missing, or a model cannot be read.
    pub async fn catalog(&self) -> Result<Arc<PieceCatalog>, String> {
        match self {
            Self::Standalone(host) => host.catalog().await,
            Self::Editor(host) => host.catalog().await,
        }
    }

    /// Fetches imagery from a catalogue source; returns the files and the warning lines.
    ///
    /// # Errors
    ///
    /// The source is unknown or the fetch fails.
    pub async fn fetch_imagery(
        &self,
        id: String,
        request: FetchRequest,
    ) -> Result<(Vec<ImageryFile>, Vec<String>), String> {
        match self {
            Self::Standalone(host) => host.fetch_imagery(id, request).await,
            Self::Editor(host) => host.fetch_imagery(id, request).await,
        }
    }

    /// Imports the OpenStreetMap extracts of the project into its own copy (`refresh` replaces the copy);
    /// afterwards the maps and sources made from the old copy are made again.
    ///
    /// # Errors
    ///
    /// The import fails (the message says why), or an import already runs in the editor.
    pub async fn osm_import(&self, refresh: bool) -> Result<ImportReport, String> {
        match self {
            Self::Standalone(host) => host.osm_import(refresh).await,
            Self::Editor(host) => host.osm_import(refresh).await,
        }
    }

    /// The project's copy of the OpenStreetMap data. It is read again when `osm/copy.toml` changes, also when
    /// another program made the change.
    ///
    /// # Errors
    ///
    /// There is no copy yet or it cannot be read.
    pub async fn osm_data(&self) -> Result<Arc<OsmData>, String> {
        match self {
            Self::Standalone(host) => host.osm_data().await,
            Self::Editor(host) => host.osm_data().await,
        }
    }

    /// What the editor shows.
    ///
    /// # Errors
    ///
    /// Not an editor, or the editor does not answer.
    pub async fn view_get(&self) -> Result<ViewState, String> {
        match self {
            Self::Standalone(_) => Err(ONLY_IN_EDITOR.to_string()),
            Self::Editor(host) => host.view_get().await,
        }
    }

    /// Moves the editor's view; returns what it shows after.
    ///
    /// # Errors
    ///
    /// Not an editor, or the editor does not answer.
    pub async fn view_go(&self, target: ViewTarget) -> Result<ViewState, String> {
        match self {
            Self::Standalone(_) => Err(ONLY_IN_EDITOR.to_string()),
            Self::Editor(host) => host.view_go(target).await,
        }
    }

    /// Builds the mod and the mission; returns the output and the progress lines.
    ///
    /// # Errors
    ///
    /// The tools are missing or the build fails.
    pub async fn build(&self) -> Result<(BuildOutput, Vec<String>), String> {
        match self {
            Self::Standalone(host) => host.build().await,
            Self::Editor(host) => host.build().await,
        }
    }
}

/// The content of `osm/copy.toml`; it changes with every import, so it tells whether what was made from the copy
/// is out of date. `None` when there is no copy.
pub(super) fn copy_stamp(dir: &Path) -> Option<String> {
    // a manifest that cannot be read counts as none: the reading of the copy reports the problem
    std::fs::read_to_string(dir.join(COPY_MANIFEST)).ok()
}

/// The text of `edits/ground.toml`; it changes with every ground edit, so it tells whether the ground that was
/// decided is out of date. `None` when there is no such file.
pub(super) fn ground_stamp(dir: &Path) -> Option<String> {
    // a file that cannot be read counts as none: the reading of the edits reports the problem
    std::fs::read_to_string(dir.join("edits").join(GROUND_FILE)).ok()
}

/// The size and the time of the last change of a file, `None` for one that is not there.
type FileStamp = Option<(u64, Option<std::time::SystemTime>)>;

fn file_stamp(path: &Path) -> FileStamp {
    // a file that cannot be looked at counts as none: the generation says what is wrong with it
    let found = std::fs::metadata(path).ok()?;
    // not every file system has the time; the size is left then
    Some((found.len(), found.modified().ok()))
}

/// The files that the plants of a map are made from.
#[derive(Default)]
struct PlantStamp {
    /// The listed tree cover files.
    covers: Vec<FileStamp>,
    /// The plant archives of the DayZ Server install, in the order of [`PLANT_ARCHIVES`].
    archives: Vec<FileStamp>,
}

impl PlantStamp {
    /// The files of `project` in `dir` with the DayZ Server install `server`.
    fn of(dir: &Path, project: &Project, server: Option<&Path>) -> Self {
        let archive = |pbo| file_stamp(&plant_archive(server?, pbo)?);
        Self {
            covers: project
                .sources
                .tree_cover
                .iter()
                .map(|file| file_stamp(&dir.join(&file.path)))
                .collect(),
            archives: PLANT_ARCHIVES.iter().map(|a| archive(a.pbo)).collect(),
        }
    }

    /// Whether a map made from the files of `self` has other plants with those of `now`. An archive that came or
    /// changed counts; one that is gone does not, as the map that was made with it is still right.
    fn outdated(&self, now: &Self) -> bool {
        let came_or_changed = |(i, archive): (usize, &FileStamp)| {
            archive.is_some() && self.archives.get(i) != Some(archive)
        };
        self.covers != now.covers || now.archives.iter().enumerate().any(came_or_changed)
    }
}

/// What a reader says when the project has no copy of the OSM data (the wording of `CopyError::Missing`).
const NO_COPY: &str = "the project has no copy of the OpenStreetMap data yet; run `naves osm import` once (builds read only the project's own copy, not the extracts)";

/// The project's copy, read again only when its manifest changed.
#[derive(Default)]
pub(super) struct CopyCache(tokio::sync::Mutex<Option<(String, Arc<OsmData>)>>);

impl CopyCache {
    /// The copy of the project in `dir`.
    pub(super) async fn get(&self, dir: &Path) -> Result<Arc<OsmData>, String> {
        let mut cache = self.0.lock().await;
        let dir = dir.to_path_buf();
        let stamp = {
            let dir = dir.clone();
            blocking(move || copy_stamp(&dir)).await?
        };
        let Some(stamp) = stamp else {
            return Err(NO_COPY.to_string());
        };
        if let Some((cached, data)) = cache.as_ref()
            && *cached == stamp
        {
            return Ok(Arc::clone(data));
        }
        let loaded = blocking(move || load_copy_settled(&dir).map_err(|e| e.to_string())).await??;
        let Some((data, _)) = loaded else {
            return Err(NO_COPY.to_string());
        };
        *cache = Some((stamp, Arc::clone(&data)));
        Ok(data)
    }
}

/// A heightmap, the ground surfaces and the imagery once they were asked for, and the project they were made
/// from.
struct Cached {
    project: Project,
    heightmap: Arc<Heightmap>,
    surfaces: Option<Arc<SurfaceGrid>>,
    /// Whether the imagery was looked for; `imagery` stays empty when the project lists none.
    imagery_loaded: bool,
    imagery: Option<Arc<LoadedImagery>>,
    /// The OSM copy the `surfaces` were decided with.
    surfaces_copy: Option<String>,
    /// The text of `edits/ground.toml` the `surfaces` were made with.
    surfaces_ground: Option<String>,
}

type CachedHeightmap = Option<Cached>;

/// The generated roads and what they were made from; they are generated again when one of these differs.
struct CachedRoads {
    roads: Arc<Generated>,
    project: Project,
    edits: WayEdits,
    /// The OSM copy.
    copy: Option<String>,
    /// The files the plants were made from.
    plants: PlantStamp,
}

/// The source layer with the project and the OSM copy (its manifest) it was read for.
type CachedSource = Option<(Project, Option<String>, Arc<Source>)>;

/// What the models of the game and the mods are read from.
pub struct ModelPlaces {
    /// The game and the cache.
    pub dirs: GameDirs,
    /// Where the project's mods are looked for.
    pub mods: ModPlaces,
    /// The language of the in-game names.
    pub language: String,
}

/// Finds [`ModelPlaces`]; the error is the message for the client.
pub type ModelLocator = Arc<dyn Fn() -> Result<ModelPlaces, String> + Send + Sync>;

/// The project folder of `naves mcp <dir>`, with the cache of what was computed from it.
pub struct StandaloneHost {
    dir: PathBuf,
    locate_tools: ToolLocator,
    locate_models: ModelLocator,
    heightmap: tokio::sync::Mutex<CachedHeightmap>,
    /// The roads generated last. Held for a moment only, never while they are made.
    roads: tokio::sync::Mutex<Option<CachedRoads>>,
    /// Held by the one generation of a map that runs, for the roads or for a build. The guard moves into the blocking
    /// closure as with `writes`: what a dropped call started goes on until it has seen that it shall stop, and the next
    /// one waits for that.
    generating: Arc<tokio::sync::Mutex<()>>,
    /// The source layer and the project it was read for.
    source: tokio::sync::Mutex<CachedSource>,
    /// The project's OSM copy.
    copy: CopyCache,
    /// The game's models, read once: the tools ask for them for every search.
    catalog: tokio::sync::Mutex<Option<Arc<PieceCatalog>>>,
    /// The general models; at most one read runs.
    models: tokio::sync::Mutex<ModelsCache>,
    /// Held by what changes the project or its build folder, so that these run one at a time.
    ///
    /// An `Arc`, and taken with `lock_owned`, so that the guard moves into the blocking closure: a request that
    /// is dropped while its blocking work still runs does not release the lock early.
    writes: Arc<tokio::sync::Mutex<()>>,
}

/// Runs blocking work off the async threads; a panic or a cancelled task becomes an error message.
pub(super) async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> T + Send + 'static,
) -> Result<T, String> {
    tokio::task::spawn_blocking(work)
        .await
        .map_err(|e| format!("internal error: {e}"))
}

/// Fetches the catalogue source `id` into the project in `dir`; returns the files and the warning lines.
/// Blocking: the callers run it in the blocking pool.
pub(super) fn fetch_from_catalog(
    dir: &Path,
    id: &str,
    request: &FetchRequest,
) -> Result<(Vec<ImageryFile>, Vec<String>), String> {
    let sources = catalog(user_catalog_path().as_deref()).map_err(|e| e.to_string())?;
    let source = find_source(&sources, id).map_err(|e| e.to_string())?;
    let warnings = Mutex::new(Vec::new());
    let files = fetch(dir, source, request, &RealHttp::new(), &|line| {
        if let (true, Ok(mut warnings)) = (line.starts_with("warning"), warnings.lock()) {
            warnings.push(line.to_string());
        }
    })
    .map_err(|e| e.to_string())?;
    Ok((files, warnings.into_inner().unwrap_or_default()))
}

/// The edit file `name` of the project folder, read by `load`; an error names the file.
fn load_edit_file<T>(
    dir: &Path,
    name: &str,
    load: impl FnOnce(&Path) -> Result<T, EditsError>,
) -> Result<T, String> {
    load(dir).map_err(|e| match e {
        // an I/O error already names the file; the others do not
        EditsError::Io { .. } => e.to_string(),
        _ => format!("{}: {e}", dir.join("edits").join(name).display()),
    })
}

/// The road edits of the project folder; an error names `edits/ways.toml`.
fn load_edits(dir: &Path) -> Result<WayEdits, String> {
    load_edit_file(dir, "ways.toml", WayEdits::load)
}

/// The terrain edits of the project folder; an error names `edits/terrain.toml`.
fn load_terrain(dir: &Path) -> Result<TerrainEdits, String> {
    load_edit_file(dir, "terrain.toml", TerrainEdits::load)
}

/// The object edits of the project folder; an error names `edits/objects.toml`.
fn load_objects(dir: &Path) -> Result<ObjectEdits, String> {
    load_edit_file(dir, "objects.toml", ObjectEdits::load)
}

/// The ground edits of the project folder; an error names `edits/ground.toml`.
fn load_ground(dir: &Path) -> Result<GroundEdits, String> {
    load_edit_file(dir, GROUND_FILE, GroundEdits::load)
}

/// The text of `edits/{name}` below `dir`; `None` when the file is not there.
fn read_edit_text(dir: &Path, name: &str) -> Result<Option<Vec<u8>>, String> {
    let path = dir.join("edits").join(name);
    match std::fs::read(&path) {
        Ok(text) => Ok(Some(text)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(source) => Err(EditsError::Io { path, source }.to_string()),
    }
}

/// Puts `edits/{name}` back to `text`, or removes it when it was not there.
fn restore_edit_text(dir: &Path, name: &str, text: Option<&[u8]>) -> Result<(), String> {
    let folder = dir.join("edits");
    let path = folder.join(name);
    let done = match text {
        None => match std::fs::remove_file(&path) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(e),
        },
        Some(text) => {
            // a file beside it, then a rename: the file is never half written
            let temp = folder.join(format!(".{name}.restore"));
            std::fs::write(&temp, text).and_then(|()| std::fs::rename(temp, &path))
        }
    };
    done.map_err(|source| EditsError::Io { path, source }.to_string())
}

fn compute_heightmap(dir: &Path, project: &Project) -> Result<Heightmap, String> {
    if project.sources.dem.is_empty() {
        return Err("the project has no elevation data: add DEM files to sources.dem".to_string());
    }
    let files: Vec<PathBuf> = project.sources.dem.iter().map(|p| dir.join(p)).collect();
    let dem = Dem::open(&files).map_err(|e| e.to_string())?;
    build_heightmap(project, &dem).map_err(|e| e.to_string())
}

impl StandaloneHost {
    /// The same host, which finds the game and the mods for the models with `locate_models`: unlike the tools, this
    /// needs the DayZ game alone.
    #[must_use]
    pub fn with_model_places(mut self, locate_models: ModelLocator) -> Self {
        self.locate_models = locate_models;
        self
    }

    /// A host for the project in `dir`; `locate_tools` runs when a build starts.
    #[must_use]
    pub fn new(dir: &Path, locate_tools: ToolLocator) -> Self {
        let tools = Arc::clone(&locate_tools);
        let locate_models: ModelLocator = Arc::new(move || {
            tools().map(|tools| ModelPlaces {
                dirs: GameDirs {
                    dayz: tools.binarize.dayz,
                    cache_dir: tools.cache_dir,
                },
                mods: tools.mods,
                language: ModelPrefs::default().language,
            })
        });
        Self {
            locate_models,
            dir: dir.to_path_buf(),
            locate_tools,
            heightmap: tokio::sync::Mutex::new(None),
            roads: tokio::sync::Mutex::new(None),
            generating: Arc::new(tokio::sync::Mutex::new(())),
            source: tokio::sync::Mutex::new(None),
            copy: CopyCache::default(),
            catalog: tokio::sync::Mutex::new(None),
            models: tokio::sync::Mutex::new(ModelsCache::Empty),
            writes: Arc::new(tokio::sync::Mutex::new(())),
        }
    }

    async fn project(&self) -> Result<Project, String> {
        let dir = self.dir.clone();
        blocking(move || Project::load(&dir).map_err(|e| e.to_string())).await?
    }

    async fn set_project_value(
        &self,
        path: String,
        value: serde_json::Value,
    ) -> Result<Project, String> {
        let writing = Arc::clone(&self.writes).lock_owned().await;
        let dir = self.dir.clone();
        blocking(move || -> Result<Project, String> {
            let _writing = writing;
            let project = Project::load(&dir).map_err(|e| e.to_string())?;
            let updated = project
                .with_value(&path, value)
                .map_err(|e| e.to_string())?;
            updated.save(&dir).map_err(|e| e.to_string())?;
            Ok(updated)
        })
        .await?
    }

    /// The heightmap and, when asked for, the ground surfaces, the imagery and the roads of the saved project.
    /// All are computed again only when the project file has changed; the rest is only made when asked for.
    /// A call that needs no roads does not wait for one that generates them.
    async fn map(&self, needs: MapNeeds) -> Result<MapData, String> {
        // taken before the project is read, so that the call after a long generation works with what is saved by then
        let turn = if needs.roads {
            Some(Arc::clone(&self.generating).lock_owned().await)
        } else {
            None
        };
        let mut data = self.map_without_roads(needs).await?;
        if let Some(turn) = turn
            && !data.project.sources.osm.is_empty()
        {
            data.roads = Some(self.roads_of(&data.project, turn).await?);
        }
        Ok(data)
    }

    /// The roads of `project` as saved, generated when the ones of the last time do not fit any more. `turn` is given back
    /// when that is over, or when the call is dropped and the generation has seen it.
    async fn roads_of(
        &self,
        project: &Project,
        turn: tokio::sync::OwnedMutexGuard<()>,
    ) -> Result<Arc<Generated>, String> {
        // Keyed on the copy and the way edits only: `Generated.surfaces` does not follow `edits/ground.toml`; the
        // ground of the views is `Cached::surfaces`.
        let locate = Arc::clone(&self.locate_tools);
        let (dir, input) = (self.dir.clone(), project.clone());
        let (edits, copy, plants) = blocking(move || {
            // without the tools no archive has changed
            let server = locate().ok().map(|tools| tools.dayz_server);
            let plants = PlantStamp::of(&dir, &input, server.as_deref());
            load_edits(&dir).map(|edits| (edits, copy_stamp(&dir), plants))
        })
        .await??;
        if let Some(made) = self.roads.lock().await.as_ref()
            && made.project == *project
            && made.edits == edits
            && made.copy == copy
            && !made.plants.outdated(&plants)
        {
            return Ok(Arc::clone(&made.roads));
        }
        let tools =
            (self.locate_tools)().map_err(|e| format!("Roads need the game's files: {e}"))?;
        let stop = Stop::new();
        let _given_up = StopOnDrop(stop.clone());
        let (dir, input) = (self.dir.clone(), project.clone());
        let generated = blocking(move || {
            let _turn = turn;
            let stages = Stages::DEFAULT;
            generate_until(&dir, &input, &tools, stages, None, &stop, &|_| {})
                .map_err(|e| e.to_string())
        })
        .await??;
        let roads = Arc::new(generated);
        // the edits read before generating: a change made meanwhile is noticed by the next call
        *self.roads.lock().await = Some(CachedRoads {
            roads: Arc::clone(&roads),
            project: project.clone(),
            edits,
            copy,
            plants,
        });
        Ok(roads)
    }

    /// The heightmap, the ground surfaces and the imagery, as [`StandaloneHost::map`].
    async fn map_without_roads(&self, needs: MapNeeds) -> Result<MapData, String> {
        let mut cache = self.heightmap.lock().await;
        let dir = self.dir.clone();
        let project = blocking(move || Project::load(&dir).map_err(|e| e.to_string())).await??;
        if cache.as_ref().is_none_or(|c| c.project != project) {
            let dir = self.dir.clone();
            let input = project.clone();
            let hm = Arc::new(blocking(move || compute_heightmap(&dir, &input)).await??);
            *cache = Some(Cached {
                project: project.clone(),
                heightmap: hm,
                surfaces: None,
                imagery_loaded: false,
                imagery: None,
                surfaces_copy: None,
                surfaces_ground: None,
            });
        }
        let Some(cached) = cache.as_mut() else {
            return Err("internal error: no cached map".to_string());
        };
        let stamp = {
            let dir = self.dir.clone();
            blocking(move || copy_stamp(&dir)).await?
        };
        // the ground edits are read with the surfaces, so a changed file is a changed grid
        let ground = {
            let dir = self.dir.clone();
            blocking(move || ground_stamp(&dir)).await?
        };
        if needs.surfaces
            && (cached.surfaces.is_none()
                || cached.surfaces_copy != stamp
                || cached.surfaces_ground != ground)
        {
            let dir = self.dir.clone();
            let hm = Arc::clone(&cached.heightmap);
            let input = project.clone();
            let grid =
                blocking(move || project_surfaces(&input, &dir, &hm).map_err(|e| e.to_string()))
                    .await??;
            cached.surfaces = Some(Arc::new(grid));
            cached.surfaces_copy.clone_from(&stamp);
            cached.surfaces_ground.clone_from(&ground);
        }
        if needs.imagery && !cached.imagery_loaded {
            let dir = self.dir.clone();
            let input = project.clone();
            let loaded =
                blocking(move || load_imagery(&input, &dir, &|_| {}).map_err(|e| e.to_string()))
                    .await??;
            cached.imagery = loaded.map(Arc::new);
            cached.imagery_loaded = true;
        }
        Ok(MapData {
            project,
            heightmap: Arc::clone(&cached.heightmap),
            surfaces: cached.surfaces.clone(),
            imagery: cached.imagery.clone(),
            roads: None,
        })
    }

    /// The source layer. The extract is read again only when the project file has changed; the edits are taken
    /// from the files again, and the ways applied again only when `edits/ways.toml` differs from what the cached
    /// source was made with.
    async fn source(&self) -> Result<Arc<Source>, String> {
        Ok(self.source_of_project().await?.2)
    }

    /// The project, the stamp of the OSM copy and the source layer made for them.
    async fn source_of_project(&self) -> Result<(Project, Option<String>, Arc<Source>), String> {
        let mut cache = self.source.lock().await;
        let dir = self.dir.clone();
        let cached = cache.clone();
        let (project, stamp, source) = blocking(move || -> Result<_, String> {
            let project = Project::load(&dir).map_err(|e| e.to_string())?;
            let stamp = copy_stamp(&dir);
            if let Some((cached_project, cached_stamp, source)) = cached
                && cached_project == project
                && cached_stamp == stamp
            {
                // the four edit files are read again: an edit made outside this server (by the editor, by hand)
                // is otherwise overwritten by the next one saved here. Only the ways need applying again; the
                // terrain, the ground and the objects are read as they are and nothing is derived from them in the
                // source.
                let edits = load_edits(&dir)?;
                let terrain = load_terrain(&dir)?;
                let ground = load_ground(&dir)?;
                let objects = load_objects(&dir)?;
                let ways_changed = edits != source.edits;
                if !ways_changed
                    && terrain == source.terrain
                    && ground == source.ground
                    && objects == source.objects
                {
                    return Ok((project, stamp, source));
                }
                let mut next = (*source).clone();
                next.edits = edits;
                if ways_changed {
                    next.reapply();
                }
                next.terrain = terrain;
                next.ground = ground;
                next.objects = objects;
                return Ok((project, stamp, Arc::new(next)));
            }
            let source = read_source(&dir, &project).map_err(|e| e.to_string())?;
            Ok((project, stamp, Arc::new(source)))
        })
        .await??;
        *cache = Some((project.clone(), stamp.clone(), Arc::clone(&source)));
        Ok((project, stamp, source))
    }

    async fn edit_ways<T: Send + 'static>(
        &self,
        op: impl FnOnce(&mut WayEdits, &Source) -> Result<T, EditsError> + Send + 'static,
    ) -> Result<(T, Arc<Source>), String> {
        // held from the read to the write, so that parallel edits do not lose each other
        let writing = Arc::clone(&self.writes).lock_owned().await;
        let (project, stamp, source) = self.source_of_project().await?;
        let dir = self.dir.clone();
        let (value, next) = blocking(move || -> Result<(T, Arc<Source>), String> {
            let _writing = writing;
            let mut edits = source.edits.clone();
            let value =
                op(&mut edits, &source).map_err(|e| format!("The edit cannot be made: {e}"))?;
            edits
                .save(&dir)
                .map_err(|e| format!("Could not save the edit: {e}"))?;
            let mut next = (*source).clone();
            next.edits = edits;
            next.reapply();
            Ok((value, Arc::new(next)))
        })
        .await??;
        *self.source.lock().await = Some((project, stamp, Arc::clone(&next)));
        Ok((value, next))
    }

    async fn edit_terrain<T: Send + 'static>(
        &self,
        op: impl FnOnce(&mut TerrainEdits, &Source) -> Result<T, EditsError> + Send + 'static,
    ) -> Result<(T, Arc<Source>), String> {
        let writing = Arc::clone(&self.writes).lock_owned().await;
        let (project, stamp, source) = self.source_of_project().await?;
        let dir = self.dir.clone();
        let (value, next) = blocking(move || -> Result<(T, Arc<Source>), String> {
            let _writing = writing;
            let mut edits = source.terrain.clone();
            let value =
                op(&mut edits, &source).map_err(|e| format!("The edit cannot be made: {e}"))?;
            edits
                .save(&dir)
                .map_err(|e| format!("Could not save the edit: {e}"))?;
            let mut next = (*source).clone();
            next.terrain = edits;
            Ok((value, Arc::new(next)))
        })
        .await??;
        *self.source.lock().await = Some((project, stamp, Arc::clone(&next)));
        Ok((value, next))
    }

    async fn edit_ground<T: Send + 'static>(
        &self,
        op: impl FnOnce(&mut GroundEdits, &Source) -> Result<T, EditsError> + Send + 'static,
    ) -> Result<(T, Arc<Source>), String> {
        let writing = Arc::clone(&self.writes).lock_owned().await;
        let (project, stamp, source) = self.source_of_project().await?;
        let dir = self.dir.clone();
        let (value, next) = blocking(move || -> Result<(T, Arc<Source>), String> {
            let _writing = writing;
            let mut edits = source.ground.clone();
            let value =
                op(&mut edits, &source).map_err(|e| format!("The edit cannot be made: {e}"))?;
            edits
                .save(&dir)
                .map_err(|e| format!("Could not save the edit: {e}"))?;
            let mut next = (*source).clone();
            next.ground = edits;
            Ok((value, Arc::new(next)))
        })
        .await??;
        *self.source.lock().await = Some((project, stamp, Arc::clone(&next)));
        // the surfaces are keyed by the text of `edits/ground.toml`: the next call that asks for them decides
        // the ground again from what was just written
        Ok((value, next))
    }

    async fn edit_objects<T: Send + 'static>(
        &self,
        op: impl FnOnce(&mut ObjectEdits, &Source) -> Result<T, EditsError> + Send + 'static,
    ) -> Result<(T, Arc<Source>), String> {
        let writing = Arc::clone(&self.writes).lock_owned().await;
        let (project, stamp, source) = self.source_of_project().await?;
        let dir = self.dir.clone();
        let (value, next) = blocking(move || -> Result<(T, Arc<Source>), String> {
            let _writing = writing;
            let mut edits = source.objects.clone();
            let value =
                op(&mut edits, &source).map_err(|e| format!("The edit cannot be made: {e}"))?;
            edits
                .save(&dir)
                .map_err(|e| format!("Could not save the edit: {e}"))?;
            let mut next = (*source).clone();
            next.objects = edits;
            Ok((value, Arc::new(next)))
        })
        .await??;
        *self.source.lock().await = Some((project, stamp, Arc::clone(&next)));
        Ok((value, next))
    }

    async fn delete_object(&self, id: u64) -> Result<(), String> {
        let writing = Arc::clone(&self.writes).lock_owned().await;
        let dir = self.dir.clone();
        blocking(move || -> Result<(), String> {
            let _writing = writing;
            let mut objects = load_objects(&dir)?;
            let mut terrain = load_terrain(&dir)?;
            objects
                .delete(id)
                .map_err(|e| format!("The edit cannot be made: {e}"))?;
            // the ids of the three kinds of entry are unique, so only one of them can have shapes
            terrain.delete_attached_to(&Attached::Model(id));
            terrain.delete_attached_to(&Attached::Bridge(id));
            // the terrain first, then the objects: a second save that fails puts the terrain back
            let before = read_edit_text(&dir, "terrain.toml")?;
            terrain
                .save(&dir)
                .map_err(|e| format!("Could not save the edit: {e}"))?;
            if let Err(error) = objects.save(&dir) {
                restore_edit_text(&dir, "terrain.toml", before.as_deref())?;
                return Err(format!("Could not save the edit: {error}"));
            }
            Ok(())
        })
        .await??;
        // the files changed behind the source cache; the next call reads them again
        *self.source.lock().await = None;
        Ok(())
    }

    /// The roads of the last build that is in the cache, when they are the roads of the saved project and its edits:
    /// nothing is generated for this alone.
    async fn built_roads(&self) -> Result<BuiltRoads, String> {
        // what a call without roads finds: a generation runs, or there was none
        let without = || {
            if self.generating.try_lock().is_err() {
                BuiltRoads::BeingMade("The roads are being generated".to_string())
            } else {
                BuiltRoads::None
            }
        };
        let (roads, project, edits, copy) = {
            let cache = self.roads.lock().await;
            let Some(made) = cache.as_ref() else {
                return Ok(without());
            };
            (
                Arc::clone(&made.roads),
                made.project.clone(),
                made.edits.clone(),
                made.copy.clone(),
            )
        };
        let dir = self.dir.clone();
        let same = blocking(move || -> Result<bool, String> {
            let saved = Project::load(&dir).map_err(|e| e.to_string())?;
            if saved != project || copy_stamp(&dir) != copy {
                return Ok(false);
            }
            // a damaged `edits/ways.toml` is not the one the roads were made with
            Ok(load_edits(&dir).ok() == Some(edits))
        })
        .await??;
        Ok(if same {
            BuiltRoads::Ready(roads)
        } else {
            without()
        })
    }

    async fn catalog(&self) -> Result<Arc<PieceCatalog>, String> {
        let mut cached = self.catalog.lock().await;
        if let Some(catalog) = cached.as_ref() {
            return Ok(Arc::clone(catalog));
        }
        let locate = Arc::clone(&self.locate_tools);
        let catalog = blocking(move || {
            let tools = locate().map_err(|e| format!("The game's models cannot be read: {e}"))?;
            road_catalog(&tools, &tools.cache_dir)
                .map(Arc::new)
                .map_err(|e| format!("The game's models could not be read: {e}"))
        })
        .await??;
        *cached = Some(Arc::clone(&catalog));
        Ok(catalog)
    }

    /// What the models are read from now: the game and the project's mods, and the mods that are not there.
    async fn models_key(&self) -> Result<(ModelsKey, Vec<String>), String> {
        let dir = self.dir.clone();
        let locate = Arc::clone(&self.locate_models);
        blocking(move || {
            let project = Project::load(&dir).map_err(|e| e.to_string())?;
            let places = locate().map_err(|e| format!("The game's models cannot be read: {e}"))?;
            let (mods, missing) = resolve_mods(&project.mods, &places.mods);
            let key = ModelsKey {
                dirs: places.dirs,
                request: ModelRequest {
                    mods,
                    language: places.language,
                },
            };
            Ok((key, missing.iter().map(ToString::to_string).collect()))
        })
        .await?
    }

    async fn models(&self) -> Result<ModelsAnswer, String> {
        let (key, mut missing) = self.models_key().await?;
        let deadline = tokio::time::Instant::now() + MODELS_WAIT;
        let mut cache = self.models.lock().await;
        loop {
            match &mut *cache {
                ModelsCache::Ready(of, read) if *of == key => {
                    return Ok(ModelsAnswer {
                        read: Some(Arc::clone(read)),
                        missing,
                    });
                }
                ModelsCache::Empty | ModelsCache::Ready(..) => {
                    *cache = ModelsCache::Reading(key.clone(), read_models(&key));
                }
                // a read of older settings is waited for too: at most one runs
                ModelsCache::Reading(of, job) => {
                    let Ok(done) = tokio::time::timeout_at(deadline, job).await else {
                        missing.push("The models of the game are still being read".to_string());
                        return Ok(ModelsAnswer {
                            read: None,
                            missing,
                        });
                    };
                    let current = *of == key;
                    let of = of.clone();
                    match done.map_err(|e| format!("internal error: {e}")).flatten() {
                        // a mod that gave no models may be downloaded in a moment: such a read is not kept
                        Ok(read) if !read.catalog.unusable().is_empty() => {
                            *cache = ModelsCache::Empty;
                            if current {
                                return Ok(ModelsAnswer {
                                    read: Some(Arc::new(read)),
                                    missing,
                                });
                            }
                        }
                        Ok(read) => *cache = ModelsCache::Ready(of, Arc::new(read)),
                        Err(why) => {
                            // the next call tries again
                            *cache = ModelsCache::Empty;
                            if current {
                                missing
                                    .push(format!("The models of the game cannot be read: {why}"));
                                return Ok(ModelsAnswer {
                                    read: None,
                                    missing,
                                });
                            }
                        }
                    }
                }
            }
        }
    }

    async fn fetch_imagery(
        &self,
        id: String,
        request: FetchRequest,
    ) -> Result<(Vec<ImageryFile>, Vec<String>), String> {
        let writing = Arc::clone(&self.writes).lock_owned().await;
        let dir = self.dir.clone();
        blocking(move || {
            let _writing = writing;
            fetch_from_catalog(&dir, &id, &request)
        })
        .await?
    }

    async fn osm_import(&self, refresh: bool) -> Result<ImportReport, String> {
        let writing = Arc::clone(&self.writes).lock_owned().await;
        let dir = self.dir.clone();
        let report = blocking(move || {
            let _writing = writing;
            let project = Project::load(&dir).map_err(|e| e.to_string())?;
            import_with(&dir, &project, refresh, &|_| {}).map_err(|e| e.to_string())
        })
        .await??;
        // the source layer, the surfaces and the roads are keyed by the copy and made again by the next call; the
        // heightmap does not depend on it
        if report.outcome != ImportOutcome::UpToDate {
            *self.source.lock().await = None;
        }
        Ok(report)
    }

    async fn osm_data(&self) -> Result<Arc<OsmData>, String> {
        self.copy.get(&self.dir).await
    }

    async fn build(&self) -> Result<(BuildOutput, Vec<String>), String> {
        let writing = Arc::clone(&self.writes).lock_owned().await;
        let turn = Arc::clone(&self.generating).lock_owned().await;
        let dir = self.dir.clone();
        let locate = Arc::clone(&self.locate_tools);
        let stop = Stop::new();
        let _given_up = StopOnDrop(stop.clone());
        blocking(move || {
            let (_writing, _turn) = (writing, turn);
            let tools = locate()?;
            let lines = Mutex::new(Vec::new());
            let out = crate::cli::build_world(&dir, &tools, &stop, &|line| {
                if let Ok(mut lines) = lines.lock() {
                    lines.push(line.to_string());
                }
            })
            .map_err(|e| e.to_string())?;
            let progress = lines.into_inner().unwrap_or_default();
            Ok::<_, String>((out, progress))
        })
        .await?
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_guide_is_filled_in_from_a_checkout_with_windows_line_ends() {
        // the same text with Windows line ends, whichever ends this checkout gave the file
        let crlf = GUIDE.replace("\r\n", "\n").replace('\n', "\r\n");
        let filled = fill_guide(&crlf, EDITOR_TOOLS, EDITOR_PARAGRAPH);
        assert!(!filled.contains("<!--"), "a placeholder was left in");
        assert_eq!(filled, *EDITOR_GUIDE);
    }

    #[tokio::test]
    async fn a_generation_blocks_no_call_that_needs_no_roads() {
        let dir = tempfile::tempdir().unwrap();
        let mut project = Project::new("Test", 47.55, 12.975, 1500.0);
        project.grid.terrain_size = 256;
        project.grid.land_size = 32;
        project.sources.dem = vec!["dem.tif".into()];
        project.save(dir.path()).unwrap();
        let dem =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/dem/koenigssee.tif");
        std::fs::copy(dem, dir.path().join("dem.tif")).unwrap();
        let host = StandaloneHost::new(dir.path(), Arc::new(|| Err("no tools".to_string())));
        assert!(matches!(host.built_roads().await, Ok(BuiltRoads::None)));
        // as a call that generates the roads holds it
        let turn = Arc::clone(&host.generating).lock_owned().await;
        let map = host.map(MapNeeds::default()).await.unwrap();
        assert_eq!(map.heightmap.size, 256);
        assert!(matches!(
            host.built_roads().await,
            Ok(BuiltRoads::BeingMade(_))
        ));
        drop(turn);
    }

    #[test]
    fn a_dropped_call_asks_its_work_to_stop() {
        let stop = Stop::new();
        let call = StopOnDrop(stop.clone());
        assert!(!stop.asked());
        drop(call);
        assert!(stop.asked());
    }

    #[tokio::test]
    async fn the_language_of_the_models_is_that_of_the_model_places() {
        let dir = tempfile::tempdir().unwrap();
        Project::new("Test", 47.5, 13.0, 1500.0)
            .save(dir.path())
            .unwrap();
        let cache_dir = dir.path().join("cache");
        let dayz = dir.path().to_path_buf();
        let host = StandaloneHost::new(dir.path(), Arc::new(|| Err("no tools".to_string())))
            .with_model_places(Arc::new(move || {
                Ok(ModelPlaces {
                    dirs: GameDirs {
                        dayz: dayz.clone(),
                        cache_dir: cache_dir.clone(),
                    },
                    mods: ModPlaces::default(),
                    language: "klingon".to_string(),
                })
            }));
        let (key, _) = host.models_key().await.unwrap();
        assert_eq!(key.request.language, "klingon");
    }
}
