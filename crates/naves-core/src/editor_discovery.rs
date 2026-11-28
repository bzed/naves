// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! How an MCP client finds a running editor: every editor that serves agents writes one small private file
//! (`<16 hex digits>.json`) into a user-only folder, and `naves mcp --attach` reads them. The format and the
//! choice of the editor live here; reading and writing the folder is done by the binary.
//!
//! The files are untrusted input: at most [`MAX_FILE`] bytes, unknown keys refused, and an error never repeats
//! what was read (a file holds the token).

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::mcp_token::Token;

/// The most bytes of a discovery file that are read.
pub const MAX_FILE: usize = 4096;

/// The most files of the folder that are read.
pub const MAX_FILES: usize = 64;

/// The one format version.
const FORMAT: u32 = 1;

/// Why a discovery file was refused. The messages never contain what was read.
#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum DiscoveryError {
    /// The file is longer than [`MAX_FILE`].
    #[error("the file is longer than {MAX_FILE} bytes")]
    TooLong,
    /// Not JSON of the expected shape (or an unknown key).
    #[error("the file is not a discovery file (line {line}, column {column})")]
    Malformed {
        /// Where the parser stopped.
        line: usize,
        /// Where the parser stopped.
        column: usize,
    },
    /// A format version other than 1.
    #[error("the file has an unknown format version")]
    Format,
    /// The token is not 64 hex digits.
    #[error("the token is not a Náves token")]
    Token,
    /// The project is not an absolute path.
    #[error("the project is not an absolute path")]
    Project,
    /// The endpoint is empty.
    #[error("the endpoint is empty")]
    Endpoint,
}

/// The file of one running editor.
#[derive(Clone, PartialEq, Eq)]
pub struct EditorFile {
    /// The project folder the editor has open (absolute).
    pub project: PathBuf,
    /// The endpoint name of its MCP server. A secret.
    pub endpoint: String,
    /// The token of its MCP server, 64 hex digits. A secret.
    pub token: String,
    /// When the editor started, in seconds since the Unix epoch.
    pub started: u64,
}

impl std::fmt::Debug for EditorFile {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("EditorFile")
            .field("project", &self.project)
            .field("endpoint", &"…")
            .field("token", &"…")
            .field("started", &self.started)
            .finish()
    }
}

/// The file as it is written and read.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Wire {
    format: u32,
    project: PathBuf,
    endpoint: String,
    token: String,
    started: u64,
}

impl EditorFile {
    /// The file's content.
    #[must_use]
    pub fn to_json(&self) -> String {
        let wire = Wire {
            format: FORMAT,
            project: self.project.clone(),
            endpoint: self.endpoint.clone(),
            token: self.token.clone(),
            started: self.started,
        };
        // Strings and numbers only: serialising cannot fail.
        serde_json::to_string(&wire).unwrap_or_default()
    }
}

/// Reads one discovery file.
///
/// # Errors
///
/// The file is too long, not a discovery file, of another format version, or its token, project or endpoint is
/// not usable. The error does not repeat the content.
pub fn parse(bytes: &[u8]) -> Result<EditorFile, DiscoveryError> {
    if bytes.len() > MAX_FILE {
        return Err(DiscoveryError::TooLong);
    }
    let wire: Wire = serde_json::from_slice(bytes).map_err(|e| DiscoveryError::Malformed {
        line: e.line(),
        column: e.column(),
    })?;
    if wire.format != FORMAT {
        return Err(DiscoveryError::Format);
    }
    if Token::from_hex(&wire.token).is_err() {
        return Err(DiscoveryError::Token);
    }
    if !wire.project.is_absolute() {
        return Err(DiscoveryError::Project);
    }
    if wire.endpoint.is_empty() {
        return Err(DiscoveryError::Endpoint);
    }
    Ok(EditorFile {
        project: wire.project,
        endpoint: wire.endpoint,
        token: wire.token,
        started: wire.started,
    })
}

/// The editors in the order a client tries them. With `project`, only the editors that have exactly this
/// project open (both paths canonicalised by the caller). Without it: first the editors whose project contains
/// `cwd`, the deepest first, then the others, newest first.
#[must_use]
pub fn candidates(
    mut files: Vec<EditorFile>,
    cwd: &Path,
    project: Option<&Path>,
) -> Vec<EditorFile> {
    // newest first; the project breaks a tie so that the order never depends on the folder's listing
    files.sort_by(|a, b| {
        b.started
            .cmp(&a.started)
            .then_with(|| a.project.cmp(&b.project))
    });
    if let Some(project) = project {
        files.retain(|f| f.project == project);
        return files;
    }
    let (mut inside, rest): (Vec<_>, Vec<_>) =
        files.into_iter().partition(|f| cwd.starts_with(&f.project));
    // stable: equal depth stays newest first
    inside.sort_by_key(|f| std::cmp::Reverse(f.project.components().count()));
    inside.extend(rest);
    inside
}

/// The folder of the discovery files: Unix `<base>/naves-editors`, where `<base>` is `$XDG_RUNTIME_DIR` when it
/// is set and a folder, else the temporary folder; Windows `%LOCALAPPDATA%\Náves\editors`. None when Windows has
/// no `%LOCALAPPDATA%`.
#[must_use]
pub fn folder() -> Option<PathBuf> {
    #[cfg(unix)]
    {
        let base = std::env::var_os("XDG_RUNTIME_DIR")
            .map(PathBuf::from)
            .filter(|p| p.is_dir())
            .unwrap_or_else(std::env::temp_dir);
        Some(base.join("naves-editors"))
    }
    #[cfg(windows)]
    {
        let base = std::env::var_os("LOCALAPPDATA").map(PathBuf::from)?;
        Some(base.join("Náves").join("editors"))
    }
}
