// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Reads the catalog of plant models (trees, bushes, ground cover) from the game's archives, and puts our own plant
//! models beside them ([`plant_catalog`]).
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

use crate::catalog_read::{
    CatalogReadError, Need, archive_stamp, cached, find_ci, read_archive, unpack_archive,
    write_cache,
};
use crate::plant_library::{LIBRARY, LIBRARY_PBO};
use crate::tools::Tools;

/// Bumped when the cached shape changes or the reader reads other models.
const CACHE_FORMAT: u32 = 2;

/// One plant model of the game or of our library.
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
    /// [`plant_archive`] for where it is in the install. [`LIBRARY_PBO`] for a model of our own.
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

/// A plant archive as the world sees it: where its models are, which file holds them and which addon the world
/// has to require for them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PlantArchive {
    /// The prefix of its models in lower case with a trailing backslash (the Nasdara archive
    /// `plants_nasdara.pbo` has the prefix `dz\plants_takistan`).
    pub prefix: &'static str,
    /// The archive's file name.
    pub pbo: &'static str,
    /// The `CfgPatches` class of the archive, for the world's `requiredAddons`.
    pub addon: &'static str,
}

/// The four plant archives.
pub const PLANT_ARCHIVES: [PlantArchive; 4] = [
    PlantArchive {
        prefix: "dz\\plants\\",
        pbo: "plants.pbo",
        addon: "DZ_Plants",
    },
    PlantArchive {
        prefix: "dz\\plants_bliss\\",
        pbo: "plants_bliss.pbo",
        addon: "DZ_Plants_Bliss",
    },
    PlantArchive {
        prefix: "dz\\plants_sakhal\\",
        pbo: "plants_sakhal.pbo",
        addon: "DZ_Plants_Sakhal",
    },
    PlantArchive {
        prefix: "dz\\plants_takistan\\",
        pbo: "plants_nasdara.pbo",
        addon: "DZ_Plants_Nasdara",
    },
];

/// The plant archives that hold some of `models`, in the order of [`PLANT_ARCHIVES`], each once. A model is named
/// as the game does (`dz\plants\tree\t_x.p3d`, any case, `/` or `\`).
#[must_use]
pub fn plant_archives_of<'a>(
    models: impl IntoIterator<Item = &'a str>,
) -> Vec<&'static PlantArchive> {
    let used: Vec<String> = models
        .into_iter()
        .map(|m| m.to_ascii_lowercase().replace('/', "\\"))
        .collect();
    PLANT_ARCHIVES
        .iter()
        .filter(|a| used.iter().any(|m| m.starts_with(a.prefix)))
        .collect()
}

/// Unpacks, below `dest` (binarize's `P:` drive), every plant archive that holds one of the `models` the world
/// uses, into the folder of its prefix (`dest/dz/plants`), where binarize looks for the models.
///
/// # Errors
/// [`CatalogReadError::MissingArchive`] naming the first model of an archive that is not in the `server`
/// install and the archive's expected place, [`CatalogReadError::Dayzmake`] if an archive cannot be unpacked.
pub fn unpack_plants(server: &Path, models: &[&str], dest: &Path) -> Result<(), CatalogReadError> {
    for archive in plant_archives_of(models.iter().copied()) {
        let Some(pbo) = plant_archive(server, archive.pbo) else {
            let model = models
                .iter()
                .copied()
                .find(|m| {
                    m.to_ascii_lowercase()
                        .replace('/', "\\")
                        .starts_with(archive.prefix)
                })
                .unwrap_or(archive.prefix);
            return Err(CatalogReadError::MissingArchive {
                model: model.to_owned(),
                pbo: ARCHIVES
                    .iter()
                    .find(|a| a.path.last() == Some(&archive.pbo))
                    .map_or_else(
                        || server.join(archive.pbo),
                        |a| a.path.iter().fold(server.to_path_buf(), |p, c| p.join(c)),
                    ),
            });
        };
        let to = archive
            .prefix
            .split('\\')
            .filter(|c| !c.is_empty())
            .fold(dest.to_path_buf(), |p, c| p.join(c));
        unpack_archive(&pbo, &to)?;
    }
    Ok(())
}

/// The plant models of the installed game and what went wrong reading them.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TreeCatalog {
    /// The models, sorted by path.
    pub models: Vec<TreeModel>,
    /// An archive or a model that could not be read; kept in the cache, so a cached call returns them too.
    pub warnings: Vec<String>,
}

/// Every plant model that a map can have, sorted by path: those of the installed game ([`tree_catalog`]) and our own
/// ([`LIBRARY`]). The cache holds the game's only, because ours come with the program.
///
/// # Errors
/// As [`tree_catalog`].
pub fn plant_catalog(tools: &Tools, cache_dir: &Path) -> Result<TreeCatalog, CatalogReadError> {
    let mut catalog = tree_catalog(tools, cache_dir)?;
    catalog.models.extend(library_catalog().models);
    catalog.models.sort_by(|a, b| a.path.cmp(&b.path));
    Ok(catalog)
}

/// Our own plant models ([`LIBRARY`]) alone, which need no install of the game.
pub(crate) fn library_catalog() -> TreeCatalog {
    TreeCatalog {
        models: LIBRARY
            .iter()
            .map(|model| TreeModel {
                path: model.path.to_owned(),
                bbox_min: model.bbox_min,
                bbox_max: model.bbox_max,
                pbo: LIBRARY_PBO.to_owned(),
            })
            .collect(),
        warnings: Vec::new(),
    }
}

/// The plant models of the installed game, sorted by path. What a map can have is in [`plant_catalog`].
///
/// The result is cached in `cache_dir` and rebuilt when one of the archives appears, goes or changes its size or
/// modification time (a game update). An archive of a DLC that is not installed is no error; an archive or a
/// model that cannot be read is a warning in [`TreeCatalog::warnings`], also on a cached call.
///
/// # Errors
/// [`CatalogReadError::MissingPbo`] naming `addons/plants.pbo` if the base archive is not in the install,
/// [`CatalogReadError::Io`] or [`CatalogReadError::Dayzmake`] if it cannot be read, [`CatalogReadError::Cache`] or
/// [`CatalogReadError::Io`] if the cache cannot be written.
pub fn tree_catalog(tools: &Tools, cache_dir: &Path) -> Result<TreeCatalog, CatalogReadError> {
    let mut found = Vec::new();
    let mut stamps = Vec::new();
    let mut warnings = Vec::new();
    for archive in &ARCHIVES {
        let label = archive.path.join("/");
        let file = find_ci(&tools.dayz_server, archive.path);
        if file.is_none() && archive.required {
            return Err(CatalogReadError::MissingPbo(tools.dayz_server.join(&label)));
        }
        let (file, stamped, warning) = archive_stamp(file, archive.required, &label, "the plants")?;
        warnings.extend(warning);
        stamps.push((label.clone(), stamped));
        found.push((archive, label, file));
    }
    let cache_file = cache_dir.join("catalog").join("trees.json");
    if let Some(catalog) = cached(&cache_file, CACHE_FORMAT, &stamps) {
        return Ok(catalog);
    }
    let mut models_out = Vec::new();
    for (archive, label, file) in found {
        let Some(pbo) = file else {
            continue;
        };
        let mut models = BTreeMap::new();
        match read_archive(&pbo, every_model, &mut models, &mut warnings) {
            Err(e) if !archive.required => {
                warnings.push(format!(
                    "{label} cannot be read: the plants it holds are not used: {e}"
                ));
                continue;
            }
            other => other?,
        }
        let name = pbo
            .file_name()
            .map_or_else(String::new, |n| n.to_string_lossy().into_owned());
        models_out.extend(models.into_iter().map(|(path, m)| TreeModel {
            path,
            bbox_min: m.bbox_min,
            bbox_max: m.bbox_max,
            pbo: name.clone(),
        }));
    }
    models_out.sort_by(|a, b| a.path.cmp(&b.path).then_with(|| a.pbo.cmp(&b.pbo)));
    for warning in &warnings {
        tracing::warn!("{warning}");
    }
    let catalog = TreeCatalog {
        models: models_out,
        warnings,
    };
    write_cache(&cache_file, CACHE_FORMAT, &stamps, &catalog)?;
    Ok(catalog)
}
