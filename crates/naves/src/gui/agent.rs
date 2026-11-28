// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The editor's side of the MCP host: answers what the agent asked, at the start of a frame.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use naves_core::project::Project;
use naves_export::generate::Source;

use naves_export::build::BuildOutput;

use super::worker::{HeightmapState, RoadsState};
use super::{NavesApp, edit};
use crate::mcp::editor::{BuildReply, EditorRequest, Ready};
use crate::mcp::host::{MapData, MapNeeds};

/// How many requests one frame answers; the rest wait for the next frame.
const PER_FRAME: usize = 32;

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

    fn answer(&mut self, request: EditorRequest, fetching: &AtomicBool) {
        // a reply whose receiver is gone (the call ran out of time) needs no answer
        match request {
            EditorRequest::Project(reply) => {
                reply.send(self.form.project.clone()).ok();
            }
            EditorRequest::SetProject { path, value, reply } => {
                reply.send(self.set_project(&path, value)).ok();
            }
            EditorRequest::Source(reply) => {
                reply.send(self.source_for_agent()).ok();
            }
            EditorRequest::Map { needs, reply } => {
                reply.send(self.map_for_agent(needs)).ok();
            }
            EditorRequest::Build(reply) => self.build_for_agent(reply),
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
            EditorRequest::Edit { op, claim, reply } => {
                if !claim.start() {
                    // the agent was told the edit timed out: it is never made
                    reply.send(Err("The edit was given up.".to_string())).ok();
                    return;
                }
                let result = self.edit_way(op).and_then(|()| {
                    self.edit
                        .session()
                        .map(edit::EditSession::source_arc)
                        .ok_or_else(|| "The edit cannot be made: the map is not ready".to_string())
                });
                reply.send(result).ok();
            }
        }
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
        let roads = if needs.roads {
            if self.edit.session().is_some_and(|s| s.dirty) {
                self.regenerate();
                return Ready::NotYet(
                    "The roads are being generated again after the edits".to_string(),
                );
            }
            match &self.roads {
                RoadsState::Ready(generated) => Some(Arc::clone(generated)),
                RoadsState::NoOsm => None,
                RoadsState::Generating => {
                    return Ready::NotYet("The roads are being generated".to_string());
                }
                RoadsState::ToolsMissing(tools) => {
                    return Ready::Failed(format!("Roads need dayzmake: {tools}"));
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

    /// Starts a build as the Build button does and keeps the reply for the end of the build.
    fn build_for_agent(&mut self, reply: BuildReply) {
        if self.building() {
            reply
                .send(Err("A build is already running".to_string()))
                .ok();
        } else if let Some(error) = self.form.error.clone() {
            reply.send(Err(error)).ok();
        } else {
            self.start_build();
            self.build_replies.push(reply);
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
