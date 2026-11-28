// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The one tokio runtime of the agent features: the editor's MCP server and the ACP chats run on it. It is built
//! on first use and lives as long as the editor, also while editor access is off.

use tokio::runtime::{Builder, Handle, Runtime};

/// The agent runtime, built lazily.
#[derive(Default)]
pub struct AgentRuntime {
    runtime: Option<Runtime>,
}

impl AgentRuntime {
    /// A handle to the runtime; it is built on the first call (2 workers named `naves-agent`).
    ///
    /// # Errors
    ///
    /// Why the runtime could not be built.
    pub fn handle(&mut self) -> Result<Handle, String> {
        if let Some(runtime) = &self.runtime {
            return Ok(runtime.handle().clone());
        }
        let runtime = Builder::new_multi_thread()
            .worker_threads(2)
            .thread_name("naves-agent")
            .enable_all()
            .build()
            .map_err(|e| format!("no runtime: {e}"))?;
        let handle = runtime.handle().clone();
        self.runtime = Some(runtime);
        Ok(handle)
    }
}

impl Drop for AgentRuntime {
    fn drop(&mut self) {
        // never waits for a task that does not end
        if let Some(runtime) = self.runtime.take() {
            runtime.shutdown_background();
        }
    }
}
