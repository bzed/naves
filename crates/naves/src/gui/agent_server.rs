// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The editor's MCP server while "Let agents use the editor" is on: a task on the agent runtime that serves the
//! private endpoint with the editor host. The GUI thread never waits for it.

use eframe::egui;
use naves_core::mcp_token::{TOKEN_ENV, Token};
use serde_json::json;
use tokio::runtime::Handle;
use tokio::task::JoinHandle;

use crate::mcp::discovery::Registration;
use crate::mcp::editor::{EditorCalls, editor_link};
use crate::mcp::endpoint::{Endpoint, serve};
use crate::mcp::host::Host;

/// How an MCP client starts the bridge to this editor.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(
    not(test),
    expect(
        dead_code,
        reason = "the ACP session of the next task starts the agent with it"
    )
)]
pub struct McpEntry {
    /// The program: this executable.
    pub command: std::path::PathBuf,
    /// Its arguments.
    pub args: Vec<String>,
    /// Its environment; holds the token, so it is never logged.
    pub env: Vec<(String, String)>,
}

/// The running server. Dropping it closes the endpoint and never waits for a client.
pub struct AgentServer {
    task: JoinHandle<()>,
    /// The socket's private directory (Unix), removed at once when the server is dropped.
    dir: Option<std::path::PathBuf>,
    /// A secret: never logged, never shown.
    #[cfg_attr(
        not(test),
        expect(
            dead_code,
            reason = "the ACP session of the next task starts the agent with it"
        )
    )]
    name: String,
    /// A secret: never logged, never shown.
    #[cfg_attr(
        not(test),
        expect(
            dead_code,
            reason = "the ACP session of the next task starts the agent with it"
        )
    )]
    token: String,
    /// The discovery file that lets `naves mcp --attach` find this editor; removed with the server.
    _registration: Registration,
}

impl AgentServer {
    /// Opens the endpoint, writes the discovery file of the editor with `project` open (into `folder`, or the user's discovery folder) and serves the endpoint
    /// on the runtime. The returned calls are what the clients ask of the
    /// editor; the GUI answers them in its frames.
    ///
    /// # Errors
    ///
    /// Why the connection could not be opened, without the endpoint name or the token.
    pub fn start(
        rt: &Handle,
        ctx: &egui::Context,
        project: &std::path::Path,
        folder: Option<&std::path::Path>,
    ) -> Result<(Self, EditorCalls), String> {
        let token = Token::generate().map_err(|e| e.to_string())?;
        let hex = token.to_hex();
        // the listener needs the runtime's reactor
        let endpoint = {
            let _entered = rt.enter();
            Endpoint::bind(token)
        }
        .map_err(|e| e.kind().to_string())?;
        let name = endpoint.name().to_string();
        let dir = endpoint.dir().map(std::path::Path::to_path_buf);
        let registration = match folder {
            Some(folder) => Registration::create_in(folder, project, &name, &hex),
            None => Registration::create(project, &name, &hex),
        }
        .map_err(|e| format!("the discovery file could not be written: {}", e.kind()))?;
        let (host, calls) = editor_link(ctx.clone());
        let task = rt.spawn(serve(endpoint, move || Host::Editor(host.clone())));
        Ok((
            Self {
                task,
                dir,
                name,
                token: hex,
                _registration: registration,
            },
            calls,
        ))
    }

    /// Whether the serving task has ended: the connection is closed and no client can get in.
    #[must_use]
    pub fn stopped(&self) -> bool {
        self.task.is_finished()
    }

    /// What an MCP client needs to start the bridge to exactly this editor: the command, its arguments and the
    /// token in its environment. Holds a secret: only for the agent the editor starts itself.
    #[must_use]
    #[cfg_attr(
        not(test),
        expect(
            dead_code,
            reason = "the ACP session of the next task starts the agent with it"
        )
    )]
    pub fn bridge_entry(&self) -> McpEntry {
        McpEntry {
            command: std::env::current_exe().unwrap_or_else(|_| "naves".into()),
            args: vec!["mcp".into(), "--attach".into(), self.name.clone()],
            env: vec![(TOKEN_ENV.to_string(), self.token.clone())],
        }
    }

    /// The entry that never changes, as the `mcpServers` JSON a client takes: `naves mcp --attach`, which finds
    /// the running editor itself. Holds no secret.
    #[must_use]
    pub fn connection_json() -> String {
        let command = std::env::current_exe().unwrap_or_else(|_| "naves".into());
        let value = json!({"mcpServers": {"naves": {
            "command": command.to_string_lossy(),
            "args": ["mcp", "--attach"],
        }}});
        serde_json::to_string_pretty(&value).unwrap_or_default()
    }

    /// Ends the serving task, as a failure of the listener would.
    #[cfg(test)]
    pub fn stop_serving(&self) {
        self.task.abort();
    }

    /// The directory of the socket, for tests.
    #[cfg(test)]
    pub fn socket_dir(&self) -> Option<std::path::PathBuf> {
        self.dir.clone()
    }

    /// The name and token, for tests that connect.
    #[cfg(test)]
    pub fn secrets(&self) -> (String, String) {
        (self.name.clone(), self.token.clone())
    }
}

impl Drop for AgentServer {
    fn drop(&mut self) {
        self.task.abort();
        // The aborted task drops the endpoint (and its directory) when the runtime gets to it, which may be
        // after the process has ended: remove the directory now.
        if let Some(dir) = &self.dir
            && let Err(e) = std::fs::remove_dir_all(dir)
            && e.kind() != std::io::ErrorKind::NotFound
        {
            tracing::warn!("the socket directory could not be removed: {e}");
        }
    }
}
