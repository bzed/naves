// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The MCP host of the running editor. A tool call becomes an [`EditorRequest`] that goes to the GUI thread
//! over a bounded queue; the GUI answers it at the start of a frame (`gui/agent.rs`). Requests carry only
//! `Send` data, so nothing here names the GUI's own types.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::mpsc::{Receiver, SyncSender, TrySendError, sync_channel};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use eframe::egui;
use naves_core::catalog::PieceCatalog;
use naves_core::edits::{EditsError, GroundEdits, ObjectEdits, TerrainEdits, WayEdits};
use naves_core::project::Project;
use naves_export::build::BuildOutput;
use naves_export::generate::Source;
use naves_export::imagery_fetch::FetchRequest;
use naves_export::osm_import::ImportReport;
use naves_formats::osm::OsmData;
use tokio::sync::oneshot;

use super::host::{
    BuiltRoads, CopyCache, MapData, MapNeeds, ModelsAnswer, blocking, fetch_from_catalog,
    still_made,
};
use crate::gui::models::Read;

/// Where the answer to a request goes.
pub type Reply<T> = oneshot::Sender<T>;

/// An edit of the road edits, run by the GUI through its edit session.
pub type EditOp = Box<dyn FnOnce(&mut WayEdits, &Source) -> Result<(), EditsError> + Send>;

/// An edit of the terrain edits, run by the GUI through its edit session.
pub type TerrainOp = Box<dyn FnOnce(&mut TerrainEdits, &Source) -> Result<(), EditsError> + Send>;

/// An edit of the ground edits, run by the GUI through its edit session.
pub type GroundOp = Box<dyn FnOnce(&mut GroundEdits, &Source) -> Result<(), EditsError> + Send>;

/// An edit of the placed models, object edits and bridge replacements, run by the GUI through its edit session.
pub type ObjectOp = Box<dyn FnOnce(&mut ObjectEdits, &Source) -> Result<(), EditsError> + Send>;

/// What the editor has of a thing the agent waits for.
#[derive(Debug)]
pub enum Ready<T> {
    /// Here it is.
    Now(T),
    /// Still being made; the text is for the agent when the wait runs out.
    NotYet(String),
    /// It cannot be had; the text says why.
    Failed(String),
}

/// Who owns an edit request: the editor, which runs it, or the host, which gives it up when its wait runs out.
/// One atomic decides, so an edit is either run (and the host waits for its answer) or never run.
#[derive(Debug, Default)]
pub struct EditClaim(AtomicU8);

impl EditClaim {
    const WAITING: u8 = 0;
    const STARTED: u8 = 1;
    const CANCELLED: u8 = 2;

    /// The editor is about to run the edit. `false` when the host gave it up: it must not run.
    #[must_use]
    pub fn start(&self) -> bool {
        self.0
            .compare_exchange(
                Self::WAITING,
                Self::STARTED,
                Ordering::AcqRel,
                Ordering::Acquire,
            )
            .is_ok()
    }

    /// The host gives the edit up. `false` when the editor has started it already.
    #[must_use]
    fn cancel(&self) -> bool {
        self.0
            .compare_exchange(
                Self::WAITING,
                Self::CANCELLED,
                Ordering::AcqRel,
                Ordering::Acquire,
            )
            .is_ok()
    }
}

/// Gives the edit up when the call that waits for it is dropped: a no-op once the editor has started it.
struct CancelOnDrop(Arc<EditClaim>);

impl Drop for CancelOnDrop {
    fn drop(&mut self) {
        // `false` means the editor runs the edit already: nothing to give up
        let _ = self.0.cancel();
    }
}

/// Where the answer to a build goes: the output and the progress lines, or why it failed.
pub type BuildReply = Reply<Result<(BuildOutput, Vec<String>), String>>;

/// Where the answer to an OSM import goes: what the import did, or why it failed.
pub type ImportReply = Reply<Result<ImportReport, String>>;

/// The view's rectangle in map metres, south-west corner and north-east corner.
#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize)]
pub struct ViewRect {
    /// West edge.
    pub x0: f64,
    /// South edge.
    pub y0: f64,
    /// East edge.
    pub x1: f64,
    /// North edge.
    pub y1: f64,
}

/// What the editor's selection is.
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct ViewSelection {
    /// The level's id.
    pub level: String,
    /// What the selection is.
    pub title: String,
    /// Where it is, in map metres.
    pub at: [f64; 2],
    /// The way it is or belongs to, as a road id.
    pub way: Option<String>,
    /// The node, when a node is selected.
    pub node: Option<String>,
}

/// What the editor shows. Every number is rounded to 0.01 m.
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct ViewState {
    /// The part of the map in view.
    pub rect: ViewRect,
    /// The active level's id.
    pub level: String,
    /// The base map's id.
    pub base_map: String,
    /// The ids of the layers that are on.
    pub layers: Vec<String>,
    /// The active tool.
    pub tool: String,
    /// The selection, if any.
    pub selection: Option<ViewSelection>,
    /// The pointer on the map, if it is over it.
    pub pointer: Option<[f64; 2]>,
}

/// Rounds to 0.01 m.
#[must_use]
pub fn round_cm(value: f64) -> f64 {
    (value * 100.0).round() / 100.0
}

/// Where `view_go` moves the view.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ViewTarget {
    /// Show this rectangle (fitted to the view's shape).
    Rect {
        /// West edge.
        x0: f64,
        /// South edge.
        y0: f64,
        /// East edge.
        x1: f64,
        /// North edge.
        y1: f64,
    },
    /// Centre on this point, keeping the zoom.
    Point {
        /// Metres east.
        x: f64,
        /// Metres north.
        y: f64,
    },
}

/// A question to the editor.
pub enum EditorRequest {
    /// What the editor shows.
    ViewGet(Reply<ViewState>),
    /// Moves the view; the answer is what the editor shows after.
    ViewGo {
        /// Where to.
        target: ViewTarget,
        /// The state after the move, or why the view was not moved.
        reply: Reply<Result<ViewState, String>>,
    },
    /// The project as the editor holds it.
    Project(Reply<Project>),
    /// Sets one field of the project.
    SetProject {
        /// Dotted path of the field.
        path: String,
        /// The new value.
        value: serde_json::Value,
        /// The new project, or why the editor refused it.
        reply: Reply<Result<Project, String>>,
    },
    /// The source layer with the edits.
    Source(Reply<Ready<Arc<Source>>>),
    /// One road edit, one undo step.
    Edit {
        /// What the edit changed, in the words of the tool ("Changed way 8421"); the chat shows it.
        label: String,
        /// The edit.
        op: EditOp,
        /// Run the edit only when [`EditClaim::start`] says so.
        claim: Arc<EditClaim>,
        /// The source layer after the edit, or why it was not made.
        reply: Reply<Result<Arc<Source>, String>>,
    },
    /// One terrain edit, one undo step.
    EditTerrain {
        /// What the edit changed, in the words of the tool ("Added a brush stroke"); the chat shows it.
        label: String,
        /// The edit.
        op: TerrainOp,
        /// Run the edit only when [`EditClaim::start`] says so.
        claim: Arc<EditClaim>,
        /// The source layer after the edit, or why it was not made.
        reply: Reply<Result<Arc<Source>, String>>,
    },
    /// One ground edit, one undo step.
    EditGround {
        /// What the edit changed, in the words of the tool ("Painted a ground stroke"); the chat shows it.
        label: String,
        /// The edit.
        op: GroundOp,
        /// Run the edit only when [`EditClaim::start`] says so.
        claim: Arc<EditClaim>,
        /// The source layer after the edit, or why it was not made.
        reply: Reply<Result<Arc<Source>, String>>,
    },
    /// One edit of the placed models, object edits or bridge replacements, one undo step.
    EditObjects {
        /// What the edit changed, in the words of the tool ("Placed a model"); the chat shows it.
        label: String,
        /// The edit.
        op: ObjectOp,
        /// Run the edit only when [`EditClaim::start`] says so.
        claim: Arc<EditClaim>,
        /// The source layer after the edit, or why it was not made.
        reply: Reply<Result<Arc<Source>, String>>,
    },
    /// Deletes a placed model, object edit or bridge replacement with the earthwork attached to it, as one undo
    /// step.
    DeleteObject {
        /// What the edit changed, in the words of the tool ("Deleted object 12"); the chat shows it.
        label: String,
        /// The entry.
        id: u64,
        /// Run the delete only when [`EditClaim::start`] says so.
        claim: Arc<EditClaim>,
        /// The source layer after the edit, or why it was not made.
        reply: Reply<Result<Arc<Source>, String>>,
    },
    /// The game's road pieces, junctions, bridges and panels, as the editor read them.
    Catalog(Reply<Ready<Arc<PieceCatalog>>>),
    /// The general model catalogue as the editor read it, and the chosen mods that are not on this machine.
    Models(Reply<(Ready<Arc<Read>>, Vec<String>)>),
    /// The heightmap and what `needs` asks for, as the editor holds them.
    Map {
        /// What the caller needs besides the heightmap.
        needs: MapNeeds,
        /// The data, or why it is not there yet.
        reply: Reply<Ready<MapData>>,
    },
    /// The roads of the last generation, for a call that needs what was built; never starts one.
    BuiltRoads(Reply<BuiltRoads>),
    /// Starts a build as if the Build button was pressed; the answer comes when the build ends.
    Build(BuildReply),
    /// Starts an OSM import as if the Import OSM data button was pressed; the answer comes when it ends.
    OsmImport {
        /// Replace the copy instead of extending it.
        refresh: bool,
        /// What the import did, or why it failed or was refused.
        reply: ImportReply,
    },
    /// The project folder.
    Dir(Reply<PathBuf>),
    /// An imagery fetch is about to run: the project folder to fetch into, or why it must not start.
    FetchStarting(Reply<Result<PathBuf, String>>),
    /// The fetch has saved new imagery into the project; the editor takes it over.
    ImageryAdded(Reply<()>),
}

/// The calls that wait for the generated roads.
#[derive(Debug, Default)]
struct RoadWaits {
    waiting: usize,
    /// The last of them was given up by its client, and none has asked since.
    given_up: bool,
}

/// [`RoadWaits`] shared by the host and the editor.
type SharedRoadWaits = Arc<Mutex<RoadWaits>>;

fn road_waits(waits: &SharedRoadWaits) -> MutexGuard<'_, RoadWaits> {
    // two plain fields: a panic elsewhere leaves them usable
    waits.lock().unwrap_or_else(PoisonError::into_inner)
}

/// One call that waits for the generated roads. When it is dropped before it is done, its client gave it up.
struct RoadWait {
    waits: SharedRoadWaits,
    ctx: egui::Context,
    done: bool,
}

impl RoadWait {
    fn new(waits: &SharedRoadWaits, ctx: &egui::Context) -> Self {
        let mut shared = road_waits(waits);
        shared.waiting += 1;
        shared.given_up = false;
        drop(shared);
        Self {
            waits: Arc::clone(waits),
            ctx: ctx.clone(),
            done: false,
        }
    }
}

impl Drop for RoadWait {
    fn drop(&mut self) {
        let mut shared = road_waits(&self.waits);
        shared.waiting = shared.waiting.saturating_sub(1);
        let last = shared.waiting == 0 && !self.done;
        shared.given_up |= last;
        drop(shared);
        if last {
            self.ctx.request_repaint();
        }
    }
}

/// The receiving end, held by the editor.
pub struct EditorCalls {
    rx: Receiver<EditorRequest>,
    ctx: egui::Context,
    /// Set by the editor when it agrees to a fetch of the agent; cleared by the host when that fetch is over.
    fetching: Arc<AtomicBool>,
    /// Set by the editor before it stops serving because the person switched agent access off.
    switched_off: Arc<AtomicBool>,
    /// The calls that wait for the generated roads.
    road_waits: SharedRoadWaits,
}

impl EditorCalls {
    /// Whether the clients gave up every call that waited for the generated roads since this was asked last. A call that
    /// ran out of time does not count: its client was told to ask again.
    #[must_use]
    pub fn take_roads_given_up(&self) -> bool {
        std::mem::take(&mut road_waits(&self.road_waits).given_up)
    }

    /// Tells the host that the person switched agent access off: from now on its calls end with
    /// [`SWITCHED_OFF`] instead of [`CLOSED`]. Call it before the server is dropped.
    pub fn switched_off(&self) {
        self.switched_off.store(true, Ordering::Release);
    }

    /// Whether a fetch of the agent runs.
    #[must_use]
    pub fn agent_fetching(&self) -> bool {
        self.fetching.load(Ordering::Acquire)
    }

    /// The flag of the agent's fetch, for the editor to set in its answer to `FetchStarting`.
    #[must_use]
    pub fn fetch_flag(&self) -> Arc<AtomicBool> {
        Arc::clone(&self.fetching)
    }

    /// The next waiting request, if any.
    #[must_use]
    pub fn try_next(&self) -> Option<EditorRequest> {
        // Empty and closed both mean there is nothing to answer now
        self.rx.try_recv().ok()
    }

    /// Asks for another frame, for requests that wait.
    pub fn request_repaint(&self) {
        self.ctx.request_repaint();
    }
}

/// How long a light request may wait for its answer.
const ASK_DEADLINE: Duration = Duration::from_secs(10);
/// How long a call waits for the map data.
const SOURCE_DEADLINE: Duration = Duration::from_secs(120);
/// How long a call waits for the generated roads: with the water and the plants that takes minutes on a large map.
const ROADS_DEADLINE: Duration = Duration::from_mins(30);
/// How often a call asks again while the map data is not there.
const SOURCE_RETRY: Duration = Duration::from_millis(200);

/// Why [`EditorHost::wait`] ended without what it waited for.
enum Waited {
    /// The deadline passed; the words of the last `NotYet`.
    TimedOut(String),
    /// It cannot be had, or the editor did not answer.
    Failed(String),
}

impl Waited {
    fn into_text(self) -> String {
        match self {
            Self::TimedOut(text) | Self::Failed(text) => text,
        }
    }
}

const CLOSED: &str = "The editor has closed.";
/// What a call hears when the person switched agent access off.
pub const SWITCHED_OFF: &str = "Agent access was switched off in the editor.";

/// The tools' view of the running editor.
#[derive(Clone)]
pub struct EditorHost {
    tx: SyncSender<EditorRequest>,
    ctx: egui::Context,
    /// Held around an edit, so that agent edits run in order.
    writes: Arc<tokio::sync::Mutex<()>>,
    /// How long an edit waits for the editor.
    edit_deadline: Duration,
    /// Set while a fetch of the agent runs: one at a time.
    fetching: Arc<AtomicBool>,
    /// The flag the editor reads, shared with [`EditorCalls`].
    shared_fetching: Arc<AtomicBool>,
    /// How long a light request waits for its answer.
    ask_deadline: Duration,
    /// Set by the editor when the person switched agent access off.
    switched_off: Arc<AtomicBool>,
    /// The project's OSM copy.
    copy: Arc<CopyCache>,
    /// The calls that wait for the generated roads.
    road_waits: SharedRoadWaits,
}

/// Ends an agent fetch when the call finishes, fails or is dropped: both flags are cleared by plain stores, so
/// that no path can leave the editor believing a fetch runs.
struct FetchGuard {
    /// Only one agent fetch runs at a time: this call holds the turn.
    turn: Arc<AtomicBool>,
    /// What the editor reads: set by the editor when it agrees to the fetch.
    shared: Arc<AtomicBool>,
}

impl Drop for FetchGuard {
    fn drop(&mut self) {
        self.shared.store(false, Ordering::Release);
        self.turn.store(false, Ordering::Release);
    }
}

/// The host for the tools and the end for the editor.
#[must_use]
pub fn editor_link(ctx: egui::Context) -> (EditorHost, EditorCalls) {
    let (tx, rx) = sync_channel(64);
    let shared = Arc::new(AtomicBool::new(false));
    let switched_off = Arc::new(AtomicBool::new(false));
    let road_waits = SharedRoadWaits::default();
    (
        EditorHost {
            tx,
            ctx: ctx.clone(),
            writes: Arc::new(tokio::sync::Mutex::new(())),
            edit_deadline: ASK_DEADLINE,
            fetching: Arc::new(AtomicBool::new(false)),
            shared_fetching: Arc::clone(&shared),
            ask_deadline: ASK_DEADLINE,
            switched_off: Arc::clone(&switched_off),
            copy: Arc::new(CopyCache::default()),
            road_waits: Arc::clone(&road_waits),
        },
        EditorCalls {
            rx,
            ctx,
            fetching: shared,
            switched_off,
            road_waits,
        },
    )
}

impl EditorHost {
    /// The same host that waits `deadline` for an edit to be started.
    #[cfg(test)]
    #[must_use]
    pub fn with_edit_deadline(mut self, deadline: Duration) -> Self {
        self.edit_deadline = deadline;
        self
    }

    /// The same host that waits `deadline` for the answer to a light request.
    #[cfg(test)]
    #[must_use]
    pub fn with_ask_deadline(mut self, deadline: Duration) -> Self {
        self.ask_deadline = deadline;
        self
    }

    /// Why the editor does not answer any more: the person switched access off, or the editor has closed.
    fn closed(&self) -> String {
        if self.switched_off.load(Ordering::Acquire) {
            SWITCHED_OFF.to_string()
        } else {
            CLOSED.to_string()
        }
    }

    /// Puts the request `make` builds in the queue; the answer comes on the returned receiver.
    fn send<T>(
        &self,
        make: impl FnOnce(Reply<T>) -> EditorRequest,
    ) -> Result<oneshot::Receiver<T>, String> {
        let (reply, answer) = oneshot::channel();
        match self.tx.try_send(make(reply)) {
            Ok(()) => {}
            Err(TrySendError::Full(_)) => return Err("The editor is busy, try again".to_string()),
            Err(TrySendError::Disconnected(_)) => return Err(self.closed()),
        }
        self.ctx.request_repaint();
        Ok(answer)
    }

    /// Sends the request `make` builds and waits for its answer.
    async fn ask<T>(&self, make: impl FnOnce(Reply<T>) -> EditorRequest) -> Result<T, String> {
        let answer = self.send(make)?;
        match tokio::time::timeout(self.ask_deadline, answer).await {
            Ok(Ok(value)) => Ok(value),
            Ok(Err(_)) => Err(self.closed()),
            Err(_) => Err("The editor did not answer in time, try again".to_string()),
        }
    }

    pub(super) async fn view_get(&self) -> Result<ViewState, String> {
        self.ask(EditorRequest::ViewGet).await
    }

    pub(super) async fn view_go(&self, target: ViewTarget) -> Result<ViewState, String> {
        self.ask(|reply| EditorRequest::ViewGo { target, reply })
            .await?
    }

    pub(super) async fn project(&self) -> Result<Project, String> {
        self.ask(EditorRequest::Project).await
    }

    pub(super) async fn set_project_value(
        &self,
        path: String,
        value: serde_json::Value,
    ) -> Result<Project, String> {
        self.ask(|reply| EditorRequest::SetProject { path, value, reply })
            .await?
    }

    /// Asks again until the editor has what the request asks for, or the deadline passes (then the words of
    /// the last `NotYet` are the error).
    async fn wait<T>(
        &self,
        limit: Duration,
        make: impl Fn(Reply<Ready<T>>) -> EditorRequest,
    ) -> Result<T, Waited> {
        let deadline = tokio::time::Instant::now() + limit;
        loop {
            match self.ask(&make).await.map_err(Waited::Failed)? {
                Ready::Now(value) => return Ok(value),
                Ready::Failed(text) => return Err(Waited::Failed(text)),
                Ready::NotYet(text) => {
                    if tokio::time::Instant::now() >= deadline {
                        return Err(Waited::TimedOut(text));
                    }
                    tokio::time::sleep(SOURCE_RETRY).await;
                }
            }
        }
    }

    /// The source layer; waits while the editor reads it.
    pub(super) async fn source(&self) -> Result<Arc<Source>, String> {
        self.wait(SOURCE_DEADLINE, EditorRequest::Source)
            .await
            .map_err(Waited::into_text)
    }

    /// The heightmap and what `needs` asks for; waits while the editor loads or generates it.
    pub(super) async fn map(&self, needs: MapNeeds) -> Result<MapData, String> {
        let limit = if needs.roads {
            ROADS_DEADLINE
        } else {
            SOURCE_DEADLINE
        };
        let mut waits = needs
            .roads
            .then(|| RoadWait::new(&self.road_waits, &self.ctx));
        let answer = self
            .wait(limit, |reply| EditorRequest::Map { needs, reply })
            .await;
        if let Some(waits) = &mut waits {
            waits.done = true;
        }
        match answer {
            Err(Waited::TimedOut(text)) if needs.roads => Err(still_made(&text)),
            answer => answer.map_err(Waited::into_text),
        }
    }

    /// Builds as the Build button does; waits for the end of the build (it has its own deadline).
    pub(super) async fn build(&self) -> Result<(BuildOutput, Vec<String>), String> {
        let answer = self.send(EditorRequest::Build)?;
        answer.await.map_err(|_| self.closed())?
    }

    /// Imports as the Import OSM data button does; waits for the end of the import. The editor reloads the map
    /// data afterwards.
    pub(super) async fn osm_import(&self, refresh: bool) -> Result<ImportReport, String> {
        let answer = self.send(|reply| EditorRequest::OsmImport { refresh, reply })?;
        answer.await.map_err(|_| self.closed())?
    }

    /// The project's copy of the OSM data, read again when `osm/copy.toml` changes.
    pub(super) async fn osm_data(&self) -> Result<Arc<OsmData>, String> {
        let dir = self.ask(EditorRequest::Dir).await?;
        self.copy.get(&dir).await
    }

    /// Fetches imagery into the editor's project; the editor takes the new files over.
    pub(crate) async fn fetch_imagery(
        &self,
        id: String,
        request: FetchRequest,
    ) -> Result<(Vec<naves_core::project::ImageryFile>, Vec<String>), String> {
        if self.fetching.swap(true, Ordering::AcqRel) {
            return Err("A fetch is already running in the editor".to_string());
        }
        // armed before the ask: whatever happens to the call, the flags are cleared
        let _running = FetchGuard {
            turn: Arc::clone(&self.fetching),
            shared: Arc::clone(&self.shared_fetching),
        };
        let dir = self.ask(EditorRequest::FetchStarting).await??;
        let fetched = blocking(move || fetch_from_catalog(&dir, &id, &request)).await??;
        self.ask(EditorRequest::ImageryAdded).await?;
        Ok(fetched)
    }

    pub(super) async fn edit_ways<T: Send + 'static>(
        &self,
        label: String,
        op: impl FnOnce(&mut WayEdits, &Source) -> Result<T, EditsError> + Send + 'static,
    ) -> Result<(T, Arc<Source>), String> {
        // an edit needs the map data; wait for it before taking the turn
        self.source().await?;
        self.edit_request(label, op).await
    }

    pub(super) async fn edit_terrain<T: Send + 'static>(
        &self,
        label: String,
        op: impl FnOnce(&mut TerrainEdits, &Source) -> Result<T, EditsError> + Send + 'static,
    ) -> Result<(T, Arc<Source>), String> {
        // an edit needs the map data; wait for it before taking the turn
        self.source().await?;
        self.terrain_request(label, op).await
    }

    pub(super) async fn edit_ground<T: Send + 'static>(
        &self,
        label: String,
        op: impl FnOnce(&mut GroundEdits, &Source) -> Result<T, EditsError> + Send + 'static,
    ) -> Result<(T, Arc<Source>), String> {
        // an edit needs the map data; wait for it before taking the turn
        self.source().await?;
        self.ground_request(label, op).await
    }

    pub(super) async fn edit_objects<T: Send + 'static>(
        &self,
        label: String,
        op: impl FnOnce(&mut ObjectEdits, &Source) -> Result<T, EditsError> + Send + 'static,
    ) -> Result<(T, Arc<Source>), String> {
        self.source().await?;
        self.objects_request(label, op).await
    }

    /// Asks the editor for the delete of `id`. When the wait runs out nothing is deleted.
    pub(super) async fn delete_object(&self, label: String, id: u64) -> Result<(), String> {
        // a delete needs the map data; wait for it before taking the turn
        self.source().await?;
        self.delete_request(label, id).await
    }

    /// Asks the editor for the delete of `id`. When the wait runs out the delete is given up for good: the editor
    /// skips it.
    pub(crate) async fn delete_request(&self, label: String, id: u64) -> Result<(), String> {
        let _turn = self.writes.lock().await;
        self.wait_claim(|claim, reply| EditorRequest::DeleteObject {
            label,
            id,
            claim,
            reply,
        })
        .await
        .map(|_| ())
    }

    /// The roads of the last build: what the editor has, or that it makes them (and nothing while they failed, so that a
    /// project without the build tools still lists what it has). Nothing is generated for this alone.
    pub(super) async fn built_roads(&self) -> Result<BuiltRoads, String> {
        self.ask(EditorRequest::BuiltRoads).await
    }

    /// The general models as the editor holds them now; nothing is waited for.
    pub(super) async fn models(&self) -> Result<ModelsAnswer, String> {
        let (read, mut missing) = self.ask(EditorRequest::Models).await?;
        let read = match read {
            Ready::Now(read) => Some(read),
            Ready::NotYet(why) | Ready::Failed(why) => {
                missing.push(why);
                None
            }
        };
        Ok(ModelsAnswer { read, missing })
    }

    /// The game's models; waits while the editor reads them.
    pub(super) async fn catalog(&self) -> Result<Arc<PieceCatalog>, String> {
        self.wait(SOURCE_DEADLINE, EditorRequest::Catalog)
            .await
            .map_err(Waited::into_text)
    }

    /// Asks the editor for the terrain edit `op`. When the wait runs out the edit is given up for good.
    async fn terrain_request<T: Send + 'static>(
        &self,
        label: String,
        op: impl FnOnce(&mut TerrainEdits, &Source) -> Result<T, EditsError> + Send + 'static,
    ) -> Result<(T, Arc<Source>), String> {
        let _turn = self.writes.lock().await;
        let (value_tx, value_rx) = oneshot::channel();
        let op: TerrainOp = Box::new(move |edits, source| {
            let value = op(edits, source)?;
            // the receiver is gone when the call was dropped; the edit is made all the same
            value_tx.send(value).ok();
            Ok(())
        });
        self.wait_edit(value_rx, |claim, reply| EditorRequest::EditTerrain {
            label,
            op,
            claim,
            reply,
        })
        .await
    }

    /// Asks the editor for the ground edit `op`. When the wait runs out the edit is given up for good.
    async fn ground_request<T: Send + 'static>(
        &self,
        label: String,
        op: impl FnOnce(&mut GroundEdits, &Source) -> Result<T, EditsError> + Send + 'static,
    ) -> Result<(T, Arc<Source>), String> {
        let _turn = self.writes.lock().await;
        let (value_tx, value_rx) = oneshot::channel();
        let op: GroundOp = Box::new(move |edits, source| {
            let value = op(edits, source)?;
            value_tx.send(value).ok();
            Ok(())
        });
        self.wait_edit(value_rx, |claim, reply| EditorRequest::EditGround {
            label,
            op,
            claim,
            reply,
        })
        .await
    }

    /// Asks the editor for the object edit `op`. When the wait runs out the edit is given up for good.
    async fn objects_request<T: Send + 'static>(
        &self,
        label: String,
        op: impl FnOnce(&mut ObjectEdits, &Source) -> Result<T, EditsError> + Send + 'static,
    ) -> Result<(T, Arc<Source>), String> {
        let _turn = self.writes.lock().await;
        let (value_tx, value_rx) = oneshot::channel();
        let op: ObjectOp = Box::new(move |edits, source| {
            let value = op(edits, source)?;
            value_tx.send(value).ok();
            Ok(())
        });
        self.wait_edit(value_rx, |claim, reply| EditorRequest::EditObjects {
            label,
            op,
            claim,
            reply,
        })
        .await
    }

    /// Sends what `make` builds from the claim and the reply, and waits for the answer and the value the edit left in
    /// `value_rx`. A wait that runs out gives the edit up for good.
    async fn wait_edit<T: Send + 'static>(
        &self,
        value_rx: oneshot::Receiver<T>,
        make: impl FnOnce(Arc<EditClaim>, Reply<Result<Arc<Source>, String>>) -> EditorRequest,
    ) -> Result<(T, Arc<Source>), String> {
        let source = self.wait_claim(make).await?;
        let value = value_rx
            .await
            .map_err(|_| "internal error: the edit returned no value".to_string())?;
        Ok((value, source))
    }

    /// Sends what `make` builds from the claim and the reply, and waits for the answer. A wait that runs out gives the
    /// request up for good: the editor skips it.
    async fn wait_claim(
        &self,
        make: impl FnOnce(Arc<EditClaim>, Reply<Result<Arc<Source>, String>>) -> EditorRequest,
    ) -> Result<Arc<Source>, String> {
        let claim = Arc::new(EditClaim::default());
        let guard = CancelOnDrop(Arc::clone(&claim));
        let mut answer = self.send(|reply| make(Arc::clone(&claim), reply))?;
        let source = match tokio::time::timeout(self.edit_deadline, &mut answer).await {
            Ok(answered) => answered.map_err(|_| self.closed())??,
            Err(_) if claim.cancel() => {
                return Err("The editor did not answer in time, try again".to_string());
            }
            // the editor has started the edit: its answer is on the way
            Err(_) => answer.await.map_err(|_| self.closed())??,
        };
        drop(guard);
        Ok(source)
    }

    /// Asks the editor for the road edit. When the wait runs out the edit is given up for good: the editor skips
    /// it.
    pub(crate) async fn edit_request<T: Send + 'static>(
        &self,
        label: String,
        op: impl FnOnce(&mut WayEdits, &Source) -> Result<T, EditsError> + Send + 'static,
    ) -> Result<(T, Arc<Source>), String> {
        let _turn = self.writes.lock().await;
        let (value_tx, value_rx) = oneshot::channel();
        let op: EditOp = Box::new(move |edits, source| {
            let value = op(edits, source)?;
            // the receiver is gone when the call was dropped; the edit is made all the same
            value_tx.send(value).ok();
            Ok(())
        });
        self.wait_edit(value_rx, |claim, reply| EditorRequest::Edit {
            label,
            op,
            claim,
            reply,
        })
        .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Asks for the map while an editor needs `busy` to make it; the text the call ends with.
    async fn asked_while_busy(needs: MapNeeds, busy: Duration) -> Option<String> {
        let (host, calls) = editor_link(egui::Context::default());
        let ready = tokio::time::Instant::now() + busy;
        let editor = tokio::spawn(async move {
            loop {
                while let Ok(request) = calls.rx.try_recv() {
                    if let EditorRequest::Map { reply, .. } = request {
                        let answer = if tokio::time::Instant::now() < ready {
                            Ready::NotYet("still being made".to_string())
                        } else {
                            Ready::Failed("made".to_string())
                        };
                        // a call that gave up needs no answer
                        reply.send(answer).ok();
                    }
                }
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        });
        let end = host.map(needs).await.err();
        editor.abort();
        end
    }

    #[test]
    fn the_roads_are_given_up_with_the_last_call_that_waits() {
        let ctx = egui::Context::default();
        let (host, calls) = editor_link(ctx.clone());
        let wait = || RoadWait::new(&host.road_waits, &ctx);
        let (first, second) = (wait(), wait());
        drop(first);
        assert!(!calls.take_roads_given_up(), "one still waits");
        drop(second);
        assert!(calls.take_roads_given_up());
        assert!(!calls.take_roads_given_up(), "told once");
        // a new call wants them again before the editor looked
        drop(wait());
        let mut again = wait();
        assert!(!calls.take_roads_given_up());
        // it got its answer, or ran out of time
        again.done = true;
        drop(again);
        assert!(!calls.take_roads_given_up());
    }

    #[tokio::test(start_paused = true)]
    async fn a_call_that_ran_out_of_time_says_that_the_roads_are_still_being_made() {
        let roads = MapNeeds {
            roads: true,
            ..MapNeeds::default()
        };
        let end = asked_while_busy(roads, Duration::from_hours(1)).await;
        assert_eq!(
            end.as_deref(),
            Some("still being made. They will be there in a while: call again")
        );
    }

    /// With the water and the plants the roads of a large map take minutes; a call for them does not give up
    /// before they are there.
    #[tokio::test(start_paused = true)]
    async fn a_call_waits_for_roads_that_take_minutes() {
        let busy = Duration::from_mins(10);
        let roads = MapNeeds {
            roads: true,
            ..MapNeeds::default()
        };
        assert_eq!(asked_while_busy(roads, busy).await.as_deref(), Some("made"));
        assert_eq!(
            asked_while_busy(MapNeeds::default(), busy).await.as_deref(),
            Some("still being made")
        );
    }
}
