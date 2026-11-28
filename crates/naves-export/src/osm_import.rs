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
    sha256_hex_of_file,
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

/// Why an import failed.
#[derive(Debug, thiserror::Error)]
pub enum OsmImportError {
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

/// The window an import of `project` reads: the map's area plus 1 km (real) on every side.
///
/// # Errors
///
/// [`OsmImportError::Projection`] when a corner of the map cannot be projected.
pub fn import_window(project: &Project) -> Result<GeoWindow, OsmImportError> {
    Ok(import_window_of(project)?)
}

/// How far outside the map a way still counts for [`changed_edits_of`], in map metres: what the road reader reads.
const EDIT_MARGIN_M: f64 = 100.0;

/// The ways that `edits/ways.toml` modifies or deletes and whose OSM original (tags the classification reads, and
/// nodes) differs between `old` and `new` on the map, as `"w<id>"` in id order.
///
/// A way that is in only one of the two counts as changed. Without readable edits the list is empty.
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
    let window = MapGeo::new(project)?.window(EDIT_MARGIN_M)?;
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
    Ok(ids.into_iter().map(|id| format!("w{id}")).collect())
}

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
    full: PathBuf,
    record: SourceRecord,
    timestamp: Option<i64>,
}

fn read_sources(
    project_dir: &Path,
    project: &Project,
    window: GeoWindow,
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
                let alone = select(std::slice::from_ref(&full), window, &OsmData::default())?;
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

/// Imports the project's OSM extracts into its own copy (`osm/copy.osm.pbf`, `osm/copy.toml`).
///
/// Without a copy, the window is read from the extracts and the copy is made. With one, an import of an area the
/// copy already covers does nothing; otherwise only the elements the copy lacks are added (an element already in
/// the copy is never replaced) and the import is appended to the manifest. An extract that differs from the one an
/// earlier import read stops an extend. With `refresh` the whole window is read again and the copy replaced.
///
/// # Errors
///
/// [`OsmImportError`]: no extracts, a missing or changed extract, a damaged copy, or a file that cannot be read or
/// written.
pub fn import(
    project_dir: &Path,
    project: &Project,
    refresh: bool,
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
                    return Ok(ImportOutcome::UpToDate);
                }
                (Some(data), Some(manifest), true)
            }
            None => (None, None, false),
        }
    };
    let sources = read_sources(project_dir, project, window)?;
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
        let selection = select(&paths, window, &data)?;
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

    let selection = select(&paths, window, &OsmData::default())?;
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
    use super::rfc3339;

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
