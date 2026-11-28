// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The editor's MCP server while "Let agents use the editor" is on: a task on the agent runtime that serves the
//! private endpoint with the editor host. The GUI thread never waits for it.

use eframe::egui;
use naves_core::mcp_token::{TOKEN_ENV, Token};
use serde_json::json;
use tokio::runtime::Handle;
use tokio::task::JoinHandle;

use crate::mcp::editor::{EditorCalls, editor_link};
use crate::mcp::endpoint::{Endpoint, serve};
use crate::mcp::host::Host;

/// How an MCP client starts the bridge to this editor.
#[derive(Debug, Clone, PartialEq, Eq)]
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
    name: String,
    /// A secret: never logged, only put in the connection the person copies.
    token: String,
}

impl AgentServer {
    /// Opens the endpoint and serves it on the runtime. The returned calls are what the clients ask of the
    /// editor; the GUI answers them in its frames.
    ///
    /// # Errors
    ///
    /// Why the connection could not be opened, without the endpoint name or the token.
    pub fn start(rt: &Handle, ctx: &egui::Context) -> Result<(Self, EditorCalls), String> {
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
        let (host, calls) = editor_link(ctx.clone());
        let task = rt.spawn(serve(endpoint, move || Host::Editor(host.clone())));
        Ok((
            Self {
                task,
                dir,
                name,
                token: hex,
            },
            calls,
        ))
    }

    /// Whether the serving task has ended: the connection is closed and no client can get in.
    #[must_use]
    pub fn stopped(&self) -> bool {
        self.task.is_finished()
    }

    /// What an MCP client needs to start the bridge: the command, its arguments and the token in its environment.
    #[must_use]
    pub fn bridge_entry(&self) -> McpEntry {
        McpEntry {
            command: std::env::current_exe().unwrap_or_else(|_| "naves".into()),
            args: vec!["mcp".into(), "--attach".into(), self.name.clone()],
            env: vec![(TOKEN_ENV.to_string(), self.token.clone())],
        }
    }

    /// The bridge entry as the `mcpServers` JSON a client takes.
    #[must_use]
    pub fn connection_json(&self) -> String {
        let entry = self.bridge_entry();
        let env: serde_json::Map<String, serde_json::Value> =
            entry.env.into_iter().map(|(k, v)| (k, json!(v))).collect();
        let value = json!({"mcpServers": {"naves": {
            "command": entry.command.to_string_lossy(),
            "args": entry.args,
            "env": env,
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
