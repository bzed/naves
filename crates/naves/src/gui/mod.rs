// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The graphical editor: project settings, a top-down map and the build.
//!
//! The widget code is thin; the logic lives in plain structs (`settings`, `map_view`, `worker`).
//! Look: the manual's palette. A pale green ground, ink text, village-green accents, and the map as the
//! one loud thing on the screen.

mod agent;
mod agent_chat;
mod agent_panel;
mod agent_runtime;
mod agent_server;
mod agent_view;
mod command_palette;
mod conversation;
mod dock;
mod edit;
mod imagery;
mod layers;
mod layout;
pub(crate) mod levels;
mod map_view;
mod missing_inputs;
pub(crate) mod models;
mod mods;
mod osm_import;
pub(crate) mod palette;
mod palette_list;
mod picture;
mod prefs_agents;
mod prefs_window;
mod problems;
mod progress;
mod rail;
mod section;
mod selection;
mod settings;
mod shortcuts;
mod stack;
#[cfg(test)]
mod testing;
mod theme;
mod trees;
mod view_presets;
mod viewport;
pub(crate) mod worker;

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use eframe::egui::{self, RichText};
use naves_core::imagery::catalog::ImageryOption;
use naves_core::prefs::{PanelSide, Preferences, ToolPaths};
use naves_core::project::{Area, Grid, ImageryFile, LAND_RATIO, Project, Scale, TreeCoverFile};
use naves_core::render::Overlay;
use naves_export::build::BuildOutput;
use naves_export::imagery_fetch::Http;
use naves_export::tools::{ToolOrigin, Tools, tool_origins};

use imagery::{FetchJob, OwnFile};
use levels::LevelDef;
use settings::SettingsForm;
use stack::LayerPanel;
use viewport::{GpuInfo, ViewEvent, ViewFrame, ViewportSet, default_views};
use worker::{
    BuildMsg, BuildWorker, CatalogJob, HeightmapJob, HeightmapState, RoadJob, RoadsMsg, RoadsState,
    SourceJob, TerrainPreviewJob,
};

use theme::{active, on_active, problem};
const SETTINGS_WIDTH: f32 = 300.0;
/// The strip the left panel folds to in a narrow window.
const LEFT_STRIP_WIDTH: f32 = 22.0;
const RIGHT_WIDTH: f32 = 230.0;
const BAND_HEIGHT: f32 = 3.0;
/// How many metres Frame selection shows when neither the selection nor the view says.
const FRAME_SPAN_M: f64 = 300.0;
const STATUS_HEIGHT: f32 = 26.0;
/// The second part of the status line while there are edits the roads were not built from.
/// The room the Ground | Finish switch takes at the right end of the status line.
const STAGE_SWITCH_WIDTH: f32 = 170.0;
const EDITED_NOTICE: &str = "● Edited: press Ctrl+R to rebuild.";

type ToolLocator = Box<dyn Fn() -> Result<Tools, String>>;

enum Line {
    Info(String),
    Warning(String),
    Error(String),
    Result(String),
}

/// What has to be read again once the running heightmap job ends: it may have read the files before they changed.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
enum AfterJob {
    /// Nothing: its result is up to date.
    #[default]
    Nothing,
    /// `edits/ground.toml` was saved: the ground is decided again.
    Ground,
    /// The settings changed: its result is out of date and the heightmap is read again (the ground with it).
    Heightmap,
}

/// The application state.
pub struct NavesApp {
    /// The stages the editor makes its maps with: those of the release, others only in tests.
    road_stages: naves_export::generate::Stages,
    form: SettingsForm,
    views: ViewportSet,
    /// Counts up with every new `MapData` and every change of what the pictures show.
    generation: u64,
    /// The levels that are built, bottom first.
    levels: Vec<&'static LevelDef>,
    /// The base map and the active level.
    panel: LayerPanel,
    /// The left panel was opened by hand in a window that is too small for it.
    left_open: bool,
    /// The sheet of shortcuts (F1) is open.
    help_open: bool,
    /// What a click picked.
    selection: Option<selection::Selection>,
    /// The tab of the bottom dock.
    dock: &'static str,
    /// The tool in use.
    tool: shortcuts::ToolId,
    /// The item that was picked last.
    item: Option<String>,
    /// The level of the picked item when it is not the active level: its tools join the rail until Esc.
    item_level: Option<levels::Level>,
    /// The search and the last used items of the palette.
    palette: palette::Palette,
    /// The keys in force.
    bindings: shortcuts::Bindings,
    /// What in the settings file's shortcuts could not be read.
    binding_notes: Vec<String>,
    /// The values of the settings file that were replaced by their defaults, and why.
    prefs_notes: Vec<String>,
    /// The per-user settings.
    prefs: Preferences,
    /// Where they are saved; without a path nothing is saved (tests, and a person without a configuration folder).
    prefs_path: Option<PathBuf>,
    /// The settings file is damaged: this says why. Changes hold for the session and are not saved.
    prefs_error: Option<String>,
    /// The last save failed: this says why.
    prefs_save_error: Option<String>,
    /// The settings window, while it is open.
    prefs_window: Option<prefs_window::PrefsWindow>,
    /// The settings window's modal, kept while the window lives in `prefs_window`.
    prefs_modal: naves_ui::modal::ModalHandler,
    /// The command palette, opened by its shortcut.
    command_palette: naves_ui::CommandPalette,
    /// Where the tools come from; replaced in tests.
    origins: fn(&ToolPaths) -> Vec<ToolOrigin>,
    /// What is wrong, from all sources.
    problems: problems::ProblemList,
    /// Warnings and errors of the last build; cleared when the next build starts.
    build_problems: Vec<problems::Problem>,
    /// Notes of the imagery merge; replaced with each new map.
    merge_problems: Vec<problems::Problem>,
    heightmap: HeightmapState,
    job: Option<HeightmapJob>,
    /// The recomputing of the map's heights after a terrain edit.
    preview_job: Option<TerrainPreviewJob>,
    /// The terrain edits the map's heights and ground show (or are being computed for).
    previewed: naves_core::edits::TerrainEdits,
    /// A preview that waits until nothing else holds the map data.
    preview_ready: Option<worker::Preview>,
    /// Counts the changes of the terrain edits the session holds; the 3D view tells the terrains it has by it.
    terrain_serial: u64,
    /// The terrain edits `terrain_serial` counted last.
    serial_edits: naves_core::edits::TerrainEdits,
    /// The `terrain_serial` the heights of the map data show.
    map_serial: u64,
    /// The `terrain_serial` the running preview job computes.
    preview_serial: u64,
    /// The `terrain_serial` the roads job that ran last was started with.
    roads_serial: u64,
    /// The terrain the roads shaped, and the `terrain_serial` of the edits it was made from.
    shaped: Option<(Arc<naves_core::heightmap::Heightmap>, u64)>,
    /// The roads behind the road layers.
    roads: RoadsState,
    /// The roads there were before the ones that are being generated: the 3D view keeps their boxes until then.
    old_roads: Option<Arc<naves_export::generate::Generated>>,
    /// The trees of the roads' build by tile, made with the build.
    tree_index: trees::TreeIndex,
    rock_index: trees::TreeIndex,
    roads_job: Option<RoadJob>,
    /// A generation that was asked to stop and has not ended yet: the next one waits for it, so that one runs at a time.
    roads_stopping: Option<RoadJob>,
    /// The roads are to be generated, and wait for the source layer or for the end of the stopped generation. However
    /// often they are asked for meanwhile, one generation starts ([`NavesApp::begin_roads`]).
    roads_due: bool,
    /// The edits the last generation was started with; none when it read the files itself.
    roads_edits: Option<RoadsEdits>,
    /// The settings of the railways and the water the roads were last asked for with.
    roads_settings: RoadsSettings,
    /// What there was before a generation that only an agent's call wants, to go back to when that call is given up.
    roads_before_agent: Option<agent::RoadsBefore>,
    /// How many generations were started (for tests).
    #[cfg(test)]
    road_starts: u32,
    /// The stage the roads job that runs has reported last.
    roads_progress: progress::RoadProgress,
    /// The game's road pieces, junctions and bridges, once they are read.
    catalog: Option<Arc<naves_core::catalog::PieceCatalog>>,
    catalog_job: Option<CatalogJob>,
    /// The general model catalogue and the list of the model browser.
    browser: models::Browser,
    /// The mods of the project on this machine.
    mods: mods::Mods,
    /// The tool paths the catalogue was asked for, to read it again when they change.
    catalog_tools: naves_core::prefs::ToolPaths,
    /// The edit session: the ways with the hand-made edits.
    edit: edit::EditState,
    /// The line Draw is drawing.
    drawing: edit::tools::Drawing,
    /// The chat's agent, while it runs. Declared before the runtime: it is dropped (and told to stop) first.
    agent_client: Option<crate::agent::client::AgentClient>,
    /// The agents the user stopped that are still leaving; each is over in the session's own task.
    agents_stopping: Vec<crate::agent::client::Stopping>,
    /// The conversation with the agent.
    chat: conversation::Conversation,
    /// The conversation so far that the agent the chat switched to gets with the next message, once (spec 5.9).
    carry: Option<String>,
    /// Where the chat panel is, how wide, and what is typed into it.
    chat_ui: agent_panel::ChatUi,
    /// Where the row of the chat under the pointer (or with the keyboard) points: outlined on the map, on every
    /// level. The view sets it every frame.
    chat_highlight: Option<crate::mcp::editor::ViewRect>,
    /// The project files as the editor last looked at them, to see what the agent changed.
    files_seen: Option<agent_chat::Files>,
    /// What is wrong with the files the agent left.
    agent_problems: agent_chat::AgentProblems,
    /// To repaint for the agent's events that wait.
    agent_ctx: Option<egui::Context>,
    /// The stream of an in-process fake agent that `agent_start` uses instead of a program (tests).
    #[cfg(test)]
    agent_fake: Option<tokio::io::DuplexStream>,
    /// The rectangle or circle an Area drag is making.
    shape_drag: Option<edit::earthwork::Drag>,
    /// The brush stroke being dragged.
    brush_drag: Option<edit::brush::BrushDrag>,
    /// The ground brush stroke being dragged.
    ground_drag: Option<edit::ground::GroundDrag>,
    /// The modifier keys held, as of the last frame of the map.
    held: egui::Modifiers,
    /// The turn Place gives the model it puts down, in degrees clockwise from north. Not saved.
    place_yaw: f64,
    /// The placed model being turned, scaled or moved, between the press and the release.
    model_drag: Option<edit::place::Drag>,
    /// The generated object being moved, between the press and the release.
    built_drag: Option<edit::built::Drag>,
    /// The gizmo of the 3D view: its axes and what it drags.
    gizmo: edit::gizmo_tool::GizmoState,
    /// The kind of the earthwork shape picked last, for Shift+V.
    last_shape: Option<naves_core::edits::ShapeKind>,
    /// The area shape used last, which V picks when the level has no Area of its own. Not saved.
    last_area_shape: Option<naves_core::edits::ShapeKind>,
    /// The line shape used last, which C picks when the level has no Line of its own. Not saved.
    last_line_shape: Option<naves_core::edits::ShapeKind>,
    /// When the next stroke or shape applies; the status line's switch sets it. Not saved.
    stage: naves_core::edits::Stage,
    /// What the status line says instead of the tool's text, until the next click or pick.
    notice: Option<&'static str>,
    /// Why there is no 3D view (no usable GPU), shown in the status line when Ctrl+Tab cannot switch.
    no_3d_reason: Option<String>,
    /// The reason while the status line shows it (after a Ctrl+Tab that could not switch).
    no_3d_notice: Option<String>,
    /// What the agent asked of the editor; none when no agent connects.
    agent_calls: Option<crate::mcp::editor::EditorCalls>,
    /// The runtime of the MCP server and the agent chats, built on first use.
    agent_runtime: agent_runtime::AgentRuntime,
    /// Where the discovery file of the agent server goes; none means the user's folder. Tests set a temporary one.
    discovery_folder: Option<std::path::PathBuf>,
    /// The `PATH` in which the agent CLIs are looked up: the process's own; tests set another.
    search_path: Option<std::ffi::OsString>,
    /// Keeps the tests' discovery folder until the app is dropped.
    #[cfg(test)]
    discovery_tmp: Option<tempfile::TempDir>,
    /// The editor's MCP server, while agents may use the editor.
    agent: Option<agent_server::AgentServer>,
    /// Why the server could not be started (no endpoint name or token in it).
    agent_error: Option<String>,
    /// What Move, Join and Bridge hold between two events.
    pending: edit::tools::Pending,
    /// Where the pointer is over the map, in map metres.
    hover: Option<viewport::WorldPoint>,
    /// What the pointer is on, with `hover`.
    pointed: Option<viewport::Pointed>,
    source_job: Option<SourceJob>,
    /// How many edit sessions were started: with the session's own count it says which state of the edits something
    /// was made from.
    sources_read: u64,
    /// The last edit error, or why the map data for editing could not be read.
    edit_problems: Vec<problems::Problem>,
    /// What is wrong with the roads, with positions.
    road_problems: Vec<problems::Problem>,
    /// What the last generation of the roads warned about, such as why the plants are left out. The log has each once,
    /// however often the roads are built again.
    road_warnings: Vec<String>,
    /// What has to be read again when `job` ends, because it changed while the job was running.
    after_job: AfterJob,
    /// The project values the current heightmap depends on.
    heightmap_inputs: HeightmapInputs,
    /// What the views reported in the last frames (for tests).
    #[cfg(test)]
    seen_events: Vec<ViewEvent>,
    /// The rectangle the active view was given in the last frame.
    map_rect: egui::Rect,
    /// The preset the compass rose put the active view on, and the place the view showed then: its button keeps its
    /// outline until the view moves away from there. Not saved.
    preset_shown: Option<(naves_render::ViewPreset, Option<viewport::ViewFocus>)>,
    /// The rectangle the active view was given (for tests).
    #[cfg(test)]
    seen_rect: egui::Rect,
    /// The rectangle the chat panel was given (for tests).
    #[cfg(test)]
    seen_chat_rect: egui::Rect,
    /// The id of the palette row under the pointer, if any (for tests).
    #[cfg(test)]
    pub hovered_row: Option<String>,
    /// The items of every level, built at most once per frame; cleared at the start of `show`.
    items_cache: Option<Arc<Vec<palette::PaletteItem>>>,
    /// How often the items were built (for tests).
    #[cfg(test)]
    items_built: usize,
    /// Items added to the list (for tests).
    #[cfg(test)]
    extra_items: Vec<palette::PaletteItem>,
    /// How many rows the item list laid out in the last frame (for tests).
    #[cfg(test)]
    palette_rows_laid_out: usize,
    /// The id of the highlighted row that was drawn with the active outline (for tests).
    #[cfg(test)]
    outlined_row: Option<String>,
    worker: Option<BuildWorker>,
    /// The progress lines of the build that runs (or ran last).
    build_progress: Vec<String>,
    /// The agent's builds that wait for the end of the running build.
    build_replies: Vec<crate::mcp::editor::BuildReply>,
    /// The import of the OSM copy: the job, who waits for it and what it said.
    osm: osm_import::OsmImportState,
    /// "Get missing data": the run that fetches every input the project lacks, and what it said.
    missing: missing_inputs::MissingInputsState,
    log: Vec<Line>,
    locate_tools: std::rc::Rc<ToolLocator>,
    /// The models of the game need the game folder alone, so they are not located with the tools.
    locate_game: worker::LocateGame,
    /// A fetch of imagery, running in the background.
    fetch: Option<FetchJob>,
    /// The network that fetches use.
    http: Arc<dyn Http + Send + Sync>,
    /// The user's own catalogue of imagery sources.
    user_catalog: Option<PathBuf>,
    /// The sources that have imagery for the area of the project.
    imagery_options: Vec<ImageryOption>,
    imagery_options_error: Option<String>,
    /// The dates typed for a search for scenes.
    fetch_from: String,
    fetch_to: String,
    /// The file of your own that is being filled in, and why it was not added.
    own_imagery: OwnFile,
    own_imagery_error: Option<String>,
}

impl Drop for NavesApp {
    fn drop(&mut self) {
        // The editor's exit: the agent runtime is closed right after, which would cut the grace of a stopped
        // agent short and leave it running. So every one of them is ended now. An agent that still runs is ended
        // by its own drop, which does the same.
        for stopping in self.agents_stopping.drain(..) {
            stopping.finish_now();
        }
    }
}

impl NavesApp {
    /// Opens the project in `dir`; `locate_tools` is called when a build starts. The models of the game are read
    /// from the game folder of these tools. For the tests, whose fake tools are all there; the window uses
    /// [`NavesApp::open_locating`].
    ///
    /// # Errors
    ///
    /// The project file cannot be loaded.
    #[cfg(test)]
    pub fn open(
        dir: &Path,
        locate_tools: ToolLocator,
    ) -> Result<Self, naves_core::project::ProjectError> {
        let locate_tools = std::rc::Rc::new(locate_tools);
        let tools = std::rc::Rc::clone(&locate_tools);
        let locate_game = Box::new(move || match tools() {
            Ok(tools) => Ok(naves_export::tools::GameDirs {
                dayz: tools.binarize.dayz,
                cache_dir: tools.cache_dir,
            }),
            Err(error) => Err(worker::ModelsError::other(error)),
        });
        Self::new(dir, locate_tools, locate_game)
    }

    /// Opens the project in `dir`; `locate_tools` is called when a build starts. The game folder is located on its
    /// own, so that a missing tool does not hide the models.
    ///
    /// # Errors
    ///
    /// The project file cannot be loaded.
    pub fn open_locating(
        dir: &Path,
        locate_tools: ToolLocator,
        locate_game: worker::LocateGame,
    ) -> Result<Self, naves_core::project::ProjectError> {
        Self::new(dir, std::rc::Rc::new(locate_tools), locate_game)
    }

    #[expect(
        clippy::too_many_lines,
        reason = "one struct literal that names every field of the app"
    )]
    fn new(
        dir: &Path,
        locate_tools: std::rc::Rc<ToolLocator>,
        locate_game: worker::LocateGame,
    ) -> Result<Self, naves_core::project::ProjectError> {
        let form = SettingsForm::load(dir)?;
        let inputs = heightmap_inputs(&form.project);
        let roads_settings = roads_settings(&form.project);
        let mut app = Self {
            form,
            views: ViewportSet::new(default_views(None)),
            generation: 0,
            levels: levels::BUILT.to_vec(),
            panel: LayerPanel::default(),
            left_open: false,
            help_open: false,
            selection: None,
            dock: "build",
            tool: shortcuts::ToolId::SELECT,
            item: None,
            item_level: None,
            palette: palette::Palette::default(),
            bindings: shortcuts::Bindings::default(),
            binding_notes: Vec::new(),
            prefs_notes: Vec::new(),
            prefs: Preferences::default(),
            prefs_path: None,
            prefs_error: None,
            prefs_save_error: None,
            prefs_window: None,
            prefs_modal: naves_ui::modal::ModalHandler::default(),
            command_palette: naves_ui::CommandPalette::default(),
            origins: tool_origins,
            problems: problems::ProblemList::default(),
            build_problems: Vec::new(),
            merge_problems: Vec::new(),
            heightmap: HeightmapState::NoDem,
            roads: RoadsState::NoOsm,
            old_roads: None,
            tree_index: trees::TreeIndex::default(),
            rock_index: trees::TreeIndex::default(),
            roads_job: None,
            roads_stopping: None,
            roads_due: false,
            roads_edits: None,
            roads_settings,
            roads_before_agent: None,
            #[cfg(test)]
            road_starts: 0,
            roads_progress: progress::RoadProgress::default(),
            catalog: None,
            catalog_job: None,
            browser: models::Browser::default(),
            mods: mods::Mods::default(),
            catalog_tools: naves_core::prefs::ToolPaths::default(),
            edit: edit::EditState::None,
            drawing: edit::tools::Drawing::default(),
            agent_client: None,
            agents_stopping: Vec::new(),
            chat: conversation::Conversation::default(),
            carry: None,
            chat_ui: agent_panel::ChatUi::default(),
            chat_highlight: None,
            files_seen: None,
            agent_problems: agent_chat::AgentProblems::default(),
            agent_ctx: None,
            #[cfg(test)]
            agent_fake: None,
            shape_drag: None,
            brush_drag: None,
            ground_drag: None,
            held: egui::Modifiers::NONE,
            place_yaw: 0.0,
            model_drag: None,
            built_drag: None,
            gizmo: edit::gizmo_tool::GizmoState::default(),
            last_shape: None,
            last_area_shape: None,
            last_line_shape: None,
            stage: naves_core::edits::Stage::default(),
            notice: None,
            no_3d_reason: None,
            no_3d_notice: None,
            agent_calls: None,
            agent_runtime: agent_runtime::AgentRuntime::default(),
            discovery_folder: None,
            search_path: std::env::var_os("PATH"),
            #[cfg(test)]
            discovery_tmp: None,
            agent: None,
            agent_error: None,
            pending: edit::tools::Pending::default(),
            hover: None,
            pointed: None,
            source_job: None,
            sources_read: 0,
            edit_problems: Vec::new(),
            road_problems: Vec::new(),
            road_warnings: Vec::new(),
            job: None,
            after_job: AfterJob::Nothing,
            preview_job: None,
            previewed: naves_core::edits::TerrainEdits::default(),
            preview_ready: None,
            terrain_serial: 0,
            serial_edits: naves_core::edits::TerrainEdits::default(),
            map_serial: 0,
            preview_serial: 0,
            roads_serial: 0,
            shaped: None,
            heightmap_inputs: inputs,
            map_rect: egui::Rect::NOTHING,
            preset_shown: None,
            #[cfg(test)]
            seen_events: Vec::new(),
            #[cfg(test)]
            seen_rect: egui::Rect::NOTHING,
            #[cfg(test)]
            seen_chat_rect: egui::Rect::NOTHING,
            #[cfg(test)]
            hovered_row: None,
            items_cache: None,
            #[cfg(test)]
            items_built: 0,
            #[cfg(test)]
            extra_items: Vec::new(),
            #[cfg(test)]
            palette_rows_laid_out: 0,
            #[cfg(test)]
            outlined_row: None,
            worker: None,
            build_progress: Vec::new(),
            build_replies: Vec::new(),
            osm: osm_import::OsmImportState::default(),
            missing: missing_inputs::MissingInputsState::default(),
            log: Vec::new(),
            road_stages: naves_export::generate::Stages::DEFAULT,
            locate_tools,
            locate_game,
            fetch: None,
            http: imagery::real_http(),
            user_catalog: imagery::user_catalog(),
            imagery_options: Vec::new(),
            imagery_options_error: None,
            fetch_from: String::new(),
            fetch_to: String::new(),
            own_imagery: OwnFile::default(),
            own_imagery_error: None,
        };
        app.refresh_imagery_options();
        app.reload_catalog();
        app.reload_heightmap();
        // a test never writes into the user's discovery folder
        #[cfg(test)]
        {
            let tmp = tempfile::tempdir().expect("a temporary folder");
            app.discovery_folder = Some(tmp.path().join("editors"));
            app.discovery_tmp = Some(tmp);
        }
        Ok(app)
    }

    /// Keeps the per-user settings in `path`: reads them now, applies them, and saves changes there. A damaged file is
    /// reported in the settings window and never overwritten.
    #[must_use]
    pub fn with_preferences(mut self, path: PathBuf) -> Self {
        match Preferences::load_with_notes(&path) {
            Ok((prefs, notes)) => {
                self.prefs = prefs;
                self.prefs_notes = notes;
            }
            Err(error) => self.prefs_error = Some(error.to_string()),
        }
        self.prefs_path = Some(path);
        self.apply_prefs();
        self.chat_ui = agent_panel::ChatUi::from_prefs(&self.prefs.agent);
        self.panel = stack::LayerPanel::from_prefs(&self.prefs.map);
        self
    }

    /// Starts or stops the editor's MCP server, keeps the choice in the settings and saves it. Switching off and
    /// on makes a new connection (a new token) and disconnects every client.
    pub fn set_agent_access(&mut self, ctx: &egui::Context, on: bool) {
        // a damaged settings file keeps agents out: nothing is read from it and nothing is written to it
        let on = on && self.prefs_error.is_none();
        if on != self.prefs.agent.editor_access && self.agent_client.is_some() {
            // the connection the agent started is gone, and agents do not start it again (spec 5.6)
            self.chat.push(conversation::Entry::Lost);
        }
        self.prefs.agent.editor_access = on;
        if let Some(calls) = &self.agent_calls {
            // before the server goes: its clients hear why
            calls.switched_off();
        }
        self.agent = None;
        self.agent_calls = None;
        if on {
            self.start_agent(ctx);
        } else {
            self.agent_error = None;
        }
        self.save_prefs();
    }

    /// Whether the editor opens the connection for agents when it starts: the setting is on and the settings file
    /// could be read (a damaged file means the defaults, and these must not switch access on).
    fn agent_wanted(&self) -> bool {
        self.prefs.agent.editor_access && self.prefs_error.is_none()
    }

    /// Opens the connection for agents; a failure is shown in the Agent tab and logged without secrets.
    fn start_agent(&mut self, ctx: &egui::Context) {
        self.agent_error = None;
        let started = self.agent_runtime.handle().and_then(|rt| {
            agent_server::AgentServer::start(
                &rt,
                ctx,
                self.form.dir(),
                self.discovery_folder.as_deref(),
            )
        });
        match started {
            Ok((server, calls)) => {
                self.agent = Some(server);
                self.agent_calls = Some(calls);
            }
            Err(reason) => {
                self.log.push(Line::Warning(format!(
                    "Could not open the connection for agents: {reason}"
                )));
                self.agent_error = Some(reason);
            }
        }
    }

    /// Takes the shortcuts of the settings.
    fn apply_prefs(&mut self) {
        let (bindings, notes) = shortcuts::Bindings::new(&self.prefs.shortcuts);
        self.bindings = bindings;
        self.binding_notes = notes;
    }

    /// Saves the settings after a change. Nothing is written without a path or over a damaged file.
    fn save_prefs(&mut self) {
        self.prefs_save_error = None;
        let Some(path) = &self.prefs_path else {
            return;
        };
        if self.prefs_error.is_some() {
            return;
        }
        // keys of the file that this version does not know stay as they are
        let known: Vec<&str> = shortcuts::SHORTCUTS.iter().map(|s| s.id).collect();
        self.prefs
            .shortcuts
            .retain(|id, _| !known.contains(&id.as_str()));
        self.prefs.shortcuts.extend(self.bindings.overrides());
        if let Err(error) = self.prefs.save(path) {
            self.prefs_save_error = Some(format!("Not saved: {error}"));
        }
        if self.prefs.tools != self.catalog_tools {
            self.reload_catalog();
        }
    }

    /// Looks for the agent CLIs in `path` instead of the process's `PATH` (for tests).
    #[cfg(test)]
    fn with_search_path(mut self, path: &Path) -> Self {
        self.search_path = Some(path.as_os_str().to_owned());
        self
    }

    /// Replaces the lookup of the tools' origins (for tests).
    #[cfg(test)]
    fn with_tool_origins(mut self, origins: fn(&ToolPaths) -> Vec<ToolOrigin>) -> Self {
        self.origins = origins;
        self
    }

    /// The window title.
    pub fn title(&self) -> String {
        format!("Náves – {}", self.form.project.name)
    }

    /// Generates the roads again, if the project lists OpenStreetMap files or has drawn ways.
    ///
    /// One generation runs at a time: one that runs is asked to stop, and the new one starts when it is over. What it
    /// still says is thrown away.
    fn reload_roads(&mut self) {
        self.stop_roads();
        self.roads_before_agent = None;
        self.roads_settings = roads_settings(&self.form.project);
        self.roads_progress = progress::RoadProgress::default();
        self.road_problems.clear();
        let old = self.boxed_roads();
        self.old_roads = None;
        let project = &self.form.project;
        if project.sources.dem.is_empty() {
            self.roads = RoadsState::NoDem;
            self.shaped = None;
            return;
        }
        if project.sources.osm.is_empty() && !self.has_way_edits() {
            self.roads = RoadsState::NoOsm;
            self.shaped = None;
            return;
        }
        self.roads = RoadsState::Generating;
        self.old_roads = old;
        self.roads_due = true;
        self.begin_roads();
    }

    /// Asks the generation that runs to stop, and takes back one that waits. The state of the roads stays.
    fn stop_roads(&mut self) {
        self.roads_due = false;
        if let Some(job) = self.roads_job.take() {
            job.stop();
            self.roads_stopping = Some(job);
        }
    }

    /// Starts the generation that is due, from the edits as they are now, unless it has to wait: for the end of the one
    /// before, or for the source layer (then it starts with it, so that the extract is read once).
    fn begin_roads(&mut self) {
        if !self.roads_due
            || self.roads_job.is_some()
            || self.roads_stopping.is_some()
            || matches!(self.edit, edit::EditState::Loading)
        {
            return;
        }
        self.roads_due = false;
        let read = self.sources_read;
        let source = self.edit.session_mut().map(|session| {
            session.dirty = false;
            (session.revision(), (*session.source).clone())
        });
        self.roads_edits = source
            .as_ref()
            .map(|(revision, source)| RoadsEdits::of(source, (read, *revision)));
        self.start_roads(source.map(|(_, source)| source));
    }

    /// Starts the generation anew when the edits it was made from are not those of the session any more: its result would
    /// be thrown away. An edit while no generation runs waits for Ctrl+R.
    fn restart_outdated_roads(&mut self) {
        let (Some(session), Some(edits)) = (self.edit.session(), self.roads_edits.as_mut()) else {
            return;
        };
        let now = (self.sources_read, session.revision());
        if self.roads_job.is_none() || edits.seen == now {
            return;
        }
        if edits.same(&session.source) {
            edits.seen = now;
            return;
        }
        self.stop_roads();
        self.roads_due = true;
        self.begin_roads();
    }

    fn start_roads(&mut self, source: Option<naves_export::generate::Source>) {
        #[cfg(test)]
        {
            self.road_starts += 1;
        }
        if let Some(source) = &source {
            self.note_terrain(&source.terrain);
        }
        self.roads_serial = self.terrain_serial;
        self.roads_progress = progress::RoadProgress::default();
        self.roads_job = Some(RoadJob::start(
            self.form.dir(),
            (self.locate_tools)(),
            source,
            self.road_stages,
        ));
    }

    /// Whether `edits/ways.toml` has way edits (a file that cannot be read counts, so that the build says why).
    fn has_way_edits(&self) -> bool {
        match &self.edit {
            edit::EditState::Ready(session) => !session.source.edits.ways.is_empty(),
            _ => !matches!(
                naves_core::edits::WayEdits::load(self.form.dir()),
                Ok(edits) if edits.ways.is_empty()
            ),
        }
    }

    /// Reads the source layer again; the session of the editor starts anew.
    fn reload_source(&mut self) {
        self.source_job = None;
        self.edit_problems.clear();
        if self.form.project.sources.dem.is_empty() {
            self.edit = edit::EditState::None;
            return;
        }
        self.edit = edit::EditState::Loading;
        self.source_job = Some(SourceJob::start(self.form.dir()));
    }

    /// Builds the roads again from the saved edits (Ctrl+R, F5).
    fn regenerate(&mut self) {
        if let Some(session) = self.edit.session_mut() {
            // they are in the generation that starts now or when the one before is over
            session.dirty = false;
        }
        self.reload_roads();
    }

    /// Makes an edit of the ways and saves it; a failure is written to the log.
    fn edit_way(
        &mut self,
        op: impl FnOnce(
            &mut naves_core::edits::WayEdits,
            &naves_export::generate::Source,
        ) -> Result<(), naves_core::edits::EditsError>,
    ) -> Result<(), String> {
        self.edit_snapshot(|snapshot, source| op(&mut snapshot.ways, source))
    }

    /// Makes an edit of the terrain and saves it; a failure is written to the log.
    pub(in crate::gui) fn edit_terrain(
        &mut self,
        op: impl FnOnce(
            &mut naves_core::edits::TerrainEdits,
            &naves_export::generate::Source,
        ) -> Result<(), naves_core::edits::EditsError>,
    ) -> Result<(), String> {
        self.edit_snapshot(|snapshot, source| op(&mut snapshot.terrain, source))
    }

    /// Makes an edit of the ground cover and saves it; a failure is written to the log.
    pub(in crate::gui) fn edit_ground(
        &mut self,
        op: impl FnOnce(
            &mut naves_core::edits::GroundEdits,
            &naves_export::generate::Source,
        ) -> Result<(), naves_core::edits::EditsError>,
    ) -> Result<(), String> {
        self.edit_snapshot(|snapshot, source| op(&mut snapshot.ground, source))
    }

    /// Makes an edit of the placed models, object edits and bridge replacements and saves it; a failure is written
    /// to the log. The first such edit of a project with an `edits/overrides.toml` moves its entries over.
    pub(in crate::gui) fn edit_objects<T>(
        &mut self,
        op: impl FnOnce(
            &mut naves_core::edits::ObjectEdits,
            &naves_export::generate::Source,
        ) -> Result<T, naves_core::edits::EditsError>,
    ) -> Result<T, String> {
        self.edit_snapshot(|snapshot, source| op(&mut snapshot.objects, source))
    }

    /// Deletes the placed model, object edit or bridge replacement `id`, and the shapes attached to it (the
    /// earthwork the build made for it): one edit, one undo step. A failure is written to the log.
    pub(in crate::gui) fn delete_object(&mut self, id: u64) -> Result<(), String> {
        use naves_core::edits::Attached;
        self.edit_snapshot(|snapshot, _| {
            snapshot.objects.delete(id)?;
            // the ids of the three kinds of entry are unique, so only one of them can have shapes
            snapshot.terrain.delete_attached_to(&Attached::Model(id));
            snapshot.terrain.delete_attached_to(&Attached::Bridge(id));
            Ok(())
        })
    }

    /// Makes an edit of all three edit files as one undo step; a failure is written to the log.
    pub(in crate::gui) fn edit_snapshot<T>(
        &mut self,
        op: impl FnOnce(
            &mut edit::Snapshot,
            &naves_export::generate::Source,
        ) -> Result<T, naves_core::edits::EditsError>,
    ) -> Result<T, String> {
        let dir = self.form.dir().to_path_buf();
        let Some(session) = self.edit.session_mut() else {
            // the reason is already a problem when the map data could not be read
            let text = match &self.edit {
                edit::EditState::Failed(error) => {
                    format!("The edit cannot be made: the map data could not be read: {error}")
                }
                _ => "The edit cannot be made: the map is not ready".to_string(),
            };
            self.log.push(Line::Warning(text.clone()));
            return Err(text);
        };
        let result = session.apply(&dir, op);
        self.edit_result(result)
    }

    /// Changes one property of the way `raw`: one edit, one undo step. A change that changes nothing is not an edit.
    fn change_way(&mut self, raw: i64, change: &edit::properties::WayChange) -> Result<(), String> {
        use naves_core::edits::{By, ElementId};
        let Some(session) = self.edit.session() else {
            return Err("The edit cannot be made: the map is not ready".to_string());
        };
        let (Some(way), Some(original), Some(id)) = (
            session.way(raw),
            session.original(raw),
            ElementId::from_raw(raw),
        ) else {
            return Err("The edit cannot be made: the road is not there any more".to_string());
        };
        if *change == edit::properties::WayChange::Reset {
            let own: Vec<ElementId> = way
                .nodes
                .iter()
                .filter_map(|&n| ElementId::from_raw(n))
                .collect();
            return self.edit_way(|edits, _| {
                edits.reset_way(id);
                // the nodes of the way go back too, unless another edited way lists them
                let used: std::collections::BTreeSet<ElementId> = edits
                    .ways
                    .iter()
                    .flat_map(|w| w.nodes.iter().copied())
                    .collect();
                edits
                    .nodes
                    .retain(|n| !own.contains(&n.id) || used.contains(&n.id));
                Ok(())
            });
        }
        let Some(tags) = edit::properties::changed_tags(&way.tags, change) else {
            return Ok(());
        };
        if tags == way.tags {
            return Ok(());
        }
        let original = original.clone();
        let nodes: Vec<ElementId> = way
            .nodes
            .iter()
            .filter_map(|&n| ElementId::from_raw(n))
            .collect();
        self.edit_way(|edits, _| edits.modify_way(&original, tags, nodes, By::User))
    }

    fn set_edit_problem(&mut self, text: String) {
        self.edit_problems = vec![problems::Problem {
            level: Some(levels::Level::Roads),
            ..problems::Problem::note(text)
        }];
    }

    fn undo(&mut self) {
        let dir = self.form.dir().to_path_buf();
        if let Some(session) = self.edit.session_mut() {
            let result = session.undo(&dir).map(|_| ());
            self.edit_result(result).ok(); // reported in the log
        }
    }

    fn redo(&mut self) {
        let dir = self.form.dir().to_path_buf();
        if let Some(session) = self.edit.session_mut() {
            let result = session.redo(&dir).map(|_| ());
            self.edit_result(result).ok(); // reported in the log
        }
    }

    /// Reports the end of an edit: a failure is written to the log, a change that took a selected road or shape away
    /// clears the selection.
    fn edit_result<T>(&mut self, result: Result<T, String>) -> Result<T, String> {
        match &result {
            Ok(_) => {
                self.edit_problems.clear();
                let written = self.edit.session_mut().map(edit::EditSession::take_written);
                if let Some(written) = written {
                    // a painted stroke, an undo or a redo of one: the map shows the ground as saved
                    if written.ground {
                        self.reload_ground();
                    }
                    // a file this write made good again has no row any more
                    self.agent_problems.files_written(written);
                }
                // a road that is gone (taken back, joined away, deleted) is no longer selected
                let gone = match self.selection.as_ref().and_then(|s| s.target.as_ref()) {
                    Some(edit::hit::Target::Way(way) | edit::hit::Target::Node { way, .. }) => {
                        self.edit.session().is_some_and(|s| s.way(*way).is_none())
                    }
                    Some(edit::hit::Target::Shape(id)) => self
                        .edit
                        .session()
                        .is_some_and(|s| !s.source.terrain.shapes.iter().any(|x| x.id == *id)),
                    Some(edit::hit::Target::GroundArea(id)) => self
                        .edit
                        .session()
                        .is_some_and(|s| !s.source.ground.areas.iter().any(|a| a.id == *id)),
                    Some(edit::hit::Target::Model(id)) => self
                        .edit
                        .session()
                        .is_some_and(|s| !s.source.objects.models.iter().any(|m| m.id == *id)),
                    // a built object and a span stay selected after an edit: their properties offer Reset
                    Some(edit::hit::Target::Built(_) | edit::hit::Target::Span(_)) | None => false,
                };
                if gone {
                    self.selection = None;
                }
            }
            Err(text) => {
                self.log.push(Line::Warning(text.clone()));
                if self
                    .edit
                    .session_mut()
                    .is_some_and(edit::EditSession::take_outside_change)
                {
                    // the files are read again; that clears the problems, so the reason is set after it
                    self.reload_source();
                }
                self.set_edit_problem(text.clone());
            }
        }
        result
    }

    fn reload_heightmap(&mut self) {
        self.views.reset_all();
        self.selection = None;
        self.reload_source();
        self.reload_roads();
        // the map may have another size or another place now
        self.old_roads = None;
        if self.form.project.sources.dem.is_empty() {
            self.heightmap = HeightmapState::NoDem;
            self.job = None;
            self.after_job = AfterJob::Nothing;
        } else {
            self.heightmap = HeightmapState::Loading;
            if self.job.is_some() {
                // One job at a time: the next one starts when this one ends, with what is saved by then.
                self.after_job = AfterJob::Heightmap;
            } else {
                self.job = Some(HeightmapJob::start(self.form.dir()));
            }
        }
    }

    /// Takes in a new copy of the OSM data: the ways for editing, the roads and the ground surfaces are made
    /// again; the elevation files and the imagery are not read again.
    fn reload_osm_data(&mut self) {
        self.selection = None;
        self.reload_source();
        self.reload_roads();
        match &self.heightmap {
            HeightmapState::Ready(old) if self.job.is_none() => {
                self.job = Some(HeightmapJob::start_surfaces(
                    self.form.dir(),
                    Arc::clone(old),
                ));
            }
            _ => self.reload_heightmap(),
        }
    }

    /// Decides the ground surfaces again from `edits/ground.toml` as saved on disk, keeping the heightmap and the
    /// imagery: what a painted stroke changes. While a job runs (it may have read the file before this save) the
    /// ground is decided again when it ends.
    pub(in crate::gui) fn reload_ground(&mut self) {
        if self.job.is_some() {
            if self.after_job == AfterJob::Nothing {
                self.after_job = AfterJob::Ground;
            }
        } else if let HeightmapState::Ready(old) = &self.heightmap {
            self.job = Some(HeightmapJob::start_surfaces(
                self.form.dir(),
                Arc::clone(old),
            ));
        }
    }

    /// Saves changed settings; only what the heightmap depends on makes it load again.
    fn settings_changed(&mut self) {
        if self.form.commit() {
            self.agent_problems.project_saved();
            // a setting can change how the map looks (the imagery brightness) without changing its data
            self.generation += 1;
            self.views.invalidate_all();
            self.refresh_imagery_options();
            let inputs = heightmap_inputs(&self.form.project);
            if inputs != self.heightmap_inputs {
                self.heightmap_inputs = inputs;
                self.reload_heightmap();
            } else if roads_settings(&self.form.project) != self.roads_settings {
                self.regenerate();
            }
        }
    }

    /// Reads the game's road pieces and all its models in the background.
    fn reload_catalog(&mut self) {
        self.catalog_tools = self.prefs.tools.clone();
        self.catalog = None;
        self.catalog_job = Some(CatalogJob::start((self.locate_tools)()));
        self.reload_models();
    }

    fn poll_catalog(&mut self) {
        let Some(result) = self.catalog_job.as_ref().and_then(CatalogJob::poll) else {
            return;
        };
        self.catalog_job = None;
        // A catalogue that cannot be read leaves the models out; the Roads panel already says which tool is missing.
        self.catalog = result.ok().map(Arc::new);
        self.browser.relist(self.catalog.as_deref());
    }

    /// The items of the game's road catalogue: pieces, junctions and bridges. None until it is read. The other
    /// models are not items of a level: see [`models`].
    fn models(&self) -> Vec<palette::PaletteItem> {
        self.browser.road_items().to_vec()
    }

    /// Takes in what the roads job reported: the stage it is at, then the roads or why there are none.
    fn poll_roads(&mut self) {
        if self.roads_stopping.as_ref().is_some_and(RoadJob::is_over) {
            self.roads_stopping = None;
        }
        self.begin_roads();
        while let Some(msg) = self.roads_job.as_ref().and_then(RoadJob::poll) {
            self.roads = match msg {
                RoadsMsg::Progress(line) => {
                    self.roads_progress.note(&line);
                    continue;
                }
                RoadsMsg::Ready(generated, trees, rocks) => {
                    self.tree_index = trees;
                    self.rock_index = rocks;
                    self.road_problems = levels::roads::problems(&generated);
                    self.take_in_road_warnings(&generated.warnings);
                    // the 3D view shows the terrain the roads shaped; the serial says which edits it was made from
                    self.shaped = Some((Arc::new(generated.heightmap.clone()), self.roads_serial));
                    RoadsState::Ready(Arc::new(*generated))
                }
                RoadsMsg::ToolsMissing(error) => {
                    self.shaped = None;
                    RoadsState::ToolsMissing(error)
                }
                RoadsMsg::Failed(error) => {
                    self.shaped = None;
                    RoadsState::Failed(error)
                }
                // only a generation in `roads_stopping` is asked to stop
                RoadsMsg::Stopped => {
                    self.shaped = None;
                    RoadsState::Failed("the generation was stopped".to_string())
                }
            };
            self.roads_job = None;
            self.roads_before_agent = None;
            self.old_roads = None;
            self.generation += 1;
        }
    }

    /// The warnings of a new map: as problems, and in the log those that the map before did not have.
    fn take_in_road_warnings(&mut self, warnings: &[String]) {
        for warning in warnings {
            if !self.road_warnings.contains(warning) {
                self.log.push(Line::Warning(warning.clone()));
            }
        }
        self.road_warnings = warnings.to_vec();
        self.road_problems
            .extend(warnings.iter().cloned().map(problems::Problem::note));
    }

    fn poll_source(&mut self) {
        let Some(result) = self.source_job.as_ref().and_then(SourceJob::poll) else {
            return;
        };
        self.source_job = None;
        self.edit = match result {
            Ok(source) => {
                let mut session = edit::EditSession::new(source);
                self.sources_read += 1;
                session.watch(self.form.dir());
                self.mods.forget_problems();
                edit::EditState::Ready(Box::new(session))
            }
            Err(error) => {
                let text = format!("The map data for editing could not be read: {error}");
                self.log.push(Line::Warning(text.clone()));
                self.set_edit_problem(text);
                edit::EditState::Failed(error)
            }
        };
        // the roads that waited for the source; without one they read it themselves
        self.begin_roads();
    }

    /// Keeps the map's heights and the ground decided from them in step with the terrain edits of the session.
    fn poll_preview(&mut self) {
        if let Some(terrain) = self.edit.session().map(|s| s.source.terrain.clone()) {
            self.note_terrain(&terrain);
        }
        self.restart_outdated_roads();
        self.refit_roads();
        if let Some(result) = self.preview_job.as_ref().and_then(TerrainPreviewJob::poll) {
            self.preview_job = None;
            match result {
                Ok(preview) => self.preview_ready = Some(preview),
                Err(error) => self.log.push(Line::Warning(format!(
                    "The terrain preview failed: {error}"
                ))),
            }
        }
        let HeightmapState::Ready(data) = &mut self.heightmap else {
            self.preview_ready = None;
            return;
        };
        if let Some(preview) = self.preview_ready.take() {
            // a new MapData with the new heights, the ground decided from them and the same everything else: the
            // agent's host and the preview job may hold the old one, nobody has to wait for them
            self.map_serial = self.preview_serial;
            *data = Arc::new(worker::MapData {
                dem: Arc::clone(&data.dem),
                heightmap: Arc::new(preview.heightmap),
                surfaces: Arc::new(preview.surfaces),
                imagery: data.imagery.clone(),
                copy_problem: data.copy_problem.clone(),
                imagery_problem: data.imagery_problem.clone(),
            });
            self.generation += 1;
        }
        let Some(session) = self.edit.session() else {
            return;
        };
        if self.preview_job.is_some()
            || self.preview_ready.is_some()
            || session.source.terrain == self.previewed
        {
            return;
        }
        self.previewed = session.source.terrain.clone();
        self.preview_serial = self.terrain_serial;
        let way_ids = session.source.ways.ways.iter().map(|w| w.id).collect();
        self.preview_job = Some(TerrainPreviewJob::start(
            Arc::clone(data),
            self.previewed.clone(),
            self.form.project.clone(),
            self.form.dir().to_path_buf(),
            way_ids,
        ));
    }

    /// Counts a change of the terrain edits: the 3D view tells the terrains it has by the count.
    fn note_terrain(&mut self, terrain: &naves_core::edits::TerrainEdits) {
        if *terrain != self.serial_edits {
            self.serial_edits = terrain.clone();
            self.terrain_serial += 1;
        }
    }

    /// Fits the roads to the terrain again, in the background, when the edits changed since the roads were made.
    /// The old roads stay on the map until the new ones are there; one job runs at a time.
    fn refit_roads(&mut self) {
        if self.roads_serial >= self.terrain_serial
            || self.roads_job.is_some()
            || self.roads_stopping.is_some()
            || self.edit.session().is_none()
            || !matches!(self.roads, RoadsState::Ready(_))
        {
            return;
        }
        self.roads_due = true;
        self.begin_roads();
    }

    /// The merge warnings of a new map's imagery, and why it has no imagery at all: in the log, and as the merge
    /// problems (which they replace).
    fn take_in_imagery_warnings(&mut self, data: &worker::MapData) {
        self.merge_problems.clear();
        if let Some(imagery) = &data.imagery {
            self.log
                .extend(imagery.warnings.iter().cloned().map(Line::Warning));
            self.merge_problems.extend(
                imagery
                    .warnings
                    .iter()
                    .cloned()
                    .map(problems::Problem::note),
            );
        }
        if let Some(problem) = &data.imagery_problem {
            // the banner over the map says it too; the list keeps it next to the other problems of the sources
            self.log.push(Line::Warning(problem.clone()));
            self.merge_problems
                .push(problems::Problem::note(problem.clone()));
        }
    }

    fn poll_background(&mut self) {
        self.poll_fetch();
        self.poll_osm_import();
        self.poll_get_missing();
        self.poll_roads();
        self.poll_catalog();
        self.poll_mods();
        self.poll_models();
        self.poll_source();
        self.poll_preview();
        if let Some(result) = self.job.as_ref().and_then(HeightmapJob::poll) {
            let keeps_imagery = self.job.as_ref().is_some_and(HeightmapJob::keeps_imagery);
            self.job = None;
            let after = std::mem::take(&mut self.after_job);
            if after == AfterJob::Heightmap {
                // the new job reads the ground file as it is now as well
                self.job = Some(HeightmapJob::start(self.form.dir()));
            } else {
                self.heightmap = match result {
                    Ok(data) => {
                        // the job applied the saved edits; the preview starts anew from what the session holds
                        self.previewed = naves_core::edits::TerrainEdits::default();
                        self.map_serial = self.terrain_serial;
                        self.preview_serial = self.terrain_serial;
                        self.preview_job = None;
                        self.preview_ready = None;
                        // the same imagery as before (new surfaces after an import): its warnings are out already
                        if !keeps_imagery {
                            self.take_in_imagery_warnings(&data);
                        }
                        self.generation += 1;
                        HeightmapState::Ready(Arc::new(data))
                    }
                    Err(error) => HeightmapState::Failed(error),
                };
                if after == AfterJob::Ground {
                    self.reload_ground();
                }
            }
        }
        let mut answers: Vec<Result<BuildOutput, String>> = Vec::new();
        if let Some(worker) = self.worker.as_mut() {
            for msg in worker.poll() {
                match msg {
                    BuildMsg::Progress(line) => {
                        self.build_progress.push(line.clone());
                        self.log.push(Line::Info(line));
                    }
                    BuildMsg::Failed {
                        error,
                        needs_osm_copy,
                    } => {
                        self.osm.build_needs = needs_osm_copy;
                        answers.push(Err(error.clone()));
                        self.build_problems
                            .push(problems::Problem::note(error.clone()));
                        self.log.push(Line::Error(error));
                    }
                    BuildMsg::Done(output) => {
                        answers.push(Ok((*output).clone()));
                        let BuildOutput {
                            mod_dir,
                            mission_dir,
                            warnings,
                            bridges,
                            smoothing,
                            planning,
                            lots,
                            edits,
                            mods,
                            weather,
                        } = *output;
                        self.build_problems
                            .extend(warnings.iter().cloned().map(problems::Problem::note));
                        self.log.extend(warnings.into_iter().map(Line::Warning));
                        self.log.extend(bridges.into_iter().map(Line::Info));
                        self.log.extend(planning.into_iter().map(Line::Info));
                        self.log.extend(smoothing.into_iter().map(Line::Info));
                        self.log.extend(lots.into_iter().map(Line::Info));
                        self.log.extend(edits.into_iter().map(Line::Info));
                        self.log.extend(mods.into_iter().map(Line::Info));
                        self.log.extend(weather.into_iter().map(Line::Info));
                        self.log.push(Line::Result(format!(
                            "Mod: {}\nMission: {}",
                            mod_dir.display(),
                            mission_dir.display()
                        )));
                    }
                }
            }
            if worker.is_finished() {
                self.worker = None;
                if answers.is_empty() {
                    // the worker ended without a result (it panicked)
                    answers.push(Err("The build ended without a result".to_string()));
                }
            }
        }
        for result in answers {
            self.answer_builds(&result);
        }
    }

    fn building(&self) -> bool {
        self.worker.is_some()
    }

    /// What happens before every frame, drawn or not: finished background work is taken in and the agent's calls
    /// are answered. eframe runs this (`App::logic`) also while the window is hidden, minimised or occluded, when
    /// no frame is drawn; `show` is not run then.
    pub(super) fn tick(&mut self) {
        self.poll_background();
        self.answer_agent();
        self.poll_agent_chat();
        self.drop_given_up_work();
        // a stopped agent is let go once its session task ended; the runtime must not be closed with one alive
        crate::agent::client::Stopping::prune(&mut self.agents_stopping);
    }

    /// Whether something runs that the window must be repainted for to see it end.
    fn busy(&self) -> bool {
        self.building()
            || self.job.is_some()
            || self.fetch.is_some()
            || self.osm.job.is_some()
            || self.get_missing_running()
            || self.preview_job.is_some()
            || self.roads_job.is_some()
            || self.roads_stopping.is_some()
            || self.source_job.is_some()
            || self.browser.is_loading()
            || self.mods.is_listing()
    }

    /// Draws the whole window into `ui`.
    ///
    /// The panels are added outermost first: the chat panel stands outside the panel of its side, and in a window
    /// too narrow for the map it takes that panel's place instead (`layout::slot_for`).
    pub fn show(&mut self, ui: &mut egui::Ui) {
        self.items_cache = None;
        // the place a row of the chat points at is drawn in this frame only: the view sets it again while the
        // pointer is on a row
        self.chat_highlight = None;
        self.apply_look(ui.ctx());
        self.refresh_problems();
        self.keyboard(ui.ctx());
        // the field of the chat says in this frame whether it takes the keyboard; while it is not drawn (a panel
        // that is closed, a place that shows its neighbour) no key of it is the field's
        self.chat_ui.field_focused = false;
        let window = ui.max_rect().size();
        let fold = layout::fold_for(window);
        let left_folded = fold.left && !self.left_open;
        let shared = self.chat_ui.open
            && layout::slot_for(window.x, left_folded, self.chat_ui.width) == layout::Slot::Shared;
        egui::Panel::bottom("build")
            .resizable(!fold.dock)
            .default_size(if fold.dock { 40.0 } else { 150.0 })
            .frame(theme::panel_frame(ui.visuals()).inner_margin(10.0))
            .show(ui, |ui| {
                dock::tab_row(ui, dock::TABS, self);
                if !fold.dock {
                    ui.add_space(4.0);
                    if let Some(tab) = dock::TABS.iter().find(|t| t.id == self.dock) {
                        (tab.show)(self, ui);
                    }
                }
            });
        self.side_panels(ui, window, left_folded, shared);
        egui::CentralPanel::default()
            .frame(theme::ground_frame(ui.visuals()))
            .show(ui, |ui| self.middle(ui));
        if self.help_open {
            self.help_ui(ui.ctx());
        }
        prefs_window::show(self, ui.ctx());
        let mut provider = command_palette::Provider::new(self);
        if let Some(command) = self.command_palette.show(ui.ctx(), &mut provider) {
            command_palette::run(self, &command);
        }
    }

    /// The chat panel, the level panel and the rail on the left, and the stack on the right.
    ///
    /// The chat panel is added before the panel of its side, so that it is the outer one.
    fn side_panels(
        &mut self,
        ui: &mut egui::Ui,
        window: egui::Vec2,
        left_folded: bool,
        shared: bool,
    ) {
        let chat_left = self.chat_ui.side == PanelSide::Left;
        if self.chat_ui.open && !shared {
            agent_panel::show(self, ui, window.x);
        }
        let left_shared = shared && chat_left;
        let left_width = if left_shared && agent_panel::shows_the_chat(self) {
            layout::shared_width(window.x, left_folded, self.chat_ui.width)
        } else {
            SETTINGS_WIDTH
        };
        if left_folded && !left_shared {
            egui::Panel::left("settings-strip")
                .resizable(false)
                .exact_size(LEFT_STRIP_WIDTH)
                .frame(theme::panel_frame(ui.visuals()))
                .show(ui, |ui| {
                    if ui
                        .button("›")
                        .on_hover_text("Open the panel of this level")
                        .clicked()
                    {
                        self.left_open = true;
                    }
                });
        } else {
            egui::Panel::left("settings")
                .resizable(false)
                .exact_size(left_width)
                .frame(theme::panel_frame(ui.visuals()).inner_margin(12.0))
                .show(ui, |ui| self.slot(ui, PanelSide::Left, left_shared));
        }
        if self.has_rail() {
            egui::Panel::left("rail")
                .resizable(false)
                .exact_size(rail::RAIL_WIDTH)
                .frame(theme::panel_frame(ui.visuals()))
                .show(ui, |ui| rail::rail_ui(self, ui));
        }
        let right_shared = shared && !chat_left;
        let right_width = if right_shared && agent_panel::shows_the_chat(self) {
            layout::shared_width(window.x, left_folded, self.chat_ui.width)
        } else {
            RIGHT_WIDTH
        };
        egui::Panel::right("stack")
            .resizable(false)
            .exact_size(right_width)
            .frame(theme::panel_frame(ui.visuals()).inner_margin(12.0))
            .show(ui, |ui| self.slot(ui, PanelSide::Right, right_shared));
    }

    /// One place of a side: the two tabs when the chat shares it, then what the tabs picked.
    fn slot(&mut self, ui: &mut egui::Ui, side: PanelSide, shared: bool) {
        if shared {
            agent_panel::slot_tabs(self, ui, side);
            ui.add_space(4.0);
        }
        if shared && agent_panel::shows_the_chat(self) {
            agent_panel::inside(self, ui);
            return;
        }
        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| match side {
                PanelSide::Left => self.left_panel(ui),
                PanelSide::Right => {
                    stack::stack_ui(self, ui);
                    self.selected_section(ui);
                }
            });
    }

    /// The interface scale and the animation time of the settings.
    fn apply_look(&self, ctx: &egui::Context) {
        if ctx.options(|o| o.theme_preference) != theme::preference(self.prefs.map.theme) {
            theme::set_choice(ctx, self.prefs.map.theme);
        }
        let scale = self.prefs.map.interface_scale;
        if (ctx.zoom_factor() - scale).abs() > f32::EPSILON {
            ctx.set_zoom_factor(scale);
        }
        let time = if self.prefs.map.no_unfold_animation {
            0.0
        } else {
            egui::Style::default().animation_time
        };
        if (ctx.global_style().animation_time - time).abs() > f32::EPSILON {
            ctx.global_style_mut(|s| s.animation_time = time);
        }
    }

    /// Collects the problems of all sources into the list; the cursor stays where it is when it can.
    fn refresh_problems(&mut self) {
        let mut rows: Vec<problems::Problem> = self.build_problems.clone();
        rows.extend(self.merge_problems.iter().cloned());
        // a build warns about the same things as the roads of the editor: each is listed once
        for problem in &self.road_problems {
            if !self.build_problems.contains(problem) {
                rows.push(problem.clone());
            }
        }
        rows.extend(self.edit_problems.iter().cloned());
        rows.extend(self.agent_problems.rows());
        rows.extend(self.mod_problems());
        // a level that could not be generated is seen from every level, not only in its own panel: the problem
        // belongs to no level, so the list shows it wherever you are
        if let HeightmapState::Failed(error) = &self.heightmap {
            rows.push(problems::Problem::note(format!(
                "The terrain could not be read: {error}"
            )));
        }
        if let RoadsState::Failed(error) | RoadsState::ToolsMissing(error) = &self.roads {
            rows.push(problems::Problem::note(format!(
                "The roads and objects could not be generated: {error}"
            )));
        }
        if let Some(error) = &self.form.error {
            rows.push(problems::Problem::note(format!("Not saved: {error}")));
        }
        if self.problems.rows != rows {
            self.problems.rows = rows;
            self.problems.cursor = self
                .problems
                .cursor
                .filter(|c| *c < self.problems.rows.len());
        }
    }

    /// Goes to a problem: the map is centred on it, at the zoom it has, when the problem has a position.
    fn go_to_problem(&mut self, index: usize) {
        self.problems.cursor = Some(index);
        let Some(at) = self.problems.rows.get(index).and_then(|p| p.at) else {
            return;
        };
        self.go_to_place(at);
    }

    /// Puts the view on `at`, at the zoom it has, without changing the level: what a click on the row of a list of
    /// places does.
    pub(in crate::gui) fn go_to_place(&mut self, at: viewport::WorldPoint) {
        if !matches!(self.heightmap, HeightmapState::Ready(_)) {
            return;
        }
        let span = self
            .views
            .active()
            .focus()
            .map_or_else(|| self.form.project.map_size_m(), |f| f.span_m);
        self.views.active_mut().set_focus(viewport::ViewFocus {
            center: at,
            span_m: span,
        });
    }

    /// Runs the action of the key pressed in this frame, if it can be done.
    fn keyboard(&mut self, ctx: &egui::Context) {
        if self.prefs_window.is_some() {
            return; // the window listens to the keys itself
        }
        if self.command_palette.is_open() {
            return; // the palette owns the keyboard while it is open
        }
        let typing = shortcuts::typing(ctx);
        // the chat's own field has keys of its own while the cursor is in it
        let typing_in_chat = self.chat_ui.open && self.chat_ui.field_focused;
        let level = self.panel.active;
        if let Some(action) =
            ctx.input(|i| shortcuts::action_for(i, &self.bindings, level, typing, typing_in_chat))
            && shortcuts::action_exists(action, self)
        {
            self.run_action(action);
        }
        if !typing && ctx.input(|i| i.key_pressed(egui::Key::Backspace)) {
            edit::tools::take_point_back(self);
        }
        self.move_view(ctx, typing, level);
    }

    /// Moves the active view by the movement keys that are held down, every frame.
    fn move_view(&mut self, ctx: &egui::Context, typing: bool, level: levels::Level) {
        let Some(movement) =
            ctx.input(|i| shortcuts::held_movement(i, &self.bindings, level, typing))
        else {
            return;
        };
        ctx.request_repaint();
        let view = self.views.active_mut();
        // a view with a camera flies by itself
        if view.fly(&movement) {
            return;
        }
        let Some(focus) = view.focus() else {
            return;
        };
        view.set_focus(viewport::ViewFocus {
            center: viewport::WorldPoint {
                x: focus.center.x + movement.pan.0 * focus.span_m,
                y: focus.center.y + movement.pan.1 * focus.span_m,
            },
            span_m: focus.span_m * movement.zoom,
        });
    }

    /// Does what a key (or a click that stands for one) asks for.
    fn run_action(&mut self, action: shortcuts::Action) {
        use shortcuts::Action;
        match action {
            Action::Level(level) => self.activate(level),
            Action::HideLevel => {
                let level = self.panel.active;
                if !self.panel.hidden.remove(&level) {
                    self.panel.hidden.insert(level);
                }
            }
            Action::ShowOthersInFull => {
                self.panel.show_others_in_full = !self.panel.show_others_in_full;
            }
            // Shift+R on the Terrain level: the ramp is a shape, drawn with Line
            Action::Tool(shortcuts::ToolId::RAMP) => {
                self.pick_shape(naves_core::edits::ShapeKind::Ramp);
            }
            Action::EarthworkShape => self.pick_last_shape(),
            Action::BrushSmaller
            | Action::BrushLarger
            | Action::BrushWeaker
            | Action::BrushStronger => self.brush_change(action),
            Action::Tool(tool) => {
                // V and C draw a shape on a level that has no Area or Line of its own
                if let Some(kind) = self.shape_for_tool(tool) {
                    self.pick_shape(kind);
                } else {
                    self.tool = tool;
                    edit::tools::sync(self);
                }
            }
            Action::SearchItems => self.palette.focus_search = true,
            Action::Settings => self.open_settings(),
            Action::AgentChat => self.toggle_chat(),
            Action::AgentMove => self.move_chat(),
            Action::CommandPalette => self.command_palette.toggle(),
            Action::Cancel => {
                self.notice = None;
                self.no_3d_notice = None;
                if self.help_open {
                    self.help_open = false;
                } else if edit::tools::cancel(self) {
                    // the line or the drag is dropped; the tool stays
                } else {
                    let had_item_level = self.item_level.take().is_some();
                    if self.tool != shortcuts::ToolId::SELECT {
                        self.tool = shortcuts::ToolId::SELECT;
                    } else if !had_item_level {
                        self.selection = None;
                    }
                }
            }
            Action::FrameSelection => self.frame_selection(),
            Action::FrameMap => self.show_whole_map(),
            Action::NextProblem | Action::PreviousProblem => {
                let level = self.panel.active;
                let forward = action == Action::NextProblem;
                let list = &mut self.problems;
                let found = if forward {
                    list.next(level)
                } else {
                    list.previous(level)
                };
                if found.is_some()
                    && let Some(index) = self.problems.cursor
                {
                    self.go_to_problem(index);
                }
            }
            Action::Build => {
                if let Err(error) = self.start_build() {
                    self.log.push(Line::Warning(error));
                }
            }
            Action::Undo => {
                // while a line is being drawn Ctrl+Z takes its last point back and saves nothing
                if !edit::tools::take_point_back(self) {
                    self.undo();
                }
            }
            Action::Finish => edit::tools::finish_drawing(self),
            Action::Delete => self.delete_selection(),
            Action::Duplicate => self.duplicate_selection(),
            Action::WorldAxes => self.switch_axes(),
            Action::FollowGround => self.follow_ground(),
            Action::Redo => self.redo(),
            Action::Regenerate => self.regenerate(),
            Action::Help => self.help_open = !self.help_open,
            Action::SwitchView => {
                self.no_3d_notice = (!self.views.can_switch())
                    .then(|| self.no_3d_reason.clone())
                    .flatten();
                self.views.switch();
            }
            // the other actions do not exist yet, see `shortcuts::action_exists`
            _ => {}
        }
    }

    /// Makes a level the one you work on. A hidden level is shown again.
    fn activate(&mut self, level: levels::Level) {
        if self.panel.active != level {
            self.notice = None;
            self.tool = shortcuts::ToolId::SELECT;
            self.item = None;
            self.item_level = None;
        }
        self.panel.active = level;
        self.panel.hidden.remove(&level);
    }

    fn open_settings(&mut self) {
        if self.prefs_window.is_none() {
            self.prefs_window = Some(prefs_window::PrefsWindow::default());
        }
    }

    /// Opens or closes the chat panel and keeps the choice. Opening puts the cursor in the field, and a place
    /// the panel has to share with its neighbour shows the chat.
    fn toggle_chat(&mut self) {
        self.chat_ui.open = !self.chat_ui.open;
        self.chat_ui.focus_field = self.chat_ui.open;
        // the panel starts the agent with each opening, not with the first message
        self.chat_ui.auto_started = false;
        self.chat_ui.shared_tab = if self.chat_ui.open {
            agent_panel::SharedTab::Agent
        } else {
            agent_panel::SharedTab::Neighbour
        };
        self.prefs.agent.panel_open = self.chat_ui.open;
        self.save_prefs();
    }

    /// Moves the chat panel to the other side of the window and keeps the side.
    fn move_chat(&mut self) {
        self.chat_ui.side = match self.chat_ui.side {
            PanelSide::Left => PanelSide::Right,
            PanelSide::Right => PanelSide::Left,
        };
        self.prefs.agent.panel = self.chat_ui.side;
        self.save_prefs();
    }

    /// Starts a build.
    ///
    /// # Errors
    ///
    /// The reason, in words: a build or an import runs, or the settings hold an error.
    fn start_build(&mut self) -> Result<(), String> {
        if self.building() {
            return Err("A build is already running".to_string());
        }
        if let Some(error) = &self.form.error {
            return Err(error.clone());
        }
        if self.osm.job.is_some() {
            return Err("An import is running; wait for it to end".to_string());
        }
        if self.get_missing_running() {
            return Err("A fetch of the missing data is running; wait for it to end".to_string());
        }
        self.osm.build_needs = false;
        self.log.clear();
        // the new log says again what the next map warns about
        self.road_warnings.clear();
        self.build_problems.clear();
        self.build_progress.clear();
        self.log.push(Line::Info("Starting the build".to_string()));
        self.worker = Some(BuildWorker::start(self.form.dir(), (self.locate_tools)()));
        Ok(())
    }

    /// The sheet of the shortcuts that work in the active level.
    fn help_ui(&mut self, ctx: &egui::Context) {
        let level = self.panel.active;
        let rows = shortcuts::sheet(self, level);
        let mut open = true;
        egui::Window::new("Keyboard shortcuts")
            .open(&mut open)
            .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
            .frame(
                egui::Frame::window(&ctx.global_style())
                    .shadow(egui::Shadow::NONE)
                    .stroke(egui::Stroke::new(
                        1.5,
                        ctx.global_style().visuals.text_color(),
                    )),
            )
            .collapsible(false)
            .resizable(false)
            .show(ctx, |ui| {
                egui::Grid::new("shortcut-sheet")
                    .num_columns(2)
                    .spacing([16.0, 4.0])
                    .show(ui, |ui| {
                        for (label, key) in rows {
                            ui.label(label);
                            ui.label(key);
                            ui.end_row();
                        }
                    });
            });
        self.help_open = open;
    }

    /// The panel of the active level: its head, the items it can place, what the level has to say, then the
    /// earthwork shapes, folded.
    fn left_panel(&mut self, ui: &mut egui::Ui) {
        let Some(def) = self.levels.iter().find(|d| d.level == self.panel.active) else {
            return;
        };
        let (level, panel) = (def.level, def.panel);
        section::level_head(self, ui);
        ui.add_space(4.0);
        // nothing is placed on the project itself
        if level == levels::Level::Project {
            panel(self, ui);
            return;
        }
        let all = self.items();
        let fits = |i: &&palette::PaletteItem| i.fits.contains(&level);
        let shapes = all
            .iter()
            .filter(fits)
            .filter(|i| i.group == edit::earthwork::GROUP)
            .count();
        if self.lists_models(level)
            || all
                .iter()
                .filter(fits)
                .any(|i| i.group != edit::earthwork::GROUP)
        {
            let count = match self.found(level).listed {
                1 => "1 item".to_owned(),
                n => format!("{n} items"),
            };
            section::section(ui, "items", "Items", Some(&count), true, |ui| {
                palette::palette_ui(self, ui);
            });
        }
        panel(self, ui);
        if shapes > 0 {
            let count = shapes.to_string();
            section::section(
                ui,
                "earthwork-shapes",
                "Earthwork shapes",
                Some(&count),
                false,
                |ui| palette::earthwork_ui(self, ui),
            );
        }
    }

    /// Whether the active level has this tool: Select when it can pick, or one of its own.
    fn has_tool(&self, tool: shortcuts::ToolId) -> bool {
        self.rail_tools().iter().any(|(t, _)| *t == tool)
    }

    /// Whether the active level shows the items panel.
    fn has_palette(&self) -> bool {
        // the earthwork shapes fit every built level
        self.levels.iter().any(|d| d.level == self.panel.active)
    }

    /// The tools Place brings to a level that is not Objects, while a model is picked in the list: the active level
    /// keeps its own keys (on Roads T stays Join).
    fn place_tools(&self) -> &'static [levels::ToolDef] {
        let on_objects = self.panel.active == levels::Level::Objects
            || self.item_level == Some(levels::Level::Objects);
        if self.picked_model().is_some() && !on_objects {
            levels::objects::PLACE_TOOLS
        } else {
            &[]
        }
    }

    /// The band, the view and the status line.
    fn middle(&mut self, ui: &mut egui::Ui) {
        let full = ui.available_rect_before_wrap();
        let band =
            egui::Rect::from_min_size(full.min, egui::vec2(full.width().max(0.0), BAND_HEIGHT));
        ui.painter()
            .rect_filled(band, 0.0, self.panel.band_colour());
        let status_h = STATUS_HEIGHT.min((full.height() - BAND_HEIGHT).max(0.0));
        let status =
            egui::Rect::from_min_max(egui::pos2(full.min.x, full.max.y - status_h), full.max);
        let map = egui::Rect::from_min_max(
            egui::pos2(full.min.x, band.max.y),
            egui::pos2(full.max.x, status.min.y.max(band.max.y)),
        );
        ui.scope_builder(egui::UiBuilder::new().max_rect(map), |ui| self.map_ui(ui));
        let brush_text = self.notice.is_none().then(|| self.brush_status()).flatten();
        // the ground brush has no stage, so it is no part of `staged` below
        let ground_text = (brush_text.is_none() && self.notice.is_none())
            .then(|| self.ground_status())
            .flatten();
        // the brush and Place say what they would do now, more than the tool of the level can say in one word
        let place_text = (brush_text.is_none() && ground_text.is_none() && self.notice.is_none())
            .then(|| self.place_status())
            .flatten();
        let gizmo_text = self.notice.is_none().then(|| self.gizmo_status()).flatten();
        let no_3d = self.no_3d_notice.clone().map(std::borrow::Cow::Owned);
        let text = no_3d
            .or(brush_text.clone())
            .or(ground_text)
            .or(place_text)
            .or(gizmo_text)
            .unwrap_or(std::borrow::Cow::Borrowed(self.status_text()));
        let staged = brush_text.is_some() || self.active_shape().is_some();
        let edited = self.edit.session().is_some_and(|s| s.dirty);
        if staged {
            // the switch has the right end of the line to itself, whatever the text on the left says
            let layout = egui::Layout::right_to_left(egui::Align::Center);
            ui.scope_builder(
                egui::UiBuilder::new().max_rect(status).layout(layout),
                |ui| {
                    ui.add_space(8.0);
                    edit::stage::stage_switch(self, ui);
                },
            );
        }
        // the text stops where the switch starts
        let mut text_rect = status;
        if staged {
            text_rect.max.x = (status.max.x - STAGE_SWITCH_WIDTH).max(status.min.x);
        }
        ui.scope_builder(egui::UiBuilder::new().max_rect(text_rect), |ui| {
            ui.set_clip_rect(ui.clip_rect().intersect(text_rect));
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                ui.add_space(8.0);
                ui.add(egui::Label::new(text.as_ref()).truncate().selectable(false));
                if edited {
                    ui.add_space(12.0);
                    let notice = ui.visuals().warn_fg_color;
                    ui.add(
                        egui::Label::new(RichText::new(EDITED_NOTICE).color(notice))
                            .selectable(false),
                    );
                }
            });
        });
    }

    /// The project's own settings, in six sections: where the map lies, its size, what is built besides the roads, the
    /// satellite imagery, the source files and the mods.
    fn settings_ui(&mut self, ui: &mut egui::Ui) {
        if let Some(error) = &self.form.error {
            // above the sections, so that it is seen whichever field it is about
            ui.colored_label(problem(ui.visuals()), format!("▲ Not saved: {error}"));
            ui.add_space(4.0);
        }
        let p = &mut self.form.project;
        let changed = place_section(ui, p) | map_size_section(ui, p) | features_section(ui, p);
        if changed {
            self.settings_changed();
        }
        self.imagery_settings_section(ui);
        self.sources_section(ui);
        self.mods_section(ui);
    }

    /// Level 0's satellite imagery: the brightness, then the files and what can be fetched.
    fn imagery_settings_section(&mut self, ui: &mut egui::Ui) {
        let imagery = section::files_text(self.form.project.sources.imagery.len());
        section::section(
            ui,
            "project-imagery",
            "Satellite imagery",
            Some(&imagery),
            true,
            |ui| {
                let mut brighter = false;
                settings_grid(ui, "settings-imagery", |ui| {
                    brighter = field(ui, "Brightness", |ui| {
                        ui.add(
                            egui::DragValue::new(&mut self.form.project.imagery.brightness)
                                .speed(0.01)
                                .range(0.25..=4.0),
                        )
                    });
                });
                if brighter {
                    self.settings_changed();
                }
                ui.add_space(8.0);
                self.imagery_section(ui);
            },
        );
    }

    /// Level 0's source files, with the import of the OpenStreetMap data under its files.
    fn sources_section(&mut self, ui: &mut egui::Ui) {
        let sources = self.form.project.sources.clone();
        let count = sources.dem.len()
            + sources.land_cover.len()
            + sources.tree_cover.len()
            + sources.osm.len();
        let count = section::files_text(count);
        section::section(ui, "project-sources", "Sources", Some(&count), true, |ui| {
            self.missing_inputs_ui(ui);
            ui.add_space(8.0);
            section::source_group(ui, "Elevation", &sources.dem, NO_DEM);
            ui.add_space(8.0);
            section::source_group(ui, "Land cover", &sources.land_cover, "None.");
            ui.add_space(8.0);
            tree_cover_files_ui(ui, &sources.tree_cover);
            ui.add_space(8.0);
            section::source_group(ui, "OpenStreetMap", &sources.osm, "None.");
            ui.add_space(4.0);
            if sources.osm.is_empty() {
                self.osm_fetch_ui(ui);
            } else {
                self.osm_import_ui(ui, osm_import::ImportPlace::Settings);
            }
            ground_without_files_ui(ui, &sources.land_cover, &sources.osm);
        });
    }

    fn build_ui(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            let can_build = !self.building() && self.form.error.is_none();
            let button = egui::Button::new(
                RichText::new("Build")
                    .color(on_active(ui.visuals()))
                    .strong(),
            )
            .fill(active(ui.visuals()));
            if ui.add_enabled(can_build, button).clicked()
                && let Err(error) = self.start_build()
            {
                self.log.push(Line::Warning(error));
            }
            if self.building() {
                ui.spinner();
            }
        });
        if self.osm.build_needs {
            ui.add_space(4.0);
            self.osm_import_ui(ui, osm_import::ImportPlace::Build);
        }
        ui.add_space(4.0);
        egui::ScrollArea::vertical()
            .stick_to_bottom(true)
            .auto_shrink([false, false])
            .show(ui, |ui| {
                for line in &self.log {
                    match line {
                        Line::Info(text) => ui.label(RichText::new(text).monospace()),
                        Line::Warning(text) => ui.colored_label(
                            ui.style().visuals.warn_fg_color,
                            RichText::new(format!("Warning: {text}")).monospace(),
                        ),
                        Line::Error(text) => ui.colored_label(
                            problem(ui.visuals()),
                            RichText::new(format!("Failed: {text}")).monospace(),
                        ),
                        Line::Result(text) => {
                            ui.colored_label(active(ui.visuals()), RichText::new(text).monospace())
                        }
                    };
                }
            });
    }

    /// The generated roads, once they are there.
    fn generated_roads(&self) -> Option<Arc<naves_export::generate::Generated>> {
        match &self.roads {
            RoadsState::Ready(generated) => Some(Arc::clone(generated)),
            _ => None,
        }
    }

    /// The terrain the view shows. The 3D view knows its own, with the strokes the roads are not fitted to yet; for the
    /// map it is the newest there is: what the roads shaped, unless the map data has later edits.
    fn shown_heights(&self) -> Option<Arc<naves_core::heightmap::Heightmap>> {
        let HeightmapState::Ready(data) = &self.heightmap else {
            return None;
        };
        let of_the_view = self.views.active().shown_heights();
        of_the_view.or_else(|| {
            let shaped = self.shaped.as_ref();
            let newest = shaped.filter(|(_, generation)| *generation >= self.map_serial);
            let newest = newest.map(|(shaped, _)| shaped);
            Some(viewport::terrain::shaped_or(newest, &data.heightmap))
        })
    }

    /// The roads whose objects the 3D view shows: the generated ones, and those of the last build while they are
    /// generated again.
    fn boxed_roads(&self) -> Option<Arc<naves_export::generate::Generated>> {
        match &self.roads {
            RoadsState::Generating => self.old_roads.clone(),
            _ => self.generated_roads(),
        }
    }

    /// The layers to draw over the base map: the ones that are on, without those that need roads that are not
    /// there yet (they wait while the roads are being placed).
    fn drawn_layers(&self) -> Vec<viewport::VisibleLayer> {
        let roads = self.generated_roads().is_some();
        layers::visible(
            &self.panel,
            &self.levels,
            f32::from(self.prefs.map.fade_percent) / 100.0,
        )
        .into_iter()
        .filter(|l| roads || !levels::roads::needs_roads(l.layer))
        // the trees are marks of the overlay, not a picture of the view
        .filter(|l| l.layer != naves_core::render::MapLayer::Trees)
        .collect()
    }

    /// The map to show; [`None`] while there is none, and `ui` says why.
    fn map_data(&self, ui: &mut egui::Ui) -> Option<Arc<worker::MapData>> {
        match &self.heightmap {
            HeightmapState::Ready(data) => return Some(Arc::clone(data)),
            HeightmapState::NoDem => {
                ui.centered_and_justified(|ui| {
                    ui.label("Add elevation files to see the map.");
                });
            }
            HeightmapState::Loading => {
                ui.centered_and_justified(|ui| {
                    ui.spinner();
                });
            }
            HeightmapState::Failed(error) => {
                ui.colored_label(
                    problem(ui.visuals()),
                    format!("▲ The map cannot be drawn: {error}"),
                );
            }
        }
        None
    }

    fn map_ui(&mut self, ui: &mut egui::Ui) {
        let Some(data) = self.map_data(ui) else {
            return;
        };
        if let Some(why) = &data.copy_problem {
            self.osm_copy_banner(ui, why);
        }
        if let Some(why) = &data.imagery_problem {
            Self::imagery_banner(ui, why);
        }
        if self.panel.base == Overlay::Imagery && data.imagery.is_none() {
            ui.centered_and_justified(|ui| {
                ui.label(
                    "No imagery yet. List GeoTIFF files in sources.imagery in naves.toml, then reopen the project.",
                );
            });
            return;
        }
        let rect = ui.available_rect_before_wrap();
        let roads = self.generated_roads();
        let boxed = self.boxed_roads();
        let layers = self.drawn_layers();
        edit::tools::sync(self);
        self.held = ui.input(|i| i.modifiers);
        self.brush_wheel(ui);
        self.place_wheel(ui);
        let overlay = self.overlay_shapes();
        let stroke = self.stroke_preview();
        self.map_rect = rect;
        let models = self.browser.shared().ok();
        let gizmo = self.gizmo_offer();
        let frame = ViewFrame {
            data: &data,
            project: &self.form.project,
            base: self.panel.base,
            layers: &layers,
            roads: roads.as_deref(),
            objects: viewport::stand_ins::ObjectInputs {
                generated: boxed.as_ref(),
                roads: self.catalog.as_ref(),
                models: models.as_ref(),
                models_on: !self.prefs.map.plain_boxes,
                source: self
                    .edit
                    .session()
                    .map(|s| (&*s.source, (self.sources_read, s.revision()))),
                ghost: self.ghost(),
                shown: self.shown_objects(boxed.as_deref()),
            },
            invert_zoom: self.prefs.map.invert_zoom,
            overlay: &overlay,
            generation: self.generation,
            shaped: self.shaped.clone(),
            terrain_gen: self.map_serial,
            edits_gen: self.terrain_serial,
            stroke: stroke.as_ref(),
            gizmo: gizmo.as_ref(),
        };
        let events = self.views.active_mut().show(ui, rect, &frame);
        self.draw_markers(ui, rect);
        if gizmo.is_none() {
            // the gizmo marks the place itself
            self.draw_selection(ui, rect);
        }
        let pointed = self.pointed.clone();
        for event in &events {
            match *event {
                ViewEvent::Hover { at, ref on } => {
                    self.hover = Some(at);
                    self.pointed = Some(on.clone());
                }
                ViewEvent::Left => {
                    self.hover = None;
                    self.pointed = None;
                }
                _ => {}
            }
            self.route(event);
        }
        // what hangs at the pointer was drawn from where the pointer was: draw again where it is
        if self.tool == shortcuts::ToolId::ADD && self.pointed != pointed {
            ui.ctx().request_repaint();
            // why nothing could be placed is said of where the pointer was
            if self.picked_model().is_some() {
                self.notice = None;
            }
        }
        #[cfg(test)]
        {
            self.seen_events.extend(events);
            self.seen_rect = rect;
        }
        view_presets::overlay(self, ui, rect);
    }

    /// An event of the view goes to the tool in use; Select picks.
    fn route(&mut self, event: &ViewEvent) {
        if edit::gizmo_tool::event(self, event) {
            return;
        }
        if self.tool == shortcuts::ToolId::SELECT {
            if let ViewEvent::Click {
                at,
                modifiers,
                ref on,
            } = *event
            {
                self.select(at, on, modifiers);
            }
            return;
        }
        // against the sky there is only the object, which is something for Place alone
        if let ViewEvent::Click { on, .. }
        | ViewEvent::SecondaryClick { on, .. }
        | ViewEvent::DoubleClick { on, .. } = event
            && !on.has_ground
            && self.tool != shortcuts::ToolId::ADD
        {
            return;
        }
        // a picked earthwork shape wins over the level's own tool of the same name
        if matches!(event, ViewEvent::Click { .. } | ViewEvent::Press { .. }) {
            self.notice = None;
            self.no_3d_notice = None;
        }
        if self.tool == shortcuts::ToolId::MOVE
            && (edit::shapes::move_event(self, event)
                || edit::place::move_event(self, event)
                || edit::built::move_event(self, event))
        {
            return;
        }
        if self.active_shape().is_some() {
            let tool = edit::earthwork::EARTHWORK_TOOLS
                .iter()
                .find(|t| t.tool == self.tool)
                .and_then(|t| t.on_event);
            if let Some(on_event) = tool {
                on_event(self, event);
            }
            return;
        }
        // the active level's tool wins over the picked item's level's, and over Place while a model is picked
        let tool = [Some(self.panel.active), self.item_level]
            .into_iter()
            .flatten()
            .filter_map(|l| self.levels.iter().find(|d| d.level == l))
            .flat_map(|d| d.tools.iter())
            .chain(self.place_tools())
            .find(|t| t.tool == self.tool)
            .and_then(|t| t.on_event);
        if let Some(on_event) = tool {
            on_event(self, event);
        }
    }

    /// What the status line says first: the tool in use, or the level. After an edit the line adds
    /// [`EDITED_NOTICE`].
    fn status_text(&self) -> &'static str {
        if let Some(notice) = self.notice {
            return notice;
        }
        if self.active_shape().is_some()
            && let Some(t) = edit::earthwork::EARTHWORK_TOOLS
                .iter()
                .find(|t| t.tool == self.tool)
        {
            return t.status;
        }
        if self.tool == shortcuts::ToolId::MOVE
            && self.selected_shape().is_some()
            && !self.level_has_tool(self.tool)
        {
            return "Move: drag a corner of the shape.";
        }
        if self.tool == shortcuts::ToolId::MOVE
            && self.selected_model().is_some()
            && !self.level_has_tool(self.tool)
        {
            return "Move: drag the object where it should stand.";
        }
        if self.tool == shortcuts::ToolId::MOVE
            && self.selected_built().is_some()
            && !self.level_has_tool(self.tool)
        {
            return "Move: drag the piece where it should stand.";
        }
        if let Some(status) = self.span_status() {
            return status;
        }
        let Some(def) = self.levels.iter().find(|d| d.level == self.panel.active) else {
            return "";
        };
        let item_def = self
            .item_level
            .and_then(|l| self.levels.iter().find(|d| d.level == l));
        let tool = [Some(def), item_def]
            .into_iter()
            .flatten()
            .flat_map(|d| d.tools.iter())
            .chain(self.place_tools())
            .find(|t| t.tool == self.tool);
        tool.map_or(def.status, |t| t.status)
    }

    /// The shapes of the editing overlay: on the Roads level, once the session is there, and the place a row of
    /// the chat points at, on every level.
    fn overlay_shapes(&self) -> Vec<edit::overlay::OverlayShape> {
        // the marks of the trees at the bottom
        let mut shapes = self.tree_shapes();
        shapes.extend(self.session_shapes());
        shapes.extend(self.shape_outlines());
        shapes.extend(self.model_shapes());
        shapes.extend(self.built_shapes());
        shapes.extend(self.brush_drag_shapes());
        shapes.extend(self.brush_ring());
        shapes.extend(self.ground_drag_shapes());
        shapes.extend(self.ground_ring());
        shapes.extend(self.ground_outline_shapes());
        shapes.extend(self.chat_highlight_shape());
        shapes
    }

    /// The closed outline of the place the chat points at, as an overlay line.
    fn chat_highlight_shape(&self) -> Option<edit::overlay::OverlayShape> {
        let at = self.chat_highlight?;
        let corner = |x: f64, y: f64| viewport::WorldPoint { x, y };
        let points = vec![
            corner(at.x0, at.y0),
            corner(at.x1, at.y0),
            corner(at.x1, at.y1),
            corner(at.x0, at.y1),
            corner(at.x0, at.y0),
        ];
        Some(edit::overlay::OverlayShape::Line {
            points,
            style: edit::overlay::LineStyle::Highlight,
        })
    }

    /// The shapes of the road session and of the shape or line being drawn.
    fn session_shapes(&self) -> Vec<edit::overlay::OverlayShape> {
        // the line being drawn shows on every level its tool is used from
        let mut drawing: Vec<viewport::WorldPoint> =
            self.drawing.points.iter().map(|p| p.0).collect();
        if let Some(drag) = &self.shape_drag {
            // the rectangle or circle being dragged, closed
            drawing = drag.outline();
            drawing.extend(drawing.first().copied());
        }
        if self.panel.active != levels::Level::Roads && drawing.is_empty() {
            return Vec::new();
        }
        let Some(session) = self.edit.session() else {
            return Vec::new();
        };
        let target = self.selection.as_ref().and_then(|s| s.target.as_ref());
        let mut shapes =
            edit::overlay::overlay(session, target, &drawing, self.hovered_way(session));
        shapes.extend(
            self.pending
                .marks()
                .into_iter()
                .map(edit::overlay::OverlayShape::Handle),
        );
        shapes
    }

    /// The way under the pointer, when the tool in use needs to see the nodes of the road it is about to work on.
    fn hovered_way(&self, session: &edit::EditSession) -> Option<edit::overlay::Hovered> {
        let ends_only = self.tool == shortcuts::ToolId::JOIN;
        if !(ends_only
            || [
                shortcuts::ToolId::MOVE,
                shortcuts::ToolId::CUT,
                shortcuts::ToolId::BRIDGE,
            ]
            .contains(&self.tool))
        {
            return None;
        }
        let at = self.hover?;
        match edit::hit::hit(session, at, self.hit_tolerance_m())? {
            edit::hit::Target::Way(way) | edit::hit::Target::Node { way, .. } => {
                Some(edit::overlay::Hovered { way, ends_only })
            }
            edit::hit::Target::Shape(_)
            | edit::hit::Target::GroundArea(_)
            | edit::hit::Target::Model(_)
            | edit::hit::Target::Built(_)
            | edit::hit::Target::Span(_) => None,
        }
    }

    /// How many metres a click may be off the line it means, from the zoom of the view.
    fn hit_tolerance_m(&self) -> f64 {
        let span = self
            .views
            .active()
            .focus()
            .map_or_else(|| self.form.project.map_size_m(), |f| f.span_m);
        let shorter = f64::from(self.map_rect.width().min(self.map_rect.height()));
        edit::hit::tolerance_m(span, shorter)
    }

    /// A click: picks in the active level, or with Alt in the highest level that has something there. The object
    /// the pointer is on comes before what is at the ground point `at` behind it. On the Roads level a source way or
    /// node comes first, with the built piece under the click listed after it. A click on a box whose object is not
    /// there any more selects nothing: neither the object nor what is behind it.
    fn select(
        &mut self,
        at: viewport::WorldPoint,
        on: &viewport::Pointed,
        modifiers: egui::Modifiers,
    ) {
        let object = selection::pick_hit(self, &on.hit, modifiers);
        if object.is_none() && selection::is_of_a_picked_level(self, &on.hit, modifiers) {
            self.selection = None;
            return;
        }
        // Alt on the Roads level picks the bridge span under the click, before the piece the road layer shows: the
        // one of the object under the pointer, which may stand high above the ground point. The object of no span
        // hides the span behind it
        let span = (self.panel.active == levels::Level::Roads && modifiers.alt)
            .then(|| {
                selection::span_hit(self, &on.hit).or_else(|| match object {
                    Some(_) => None,
                    None => edit::built::pick_span(self, at),
                })
            })
            .flatten();
        let piece = object.or_else(|| selection::pick_at(self, at, modifiers));
        let way_at = if selection::is_on_a_way(&on.hit) {
            on.at
        } else {
            at
        };
        let source = (self.panel.active == levels::Level::Roads && !modifiers.alt)
            .then(|| {
                let session = self.edit.session()?;
                edit::hit::pick_source(session, way_at, self.hit_tolerance_m())
            })
            .flatten();
        // on the Terrain level a shape comes before the point of the ground; on the others a shape is picked by
        // its outline, and only when nothing of the level is there
        let on_terrain = self.panel.active == levels::Level::Terrain && !modifiers.alt;
        let shape_first = on_terrain.then(|| self.shape_at(at, true)).flatten();
        self.selection = if span.is_some() {
            span
        } else if shape_first.is_some() {
            shape_first
        } else {
            let picked = match (source, piece) {
                (Some(mut source), Some(piece)) => {
                    source.rows.push(("Built here".to_string(), String::new()));
                    source.rows.extend(piece.rows);
                    Some(source)
                }
                (Some(source), None) => Some(source),
                (None, piece) => piece,
            };
            picked.or_else(|| {
                (!modifiers.alt && !on_terrain)
                    .then(|| self.shape_at(at, false))
                    .flatten()
            })
        };
        if modifiers.alt
            && let Some(selection) = &self.selection
        {
            self.activate(selection.level);
        }
    }

    /// A diamond with a white edge for each shown problem that has a position.
    fn draw_markers(&self, ui: &egui::Ui, rect: egui::Rect) {
        if !self.problems.markers {
            return;
        }
        let painter = ui.painter().with_clip_rect(rect);
        for index in self.problems.shown(self.panel.active) {
            let Some(at) = self.problems.rows.get(index).and_then(|p| p.at) else {
                continue;
            };
            if let Some(pos) = self.views.active().project(at, rect) {
                let diamond = |r: f32| {
                    vec![
                        pos + egui::vec2(0.0, -r),
                        pos + egui::vec2(r, 0.0),
                        pos + egui::vec2(0.0, r),
                        pos + egui::vec2(-r, 0.0),
                    ]
                };
                painter.add(egui::Shape::convex_polygon(
                    diamond(9.0),
                    theme::problem(ui.visuals()),
                    egui::Stroke::new(2.5, egui::Color32::WHITE),
                ));
            }
        }
    }

    /// The marker of the selection, where the active view says the point is.
    fn draw_selection(&self, ui: &egui::Ui, rect: egui::Rect) {
        let Some(selection) = &self.selection else {
            return;
        };
        if let Some(pos) = self.views.active().project(selection.at, rect) {
            let painter = ui.painter().with_clip_rect(rect);
            painter.circle_stroke(pos, 9.0, egui::Stroke::new(5.0, egui::Color32::WHITE));
            painter.circle_stroke(pos, 9.0, egui::Stroke::new(2.5, egui::Color32::BLACK));
        }
    }

    /// Frames the selection in the active view, keeping the zoom unless the selection has a size.
    fn frame_selection(&mut self) {
        if !matches!(self.heightmap, HeightmapState::Ready(_)) {
            return;
        }
        let Some(selection) = &self.selection else {
            return;
        };
        let view = self.views.active_mut();
        let span = selection
            .span_m
            .or_else(|| view.focus().map(|f| f.span_m))
            .unwrap_or(FRAME_SPAN_M);
        view.set_focus(viewport::ViewFocus {
            center: selection.at,
            span_m: span,
        });
    }

    /// Shows the whole map in the active view.
    fn show_whole_map(&mut self) {
        if !matches!(self.heightmap, HeightmapState::Ready(_)) {
            return;
        }
        let size = self.form.project.map_size_m();
        self.views.active_mut().set_focus(viewport::ViewFocus {
            center: viewport::WorldPoint {
                x: size / 2.0,
                y: size / 2.0,
            },
            span_m: size,
        });
    }

    /// Puts the active view on `preset`; a view without presets shows the whole map instead.
    fn view_preset(&mut self, preset: naves_render::ViewPreset) {
        if self.views.active_mut().show_preset(preset) {
            return;
        }
        self.show_whole_map();
    }

    /// Switches the buildings and props of the 3D view between their models and plain boxes, and keeps the choice.
    fn toggle_models(&mut self) {
        self.prefs.map.plain_boxes = !self.prefs.map.plain_boxes;
        self.save_prefs();
    }

    /// The properties of the generated object or bridge span that is selected, with the changes they offer; `true`
    /// when one of them is selected.
    fn built_properties_ui(&mut self, ui: &mut egui::Ui) -> bool {
        let piece = self.selected_built().and_then(|id| self.built_object(&id));
        if let Some(piece) = piece {
            let edit = self.object_edit(&piece.id);
            let picked = self.picked_model().map(str::to_owned);
            if let Some(change) =
                edit::built::built_properties(ui, &piece, edit.as_ref(), picked.as_deref())
            {
                // a failure is a problem and in the log already
                self.change_built(&piece, &change).ok();
            }
            return true;
        }
        let span = self.selected_span().and_then(|id| {
            let generated = self.generated_roads()?;
            generated.spans.iter().find(|span| span.id == id).cloned()
        });
        let Some(span) = span else {
            return false;
        };
        let replacement = self.span_replacement(&span);
        if let Some(change) = edit::built::span_properties(ui, &span, replacement.as_ref()) {
            // a failure is a problem and in the log already
            self.change_span(&span, &change).ok();
        }
        true
    }

    /// The piece of the last build that a click on a way listed below it, under the way's own properties.
    fn built_here_ui(&self, ui: &mut egui::Ui) {
        let rows = self.selection.as_ref().map(|s| {
            let from = s.rows.iter().position(|(name, _)| name == "Built here");
            from.map_or_else(Vec::new, |i| s.rows.iter().skip(i).cloned().collect())
        });
        let Some(rows) = rows.filter(|rows| !rows.is_empty()) else {
            return;
        };
        ui.add_space(8.0);
        egui::Grid::new("built-here")
            .num_columns(2)
            .spacing([10.0, 4.0])
            .show(ui, |ui| {
                for (name, value) in &rows {
                    ui.label(name);
                    ui.label(value);
                    ui.end_row();
                }
            });
    }

    /// The section under the stack: what is selected, or the model picked in the list; nothing while there is
    /// neither.
    fn selected_section(&mut self, ui: &mut egui::Ui) {
        let picked = self.item.clone().is_some_and(|id| {
            self.item_by_id(&id)
                .is_some_and(|i| i.kind == palette::ItemKind::Model)
        });
        let title = if self.selection.is_some() {
            "Selected"
        } else if picked {
            "Picked model"
        } else {
            return;
        };
        section::section(ui, "selected", title, None, true, |ui| {
            self.properties_ui(ui);
        });
    }

    /// The properties of the selected ground area, with the changes they offer; `true` when one is selected.
    fn ground_area_ui(&mut self, ui: &mut egui::Ui) -> bool {
        let Some(id) = self.selected_ground_area() else {
            return false;
        };
        let area = self
            .edit
            .session()
            .and_then(|s| s.source.ground.areas.iter().find(|a| a.id == id))
            .cloned();
        let Some(area) = area else {
            return false;
        };
        if let Some(change) =
            edit::properties::ground_area_properties(ui, &area, self.form.project.ground.edge_m)
        {
            // a failure is a problem and in the log already
            self.change_ground_area(id, &change).ok();
        }
        true
    }

    /// What the selection is, under the stack.
    fn properties_ui(&mut self, ui: &mut egui::Ui) {
        if self.ground_area_ui(ui) {
            return;
        }
        if let Some(id) = self.selected_shape() {
            let shape = self
                .edit
                .session()
                .and_then(|s| s.source.terrain.shapes.iter().find(|x| x.id == id));
            if let Some(shape) = shape {
                let ground = self.shape_ground(shape);
                let attached = shape.attached.map(|attached| match attached {
                    naves_core::edits::Attached::Way(way) => way.to_string(),
                    naves_core::edits::Attached::Model(id) => format!("model {id}"),
                    naves_core::edits::Attached::Bridge(id) => format!("bridge {id}"),
                });
                if let Some(change) =
                    edit::properties::shape_properties(ui, shape, attached, ground)
                {
                    // a failure is a problem and in the log already
                    self.change_shape(id, &change).ok();
                }
                return;
            }
        }
        let model = self.selected_model().and_then(|id| {
            let session = self.edit.session()?;
            session
                .source
                .objects
                .models
                .iter()
                .find(|model| model.id == id)
                .cloned()
        });
        if let Some(model) = model {
            let catalog = self.catalog.as_deref();
            let is_road_part = catalog.is_some_and(|catalog| catalog.is_road_part(&model.model));
            // without the road catalogue it is not known which models it has an outline for
            let can_fit =
                catalog.is_none_or(|catalog| catalog.placed_footprint(&model.model).is_some());
            let can_tilt = !viewport::stand_ins::is_upright(catalog, None, &model.model);
            let name = self.listed_name(&model.model);
            if let Some(change) =
                edit::place::model_properties(ui, &model, &name, is_road_part, can_fit, can_tilt)
            {
                // a failure is a problem and in the log already
                self.change_model(model.id, &change).ok();
            }
            return;
        }
        if self.built_properties_ui(ui) {
            return;
        }
        let way = self
            .selection
            .as_ref()
            .and_then(|s| match s.target.as_ref()? {
                edit::hit::Target::Way(way) => Some((*way, None)),
                edit::hit::Target::Node { node, way } => Some((*way, Some(*node))),
                edit::hit::Target::Shape(_)
                | edit::hit::Target::GroundArea(_)
                | edit::hit::Target::Model(_)
                | edit::hit::Target::Built(_)
                | edit::hit::Target::Span(_) => None,
            });
        if let Some((raw, node)) = way
            && let Some(session) = self.edit.session()
            && session.way(raw).is_some()
        {
            if let Some(change) = edit::properties::way_properties(ui, session, raw, node) {
                // a failure is a problem and in the log already
                self.change_way(raw, &change).ok();
            }
            self.built_here_ui(ui);
            return;
        }
        let Some(selection) = &self.selection else {
            let model = self
                .item
                .clone()
                .and_then(|id| self.item_by_id(&id))
                .filter(|i| i.kind == palette::ItemKind::Model);
            if let Some(model) = model {
                edit::properties::model_card(ui, &model);
            }
            return;
        };
        ui.label(RichText::new(&selection.title).strong());
        egui::Grid::new("properties")
            .num_columns(2)
            .spacing([10.0, 4.0])
            .show(ui, |ui| {
                for (name, value) in &selection.rows {
                    ui.label(name);
                    ui.label(value);
                    ui.end_row();
                }
            });
        if let Some(origin) = &selection.origin {
            ui.label(origin);
        }
    }

    /// Adds a level that only tests build.
    #[cfg(test)]
    fn with_extra_level(mut self, def: &'static LevelDef) -> Self {
        self.levels.push(def);
        self.levels.sort_by_key(|d| d.level.digit());
        self
    }

    #[cfg(test)]
    fn map_texture_is_empty(&self) -> bool {
        !self.views.active().holds_picture()
    }

    fn with_views(mut self, views: Vec<Box<dyn viewport::Viewport>>) -> Self {
        self.views = ViewportSet::new(views);
        self
    }
}

/// Level 0's place: name, centre and real extent. Returns whether a value changed.
fn place_section(ui: &mut egui::Ui, p: &mut Project) -> bool {
    let mut changed = false;
    section::section(ui, "project-place", "Place", None, true, |ui| {
        settings_grid(ui, "settings-place", |ui| {
            changed |= field(ui, "Name", |ui| ui.text_edit_singleline(&mut p.name));
            changed |= field(ui, "Latitude", |ui| {
                ui.add(
                    egui::DragValue::new(&mut p.area.center_lat)
                        .speed(0.001)
                        .suffix("°"),
                )
            });
            changed |= field(ui, "Longitude", |ui| {
                ui.add(
                    egui::DragValue::new(&mut p.area.center_lon)
                        .speed(0.001)
                        .suffix("°"),
                )
            });
            changed |= field(ui, "Real extent", |ui| {
                ui.add(
                    egui::DragValue::new(&mut p.area.real_extent_m)
                        .speed(50.0)
                        .suffix(" m"),
                )
            });
        });
    });
    changed
}

/// Level 0's switches for the water and the railways of OpenStreetMap. Returns whether one changed.
fn features_section(ui: &mut egui::Ui, p: &mut Project) -> bool {
    let mut changed = false;
    section::section(
        ui,
        "project-features",
        "Water and railways",
        None,
        true,
        |ui| {
            changed |= theme::checkbox(ui, &mut p.water.build, "Build rivers, streams and lakes")
                .on_hover_text("Off: the map has no water, and the roads are generated much sooner")
                .changed();
            changed |= theme::checkbox(ui, &mut p.rail.build, "Build railways")
                .on_hover_text("Off: the map has no tracks")
                .changed();
        },
    );
    changed
}

/// Level 0's map size: both scales and both grids, and the distance between vertices. Returns whether a value changed.
fn map_size_section(ui: &mut egui::Ui, p: &mut Project) -> bool {
    let mut changed = false;
    let size = format!("{:.0} m", p.map_size_m());
    section::section(
        ui,
        "project-map-size",
        "Map size",
        Some(&size),
        true,
        |ui| {
            settings_grid(ui, "settings-map-size", |ui| {
                changed |= field(ui, "Horizontal scale", |ui| {
                    ui.add(
                        egui::DragValue::new(&mut p.scale.horizontal)
                            .speed(0.01)
                            .range(0.0..=1.0),
                    )
                });
                changed |= field(ui, "Height scale", |ui| {
                    ui.add(
                        egui::DragValue::new(&mut p.scale.height)
                            .speed(0.01)
                            .range(0.0..=2.0),
                    )
                });
                let terrain = field(ui, "Terrain grid", |ui| {
                    power_of_two(ui, "terrain", &mut p.grid.terrain_size, 256, 8192)
                });
                if terrain {
                    // DayZ needs 8 terrain cells per land cell, so the land grid is not a choice.
                    p.grid.land_size = p.grid.terrain_size / LAND_RATIO;
                }
                changed |= terrain;
                field(ui, "Material grid", |ui| {
                    ui.label(format!("{0} × {0} land cells", p.grid.land_size))
                });
            });
            ui.add_space(4.0);
            let quiet = ui.visuals().weak_text_color();
            ui.label(
                RichText::new(format!("A vertex every {:.2} m", p.terrain_cell_m())).color(quiet),
            );
        },
    );
    changed
}

/// What to do when the project lists no elevation files.
const NO_DEM: &str =
    "None yet. Add DEM files to sources.dem in naves.toml, then reopen the project.";

/// The elevation files, or what to do when there are none.
fn dem_files_ui(ui: &mut egui::Ui, p: &Project) {
    section::files_ui(ui, &p.sources.dem, NO_DEM);
}

/// The tree cover files.
fn tree_cover_files_ui(ui: &mut egui::Ui, files: &[TreeCoverFile]) {
    let paths: Vec<PathBuf> = files.iter().map(|file| file.path.clone()).collect();
    section::source_group(ui, "Tree cover", &paths, "None.");
}

/// The land cover, tree cover and OpenStreetMap files, and what the ground follows when there are neither land
/// cover nor OpenStreetMap ones.
fn ground_files_ui(ui: &mut egui::Ui, p: &Project) {
    section::source_group(ui, "Land cover", &p.sources.land_cover, "None.");
    ui.add_space(8.0);
    tree_cover_files_ui(ui, &p.sources.tree_cover);
    ui.add_space(8.0);
    section::source_group(ui, "OpenStreetMap", &p.sources.osm, "None.");
    ground_without_files_ui(ui, &p.sources.land_cover, &p.sources.osm);
}

/// What the ground follows when the project lists neither land cover nor OpenStreetMap files.
fn ground_without_files_ui(ui: &mut egui::Ui, land_cover: &[PathBuf], osm: &[PathBuf]) {
    if land_cover.is_empty() && osm.is_empty() {
        ui.add_space(4.0);
        ui.label(
            "Without them the ground follows slope and altitude. List files in sources.land_cover and \
             sources.osm in naves.toml, then reopen the project.",
        );
    }
}

/// The grid of a settings section: the labels in a column of their own width in every section, so that the
/// values line up from one section to the next.
fn settings_grid(ui: &mut egui::Ui, id: &str, rows: impl FnOnce(&mut egui::Ui)) {
    egui::Grid::new(id)
        .num_columns(2)
        .spacing([10.0, 6.0])
        .min_col_width(SETTINGS_LABEL_WIDTH)
        .show(ui, rows);
}

/// The width of the label column of the settings grids.
const SETTINGS_LABEL_WIDTH: f32 = 112.0;

/// One labelled row of the settings grid; the label is also the widget's accessible name.
/// Returns whether the widget changed the value.
fn field(
    ui: &mut egui::Ui,
    label: &str,
    widget: impl FnOnce(&mut egui::Ui) -> egui::Response,
) -> bool {
    let name = ui.label(label);
    let response = widget(ui).labelled_by(name.id);
    ui.end_row();
    response.changed()
}

/// The project values the map depends on: the area, the scales, the grid and the files of every source.
type HeightmapInputs = (
    Area,
    Scale,
    Grid,
    Vec<PathBuf>,
    Vec<PathBuf>,
    Vec<PathBuf>,
    Vec<ImageryFile>,
);

fn heightmap_inputs(project: &Project) -> HeightmapInputs {
    (
        project.area.clone(),
        project.scale.clone(),
        project.grid.clone(),
        project.sources.dem.clone(),
        project.sources.land_cover.clone(),
        project.sources.osm.clone(),
        project.sources.imagery.clone(),
    )
}

/// The settings of the railways and the water: a change of them needs new roads, but no new map data.
type RoadsSettings = (
    naves_core::project::RailSettings,
    naves_core::project::WaterSettings,
);

fn roads_settings(project: &Project) -> RoadsSettings {
    (project.rail.clone(), project.water.clone())
}

/// The edits a generation of the roads was made from. The ground is not among them: it does not move a road.
#[derive(Clone)]
struct RoadsEdits {
    ways: naves_core::edits::WayEdits,
    terrain: naves_core::edits::TerrainEdits,
    objects: naves_core::edits::ObjectEdits,
    /// The state of the session ([`NavesApp::sources_read`] and its revision) that was found to hold the same last.
    seen: (u64, u64),
}

impl RoadsEdits {
    fn of(source: &naves_export::generate::Source, seen: (u64, u64)) -> Self {
        Self {
            ways: source.edits.clone(),
            terrain: source.terrain.clone(),
            objects: source.objects.clone(),
            seen,
        }
    }

    /// Whether `source` holds the same edits.
    fn same(&self, source: &naves_export::generate::Source) -> bool {
        self.ways == source.edits
            && self.terrain == source.terrain
            && self.objects == source.objects
    }
}

/// A drop-down with the powers of two from `min` to `max`; the response is marked changed when the value is.
fn power_of_two(
    ui: &mut egui::Ui,
    id: &str,
    value: &mut u32,
    min: u32,
    max: u32,
) -> egui::Response {
    let before = *value;
    let mut response = egui::ComboBox::from_id_salt(id)
        .selected_text(value.to_string())
        .show_ui(ui, |ui| {
            let mut v = min;
            while v <= max {
                ui.selectable_value(value, v, v.to_string());
                v *= 2;
            }
        })
        .response;
    if *value != before {
        response.mark_changed();
    }
    response
}

/// The reason shown when the window had to start without the wgpu renderer.
fn no_wgpu_reason(error: &dyn std::fmt::Display) -> String {
    format!("The 3D view needs a graphics card with Vulkan, Metal or DirectX 12: {error}")
}

/// What the wgpu renderer of the window offers the 3D view.
fn gpu_info(cc: &eframe::CreationContext<'_>) -> Option<GpuInfo> {
    let state = cc.wgpu_render_state.as_ref()?;
    Some(GpuInfo {
        format: state.target_format,
        // `depth_buffer: 24` in `run` makes eframe create this format
        depth: eframe::wgpu::TextureFormat::Depth24Plus,
    })
}

fn open_app(dir: &Path) -> anyhow::Result<NavesApp> {
    let mut app = NavesApp::open_locating(
        dir,
        Box::new(|| crate::user_prefs::locate_tools().map_err(|e| e.to_string())),
        Box::new(|| crate::user_prefs::locate_game().map_err(worker::ModelsError::from)),
    )?
    .with_mod_libraries(mods::find_libraries());
    if let Some(path) = crate::user_prefs::path() {
        app = app.with_preferences(path);
    }
    Ok(app)
}

/// Opens the window for the project in `dir`.
///
/// The window draws with wgpu (Vulkan, Metal or DirectX 12). When that fails, for want of a usable GPU,
/// it starts again with OpenGL and without the 3D view, and Ctrl+Tab says why.
///
/// # Errors
///
/// The project cannot be loaded or the window cannot be created.
pub fn run(dir: &Path) -> anyhow::Result<()> {
    let app = open_app(dir)?;
    match run_window(app, eframe::Renderer::Wgpu) {
        Ok(()) => Ok(()),
        Err(error) => {
            tracing::warn!("the window cannot use wgpu, starting with OpenGL: {error}");
            let mut app = open_app(dir)?;
            app.no_3d_reason = Some(no_wgpu_reason(&error));
            run_window(app, eframe::Renderer::Glow)
                .map_err(|e| anyhow::anyhow!("cannot open the window: {e}"))
        }
    }
}

fn run_window(app: NavesApp, renderer: eframe::Renderer) -> Result<(), eframe::Error> {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([1180.0, 760.0])
            .with_title(app.title()),
        renderer,
        depth_buffer: 24,
        ..Default::default()
    };
    let theme_choice = app.prefs.map.theme;
    eframe::run_native(
        "naves",
        options,
        Box::new(move |cc| {
            theme::apply_theme(&cc.egui_ctx, theme_choice);
            let mut app = app.with_views(default_views(gpu_info(cc)));
            if app.agent_wanted() {
                app.start_agent(&cc.egui_ctx);
            }
            Ok(Box::new(Shell(app)))
        }),
    )
}

struct Shell(NavesApp);

impl eframe::App for Shell {
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.0.tick();
        if self.0.busy() {
            ctx.request_repaint_after(Duration::from_millis(100));
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        self.0.show(ui);
    }
}

#[cfg(test)]
mod tests;
