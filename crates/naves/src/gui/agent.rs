// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The editor's side of the MCP host: answers what the agent asked, at the start of a frame.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use naves_core::project::Project;
use naves_export::generate::Source;

use naves_export::build::BuildOutput;

use super::edit::hit::Target;
use super::stack;
use super::viewport::{ViewFocus, WorldPoint};
use super::worker::{HeightmapState, RoadsState};
use super::{NavesApp, conversation, edit};
use crate::mcp::editor::{
    BuildReply, EditClaim, EditorRequest, Ready, ViewRect, ViewSelection, ViewState, ViewTarget,
    round_cm,
};
use crate::mcp::host::{BuiltRoads, MapData, MapNeeds};
use naves_core::edits::ElementId;

/// How many map sizes outside the map the view may be sent, and how large a rectangle may be: far enough for
/// anything real, near enough that no coordinate overflows when it is rounded.
const VIEW_REACH: f64 = 10.0;

/// How many requests one frame answers; the rest wait for the next frame.
const PER_FRAME: usize = 32;

/// The roads and what goes with them as they were before a generation that only an agent's call wants.
pub(super) struct RoadsBefore {
    roads: RoadsState,
    problems: Vec<super::problems::Problem>,
    serial: u64,
    /// The edits they were made from.
    edits: Option<super::RoadsEdits>,
}

/// What a call that needs the roads hears while they are made.
const BEING_MADE: &str = "The roads are being generated";

/// What an edit request hears when the agent gave it up before the editor ran it.
const GIVEN_UP: &str = "The edit was given up.";

impl NavesApp {
    /// Answers the waiting requests of the agent (at most [`PER_FRAME`]).
    pub(super) fn answer_agent(&mut self) {
        let Some(calls) = self.agent_calls.take() else {
            return;
        };
        let fetching = calls.fetch_flag();
        let mut answered = 0;
        while answered < PER_FRAME
            && let Some(request) = calls.try_next()
        {
            self.answer(request, &fetching);
            answered += 1;
        }
        if answered == PER_FRAME {
            // there may be more: they wait for the next frame
            calls.request_repaint();
        }
        self.agent_calls = Some(calls);
    }

    #[expect(
        clippy::too_many_lines,
        reason = "one arm per request of the agent, in the order of the tools"
    )]
    fn answer(&mut self, request: EditorRequest, fetching: &AtomicBool) {
        // a reply whose receiver is gone (the call ran out of time) needs no answer
        match request {
            EditorRequest::ViewGet(reply) => {
                reply.send(self.view_state()).ok();
            }
            EditorRequest::ViewGo { target, reply } => {
                let answer = self.view_go(target).map(|()| self.view_state());
                reply.send(answer).ok();
            }
            EditorRequest::Project(reply) => {
                reply.send(self.form.project.clone()).ok();
            }
            EditorRequest::SetProject { path, value, reply } => {
                reply.send(self.set_project(&path, value)).ok();
            }
            EditorRequest::Source(reply) => {
                reply.send(self.source_for_agent()).ok();
            }
            // a call that was given up before its request came up must not start a generation
            EditorRequest::Map { reply, .. } if reply.is_closed() => {}
            EditorRequest::Map { needs, reply } => {
                reply.send(self.map_for_agent(needs)).ok();
            }
            EditorRequest::BuiltRoads(reply) => {
                reply.send(self.built_for_agent()).ok();
            }
            EditorRequest::Build(reply) => self.build_for_agent(reply),
            EditorRequest::OsmImport { refresh, reply } => {
                self.osm_import_for_agent(refresh, reply);
            }
            EditorRequest::Dir(reply) => {
                reply.send(self.form.dir().to_path_buf()).ok();
            }
            EditorRequest::FetchStarting(reply) => {
                let answer = if self.fetch.is_some() || fetching.load(Ordering::Acquire) {
                    Err("A fetch is already running in the editor".to_string())
                } else {
                    // both are on this thread: no fetch can start between the check and the flag
                    fetching.store(true, Ordering::Release);
                    Ok(self.form.dir().to_path_buf())
                };
                if reply.send(answer).is_err() {
                    // the call gave up before it heard: no fetch will run
                    fetching.store(false, Ordering::Release);
                }
            }
            EditorRequest::ImageryAdded(reply) => {
                self.adopt_saved_imagery();
                reply.send(()).ok();
            }
            EditorRequest::Edit {
                label,
                op,
                claim,
                reply,
            } => {
                let result = self.claimed_edit(&claim, label, |app| app.edit_way(op));
                reply.send(result).ok();
            }
            EditorRequest::EditTerrain {
                label,
                op,
                claim,
                reply,
            } => {
                let result = self.claimed_edit(&claim, label, |app| app.edit_terrain(op));
                reply.send(result).ok();
            }
            EditorRequest::EditGround {
                label,
                op,
                claim,
                reply,
            } => {
                let result = self.claimed_edit(&claim, label, |app| app.edit_ground(op));
                reply.send(result).ok();
            }
            EditorRequest::EditObjects {
                label,
                op,
                claim,
                reply,
            } => {
                let result = self.claimed_edit(&claim, label, |app| app.edit_objects(op));
                reply.send(result).ok();
            }
            EditorRequest::DeleteObject {
                label,
                id,
                claim,
                reply,
            } => {
                let result = self.claimed_edit(&claim, label, |app| app.delete_object(id));
                reply.send(result).ok();
            }
            EditorRequest::Catalog(reply) => {
                let answer = match (self.catalog.as_ref(), self.catalog_job.is_some()) {
                    (Some(catalog), _) => Ready::Now(Arc::clone(catalog)),
                    (None, true) => {
                        Ready::NotYet("The game's models are still being read".to_string())
                    }
                    (None, false) => Ready::Failed(
                        "The game's models could not be read; the Roads and Objects lists say why"
                            .to_string(),
                    ),
                };
                reply.send(answer).ok();
            }
            EditorRequest::Models(reply) => {
                let answer = match self.browser.shared() {
                    Ok(read) => Ready::Now(read),
                    Err(super::models::ModelsState::Reading) => {
                        Ready::NotYet("The models of the game are still being read".to_string())
                    }
                    Err(super::models::ModelsState::Failed(why)) => Ready::Failed(why),
                };
                let missing = self.mods.missing.iter().map(ToString::to_string).collect();
                reply.send((answer, missing)).ok();
            }
        }
    }

    /// Makes the edit an agent asked for, unless the agent was told its wait ran out: then it is never made (the
    /// editor skipped the request). Answers the source layer after the edit.
    fn claimed_edit(
        &mut self,
        claim: &EditClaim,
        label: String,
        edit: impl FnOnce(&mut Self) -> Result<(), String>,
    ) -> Result<Arc<Source>, String> {
        if !claim.start() {
            return Err(GIVEN_UP.to_string());
        }
        self.recorded_edit(label, edit)
    }

    /// Makes the edit an agent asked for and records it as a row of the chat: what it changed, the undo step that
    /// has it and where the change is on the map (a change of `edits/terrain.toml` or `edits/objects.toml` leaves the
    /// roads alone, so it frames no place). Answers the source layer after the edit, as the request's answer.
    fn recorded_edit(
        &mut self,
        label: String,
        edit: impl FnOnce(&mut Self) -> Result<(), String>,
    ) -> Result<Arc<Source>, String> {
        // the ways as they were, to see what the edit changed on the map
        let before = self.projected_ways();
        let result = edit(self).and_then(|()| self.source_after_edit());
        if result.is_ok() {
            self.record_map_edit(label, &before);
        }
        result
    }

    /// The source layer after an edit the editor just made, as the answer of the edit's request.
    fn source_after_edit(&mut self) -> Result<Arc<Source>, String> {
        self.edit
            .session()
            .map(edit::EditSession::source_arc)
            .ok_or_else(|| "The edit cannot be made: the map is not ready".to_string())
    }

    /// The road ways as the session shows them; empty without a session.
    fn projected_ways(&self) -> Vec<edit::ProjectedWay> {
        self.edit
            .session()
            .map(|session| session.projected().to_vec())
            .unwrap_or_default()
    }

    /// Adds the chat's row for an edit an agent just made: what it changed, the undo step that has it and where
    /// the change is. The rows come from the editor, so they say what really happened whatever the agent calls its
    /// tools, and they are there whether or not the chat has an agent of its own.
    fn record_map_edit(&mut self, label: String, before: &[edit::ProjectedWay]) {
        let Some((step, at)) = self.edit.session().and_then(|session| {
            let step = session.last_step()?;
            Some((step, edit::changed_bounds(before, session.projected())))
        }) else {
            return;
        };
        self.chat
            .push(conversation::Entry::MapEdit { label, step, at });
    }

    /// The aspect (width over height) of the active view; 1 before it was drawn.
    fn view_aspect(&self) -> f64 {
        let (w, h) = (
            f64::from(self.map_rect.width()),
            f64::from(self.map_rect.height()),
        );
        if w.is_finite() && h.is_finite() && w > 0.0 && h > 0.0 {
            w / h
        } else {
            1.0
        }
    }

    /// What the editor shows, for the agent.
    pub(super) fn view_state(&self) -> ViewState {
        let size = self.form.project.map_size_m();
        let aspect = self.view_aspect();
        let rect = match self.views.active().focus() {
            Some(focus) => {
                let (w, h) = if aspect >= 1.0 {
                    (focus.span_m * aspect, focus.span_m)
                } else {
                    (focus.span_m, focus.span_m / aspect)
                };
                ViewRect {
                    x0: round_cm(focus.center.x - w / 2.0),
                    y0: round_cm(focus.center.y - h / 2.0),
                    x1: round_cm(focus.center.x + w / 2.0),
                    y1: round_cm(focus.center.y + h / 2.0),
                }
            }
            None => ViewRect {
                x0: 0.0,
                y0: 0.0,
                x1: round_cm(size),
                y1: round_cm(size),
            },
        };
        let id =
            |raw: i64| ElementId::from_raw(raw).map_or_else(|| raw.to_string(), |i| i.to_string());
        let selection = self.selection.as_ref().map(|s| {
            let (way, node) = match s.target.as_ref() {
                Some(Target::Way(way)) => (Some(id(*way)), None),
                Some(Target::Node { node, way }) => (Some(id(*way)), Some(id(*node))),
                Some(
                    Target::Shape(_)
                    | Target::GroundArea(_)
                    | Target::Model(_)
                    | Target::Built(_)
                    | Target::Span(_),
                )
                | None => (None, None),
            };
            ViewSelection {
                level: s.level.id().to_string(),
                title: s.title.clone(),
                at: [round_cm(s.at.x), round_cm(s.at.y)],
                way,
                node,
            }
        });
        ViewState {
            rect,
            level: self.panel.active.id().to_string(),
            base_map: stack::overlay_id(self.panel.base).to_string(),
            layers: self.panel.on.iter().map(|l| l.id().to_string()).collect(),
            tool: self.tool.0.to_string(),
            selection,
            pointer: self.hover.map(|p| [round_cm(p.x), round_cm(p.y)]),
        }
    }

    /// Moves the active view. A rectangle is fitted into the view's shape; a point keeps the span.
    ///
    /// # Errors
    ///
    /// The target is more than ten map sizes away from the map: nothing moves.
    pub(super) fn view_go(&mut self, target: ViewTarget) -> Result<(), String> {
        let reach = VIEW_REACH * self.form.project.map_size_m();
        // the centre and the extent (the ends of a rectangle may be far apart, but not so far that the numbers
        // overflow when they are rounded)
        let (centre, extent) = match target {
            ViewTarget::Rect { x0, y0, x1, y1 } => (
                [x0 + (x1 - x0) / 2.0, y0 + (y1 - y0) / 2.0],
                [x1 - x0, y1 - y0],
            ),
            ViewTarget::Point { x, y } => ([x, y], [0.0, 0.0]),
        };
        if centre.into_iter().chain(extent).any(|v| v.abs() > reach) {
            return Err("the rectangle is far outside the map".to_string());
        }
        let aspect = self.view_aspect();
        let focus = match target {
            ViewTarget::Rect { x0, y0, x1, y1 } => {
                let (w, h) = (x1 - x0, y1 - y0);
                let span_m = if aspect >= 1.0 {
                    h.max(w / aspect)
                } else {
                    w.max(h * aspect)
                };
                ViewFocus {
                    center: WorldPoint {
                        x: x0 + w / 2.0,
                        y: y0 + h / 2.0,
                    },
                    span_m,
                }
            }
            ViewTarget::Point { x, y } => ViewFocus {
                center: WorldPoint { x, y },
                span_m: self
                    .views
                    .active()
                    .focus()
                    .map_or_else(|| self.form.project.map_size_m(), |f| f.span_m),
            },
        };
        if focus.span_m.is_finite() && focus.center.x.is_finite() && focus.center.y.is_finite() {
            self.views.active_mut().set_focus(focus);
        }
        Ok(())
    }

    fn set_project(&mut self, path: &str, value: serde_json::Value) -> Result<Project, String> {
        let updated = self
            .form
            .project
            .with_value(path, value)
            .map_err(|e| e.to_string())?;
        let before = std::mem::replace(&mut self.form.project, updated);
        self.settings_changed();
        if let Some(error) = self.form.error.take() {
            self.form.project = before;
            return Err(error);
        }
        Ok(self.form.project.clone())
    }

    /// The heightmap, the surfaces, the imagery and, when asked for, the roads, from what the editor holds.
    /// Roads that the edits have not been built into are generated again first.
    fn map_for_agent(&mut self, needs: MapNeeds) -> Ready<MapData> {
        let data = match &self.heightmap {
            HeightmapState::Ready(data) => Arc::clone(data),
            HeightmapState::Loading => {
                return Ready::NotYet("The map is still being loaded".to_string());
            }
            HeightmapState::NoDem => {
                return Ready::Failed(
                    "The project has no elevation data yet: add DEM files to sources.dem"
                        .to_string(),
                );
            }
            HeightmapState::Failed(error) => {
                return Ready::Failed(format!("The map could not be made: {error}"));
            }
        };
        if needs.surfaces
            && let Some(problem) = &data.copy_problem
        {
            // the editor shows the map without OpenStreetMap ground; an agent must not take that for the truth
            return Ready::Failed(format!(
                "The ground surfaces need the project's OpenStreetMap copy: {}",
                crate::mcp::with_tool_hint(problem)
            ));
        }
        let roads = if needs.roads {
            // a generation that runs or waits has the edits of now ([`NavesApp::restart_outdated_roads`]): the call waits
            // for it, and starts none
            if let Some(what) = self.roads_being_made() {
                return Ready::NotYet(what);
            }
            if self.edit.session().is_some_and(|s| s.dirty) {
                let before = RoadsBefore {
                    roads: self.roads.clone(),
                    problems: self.road_problems.clone(),
                    serial: self.roads_serial,
                    edits: self.roads_edits.clone(),
                };
                self.regenerate();
                // no generation starts when there is nothing to place any more
                if let Some(what) = self.roads_being_made() {
                    self.roads_before_agent = Some(before);
                    return Ready::NotYet(what);
                }
            }
            match &self.roads {
                RoadsState::Ready(generated) => Some(Arc::clone(generated)),
                RoadsState::NoOsm => None,
                RoadsState::NoDem => {
                    return Ready::Failed(
                        "The project has no elevation data yet: add DEM files to sources.dem"
                            .to_string(),
                    );
                }
                RoadsState::Generating => return Ready::NotYet(BEING_MADE.to_string()),
                RoadsState::ToolsMissing(tools) => {
                    return Ready::Failed(format!("Roads need the game's files: {tools}"));
                }
                RoadsState::Failed(error) => return Ready::Failed(error.clone()),
            }
        } else {
            None
        };
        Ready::Now(MapData {
            project: self.form.project.clone(),
            heightmap: Arc::clone(&data.heightmap),
            surfaces: Some(Arc::clone(&data.surfaces)),
            imagery: data.imagery.clone(),
            roads,
        })
    }

    /// What the generation of the roads that runs or waits is doing; none when there is none.
    fn roads_being_made(&self) -> Option<String> {
        if self.roads_job.is_none() && !self.roads_due {
            return None;
        }
        Some(if self.roads_stopping.is_some() {
            format!("{BEING_MADE} (the last generation is being stopped)")
        } else if self.roads_job.is_none() {
            format!("{BEING_MADE} (the map data is being read)")
        } else {
            format!("{BEING_MADE} ({})", self.roads_progress.text())
        })
    }

    /// The roads of the last generation for a call that does not wait for one and starts none. Roads that the way edits
    /// have changed since do not count; an edit of the terrain or the objects leaves the ids of what was built.
    fn built_for_agent(&self) -> BuiltRoads {
        if let Some(what) = self.roads_being_made() {
            return BuiltRoads::BeingMade(what);
        }
        let ways = self.edit.session().map(|s| &s.source.edits);
        let same = match (&self.roads_edits, ways) {
            (Some(edits), Some(ways)) => edits.ways == *ways,
            _ => true,
        };
        match &self.roads {
            RoadsState::Ready(generated) if same => BuiltRoads::Ready(Arc::clone(generated)),
            _ => BuiltRoads::None,
        }
    }

    /// Ends what only agents' calls wanted that were all given up: the generation of the roads (the map goes back to the
    /// roads before it, marked as older than the edits) and the generating part of a build.
    pub(super) fn drop_given_up_work(&mut self) {
        let given_up = self
            .agent_calls
            .as_ref()
            .is_some_and(crate::mcp::editor::EditorCalls::take_roads_given_up);
        if given_up && let Some(before) = self.roads_before_agent.take() {
            self.stop_roads();
            self.roads = before.roads;
            self.road_problems = before.problems;
            self.roads_serial = before.serial;
            self.roads_edits = before.edits;
            self.old_roads = None;
            if let Some(session) = self.edit.session_mut() {
                session.dirty = true;
            }
        }
        if !self.build_replies.is_empty()
            && self.build_replies.iter().all(BuildReply::is_closed)
            && let Some(worker) = &self.worker
        {
            worker.stop();
        }
    }

    /// Starts a build as the Build button does and keeps the reply for the end of the build.
    pub(super) fn build_for_agent(&mut self, reply: BuildReply) {
        match self.start_build() {
            Ok(()) => self.build_replies.push(reply),
            Err(error) => {
                reply.send(Err(error)).ok();
            }
        }
    }

    /// Answers the agent's builds that wait.
    pub(super) fn answer_builds(&mut self, result: &Result<BuildOutput, String>) {
        if self.build_replies.is_empty() {
            return;
        }
        let progress = self.build_progress.clone();
        for reply in std::mem::take(&mut self.build_replies) {
            reply
                .send(result.clone().map(|output| (output, progress.clone())))
                .ok();
        }
    }

    fn source_for_agent(&self) -> Ready<Arc<Source>> {
        match &self.edit {
            edit::EditState::Ready(session) => Ready::Now(session.source_arc()),
            edit::EditState::Loading => {
                Ready::NotYet("The map data is still being read".to_string())
            }
            edit::EditState::Failed(error) => Ready::Failed(format!(
                "The map data for editing could not be read: {error}"
            )),
            edit::EditState::None => Ready::Failed(
                "The project has no elevation data yet: add DEM files to sources.dem".to_string(),
            ),
        }
    }
}
