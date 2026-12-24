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
//!
//! Everything in the folder is untrusted, and cleanup is the one thing here that deletes: [`FitCache::open`] removes
//! only sibling folders whose name is all digits, [`FitCache::trim`] only the files a [`FitStore::put`] wrote
//! (`<64 hex>.json` and its temp files, in a two-hex folder), and neither does anything at all when the cache root or
//! the epoch's folder is a symlink (it may name a folder that is not ours).

use std::ffi::OsString;
use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use naves_core::roadfit::{FIT_EPOCH, FitKey, FitStore, StretchFit};

/// A cache file larger than this is a miss; [`FitStore::get`] checks the size before it reads.
pub const MAX_ENTRY_BYTES: u64 = 16 * 1024 * 1024;
/// The folder is trimmed to this size after a build, oldest files first ([`FitCache::trim`]).
pub const MAX_CACHE_BYTES: u64 = 2 * 1024 * 1024 * 1024;
/// `NAVES_CACHE=off` builds without the fits of earlier builds.
pub const CACHE_ENV: &str = "NAVES_CACHE";

/// The folder of the fits inside the cache folder; the epoch is a folder in it.
const FIT_DIR: &str = "fit";
/// What the name of a fit's file ends with.
const ENTRY_SUFFIX: &str = ".json";
/// What the name of a temp file of [`FitStore::put`] starts with (`tempfile`'s prefix).
const TEMP_PREFIX: &str = ".tmp";
/// How many hex digits an epoch folder's name has.
const ENTRY_HEX: usize = 64;
/// How many hex digits the name of the folder a fit is in has.
const FOLDER_HEX: usize = 2;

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
    /// Whether cleanup may run: not when the cache root or this epoch's folder is a symlink.
    cleanup: bool,
}

/// `key` as 64 lower-case hex digits, the name of its file.
fn hex(key: &FitKey) -> String {
    use std::fmt::Write as _;

    key.0.iter().fold(String::new(), |mut out, byte| {
        let _ = write!(out, "{byte:02x}");
        out
    })
}

/// Whether `path` is a symbolic link (also for a path that does not exist).
fn symlink(path: &Path) -> bool {
    std::fs::symlink_metadata(path).is_ok_and(|meta| meta.file_type().is_symlink())
}

/// Whether `name` is the name of a folder of an epoch: ASCII digits only, and not empty.
fn is_epoch_folder(name: &str) -> bool {
    !name.is_empty() && name.bytes().all(|byte| byte.is_ascii_digit())
}

/// Whether `name` is the name of the folder a fit is in: two lower-case hex digits.
fn is_fit_folder(name: &str) -> bool {
    name.len() == FOLDER_HEX
        && name
            .bytes()
            .all(|byte| byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase())
}

/// Whether `name` is the name of a fit's file: 64 lower-case hex digits and `.json`.
fn is_fit_file(name: &str) -> bool {
    name.strip_suffix(ENTRY_SUFFIX).is_some_and(|stem| {
        stem.len() == ENTRY_HEX
            && stem
                .bytes()
                .all(|byte| byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase())
    })
}

impl FitCache {
    /// Opens the folder of this epoch under `cache_dir` (creating it) and removes the folders of other epochs: a fit
    /// of another epoch is not the fit this code makes.
    ///
    /// Nothing is removed when `cache_dir/fit` or the epoch's folder is a symlink: such a folder may name one that is
    /// not ours, and this is the only code that deletes.
    pub fn open(cache_dir: &Path) -> FitCache {
        let root = cache_dir.join(FIT_DIR);
        let dir = root.join(FIT_EPOCH.to_string());
        let cleanup = !symlink(&root) && !symlink(&dir);
        if !cleanup {
            tracing::debug!(
                folder = %root.display(),
                "a folder of the fit cache is a symlink; nothing in it is removed"
            );
        }
        if let Err(e) = std::fs::create_dir_all(&dir) {
            tracing::warn!(
                folder = %dir.display(),
                error = %e,
                "the folder of the fits cannot be made; no fit is kept or read"
            );
        }
        if cleanup {
            remove_other_epochs(&root, &dir);
        }
        FitCache { dir, cleanup }
    }

    /// The file the fit for `key` is kept in.
    #[must_use]
    pub fn path(&self, key: &FitKey) -> PathBuf {
        let name = hex(key);
        let folder = name.get(..FOLDER_HEX).unwrap_or("00");
        self.dir.join(folder).join(format!("{name}{ENTRY_SUFFIX}"))
    }

    /// Removes the least recently used files until the folder holds at most [`MAX_CACHE_BYTES`].
    pub fn trim(&self) {
        self.trim_to(MAX_CACHE_BYTES);
    }

    /// [`FitCache::trim`] with the limit given, by modification time (oldest first, by path among equals). Only the
    /// files a [`FitStore::put`] wrote are counted and removed, and a file that cannot be removed is logged and stays.
    pub fn trim_to(&self, max_bytes: u64) {
        if !self.cleanup {
            tracing::debug!(
                folder = %self.dir.display(),
                "a folder of the fit cache is a symlink; it is not trimmed"
            );
            return;
        }
        let mut files: Vec<(std::time::SystemTime, u64, PathBuf)> = Vec::new();
        let mut total = 0_u64;
        // the layout is our own, so it is walked by name: nothing else in the folder is counted or looked at
        let Ok(folders) = std::fs::read_dir(&self.dir) else {
            return;
        };
        for folder in folders.flatten() {
            let Some(folder_name) = folder.file_name().to_str().map(str::to_owned) else {
                continue;
            };
            if !is_fit_folder(&folder_name) {
                continue;
            }
            let folder_path = folder.path();
            // a two-hex folder that is a symlink may name one that is not ours: not followed, so not trimmed
            if symlink(&folder_path) || !folder_path.is_dir() {
                continue;
            }
            let Ok(entries) = std::fs::read_dir(&folder_path) else {
                continue;
            };
            for entry in entries.flatten() {
                let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
                    continue;
                };
                if !is_fit_file(&name) && !name.starts_with(TEMP_PREFIX) {
                    continue;
                }
                let path = entry.path();
                // the entry itself, never what a symlink of that name points at
                let Ok(meta) = std::fs::symlink_metadata(&path) else {
                    continue;
                };
                if !meta.is_file() {
                    continue;
                }
                total = total.saturating_add(meta.len());
                let used = meta.modified().unwrap_or(std::time::UNIX_EPOCH);
                files.push((used, meta.len(), path));
            }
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
    ///
    /// Opened for writing: setting the times of a read-only handle needs write access on Windows, and a cache file is
    /// ours to touch.
    fn touch(path: &Path) {
        let Ok(file) = std::fs::OpenOptions::new().write(true).open(path) else {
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

/// Removes the folders of other epochs: a sibling whose name is all digits, that is a real directory (not a symlink,
/// which may name a folder that is not ours) and is not `keep`.
fn remove_other_epochs(root: &Path, keep: &Path) {
    let Ok(entries) = std::fs::read_dir(root) else {
        return;
    };
    for entry in entries.flatten() {
        let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
            continue;
        };
        let path = entry.path();
        if path == keep || !is_epoch_folder(&name) || symlink(&path) {
            continue;
        }
        if !path.is_dir() {
            continue;
        }
        if let Err(e) = std::fs::remove_dir_all(&path) {
            tracing::warn!(
                folder = %path.display(),
                error = %e,
                "the folder of another fit epoch cannot be removed"
            );
        }
    }
}

impl FitStore for FitCache {
    fn get(&self, key: &FitKey) -> Option<StretchFit> {
        let path = self.path(key);
        // only a plain file is opened (a FIFO or device named like a fit would block or never end); then one handle:
        // the size that is checked is the size of what is read, and what is read is bounded
        if !std::fs::symlink_metadata(&path).ok()?.is_file() {
            return None;
        }
        let file = std::fs::File::open(&path).ok()?;
        let meta = file.metadata().ok()?;
        if !meta.is_file() || meta.len() > MAX_ENTRY_BYTES {
            return None;
        }
        let mut bytes = Vec::new();
        let limit = MAX_ENTRY_BYTES.checked_add(1)?;
        if file.take(limit).read_to_end(&mut bytes).is_err() {
            return None;
        }
        if u64::try_from(bytes.len()).unwrap_or(u64::MAX) > MAX_ENTRY_BYTES {
            return None;
        }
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

/// The fits of the builds of `cache_dir`, unless this build keeps none: `on` is the build's own switch,
/// [`CACHE_ENV`]`=off` turns them off as well, and no folder at all means none is kept there
/// (`Tools::durable_cache_dir`: a folder in the system's temporary folder is not one to delete in).
#[must_use]
pub fn store(
    cache_dir: Option<&Path>,
    on: bool,
    env: &dyn Fn(&str) -> Option<OsString>,
) -> Option<Arc<FitCache>> {
    let off = env(CACHE_ENV)
        .and_then(|value| value.to_str().map(str::to_owned))
        .is_some_and(|value| value.eq_ignore_ascii_case("off"));
    if !on || off {
        return None;
    }
    let cache_dir = cache_dir?;
    Some(Arc::new(FitCache::open(cache_dir)))
}
