// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The fits of earlier builds, kept in the user's cache folder: one file per [`FitKey`].
//!
//! A fit holds every input of a fit, so a line, a start, a goal, a piece as the catalog reads it or a rule that
//! changed misses by itself; only a change of [`naves_core::roadfit::fit_line_with`] needs
//! [`naves_core::roadfit::FIT_EPOCH`], whose folder is the only one that is read (the folders of other epochs are
//! removed by [`FitCache::open`]).
//!
//! A file is `serde_json` with `float_roundtrip`, so a fit read back is bit for bit the fit that was written, and a
//! damaged file, a file of another key or a fit that does not fit its pieces ([`naves_core::roadfit::check_fit`]) is a
//! miss: the fit is made again.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use naves_core::roadfit::{FIT_EPOCH, FitKey, FitStore, StretchFit};

use crate::tools::Tools;

/// A cache file larger than this is a miss; [`FitCache::get`] checks the size before it reads.
pub const MAX_ENTRY_BYTES: u64 = 16 * 1024 * 1024;
/// The folder is trimmed to this size after a build, oldest files first ([`FitCache::trim`]).
pub const MAX_CACHE_BYTES: u64 = 2 * 1024 * 1024 * 1024;
/// `NAVES_CACHE=off` builds without the fits of earlier builds.
pub const CACHE_ENV: &str = "NAVES_CACHE";

/// The folder of the fits inside the cache folder; the epoch is a folder in it.
const FIT_DIR: &str = "fit";

/// What one cache file holds: the key it is for, so that the file of another key is a miss, and the fit.
#[derive(Debug, serde::Serialize, serde::Deserialize)]
struct Entry {
    key: String,
    fit: StretchFit,
}

/// The fits of earlier builds: `<cache_dir>/fit/<FIT_EPOCH>/<hex[0..2]>/<hex>.json`.
#[derive(Debug)]
pub struct FitCache {
    dir: PathBuf,
}

/// `key` as 64 lower-case hex digits, the name of its file.
fn hex(key: &FitKey) -> String {
    use std::fmt::Write as _;

    key.0.iter().fold(String::new(), |mut out, byte| {
        let _ = write!(out, "{byte:02x}");
        out
    })
}

impl FitCache {
    /// Opens the folder of this epoch under `cache_dir` (creating it) and removes the folders of other epochs: a fit
    /// of another epoch is not the fit this code makes.
    pub fn open(cache_dir: &Path) -> FitCache {
        let root = cache_dir.join(FIT_DIR);
        let dir = root.join(FIT_EPOCH.to_string());
        if let Err(e) = std::fs::create_dir_all(&dir) {
            tracing::warn!(
                folder = %dir.display(),
                error = %e,
                "the folder of the fits cannot be made; no fit is kept or read"
            );
        }
        if let Ok(entries) = std::fs::read_dir(&root) {
            for entry in entries.flatten() {
                let path = entry.path();
                if path != dir
                    && path.is_dir()
                    && let Err(e) = std::fs::remove_dir_all(&path)
                {
                    tracing::warn!(
                        folder = %path.display(),
                        error = %e,
                        "the folder of another fit epoch cannot be removed"
                    );
                }
            }
        }
        FitCache { dir }
    }

    /// The file the fit for `key` is kept in.
    #[must_use]
    pub fn path(&self, key: &FitKey) -> PathBuf {
        let name = hex(key);
        let folder = name.get(..2).unwrap_or("00");
        self.dir.join(folder).join(format!("{name}.json"))
    }

    /// Removes the least recently used files until the folder holds at most [`MAX_CACHE_BYTES`].
    pub fn trim(&self) {
        self.trim_to(MAX_CACHE_BYTES);
    }

    /// [`FitCache::trim`] with the limit given, by modification time (oldest first, by path among equals). A file
    /// that cannot be removed is logged and stays.
    pub fn trim_to(&self, max_bytes: u64) {
        let mut files: Vec<(std::time::SystemTime, u64, PathBuf)> = Vec::new();
        let mut total = 0_u64;
        for entry in walkdir::WalkDir::new(&self.dir)
            .into_iter()
            .filter_map(Result::ok)
        {
            if !entry.file_type().is_file() {
                continue;
            }
            let Ok(meta) = entry.metadata() else {
                continue;
            };
            total = total.saturating_add(meta.len());
            let used = meta.modified().unwrap_or(std::time::UNIX_EPOCH);
            files.push((used, meta.len(), entry.into_path()));
        }
        if total <= max_bytes {
            return;
        }
        files.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.2.cmp(&b.2)));
        for (_, len, path) in files {
            if total <= max_bytes {
                break;
            }
            match std::fs::remove_file(&path) {
                Ok(()) => total = total.saturating_sub(len),
                Err(e) => tracing::warn!(
                    path = %path.display(),
                    error = %e,
                    "a fit of an earlier build cannot be removed"
                ),
            }
        }
    }

    /// Marks the file at `path` as used now, so that [`FitCache::trim`] removes it last.
    fn touch(path: &Path) {
        let Ok(file) = std::fs::File::open(path) else {
            return;
        };
        let now = std::fs::FileTimes::new().set_modified(std::time::SystemTime::now());
        if let Err(e) = file.set_times(now) {
            tracing::debug!(
                path = %path.display(),
                error = %e,
                "the modification time of a fit cannot be set"
            );
        }
    }
}

impl FitStore for FitCache {
    fn get(&self, key: &FitKey) -> Option<StretchFit> {
        let path = self.path(key);
        let meta = std::fs::metadata(&path).ok()?;
        if !meta.is_file() || meta.len() > MAX_ENTRY_BYTES {
            return None;
        }
        let bytes = std::fs::read(&path).ok()?;
        let entry: Entry = serde_json::from_slice(&bytes).ok()?;
        if entry.key != hex(key) {
            return None;
        }
        Self::touch(&path);
        Some(entry.fit)
    }

    fn put(&self, key: &FitKey, fit: &StretchFit) {
        let path = self.path(key);
        let Some(folder) = path.parent() else {
            return;
        };
        let entry = Entry {
            key: hex(key),
            fit: fit.clone(),
        };
        // a temp file in the same folder and a rename: a build that reads while another writes sees one or the other
        let written = std::fs::create_dir_all(folder).and_then(|()| {
            let mut file = tempfile::NamedTempFile::new_in(folder)?;
            serde_json::to_writer(file.as_file_mut(), &entry).map_err(std::io::Error::other)?;
            file.persist(&path).map(|_| ()).map_err(|e| e.error)
        });
        if let Err(error) = written {
            tracing::warn!(
                path = %path.display(),
                %error,
                "a fit is not kept for the next build"
            );
        }
    }
}

/// The fits of the builds of `tools`' cache folder, unless this build keeps none: `on` is the build's own switch and
/// [`CACHE_ENV`]`=off` turns them off as well.
#[must_use]
pub fn store(
    tools: &Tools,
    on: bool,
    env: &dyn Fn(&str) -> Option<OsString>,
) -> Option<Arc<FitCache>> {
    let off = env(CACHE_ENV)
        .and_then(|value| value.to_str().map(str::to_owned))
        .is_some_and(|value| value.eq_ignore_ascii_case("off"));
    if !on || off {
        return None;
    }
    Some(Arc::new(FitCache::open(&tools.cache_dir)))
}
