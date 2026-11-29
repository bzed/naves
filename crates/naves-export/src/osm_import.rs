// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The project's own OSM copy, writing side: first import, extend and refresh.
//!
//! [`import`] reads the extracts listed in `[sources] osm` of `naves.toml` for the import window of the project
//! ([`import_window`]) and writes `osm/copy.osm.pbf` and `osm/copy.toml` (see [`naves_core::osmcopy`] for the
//! reading side and the manifest). Both files are written atomically, the data first and the manifest last: a
//! manifest that names an import is a promise that its data is in the PBF.

use std::path::{Path, PathBuf};

use naves_core::edits::ways::{WayAction, WayEdits, fingerprint};
use naves_core::heightmap::MapGeo;
use naves_core::landcover::GeoWindow;
use naves_core::osm::{OsmError, ways_from};
use naves_core::osmcopy::{
    Added, COPY_MANIFEST, COPY_PBF, CopyError, ImportRecord, MANIFEST_FORMAT, Manifest,
    SourceRecord, covers, import_window_of, load_copy, render_manifest, select, sha256_hex_of,
    sha256_hex_of_file, uncovered_by,
};
use naves_core::osmdata::read_header;
use naves_core::project::Project;
use naves_core::projection::ProjectionError;
use naves_formats::osm::OsmData;
use naves_formats::osm_pbf::{PbfHeader, PbfWriteError, write_pbf};

use crate::geotiff_write::write_atomic;
use crate::imagery_fetch::FetchError;

/// What an import did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ImportOutcome {
    /// There was no copy; it was made.
    Created(Added),
    /// The copy lacked part of the window; the elements it lacked were added.
    Extended(Added),
    /// The copy already covers the window; nothing was written.
    UpToDate,
    /// The copy was read again from the extracts and replaced.
    Refreshed {
        /// What the new copy holds.
        added: Added,
        /// The edits (`modify` and `delete` in `edits/ways.toml`) whose OSM way differs between the old and the new
        /// copy on the map, as `"w<id>"` in id order. Empty when there was no readable old copy.
        changed_edits: Vec<String>,
    },
}

/// What an import did and what it noticed on the way.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportReport {
    /// What was done.
    pub outcome: ImportOutcome,
    /// Things the person should know although the import went through: extracts that do not cover the whole
    /// area to import (the map and its margin), extracts in `naves.toml` that were not read, a lock that was taken over.
    pub warnings: Vec<String>,
}

/// The lock file of an import, relative to the project folder.
pub const IMPORT_LOCK: &str = "osm/.import.lock";

/// A lock older than this is taken to be left over by an import that died.
const STALE_LOCK: std::time::Duration = std::time::Duration::from_secs(3600);

/// Why an import failed.
#[derive(Debug, thiserror::Error)]
pub enum OsmImportError {
    /// Another import of the project runs (the lock file exists).
    #[error(
        "another import of this project is running ({}); wait for it to end, or remove the file if no import runs",
        path.display()
    )]
    Locked {
        /// The lock file.
        path: PathBuf,
    },
    /// `[sources] osm` of the project is empty.
    #[error("the project lists no OSM extracts in [sources] osm; there is nothing to import")]
    NoSources,
    /// An extract named in the project does not exist.
    #[error("the OSM extract {} does not exist", path.display())]
    SourceMissing {
        /// The path as written in `naves.toml`.
        path: PathBuf,
    },
    /// An extract differs from the one an earlier import read.
    #[error(
        "the OSM extract {} has changed since it was imported; restore the old file or run `naves osm import --refresh`",
        path.display()
    )]
    SourceChanged {
        /// The path as written in `naves.toml`.
        path: PathBuf,
    },
    /// An extract has no data in the import window.
    #[error("the OSM extract {} has no data in the import window", path.display())]
    SourceOutsideWindow {
        /// The path as written in `naves.toml`.
        path: PathBuf,
    },
    /// The existing copy cannot be used.
    #[error(transparent)]
    Copy(#[from] CopyError),
    /// An extract cannot be read.
    #[error(transparent)]
    Osm(#[from] OsmError),
    /// The map's area cannot be projected.
    #[error(transparent)]
    Projection(#[from] ProjectionError),
    /// The copy cannot be written as a PBF file.
    #[error("writing the copy: {0}")]
    Write(#[from] PbfWriteError),
    /// A file cannot be read or written.
    #[error("{}: {source}", path.display())]
    Io {
        /// The file concerned.
        path: PathBuf,
        /// What went wrong.
        source: std::io::Error,
    },
}

/// The exclusive right to write the copy: the file [`IMPORT_LOCK`], created with `create_new` and removed on drop.
struct ImportLock {
    path: PathBuf,
}

/// What a lock file held when it was judged stale: its content and its time, to tell it from a lock made after.
#[derive(Debug, PartialEq, Eq)]
struct SeenLock {
    content: String,
    modified: Option<std::time::SystemTime>,
}

impl SeenLock {
    /// The lock file at `path` as it is now; `None` when it cannot be read (it is gone).
    fn read(path: &Path) -> Option<Self> {
        let modified = std::fs::metadata(path).and_then(|m| m.modified()).ok();
        let content = std::fs::read_to_string(path).ok()?;
        Some(Self { content, modified })
    }

    /// The process that wrote the lock, from its `pid <n>` line.
    fn pid(&self) -> Option<u32> {
        self.content
            .trim()
            .strip_prefix("pid ")?
            .trim()
            .parse()
            .ok()
    }

    /// Why the lock is left over by an import that is not running any more, or `None` while it may be running: the
    /// process that wrote it is gone (only where that can be told, see [`process_gone`]), or it is older than an
    /// hour.
    fn stale_because(&self) -> Option<&'static str> {
        if self.pid().is_some_and(process_gone) {
            return Some("the import that made it is not running any more");
        }
        self.modified
            .and_then(|t| t.elapsed().ok())
            .is_some_and(|age| age > STALE_LOCK)
            .then_some("it was older than an hour")
    }
}

/// Whether the process `pid` is known to be gone: on Linux, `/proc/<pid>` is missing (while `/proc` is mounted).
#[cfg(target_os = "linux")]
fn process_gone(pid: u32) -> bool {
    let proc = Path::new("/proc");
    proc.join("self").exists() && !proc.join(pid.to_string()).exists()
}

/// Whether the process `pid` is known to be gone: never told here, the age of the lock decides.
#[cfg(not(target_os = "linux"))]
fn process_gone(_pid: u32) -> bool {
    false
}

impl ImportLock {
    /// Takes the lock. A lock left over by an import that is not running any more (its process is gone, or the
    /// lock is older than an hour) is taken over; `warnings` then says so.
    fn take(project_dir: &Path, warnings: &mut Vec<String>) -> Result<Self, OsmImportError> {
        use std::io::Write as _;
        let path = project_dir.join(IMPORT_LOCK);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(io_error(parent))?;
        }
        let create = || {
            std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&path)
                .map_err(|e| {
                    if e.kind() == std::io::ErrorKind::AlreadyExists {
                        OsmImportError::Locked { path: path.clone() }
                    } else {
                        OsmImportError::Io {
                            path: path.clone(),
                            source: e,
                        }
                    }
                })
        };
        let mut file = match create() {
            Err(OsmImportError::Locked { .. }) => match SeenLock::read(&path) {
                // the lock went away between the two looks: try once more, `create_new` decides
                None => create()?,
                Some(seen) => {
                    let Some(why) = seen.stale_because() else {
                        return Err(OsmImportError::Locked { path });
                    };
                    take_over(&path, &seen)?;
                    let file = create()?;
                    warnings.push(format!(
                        "{} was taken over ({why}); an import that was stopped left it behind",
                        path.display()
                    ));
                    file
                }
            },
            other => other?,
        };
        // the content is for a person who looks at a stale lock, and for the next import's liveness check
        writeln!(file, "pid {}", std::process::id()).ok();
        Ok(Self { path })
    }
}

/// Moves the stale lock `seen` at `path` out of the way, so that `create_new` can make a new one.
///
/// The lock is first renamed to a name of this process alone: of two imports that take over the same lock, only one
/// rename succeeds, and the other finds the file gone (`Ok`: the following `create_new` decides between the two). A
/// lock that turns out to differ from `seen` was made after the look by an import that runs: it is put back and the
/// answer is [`OsmImportError::Locked`].
fn take_over(path: &Path, seen: &SeenLock) -> Result<(), OsmImportError> {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let aside = path.with_extension(format!("lock.stale-{}-{nanos}", std::process::id()));
    match std::fs::rename(path, &aside) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(source) => {
            return Err(OsmImportError::Io {
                path: path.to_path_buf(),
                source,
            });
        }
    }
    if SeenLock::read(&aside).as_ref() == Some(seen) {
        std::fs::remove_file(&aside).map_err(io_error(&aside))?;
        return Ok(());
    }
    // a live lock: back to its place (a hard link does not replace a lock made meanwhile), then the moved name goes
    let back = std::fs::hard_link(&aside, path);
    std::fs::remove_file(&aside).ok(); // a left-over name is harmless; the lock is the file at `path`
    match back {
        Ok(()) => Err(OsmImportError::Locked {
            path: path.to_path_buf(),
        }),
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => Err(OsmImportError::Locked {
            path: path.to_path_buf(),
        }),
        Err(source) => Err(OsmImportError::Io {
            path: path.to_path_buf(),
            source,
        }),
    }
}

impl Drop for ImportLock {
    fn drop(&mut self) {
        // nothing to do about a failure here: the next import reports a lock that stays
        std::fs::remove_file(&self.path).ok();
    }
}

/// The window an import of `project` reads: the map's area plus 1 km (real) on every side.
///
/// # Errors
///
/// [`OsmImportError::Projection`] when a corner of the map cannot be projected.
pub fn import_window(project: &Project) -> Result<GeoWindow, OsmImportError> {
    Ok(import_window_of(project)?)
}

/// The ways that `edits/ways.toml` modifies or deletes and whose OSM original (tags the classification reads, and
/// nodes) differs between `old` and `new` on the map, as `"w<id>"` in id order, followed by the OSM nodes it moves
/// whose original position (`base`) is not the position in `new`, as `"n<id>"` in id order.
///
/// A way that is in only one of the two counts as changed; so does a moved node that `old` has and `new` lacks.
/// Without readable edits the list is empty.
fn changed_edits_of(
    project_dir: &Path,
    project: &Project,
    old: &OsmData,
    new: &OsmData,
) -> Result<Vec<String>, OsmImportError> {
    // A damaged edits file is reported where the edits are used (the build); the refresh itself is not its business.
    let Ok(edits) = WayEdits::load(project_dir) else {
        return Ok(Vec::new());
    };
    let window = MapGeo::new(project)?.window(crate::generate::WAY_MARGIN_M)?;
    let (before, after) = (ways_from(old, window), ways_from(new, window));
    let print = |ways: &naves_core::osm::OsmWays, id: i64| {
        ways.ways
            .iter()
            .find(|w| w.id == id)
            .map(|w| fingerprint(&w.tags, &w.nodes))
    };
    let mut ids: Vec<i64> = edits
        .ways
        .iter()
        .filter(|e| matches!(e.action, WayAction::Modify | WayAction::Delete))
        .filter_map(|e| e.id.raw())
        .filter(|&id| print(&before, id) != print(&after, id))
        .collect();
    ids.sort_unstable();
    ids.dedup();
    let mut moved: Vec<i64> = edits
        .nodes
        .iter()
        .filter_map(|e| Some((e.id.raw()?, e.base?)))
        .filter(|&(id, (lat, lon))| match new.nodes.get(&id) {
            Some(n) => {
                (n.lat - lat).abs() > POSITION_EPSILON || (n.lon - lon).abs() > POSITION_EPSILON
            }
            None => old.nodes.contains_key(&id),
        })
        .map(|(id, _)| id)
        .collect();
    moved.sort_unstable();
    moved.dedup();
    Ok(ids
        .into_iter()
        .map(|id| format!("w{id}"))
        .chain(moved.into_iter().map(|id| format!("n{id}")))
        .collect())
}

/// Positions closer than this, in degrees (about a millimetre), are the same; the PBF stores steps of 1e-7 degrees.
const POSITION_EPSILON: f64 = 1e-8;

fn io_error(path: &Path) -> impl FnOnce(std::io::Error) -> OsmImportError + '_ {
    move |source| OsmImportError::Io {
        path: path.to_path_buf(),
        source,
    }
}

/// Seconds since 1970-01-01 as an RFC 3339 string in UTC (`2026-11-05T20:21:03Z`).
///
/// Hand-written (civil-from-days, after Howard Hinnant) because no crate of this one's dependencies formats
/// dates; `None` for a time before 1970 or beyond year 9999.
fn rfc3339(seconds: i64) -> Option<String> {
    if !(0..253_402_300_800).contains(&seconds) {
        return None;
    }
    let (days, rest) = (seconds / 86_400, seconds % 86_400);
    let z = days + 719_468;
    let era = z / 146_097;
    let doe = z % 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    Some(format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}Z",
        rest / 3600,
        rest % 3600 / 60,
        rest % 60
    ))
}

struct Source {
    /// As written in `naves.toml`.
    listed: PathBuf,
    /// The bounding box of the header, as a window; `None` for an extract whose header has none.
    bbox: Option<GeoWindow>,
    full: PathBuf,
    record: SourceRecord,
    timestamp: Option<i64>,
}

fn read_sources(
    project_dir: &Path,
    project: &Project,
    window: GeoWindow,
    progress: &dyn Fn(&str),
) -> Result<Vec<Source>, OsmImportError> {
    if project.sources.osm.is_empty() {
        return Err(OsmImportError::NoSources);
    }
    project
        .sources
        .osm
        .iter()
        .map(|listed| {
            let full = project_dir.join(listed);
            if !full.is_file() {
                return Err(OsmImportError::SourceMissing {
                    path: listed.clone(),
                });
            }
            let header = read_header(&full)?;
            // the header's bounding box tells cheaply; an extract without one is read once, alone, and must
            // yield something (a real extract has a box, so the extra pass is for hand-made files)
            let overlaps = if let Some((s, w, n, e)) = header.bbox {
                s <= window.north && n >= window.south && w <= window.east && e >= window.west
            } else {
                let alone = select(
                    std::slice::from_ref(&full),
                    window,
                    &OsmData::default(),
                    progress,
                )?;
                !alone.data.nodes.is_empty()
            };
            if !overlaps {
                return Err(OsmImportError::SourceOutsideWindow {
                    path: listed.clone(),
                });
            }
            let replication = header.replication_timestamp.and_then(rfc3339);
            let modified = if replication.is_none() {
                let mtime = std::fs::metadata(&full)
                    .and_then(|m| m.modified())
                    .map_err(io_error(&full))?;
                mtime
                    .duration_since(std::time::UNIX_EPOCH)
                    .ok()
                    .and_then(|d| i64::try_from(d.as_secs()).ok())
                    .and_then(rfc3339)
            } else {
                None
            };
            Ok(Source {
                listed: listed.clone(),
                bbox: header.bbox.map(|(south, west, north, east)| GeoWindow {
                    south,
                    north,
                    west,
                    east,
                }),
                record: SourceRecord {
                    path: listed.clone(),
                    replication_timestamp: replication,
                    modified,
                    sha256: sha256_hex_of_file(&full).map_err(io_error(&full))?,
                },
                timestamp: header.replication_timestamp,
                full,
            })
        })
        .collect()
}

fn write_files(
    project_dir: &Path,
    data: &OsmData,
    mut manifest: Manifest,
    sources: &[Source],
) -> Result<(), OsmImportError> {
    // the newest replication timestamp and the union of the windows keep the header deterministic
    let bbox = manifest
        .import
        .iter()
        .fold(None, |acc: Option<(f64, f64, f64, f64)>, i| {
            let w = i.window;
            Some(match acc {
                None => (w.south, w.west, w.north, w.east),
                Some((s, we, n, e)) => (
                    s.min(w.south),
                    we.min(w.west),
                    n.max(w.north),
                    e.max(w.east),
                ),
            })
        });
    let header = PbfHeader {
        replication_timestamp: sources.iter().filter_map(|s| s.timestamp).max(),
        bbox,
    };
    let mut pbf = Vec::new();
    write_pbf(data, &header, &mut pbf)?;
    manifest.pbf_sha256 = sha256_hex_of(&pbf);
    let text = render_manifest(&manifest)?;
    let atomic = |relative: &str, bytes: &[u8]| {
        let path = project_dir.join(relative);
        write_atomic(&path, bytes).map_err(|e| match e {
            FetchError::Io { path, source } => OsmImportError::Io { path, source },
            other => OsmImportError::Io {
                path: path.clone(),
                source: std::io::Error::other(other.to_string()),
            },
        })
    };
    atomic(COPY_PBF, &pbf)?;
    atomic(COPY_MANIFEST, text.as_bytes())
}

fn counts(data: &OsmData) -> Added {
    Added {
        nodes: data.nodes.len(),
        ways: data.ways.len(),
        relations: data.relations.len(),
    }
}

fn record(window: GeoWindow, sources: &[Source], added: Added, refresh: bool) -> ImportRecord {
    ImportRecord {
        window,
        sources: sources.iter().map(|s| s.record.clone()).collect(),
        added,
        refresh,
    }
}

/// The warning for extracts whose headers together do not contain the import window; `None` when they do, or
/// when an extract has no bounding box (then nothing can be said).
fn coverage_warning(sources: &[Source], window: GeoWindow) -> Option<String> {
    let boxes: Option<Vec<GeoWindow>> = sources.iter().map(|s| s.bbox).collect();
    let missing = uncovered_by(&boxes?, window)?;
    Some(format!(
        "the extracts do not cover the whole area to import (the map and its margin; not covered: latitude {:.5} to {:.5}, longitude {:.5} to {:.5}); the copy has no data there",
        missing.south, missing.north, missing.west, missing.east
    ))
}

/// A warning when the extracts in `naves.toml` are not the ones the copy was made from (an import that finds the
/// window covered reads nothing, so an added or removed extract does not take effect by itself).
fn sources_warning(manifest: &Manifest, project: &Project) -> Option<String> {
    let made_from: std::collections::BTreeSet<&Path> = manifest
        .import
        .iter()
        .flat_map(|i| &i.sources)
        .map(|s| s.path.as_path())
        .collect();
    let listed: std::collections::BTreeSet<&Path> =
        project.sources.osm.iter().map(PathBuf::as_path).collect();
    (made_from != listed).then(|| {
        "the extracts listed in naves.toml differ from the ones the copy was made from; \
         run `naves osm import --refresh` to read them"
            .to_string()
    })
}

/// Imports the project's OSM extracts into its own copy (`osm/copy.osm.pbf`, `osm/copy.toml`).
///
/// [`import_with`] without progress lines and warnings.
///
/// # Errors
///
/// As [`import_with`].
pub fn import(
    project_dir: &Path,
    project: &Project,
    refresh: bool,
) -> Result<ImportOutcome, OsmImportError> {
    Ok(import_with(project_dir, project, refresh, &|_| {})?.outcome)
}

/// Imports the project's OSM extracts into its own copy (`osm/copy.osm.pbf`, `osm/copy.toml`).
///
/// Without a copy, the window is read from the extracts and the copy is made. With one, an import of an area the
/// copy already covers does nothing; otherwise only the elements the copy lacks are added (an element already in
/// the copy is never replaced) and the import is appended to the manifest. An extract that differs from the one an
/// earlier import read stops an extend. With `refresh` the whole window is read again and the copy replaced.
///
/// Only one import of a project runs at a time (the lock file [`IMPORT_LOCK`]). `progress` gets a line at the
/// start of every pass over the extracts.
///
/// # Errors
///
/// [`OsmImportError`]: no extracts, a missing or changed extract, a damaged copy, another import running, or a
/// file that cannot be read or written.
pub fn import_with(
    project_dir: &Path,
    project: &Project,
    refresh: bool,
    progress: &dyn Fn(&str),
) -> Result<ImportReport, OsmImportError> {
    // before the lock, which makes `osm/`: a project without extracts is left as it is
    if project.sources.osm.is_empty() {
        return Err(OsmImportError::NoSources);
    }
    let mut warnings = Vec::new();
    let _lock = ImportLock::take(project_dir, &mut warnings)?;
    let outcome = import_locked(project_dir, project, refresh, progress, &mut warnings)?;
    Ok(ImportReport { outcome, warnings })
}

fn import_locked(
    project_dir: &Path,
    project: &Project,
    refresh: bool,
    progress: &dyn Fn(&str),
    warnings: &mut Vec<String>,
) -> Result<ImportOutcome, OsmImportError> {
    let window = import_window(project)?;
    let (data, mut manifest, existed) = if refresh {
        // a refresh replaces the copy, so a damaged one is not an error: only whether there was one
        let existed =
            project_dir.join(COPY_PBF).exists() || project_dir.join(COPY_MANIFEST).exists();
        (None, None, existed)
    } else {
        match load_copy(project_dir)? {
            Some((data, manifest)) => {
                if covers(&manifest, window) {
                    warnings.extend(sources_warning(&manifest, project));
                    return Ok(ImportOutcome::UpToDate);
                }
                (Some(data), Some(manifest), true)
            }
            None => (None, None, false),
        }
    };
    let sources = read_sources(project_dir, project, window, progress)?;
    warnings.extend(coverage_warning(&sources, window));
    let paths: Vec<PathBuf> = sources.iter().map(|s| s.full.clone()).collect();

    if let (Some(data), Some(manifest)) = (data, manifest.as_mut()) {
        for source in &sources {
            let changed = manifest
                .import
                .iter()
                .flat_map(|i| &i.sources)
                .any(|old| old.path == source.listed && old.sha256 != source.record.sha256);
            if changed {
                return Err(OsmImportError::SourceChanged {
                    path: source.listed.clone(),
                });
            }
        }
        let selection = select(&paths, window, &data, progress)?;
        let mut merged = (*data).clone();
        let (nodes, ways, relations) = merged.merge_missing(selection.data);
        let added = Added {
            nodes,
            ways,
            relations,
        };
        manifest.import.push(record(window, &sources, added, false));
        write_files(project_dir, &merged, manifest.clone(), &sources)?;
        return Ok(ImportOutcome::Extended(added));
    }

    let selection = select(&paths, window, &OsmData::default(), progress)?;
    let added = counts(&selection.data);
    let changed_edits = if existed {
        // Best effort: a copy that cannot be loaded (a refresh repairs those) has nothing to compare with, so the
        // list is empty then. The old copy is read before it is replaced.
        match load_copy(project_dir).ok().flatten() {
            Some((old, _)) => changed_edits_of(project_dir, project, &old, &selection.data)?,
            None => Vec::new(),
        }
    } else {
        Vec::new()
    };
    let manifest = Manifest {
        format: MANIFEST_FORMAT,
        pbf_sha256: String::new(),
        import: vec![record(window, &sources, added, refresh)],
    };
    write_files(project_dir, &selection.data, manifest, &sources)?;
    Ok(if existed {
        ImportOutcome::Refreshed {
            added,
            changed_edits,
        }
    } else {
        ImportOutcome::Created(added)
    })
}

#[cfg(test)]
mod tests {
    use super::{OsmImportError, SeenLock, rfc3339, take_over};

    fn lock_in(dir: &tempfile::TempDir, content: &str) -> std::path::PathBuf {
        let path = dir.path().join(".import.lock");
        std::fs::write(&path, content).unwrap();
        path
    }

    #[test]
    fn a_taker_that_finds_the_stale_lock_gone_leaves_the_choice_to_create_new() {
        let dir = tempfile::TempDir::new().unwrap();
        let path = lock_in(&dir, "pid 1\n");
        let seen = SeenLock::read(&path).unwrap();
        // the other taker renamed it first
        std::fs::remove_file(&path).unwrap();
        take_over(&path, &seen).unwrap();
        assert!(!path.exists());
    }

    #[test]
    fn a_lock_made_after_the_look_is_put_back_and_stays_locked() {
        let dir = tempfile::TempDir::new().unwrap();
        let path = lock_in(&dir, "pid 1\n");
        let seen = SeenLock::read(&path).unwrap();
        // the other taker won and made its own lock before this rename
        std::fs::write(&path, "pid 2\n").unwrap();
        let err = take_over(&path, &seen).unwrap_err();
        assert!(matches!(err, OsmImportError::Locked { .. }), "{err:?}");
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "pid 2\n");
        assert_eq!(
            std::fs::read_dir(dir.path()).unwrap().count(),
            1,
            "no name left aside"
        );
    }

    #[test]
    fn the_stale_lock_seen_is_removed() {
        let dir = tempfile::TempDir::new().unwrap();
        let path = lock_in(&dir, "pid 1\n");
        let seen = SeenLock::read(&path).unwrap();
        take_over(&path, &seen).unwrap();
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
    }

    #[test]
    fn rfc3339_known_dates() {
        assert_eq!(rfc3339(0).as_deref(), Some("1970-01-01T00:00:00Z"));
        assert_eq!(
            rfc3339(1_700_000_000).as_deref(),
            Some("2023-11-14T22:13:20Z")
        );
        assert_eq!(
            rfc3339(951_782_400).as_deref(),
            Some("2000-02-29T00:00:00Z"),
            "a leap day"
        );
        assert_eq!(
            rfc3339(4_102_444_799).as_deref(),
            Some("2099-12-31T23:59:59Z")
        );
        assert_eq!(rfc3339(-1), None);
    }
}
