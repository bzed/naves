// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The agents Settings → Agent offers to set up: the program that speaks ACP for each, and where its own
//! documentation says so.
//!
//! The programs change with the agents' releases, so the table is checked against each agent's documentation
//! whenever it is touched, and the manual says where to look when one of them has changed.

use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::path::PathBuf;

use naves_core::prefs::{AgentCommand, MAX_AGENTS};

use super::register;

/// An agent that can be set up with one click.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Preset {
    /// The id the entry gets when the id is still free, 1 to 64 characters of `a-z`, `0-9` and `-`.
    pub id: &'static str,
    /// The name shown in the GUI and in the chat's header.
    pub name: &'static str,
    /// The program that speaks ACP for the agent; it must be on `PATH` or given as a full path.
    pub program: &'static str,
    /// The arguments that make the program speak ACP.
    pub args: &'static [&'static str],
    /// Where the agent's documentation says how it is started and how it is installed.
    pub docs: &'static str,
}

/// The presets, in the order they are offered.
///
/// Verified against the agents' own documentation and the ACP registry on 2026-12-01: Claude Code's adapter is
/// `claude-agent-acp` (`@agentclientprotocol/claude-agent-acp`, formerly Zed's `claude-code-acp`), Codex is
/// `codex-acp` (`@agentclientprotocol/codex-acp`), Gemini CLI takes `--acp` (`--experimental-acp` was the old
/// name), Mistral Vibe ships `vibe-acp`, and `OpenCode`'s subcommand is `opencode acp`.
pub const PRESETS: [Preset; 5] = [
    Preset {
        id: "claude",
        name: "Claude Agent",
        program: "claude-agent-acp",
        args: &[],
        docs: "https://github.com/agentclientprotocol/claude-agent-acp",
    },
    Preset {
        id: "codex",
        name: "Codex",
        program: "codex-acp",
        args: &[],
        docs: "https://github.com/agentclientprotocol/codex-acp",
    },
    Preset {
        id: "gemini",
        name: "Gemini CLI",
        program: "gemini",
        args: &["--acp"],
        docs: "https://geminicli.com/docs/cli/acp-mode/",
    },
    Preset {
        id: "vibe",
        name: "Mistral Vibe",
        program: "vibe-acp",
        args: &[],
        docs: "https://github.com/mistralai/mistral-vibe",
    },
    Preset {
        id: "opencode",
        name: "OpenCode",
        program: "opencode",
        args: &["acp"],
        docs: "https://github.com/anomalyco/opencode",
    },
];

impl Preset {
    /// Where the program is, when it is installed: the `path` given is searched, not the process's own `PATH`
    /// (the settings window passes the one it shows).
    #[must_use]
    pub fn found(&self, path: Option<&OsStr>) -> Option<PathBuf> {
        register::find_program_in(self.program, path)
    }

    /// The entry this preset sets up, under `id`.
    #[must_use]
    pub fn agent(&self, id: String) -> AgentCommand {
        AgentCommand {
            id,
            name: self.name.to_string(),
            command: PathBuf::from(self.program),
            args: self.args.iter().map(|arg| (*arg).to_string()).collect(),
            chosen: BTreeMap::new(),
            models: Vec::new(),
        }
    }
}

/// The id of a new entry that comes from `preset`: the preset's own id while it is free, else the first free
/// `custom-{n}`.
#[must_use]
pub fn new_id(preset: &str, taken: impl Fn(&str) -> bool) -> String {
    if !taken(preset) {
        return preset.to_string();
    }
    // a list holds at most `MAX_AGENTS` entries, so the search ends within it
    (1..=MAX_AGENTS)
        .map(|n| format!("custom-{n}"))
        .find(|id| !taken(id))
        .unwrap_or_else(|| "custom".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn valid(preset: &Preset) -> bool {
        preset.agent(preset.id.to_string()).check().is_ok()
    }

    #[test]
    fn every_preset_is_a_usable_entry() {
        for preset in PRESETS {
            assert!(valid(&preset), "{}", preset.id);
            assert!(preset.docs.starts_with("https://"), "{}", preset.id);
            assert!(!preset.program.is_empty() && !preset.name.is_empty());
        }
        assert_eq!(
            PRESETS.map(|p| p.id),
            ["claude", "codex", "gemini", "vibe", "opencode"]
        );
        let gemini = PRESETS.iter().find(|p| p.id == "gemini").unwrap();
        assert_eq!(gemini.args, ["--acp"]);
        let opencode = PRESETS.iter().find(|p| p.id == "opencode").unwrap();
        assert_eq!(opencode.args, ["acp"]);
    }

    #[test]
    fn the_id_of_a_new_entry_is_free() {
        assert_eq!(new_id("codex", |_| false), "codex");
        assert_eq!(new_id("codex", |id| id == "codex"), "custom-1");
        assert_eq!(
            new_id("codex", |id| id == "codex" || id == "custom-1"),
            "custom-2"
        );
    }
}
