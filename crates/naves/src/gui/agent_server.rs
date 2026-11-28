// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The editor's MCP server while "Let agents use the editor" is on: a small tokio runtime of its own that serves
//! the private endpoint with the editor host. The GUI thread never waits for it.

use eframe::egui;
use naves_core::mcp_token::{TOKEN_ENV, Token};
use serde_json::json;
use tokio::runtime::{Builder, Runtime};
use tokio::task::JoinHandle;

use crate::mcp::editor::{EditorCalls, editor_link};
use crate::mcp::endpoint::{Endpoint, serve};
use crate::mcp::host::Host;

/// The running server. Dropping it closes the endpoint and never waits for a client.
pub struct AgentServer {
    runtime: Option<Runtime>,
    task: JoinHandle<()>,
    /// A secret: never logged, never shown.
    name: String,
    /// A secret: never logged, only put in the connection the person copies.
    token: String,
}

impl AgentServer {
    /// Starts the runtime, opens the endpoint and serves it. The returned calls are what the clients ask of the
    /// editor; the GUI answers them in its frames.
    ///
    /// # Errors
    ///
    /// Why the connection could not be opened, without the endpoint name or the token.
    pub fn start(ctx: &egui::Context) -> Result<(Self, EditorCalls), String> {
        let runtime = Builder::new_multi_thread()
            .worker_threads(2)
            .thread_name("naves-agent")
            .enable_all()
            .build()
            .map_err(|e| format!("no runtime: {e}"))?;
        let token = Token::generate().map_err(|e| e.to_string())?;
        let hex = token.to_hex();
        // the listener needs the runtime's reactor
        let endpoint = runtime
            .block_on(async { Endpoint::bind(token) })
            .map_err(|e| e.kind().to_string())?;
        let name = endpoint.name().to_string();
        let (host, calls) = editor_link(ctx.clone());
        let task = runtime.spawn(serve(endpoint, move || Host::Editor(host.clone())));
        Ok((
            Self {
                runtime: Some(runtime),
                task,
                name,
                token: hex,
            },
            calls,
        ))
    }

    /// What an MCP client needs: the bridge command and the token in its environment.
    #[must_use]
    pub fn connection_json(&self) -> String {
        let command = std::env::current_exe().map_or_else(
            |_| "naves".to_string(),
            |p| p.to_string_lossy().into_owned(),
        );
        let value = json!({"mcpServers": {"naves": {
            "command": command,
            "args": ["mcp", "--attach", self.name],
            "env": {TOKEN_ENV: self.token},
        }}});
        serde_json::to_string_pretty(&value).unwrap_or_default()
    }

    /// The name and token, for tests that connect.
    #[cfg(test)]
    pub fn secrets(&self) -> (String, String) {
        (self.name.clone(), self.token.clone())
    }
}

impl Drop for AgentServer {
    fn drop(&mut self) {
        // dropping the serving task drops the endpoint and so its directory
        self.task.abort();
        if let Some(runtime) = self.runtime.take() {
            runtime.shutdown_background();
        }
    }
}
