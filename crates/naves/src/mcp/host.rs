// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! What the MCP tools ask for: the project, the map data, imagery and the build. [`Host`] is the seam between
//! the tools and where the data lives; [`StandaloneHost`] reads and writes the project folder of `naves mcp`.
//! All errors are the message text that the tools hand to the client.

use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex};

use naves_core::dem::Dem;
use naves_core::edits::{EditsError, WayEdits};
use naves_core::heightmap::{Heightmap, build_heightmap};
use naves_core::imagery::catalog::{catalog, find_source, user_catalog_path};
use naves_core::imagery::{LoadedImagery, load_imagery};
use naves_core::osmcopy::{COPY_MANIFEST, load_copy_settled};
use naves_core::project::{ImageryFile, Project};
use naves_core::surface::{SurfaceGrid, project_surfaces};
use naves_export::build::BuildOutput;
use naves_export::generate::{Generated, Source, generate, read_source};
use naves_export::imagery_fetch::{FetchRequest, RealHttp, fetch};
use naves_export::osm_import::{ImportOutcome, ImportReport, import_with};
use naves_export::tools::Tools;
use naves_formats::osm::OsmData;

use super::editor::{EditorHost, ViewState, ViewTarget};

/// The answer of a tool that has no meaning without the editor.
const ONLY_IN_EDITOR: &str = "only in the editor";

/// Finds the build tools when they are needed.
pub type ToolLocator = Arc<dyn Fn() -> Result<Tools, String> + Send + Sync>;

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
- `view_get`: what the editor shows: the rectangle, the level, the base map, the layers, the tool, the selection
  and the pointer. When the user says \"here\" or \"the shown area\", read this first.
- `view_go`: move the editor's view to a rectangle or to a point, so that the user sees what you are talking
  about.
";

/// What only the editor can say about looking and undo.
const EDITOR_PARAGRAPH: &str = "\
The user watches this in the editor: the map, the levels and the layers, and your change appears at once, a changed
road drawn in blue. The status line then says **Edited: press Ctrl+R to rebuild.**, and **Ctrl+Z** takes your edit
back, in the order it happened with the user's own edits. Look before you change, and say that the change is on the
map. A build is what puts it into the game.
";

/// The same for `naves mcp <dir>`, which has neither a view nor an undo.
const STANDALONE_PARAGRAPH: &str = "\
Nothing shows this: this server edits the project folder on its own, without the editor, so an edit is written to
`edits/ways.toml` at once and stays, and there is no undo. A build is what puts the change into the game.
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
render_topdown, roads_list and the road tools take them. Call the tool `guide` first: it explains the project, \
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
    /// Whether the roads were generated; `roads` stays empty when the project lists no OpenStreetMap file.
    roads_loaded: bool,
    roads: Option<Arc<Generated>>,
    /// The road edits the `roads` were generated with; they are generated again when the file differs.
    roads_edits: Option<WayEdits>,
    /// The OSM copy the `roads` were generated from.
    roads_copy: Option<String>,
    /// The OSM copy the `surfaces` were decided with.
    surfaces_copy: Option<String>,
}

type CachedHeightmap = Option<Cached>;

/// The source layer with the project and the OSM copy (its manifest) it was read for.
type CachedSource = Option<(Project, Option<String>, Arc<Source>)>;

/// The project folder of `naves mcp <dir>`, with the cache of what was computed from it.
pub struct StandaloneHost {
    dir: PathBuf,
    locate_tools: ToolLocator,
    heightmap: tokio::sync::Mutex<CachedHeightmap>,
    /// The source layer and the project it was read for.
    source: tokio::sync::Mutex<CachedSource>,
    /// The project's OSM copy.
    copy: CopyCache,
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

/// The road edits of the project folder; an error names `edits/ways.toml`.
fn load_edits(dir: &Path) -> Result<WayEdits, String> {
    WayEdits::load(dir).map_err(|e| match e {
        // an I/O error already names the file; the others do not
        EditsError::Io { .. } => e.to_string(),
        _ => format!("{}: {e}", dir.join("edits/ways.toml").display()),
    })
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
    /// A host for the project in `dir`; `locate_tools` runs when a build starts.
    #[must_use]
    pub fn new(dir: &Path, locate_tools: ToolLocator) -> Self {
        Self {
            dir: dir.to_path_buf(),
            locate_tools,
            heightmap: tokio::sync::Mutex::new(None),
            source: tokio::sync::Mutex::new(None),
            copy: CopyCache::default(),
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
    async fn map(&self, needs: MapNeeds) -> Result<MapData, String> {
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
                roads_loaded: false,
                roads: None,
                roads_edits: None,
                roads_copy: None,
                surfaces_copy: None,
            });
        }
        let Some(cached) = cache.as_mut() else {
            return Err("internal error: no cached map".to_string());
        };
        let stamp = {
            let dir = self.dir.clone();
            blocking(move || copy_stamp(&dir)).await?
        };
        if needs.surfaces && (cached.surfaces.is_none() || cached.surfaces_copy != stamp) {
            let dir = self.dir.clone();
            let hm = Arc::clone(&cached.heightmap);
            let input = project.clone();
            let grid =
                blocking(move || project_surfaces(&input, &dir, &hm).map_err(|e| e.to_string()))
                    .await??;
            cached.surfaces = Some(Arc::new(grid));
            cached.surfaces_copy.clone_from(&stamp);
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
        if needs.roads && !project.sources.osm.is_empty() {
            let dir = self.dir.clone();
            let edits = blocking(move || load_edits(&dir)).await??;
            if !cached.roads_loaded
                || cached.roads_edits.as_ref() != Some(&edits)
                || cached.roads_copy != stamp
            {
                let tools =
                    (self.locate_tools)().map_err(|e| format!("Roads need dayzmake: {e}"))?;
                let dir = self.dir.clone();
                let input = project.clone();
                let generated = blocking(move || {
                    generate(&dir, &input, &tools, &|_| {}).map_err(|e| e.to_string())
                })
                .await??;
                cached.roads = Some(Arc::new(generated));
                // the edits read before generating: a change made meanwhile is noticed by the next call
                cached.roads_edits = Some(edits);
                cached.roads_copy = stamp;
            }
        }
        if needs.roads {
            cached.roads_loaded = true;
        }
        Ok(MapData {
            project,
            heightmap: Arc::clone(&cached.heightmap),
            surfaces: cached.surfaces.clone(),
            imagery: cached.imagery.clone(),
            roads: cached.roads.clone(),
        })
    }

    /// The source layer. The extract is read again only when the project file has changed; the edits are
    /// applied again only when `edits/ways.toml` differs from what the cached source was made with.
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
                let edits = load_edits(&dir)?;
                if edits == source.edits {
                    return Ok((project, stamp, source));
                }
                let mut next = (*source).clone();
                next.edits = edits;
                next.reapply();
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
        let dir = self.dir.clone();
        let locate = Arc::clone(&self.locate_tools);
        blocking(move || {
            let _writing = writing;
            let tools = locate()?;
            let lines = Mutex::new(Vec::new());
            let out = crate::cli::build_world(&dir, &tools, &|line| {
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
}
