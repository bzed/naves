// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Reads the catalog of plant models (trees, bushes, ground cover) from the game's archives.
//!
//! Four archives of the DayZ Server install hold plants: `addons/plants.pbo`, `addons/plants_bliss.pbo`,
//! `sakhal/addons/plants_sakhal.pbo` and `nasdara/addons/plants_nasdara.pbo` (folder names are found in any
//! case). Every `.p3d` of them is listed with its path (the archive's prefix and the path inside it, lower case,
//! as the game names a model), the bounding box as the binarized model stores it and the archive's file name.
//! Like the road catalog the result is cached per user as JSON and rebuilt when an archive appears, goes or
//! changes its size or modification time; the models themselves are game data and are never kept.
//!
//! `dayzmake_core::index::models` was considered and not used: it walks every addons folder of the install and
//! lists every model of every archive (feature `index` brings `serde_json` and `csv` with it), where only four
//! known archives are wanted and their bounding boxes are needed, not only their names.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::catalog_read::{CatalogReadError, Need, Stamp, find_ci, io, read_archive, stamp};
use crate::tools::Tools;

/// Bumped when the cached shape changes or the reader reads other models.
const CACHE_FORMAT: u32 = 1;

/// One plant model of the game.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TreeModel {
    /// The model as the game names it: the archive's prefix and the path inside it, lower case, backslashes.
    pub path: String,
    /// The lower corner of the bounding box as the model stores it. The binarized box is centred on the
    /// model, not on its origin (the trunk foot), so it gives sizes, not the height offset.
    pub bbox_min: [f32; 3],
    /// The upper corner of the bounding box.
    pub bbox_max: [f32; 3],
    /// The file name of the archive that holds the model, for example `plants_nasdara.pbo`; see
    /// [`plant_archive`] for where it is in the install.
    pub pbo: String,
}

/// An archive that holds plants.
struct Archive {
    /// The folders below the server install and the file name, matched in any case.
    path: &'static [&'static str],
    /// Whether the catalog cannot be made without it.
    required: bool,
}

/// The plant archives, in the order they are read.
const ARCHIVES: [Archive; 4] = [
    Archive {
        path: &["addons", "plants.pbo"],
        required: true,
    },
    Archive {
        path: &["addons", "plants_bliss.pbo"],
        required: false,
    },
    Archive {
        path: &["sakhal", "addons", "plants_sakhal.pbo"],
        required: false,
    },
    Archive {
        path: &["nasdara", "addons", "plants_nasdara.pbo"],
        required: false,
    },
];

/// Every model counts; one that cannot be read is a warning.
fn every_model(path: &str) -> Need {
    if Path::new(path)
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("p3d"))
    {
        Need::Part
    } else {
        Need::No
    }
}

/// The plant archive whose file name is `pbo` (a [`TreeModel::pbo`]) in the DayZ Server install `server`, if it
/// is there. A later task unpacks the archives a world uses for binarize from it.
#[must_use]
pub fn plant_archive(server: &Path, pbo: &str) -> Option<PathBuf> {
    ARCHIVES
        .iter()
        .find(|a| {
            a.path
                .last()
                .is_some_and(|name| name.eq_ignore_ascii_case(pbo))
        })
        .and_then(|a| find_ci(server, a.path))
}

#[derive(Serialize, Deserialize)]
struct CacheFile {
    format: u32,
    /// Per archive (its path as `ARCHIVES` names it), its stamp, `None` if it is absent.
    stamps: Vec<(String, Option<Stamp>)>,
    models: Vec<TreeModel>,
}

/// The plant models of the installed game, sorted by path.
///
/// The result is cached in `cache_dir` and rebuilt when one of the archives appears, goes or changes its size or
/// modification time (a game update). An archive of a DLC that is not installed is no error, an archive that
/// cannot be read and a model that cannot be read are warnings in the log.
///
/// # Errors
/// [`CatalogReadError::MissingPbo`] naming `addons/plants.pbo` if the base archive is not in the install,
/// [`CatalogReadError::Io`] or [`CatalogReadError::Dayzmake`] if it cannot be read, [`CatalogReadError::Cache`] or
/// [`CatalogReadError::Io`] if the cache cannot be written.
pub fn tree_catalog(tools: &Tools, cache_dir: &Path) -> Result<Vec<TreeModel>, CatalogReadError> {
    let mut found = Vec::new();
    let mut stamps = Vec::new();
    for archive in &ARCHIVES {
        let label = archive.path.join("/");
        let file = find_ci(&tools.dayz_server, archive.path);
        if file.is_none() && archive.required {
            return Err(CatalogReadError::MissingPbo(tools.dayz_server.join(&label)));
        }
        let stamped = match file.as_deref().map(stamp).transpose() {
            Ok(stamped) => stamped,
            Err(e) if !archive.required => {
                tracing::warn!("{label} cannot be read, the plants it holds are not used: {e}");
                stamps.push((label, None));
                continue;
            }
            Err(e) => return Err(e),
        };
        stamps.push((label.clone(), stamped));
        found.push((archive, label, file));
    }
    let cache_file = cache_dir.join("catalog").join("trees.json");
    if let Some(models) = cached(&cache_file, &stamps) {
        return Ok(models);
    }
    let mut result = Vec::new();
    for (archive, label, file) in found {
        let Some(pbo) = file else {
            tracing::info!("{label} is not in the DayZ Server install");
            continue;
        };
        let mut models = BTreeMap::new();
        let mut warnings = Vec::new();
        match read_archive(&pbo, every_model, &mut models, &mut warnings) {
            Err(e) if !archive.required => {
                tracing::warn!("{label} cannot be read, the plants it holds are not used: {e}");
                continue;
            }
            other => other?,
        }
        for warning in warnings {
            tracing::warn!("{warning}");
        }
        let name = pbo
            .file_name()
            .map_or_else(String::new, |n| n.to_string_lossy().into_owned());
        result.extend(models.into_iter().map(|(path, m)| TreeModel {
            path,
            bbox_min: m.bbox_min,
            bbox_max: m.bbox_max,
            pbo: name.clone(),
        }));
    }
    result.sort_by(|a, b| a.path.cmp(&b.path).then_with(|| a.pbo.cmp(&b.pbo)));
    write_cache(&cache_file, &stamps, &result)?;
    Ok(result)
}

/// The cached models if they were made from these very archives; a missing, unreadable or outdated cache is
/// not an error, the game files are the source of truth.
fn cached(file: &Path, stamps: &[(String, Option<Stamp>)]) -> Option<Vec<TreeModel>> {
    let text = std::fs::read_to_string(file).ok()?;
    let cache: CacheFile = serde_json::from_str(&text).ok()?;
    (cache.format == CACHE_FORMAT && cache.stamps == stamps).then_some(cache.models)
}

fn write_cache(
    file: &Path,
    stamps: &[(String, Option<Stamp>)],
    models: &[TreeModel],
) -> Result<(), CatalogReadError> {
    let dir = file.parent().unwrap_or(Path::new("."));
    std::fs::create_dir_all(dir).map_err(io(dir))?;
    let text = serde_json::to_string(&CacheFile {
        format: CACHE_FORMAT,
        stamps: stamps.to_vec(),
        models: models.to_vec(),
    })
    .map_err(|source| CatalogReadError::Cache {
        path: file.to_path_buf(),
        source,
    })?;
    // temp file in the same folder, then rename: a reader never sees half a file
    let tmp = tempfile::NamedTempFile::new_in(dir).map_err(io(dir))?;
    std::fs::write(tmp.path(), text).map_err(io(tmp.path()))?;
    tmp.persist(file).map_err(|e| io(file)(e.error))?;
    Ok(())
}
