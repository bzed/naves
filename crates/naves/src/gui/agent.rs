// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The editor's side of the MCP host: answers what the agent asked, at the start of a frame.

use std::sync::Arc;

use naves_core::project::Project;
use naves_export::generate::Source;

use super::{NavesApp, edit};
use crate::mcp::editor::{EditorRequest, Ready};

/// How many requests one frame answers; the rest wait for the next frame.
const PER_FRAME: usize = 32;

impl NavesApp {
    /// Answers the waiting requests of the agent (at most [`PER_FRAME`]).
    pub(super) fn answer_agent(&mut self) {
        let Some(calls) = self.agent_calls.take() else {
            return;
        };
        let mut answered = 0;
        while answered < PER_FRAME
            && let Some(request) = calls.try_next()
        {
            self.answer(request);
            answered += 1;
        }
        if answered == PER_FRAME {
            // there may be more: they wait for the next frame
            calls.request_repaint();
        }
        self.agent_calls = Some(calls);
    }

    fn answer(&mut self, request: EditorRequest) {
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
