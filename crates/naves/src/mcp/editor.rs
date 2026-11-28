// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The MCP host of the running editor. A tool call becomes an [`EditorRequest`] that goes to the GUI thread
//! over a bounded queue; the GUI answers it at the start of a frame (`gui/agent.rs`). Requests carry only
//! `Send` data, so nothing here names the GUI's own types.

use std::sync::Arc;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::mpsc::{Receiver, SyncSender, TrySendError, sync_channel};
use std::time::Duration;

use eframe::egui;
use naves_core::edits::{EditsError, WayEdits};
use naves_core::project::Project;
use naves_export::generate::Source;
use tokio::sync::oneshot;

/// Where the answer to a request goes.
pub type Reply<T> = oneshot::Sender<T>;

/// An edit of the road edits, run by the GUI through its edit session.
pub type EditOp = Box<dyn FnOnce(&mut WayEdits, &Source) -> Result<(), EditsError> + Send>;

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

/// A question to the editor.
pub enum EditorRequest {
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
        /// The edit.
        op: EditOp,
        /// Run the edit only when [`EditClaim::start`] says so.
        claim: Arc<EditClaim>,
        /// The source layer after the edit, or why it was not made.
        reply: Reply<Result<Arc<Source>, String>>,
    },
}

/// The receiving end, held by the editor.
pub struct EditorCalls {
    rx: Receiver<EditorRequest>,
    ctx: egui::Context,
}

impl EditorCalls {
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
/// How often a call asks again while the map data is not there.
const SOURCE_RETRY: Duration = Duration::from_millis(200);

const CLOSED: &str = "The editor has closed.";

/// The tools' view of the running editor.
#[derive(Clone)]
pub struct EditorHost {
    tx: SyncSender<EditorRequest>,
    ctx: egui::Context,
    /// Held around an edit, so that agent edits run in order.
    writes: Arc<tokio::sync::Mutex<()>>,
    /// How long an edit waits for the editor.
    edit_deadline: Duration,
}

/// The host for the tools and the end for the editor.
#[must_use]
#[cfg_attr(
    not(test),
    expect(dead_code, reason = "the editor starts it (phase 2, Task 7)")
)]
pub fn editor_link(ctx: egui::Context) -> (EditorHost, EditorCalls) {
    let (tx, rx) = sync_channel(64);
    (
        EditorHost {
            tx,
            ctx: ctx.clone(),
            writes: Arc::new(tokio::sync::Mutex::new(())),
            edit_deadline: ASK_DEADLINE,
        },
        EditorCalls { rx, ctx },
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

    /// Puts the request `make` builds in the queue; the answer comes on the returned receiver.
    fn send<T>(
        &self,
        make: impl FnOnce(Reply<T>) -> EditorRequest,
    ) -> Result<oneshot::Receiver<T>, String> {
        let (reply, answer) = oneshot::channel();
        match self.tx.try_send(make(reply)) {
            Ok(()) => {}
            Err(TrySendError::Full(_)) => return Err("The editor is busy, try again".to_string()),
            Err(TrySendError::Disconnected(_)) => return Err(CLOSED.to_string()),
        }
        self.ctx.request_repaint();
        Ok(answer)
    }

    /// Sends the request `make` builds and waits for its answer.
    async fn ask<T>(&self, make: impl FnOnce(Reply<T>) -> EditorRequest) -> Result<T, String> {
        let answer = self.send(make)?;
        match tokio::time::timeout(ASK_DEADLINE, answer).await {
            Ok(Ok(value)) => Ok(value),
            Ok(Err(_)) => Err(CLOSED.to_string()),
            Err(_) => Err("The editor did not answer in time, try again".to_string()),
        }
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

    /// The source layer; waits while the editor reads it.
    pub(super) async fn source(&self) -> Result<Arc<Source>, String> {
        let deadline = tokio::time::Instant::now() + SOURCE_DEADLINE;
        loop {
            match self.ask(EditorRequest::Source).await? {
                Ready::Now(source) => return Ok(source),
                Ready::Failed(text) => return Err(text),
                Ready::NotYet(text) => {
                    if tokio::time::Instant::now() >= deadline {
                        return Err(text);
                    }
                    tokio::time::sleep(SOURCE_RETRY).await;
                }
            }
        }
    }

    pub(super) async fn edit_ways<T: Send + 'static>(
        &self,
        op: impl FnOnce(&mut WayEdits, &Source) -> Result<T, EditsError> + Send + 'static,
    ) -> Result<(T, Arc<Source>), String> {
        // an edit needs the map data; wait for it before taking the turn
        self.source().await?;
        self.edit_request(op).await
    }

    /// Asks the editor for the edit. When the wait runs out the edit is given up for good: the editor skips it.
    pub(crate) async fn edit_request<T: Send + 'static>(
        &self,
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
        let claim = Arc::new(EditClaim::default());
        let mut answer = self.send(|reply| EditorRequest::Edit {
            op,
            claim: Arc::clone(&claim),
            reply,
        })?;
        let source = match tokio::time::timeout(self.edit_deadline, &mut answer).await {
            Ok(answered) => answered.map_err(|_| CLOSED.to_string())??,
            Err(_) if claim.cancel() => {
                return Err("The editor did not answer in time, try again".to_string());
            }
            // the editor has started the edit: its answer is on the way
            Err(_) => answer.await.map_err(|_| CLOSED.to_string())??,
        };
        let value = value_rx
            .await
            .map_err(|_| "internal error: the edit returned no value".to_string())?;
        Ok((value, source))
    }
}
