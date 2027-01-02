// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Reads the catalog of road pieces, bridge parts, rail pieces and water pieces from the game's archives.
//!
//! Seven archives of the DayZ Server install are read: `addons/structures_roads.pbo` (the road pieces, the
//! bridges and the concrete panels), `sakhal/addons/structures_sakhal.pbo` (`bridge_wood2`, `bridge_concrete3` and
//! the grey pieces of the 7 m road),
//! `addons/structures_industrial.pbo` (the concrete pipe), the rail models of `addons/structures_rail.pbo`
//! (standard gauge) and `addons/structures_rail_bliss.pbo` (narrow gauge) and the water models of
//! `addons/water.pbo` and `addons/water_bliss.pbo` (Livonia's, which holds only its own `enoch_*` models: they are
//! shaped for Livonia's terrain, so none of them is used, and Sakhal's `sakhal/addons/water_sakhal.pbo` is not read for
//! the same reason; a missing archive is a warning). Folder names are found in any case (`Addons` on a
//! client install). Each archive is read in process with dayzmake-core: its header gives the prefix (the model
//! paths are the prefix and the path inside the archive), and only the models the catalog uses are read out of
//! it, without loading the whole archive. The parsed result is cached per user
//! as JSON; the models themselves are game data and are never kept or distributed.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use dayzmake_core::pbo::{PBO, TolerantRead, UnpackOptions, unpack};
use dayzmake_core::warning::Warnings;
use naves_core::catalog::{
    CatalogError, GREY_PIECE_WARNING, NO_GREY_PIECE_WARNING, PieceCatalog, SAKHAL_PARTS_PREFIX,
    is_catalog_model, model_key, rail, water,
};
use naves_core::power::models::{HV_TOWER, MODELS, pole_model};
use naves_formats::odol::{OdolError, OdolModel, read_odol};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

use crate::game_files::GameFiles;
use crate::tools::Tools;
use dayzmake_core::measure::{ModelShape, measure};
use naves_core::crosses::cross_model;
use naves_core::forestry::models::forest_model;
use naves_core::rocks::rock_model;
use naves_core::seat::ModelBox;

/// Bumped when the cached shape changes, or when the model reader reads more or other models (6 to 7: the
/// models are read with `dayzmake-core`; 7 to 8: the dirt-track T is left out; 8 to 9: the road enters an end cap
/// at `le`/`pe`; 9 to 10: the rail archives; 10 to 11: the water archives; 11 to 12: the streambeds of the water
/// archives, whose ground is in the file name; 12 to 13: the bounding centres of the rail models;
/// 13 to 14: the grey pieces of the 7 m road; 14 to 15: the arrow streambeds).
const CACHE_FORMAT: u32 = 15;

/// Errors from reading the catalog.
#[derive(Debug, thiserror::Error)]
pub enum CatalogReadError {
    /// The road PBO is not in the DayZ Server install.
    #[error(
        "{} not found; the road pieces are read from the DayZ Server install (set DAYZ_SERVER or Settings, External tools)",
        .0.display()
    )]
    MissingPbo(PathBuf),
    /// An archive that holds a model the build uses is not in the DayZ Server install.
    #[error(
        "the model {model} needs {}, which is not in the DayZ Server install (set DAYZ_SERVER or Settings, External tools)",
        .pbo.display()
    )]
    MissingArchive {
        /// The model that needs it.
        model: String,
        /// Where the archive was looked for.
        pbo: PathBuf,
    },
    /// Reading or unpacking an archive failed (damaged, truncated or not a PBO).
    #[error("{what} {}: {source}", path.display())]
    Dayzmake {
        /// What was attempted.
        what: &'static str,
        /// The archive.
        path: PathBuf,
        /// What dayzmake-core says.
        source: std::io::Error,
    },
    /// The archive's header names no prefix.
    #[error("the archive {} names no prefix", .0.display())]
    NoPrefix(PathBuf),
    /// A road piece that the catalog needs cannot be read.
    #[error("the model {model} cannot be read: {source}")]
    Model {
        /// The file name.
        model: String,
        /// Why not.
        source: OdolError,
    },
    /// A model of the install is not of the size its attachment points were measured on.
    #[error(
        "the installed model {path} is {found:.2} m {measure}, Náves knows it with {known:.2} m; its attachment \
         points have to be measured again"
    )]
    ModelSize {
        /// The game path of the model.
        path: &'static str,
        /// Its size in the install.
        found: f64,
        /// The size the table has.
        known: f64,
        /// Which size: `wide`, `tall` or `deep`.
        measure: &'static str,
    },
    /// A model of a forest object or a rock is not in the game's files or cannot be read.
    #[error(
        "the model {path} of a forest object or a rock cannot be read from the DayZ install: {why}"
    )]
    ForestModel {
        /// The game path of the model.
        path: &'static str,
        /// Why not.
        why: String,
    },
    /// A model of a forest object or a rock is not of the size the table has.
    #[error(
        "the installed model {path} is {found}, Náves knows it with {known}; its box has to be measured again"
    )]
    ForestModelSize {
        /// The game path of the model.
        path: &'static str,
        /// Its box in the install.
        found: String,
        /// The box the table has.
        known: String,
    },
    /// The models do not make a complete catalog.
    #[error(transparent)]
    Catalog(#[from] CatalogError),
    /// A file operation failed.
    #[error("{}: {source}", path.display())]
    Io {
        /// The file or folder concerned.
        path: PathBuf,
        /// The underlying error.
        source: std::io::Error,
    },
    /// The cache file cannot be written.
    #[error("cannot write the catalog cache {}: {source}", path.display())]
    Cache {
        /// The cache file.
        path: PathBuf,
        /// The underlying error.
        source: serde_json::Error,
    },
}

pub(crate) fn io(path: &Path) -> impl FnOnce(std::io::Error) -> CatalogReadError + '_ {
    move |source| CatalogReadError::Io {
        path: path.to_path_buf(),
        source,
    }
}

/// What of an archive the catalog takes, by the path inside it (lower case, backslashes).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Need {
    /// Not used.
    No,
    /// A road piece: one that cannot be read fails the catalog.
    Piece,
    /// A bridge part: one that cannot be read is a warning.
    Part,
}

/// One archive the catalog reads.
struct Archive {
    /// The folders below the server install and the file name, matched in any case.
    path: &'static [&'static str],
    /// Whether the catalog cannot be built without it.
    required: bool,
    /// What it holds that the catalog uses.
    needs: fn(&str) -> Need,
}

fn roads_needs(path: &str) -> Need {
    let Some((folder, file)) = path.split_once('\\') else {
        return Need::No;
    };
    let is_model = Path::new(file)
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("p3d"));
    if file.contains('\\') || !is_model {
        return Need::No;
    }
    match folder {
        "parts" if is_catalog_model(file) => Need::Piece,
        "bridges" => Need::Part,
        "panels" if matches!(file, "panel_concrete_1.p3d" | "panel_concrete_2.p3d") => Need::Part,
        _ => Need::No,
    }
}

/// The two bridges and the pieces of the grey 7 m road. One that cannot be read is a warning.
fn sakhal_needs(path: &str) -> Need {
    if let Some(file) = path.strip_prefix("roads\\parts\\") {
        return if !file.contains('\\') && is_catalog_model(file) {
            Need::Part
        } else {
            Need::No
        };
    }
    match path {
        "roads\\bridges\\bridge_wood2.p3d" | "roads\\bridges\\bridge_concrete3.p3d" => Need::Part,
        _ => Need::No,
    }
}

fn industrial_needs(path: &str) -> Need {
    if path == "misc\\misc_concretepipe.p3d" {
        Need::Part
    } else {
        Need::No
    }
}

/// The rail models of a rail archive (`tracks`, `bridges` and `misc` folders) that the catalog uses. One that
/// cannot be read is a warning.
fn rail_needs(path: &str) -> Need {
    let Some((folder, file)) = path.split_once('\\') else {
        return Need::No;
    };
    let is_model = Path::new(file)
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("p3d"));
    if file.contains('\\') || !is_model || !matches!(folder, "tracks" | "bridges" | "misc") {
        return Need::No;
    }
    if rail::classify(file).is_some() {
        Need::Part
    } else {
        Need::No
    }
}

/// The water models of a water archive (`streams`, `streambed` and `stones` folders, and the `ponds` and `river` of
/// Livonia's) that the catalog uses. One that cannot be read is a warning; a model the catalog does not use (a curve,
/// a proxy) is not read at all.
fn water_needs(path: &str) -> Need {
    if !path
        .rsplit_once('.')
        .is_some_and(|(_, extension)| extension.eq_ignore_ascii_case("p3d"))
    {
        return Need::No;
    }
    if water::classify(path).is_some() {
        Need::Part
    } else {
        Need::No
    }
}

/// The archives of the rail models, as their labels (the path in the install) spell them: what a warning about them
/// starts with (see [`is_rail_warning`]).
const RAIL_ARCHIVES: [&str; 2] = [
    "addons/structures_rail.pbo",
    "addons/structures_rail_bliss.pbo",
];

/// The prefix of the warning a model the catalog cannot use gets ([`PieceCatalog::from_models`]): it names the model's
/// path in the archive, not the archive, since the catalog is built from models and does not know which file of the
/// install they came from (see [`is_water_warning`]).
const MODEL_WARNING: [&str; 2] = ["rail model ", "water model "];

/// Whether `warning` of [`PieceCatalog::warnings`] is about a rail archive or one of its models: a rail archive that
/// is missing or cannot be read, a rail model that cannot be read, or a rail model the catalog cannot use. Each such
/// warning starts with the archive's path in the install, or with `rail model ` for one the catalog measured. A build
/// with the rail stage off uses no rail model and leaves these out of its warnings.
#[must_use]
pub fn is_rail_warning(warning: &str) -> bool {
    warning.starts_with(MODEL_WARNING[0])
        || RAIL_ARCHIVES.iter().any(|label| warning.starts_with(label))
}

/// Whether `warning` of [`PieceCatalog::warnings`] is about the grey set of the 7 m road: a piece of it that cannot be
/// read or used, or a brown piece it has no grey one for. A build that lays no grey road leaves these out of its
/// warnings, except about a piece the user placed.
#[must_use]
pub fn is_grey_warning(warning: &str) -> bool {
    warning.starts_with(SAKHAL_PARTS_PREFIX)
        || warning.starts_with(GREY_PIECE_WARNING)
        || warning.contains(NO_GREY_PIECE_WARNING)
}

/// The archives of the water models, as their labels (the path in the install) spell them: what a warning about them
/// starts with (see [`is_water_warning`]).
const WATER_ARCHIVES: [&str; 2] = ["addons/water.pbo", "addons/water_bliss.pbo"];

/// Whether `warning` of [`PieceCatalog::warnings`] is about a water archive or one of its models: a water archive that
/// is missing or cannot be read, a water model that cannot be read, or a water model the catalog cannot use. Such a
/// warning starts with the archive's path in the install, or — for a model the catalog measured and could not size —
/// with `water model ` and the model's path (the catalog has no archive to name). A build with the water stage off uses
/// no water model and leaves these out of its warnings.
#[must_use]
pub fn is_water_warning(warning: &str) -> bool {
    warning.starts_with(MODEL_WARNING[1])
        || WATER_ARCHIVES
            .iter()
            .any(|label| warning.starts_with(label))
}

/// The archives, in the order they are read.
const ARCHIVES: [Archive; 7] = [
    Archive {
        path: &["addons", "structures_roads.pbo"],
        required: true,
        needs: roads_needs,
    },
    Archive {
        path: &["sakhal", "addons", "structures_sakhal.pbo"],
        required: false,
        needs: sakhal_needs,
    },
    Archive {
        path: &["addons", "structures_industrial.pbo"],
        required: false,
        needs: industrial_needs,
    },
    Archive {
        path: &["addons", "structures_rail.pbo"],
        required: false,
        needs: rail_needs,
    },
    Archive {
        path: &["addons", "structures_rail_bliss.pbo"],
        required: false,
        needs: rail_needs,
    },
    Archive {
        path: &["addons", "water.pbo"],
        required: false,
        needs: water_needs,
    },
    Archive {
        path: &["addons", "water_bliss.pbo"],
        required: false,
        needs: water_needs,
    },
];

/// The folder of the models of the road archive, lower case.
pub(crate) const ROADS_FOLDER: &str = "dz\\structures\\roads\\";

/// Whether the model `key` (lower case, with backslashes, as [`model_key`] makes it) lies in a folder of an archive
/// the road catalogue reads: only such a model can be one of the catalogue.
#[must_use]
pub fn in_road_catalog_folder(key: &str) -> bool {
    ARCHIVES.iter().any(|archive| {
        if archive.required {
            key.starts_with(ROADS_FOLDER)
        } else {
            EXTRA_ARCHIVES
                .iter()
                .any(|extra| extra.pbo == archive.path && key.starts_with(extra.models))
        }
    })
}

/// Whether the model `key` (lower case, with backslashes) lies in a folder of an archive the build takes from the
/// server install: the road one and those of [`EXTRA_ARCHIVES`].
pub(crate) fn in_server_archive(key: &str) -> bool {
    key.starts_with(ROADS_FOLDER)
        || EXTRA_ARCHIVES
            .iter()
            .any(|extra| key.starts_with(extra.models))
}

/// The entry of `folder` that is named `name` in any case; an exact match is preferred, else the first in name
/// order.
pub(crate) fn entry_ci(folder: &Path, name: &str) -> Option<PathBuf> {
    let exact = folder.join(name);
    if exact.exists() {
        return Some(exact);
    }
    std::fs::read_dir(folder)
        .ok()?
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| {
            p.file_name()
                .is_some_and(|n| n.to_string_lossy().eq_ignore_ascii_case(name))
        })
        .min()
}

/// The file below `root` whose path components match `parts` in any case; an exact match is preferred, else
/// the first in name order.
pub(crate) fn find_ci(root: &Path, parts: &[&str]) -> Option<PathBuf> {
    find_path_ci(root, parts).filter(|at| at.is_file())
}

/// Like [`find_ci`], for a folder as well as a file.
pub(crate) fn find_path_ci(root: &Path, parts: &[&str]) -> Option<PathBuf> {
    let mut at = root.to_path_buf();
    for part in parts {
        at = entry_ci(&at, part)?;
    }
    Some(at)
}

/// What identifies an archive a cache was made from.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Stamp {
    size: u64,
    modified_secs: u64,
    modified_nanos: u32,
}

/// A catalog cached with the stamps of the archives it was read from.
#[derive(Serialize, Deserialize)]
struct CacheFile<T> {
    format: u32,
    /// Per archive (its path in the install as the catalog names it), its stamp, `None` if it is absent.
    stamps: Vec<(String, Option<Stamp>)>,
    catalog: T,
}

pub(crate) fn stamp(pbo: &Path) -> Result<Stamp, CatalogReadError> {
    let meta = std::fs::metadata(pbo).map_err(io(pbo))?;
    let modified = meta
        .modified()
        .map_err(io(pbo))?
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    Ok(Stamp {
        size: meta.len(),
        modified_secs: modified.as_secs(),
        modified_nanos: modified.subsec_nanos(),
    })
}

/// An archive as found: its file, its stamp and a warning about it.
type Found = (Option<PathBuf>, Option<Stamp>, Option<String>);

/// The archive `file` (if it was found) with its stamp. An optional archive whose size and time cannot be read
/// is treated as absent, with a warning that starts with its `label` and says that `unused` is not used.
///
/// # Errors
/// [`CatalogReadError::Io`] if a `required` archive cannot be stated.
pub(crate) fn archive_stamp(
    file: Option<PathBuf>,
    required: bool,
    label: &str,
    unused: &str,
) -> Result<Found, CatalogReadError> {
    match file.as_deref().map(stamp).transpose() {
        Ok(stamped) => Ok((file, stamped, None)),
        Err(e) if !required => Ok((
            None,
            None,
            Some(format!(
                "{label} cannot be read: {unused} it holds are not used: {e}"
            )),
        )),
        Err(e) => Err(e),
    }
}

/// The catalog of the road pieces and bridge parts of the installed game.
///
/// The result is cached in `cache_dir` and rebuilt when one of the archives appears, goes or changes its size
/// or modification time (a game update). A missing optional archive, or a bridge part that is missing or
/// cannot be read, is a warning in [`PieceCatalog::warnings`].
///
/// # Errors
/// [`CatalogReadError::MissingPbo`] naming the road archive, [`CatalogReadError::Dayzmake`] if an archive
/// cannot be read, [`CatalogReadError::Model`] naming a road piece that cannot be read, or a [`CatalogError`] if the
/// models do not make a catalog.
pub fn road_catalog(tools: &Tools, cache_dir: &Path) -> Result<PieceCatalog, CatalogReadError> {
    let mut found = Vec::new();
    let mut stamps = Vec::new();
    let mut early = Vec::new();
    for archive in &ARCHIVES {
        let label = archive.path.join("/");
        let file = find_ci(&tools.dayz_server, archive.path);
        if file.is_none() && archive.required {
            return Err(CatalogReadError::MissingPbo(
                tools.dayz_server.join(archive.path.join("/")),
            ));
        }
        let (file, stamped, warning) = archive_stamp(file, archive.required, &label, "the models")?;
        early.extend(warning);
        stamps.push((label.clone(), stamped));
        found.push((archive, label, file));
    }
    let cache_file = cache_dir.join("catalog").join("roads.json");
    if let Some(mut catalog) = cached::<PieceCatalog>(&cache_file, CACHE_FORMAT, &stamps) {
        for warning in early {
            catalog.warn(warning);
        }
        return Ok(catalog);
    }
    let mut models = BTreeMap::new();
    let mut warnings = early;
    for (archive, label, file) in found {
        let Some(pbo) = file else {
            if !warnings.iter().any(|w| w.starts_with(&label)) {
                tracing::warn!("{label} is not in the DayZ Server install");
                warnings.push(format!(
                    "{label} is not in the DayZ Server install: the models it holds are not used"
                ));
            }
            continue;
        };
        let first = warnings.len();
        match read_archive(&pbo, archive.needs, &mut models, &mut warnings) {
            Err(e) if !archive.required => warnings.push(format!(
                "{label} cannot be read: the models it holds are not used: {e}"
            )),
            other => other?,
        }
        // a rail or a water model's warning names its archive first, so that a build without that stage can leave it
        // out
        if RAIL_ARCHIVES.contains(&label.as_str()) || WATER_ARCHIVES.contains(&label.as_str()) {
            for warning in warnings.iter_mut().skip(first) {
                if !warning.starts_with(&label) {
                    *warning = format!("{label}: {warning}");
                }
            }
        }
    }
    let mut catalog = PieceCatalog::from_models(&models)?;
    for warning in warnings {
        catalog.warn(warning);
    }
    write_cache(&cache_file, CACHE_FORMAT, &stamps, &catalog)?;
    Ok(catalog)
}

/// The cached catalog if it was made from these very archives. A missing, unreadable or outdated cache is
/// not an error: the catalog is rebuilt from the game files, which are the source of truth.
pub(crate) fn cached<T: DeserializeOwned>(
    file: &Path,
    format: u32,
    stamps: &[(String, Option<Stamp>)],
) -> Option<T> {
    let text = std::fs::read_to_string(file).ok()?;
    let cache: CacheFile<T> = serde_json::from_str(&text).ok()?;
    (cache.format == format && cache.stamps == stamps).then_some(cache.catalog)
}

/// Writes `catalog` and the `stamps` it was made from to `file` (atomically).
pub(crate) fn write_cache<T: Serialize>(
    file: &Path,
    format: u32,
    stamps: &[(String, Option<Stamp>)],
    catalog: &T,
) -> Result<(), CatalogReadError> {
    let dir = file.parent().unwrap_or(Path::new("."));
    std::fs::create_dir_all(dir).map_err(io(dir))?;
    let text = serde_json::to_string(&CacheFile {
        format,
        stamps: stamps.to_vec(),
        catalog,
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

/// The most decompressed bytes of models one archive's catalog read takes (the models the catalog uses are a few
/// hundred KiB in the game; this only bounds a damaged or hostile archive). Entries past it are left unread
/// and reported as warnings.
const MAX_BYTES: u64 = 512 << 20;

/// Wraps an error of dayzmake-core as [`CatalogReadError::Dayzmake`].
pub(crate) fn core<'a>(
    what: &'static str,
    path: &'a Path,
) -> impl FnOnce(std::io::Error) -> CatalogReadError + 'a {
    move |source| CatalogReadError::Dayzmake {
        what,
        path: path.to_path_buf(),
        source,
    }
}

/// Unpacks `pbo` into `out` (which is made) with dayzmake-core; its warnings go to the log.
pub(crate) fn unpack_archive(pbo: &Path, out: &Path) -> Result<(), CatalogReadError> {
    std::fs::create_dir_all(out).map_err(io(out))?;
    let mut file = std::io::BufReader::new(std::fs::File::open(pbo).map_err(io(pbo))?);
    let mut warnings = Warnings::new();
    unpack(&mut file, out, &UnpackOptions::default(), &mut warnings)
        .map_err(core("cannot unpack", pbo))?;
    for warning in warnings.warnings() {
        tracing::warn!("unpacking {}: {warning}", pbo.display());
    }
    Ok(())
}

/// Unpacks the road PBO so that `dest/dz/structures/roads/` holds the game's road models, where `binarize`
/// looks for them below its `P:` drive.
///
/// # Errors
/// [`CatalogReadError::MissingPbo`] naming the file, [`CatalogReadError::Dayzmake`] if it cannot be unpacked.
pub fn unpack_roads(pbo: &Path, dest: &Path) -> Result<(), CatalogReadError> {
    if !pbo.is_file() {
        return Err(CatalogReadError::MissingPbo(pbo.to_path_buf()));
    }
    unpack_archive(pbo, &dest.join("dz").join("structures").join("roads"))
}

/// An archive besides the road one whose models binarize needs on its `P:` drive when a world uses them.
struct Extra {
    /// The prefix of the models it holds, lower case, with backslashes and a trailing one.
    models: &'static str,
    /// The folders below the server install and the file name, matched in any case.
    pbo: &'static [&'static str],
    /// The folders below `P:` it is unpacked into.
    to: &'static [&'static str],
}

/// The archives of [`unpack_used`]: the Sakhal bridges, the culvert pipe and the tower (industrial), the rail models
/// (standard and Livonia sets: tracks, bridges and the crossing, signal, platform and line break models), the water
/// models and the poles and wires of the power lines. The concrete panels are in the road archive. Every archive of
/// [`ARCHIVES`] besides the road one has its entry here.
const EXTRA_ARCHIVES: [Extra; 7] = [
    Extra {
        models: "dz\\structures_sakhal\\",
        pbo: &["sakhal", "addons", "structures_sakhal.pbo"],
        to: &["dz", "structures_sakhal"],
    },
    Extra {
        models: "dz\\structures\\industrial\\",
        pbo: &["addons", "structures_industrial.pbo"],
        to: &["dz", "structures", "industrial"],
    },
    Extra {
        models: "dz\\structures\\rail\\",
        pbo: &["addons", "structures_rail.pbo"],
        to: &["dz", "structures", "rail"],
    },
    Extra {
        models: "dz\\structures_bliss\\rail\\",
        pbo: &["addons", "structures_rail_bliss.pbo"],
        to: &["dz", "structures_bliss", "rail"],
    },
    Extra {
        models: "dz\\water\\",
        pbo: &["addons", "water.pbo"],
        to: &["dz", "water"],
    },
    Extra {
        models: "dz\\water_bliss\\",
        pbo: &["addons", "water_bliss.pbo"],
        to: &["dz", "water_bliss"],
    },
    Extra {
        models: "dz\\structures_bliss\\industrial\\",
        pbo: &POWER_PBO,
        to: &["dz", "structures_bliss", "industrial"],
    },
];

/// Unpacks, below `dest` (the `P:` drive), every archive besides the road one that holds one of the `models` the
/// world uses (`dz/structures_sakhal` for the Sakhal bridges, `dz/structures/industrial` for the pipe,
/// `dz/structures/rail` and `dz/structures_bliss/rail` for the rails, `dz/water` and `dz/water_bliss` for the
/// water, `dz/structures_bliss/industrial` for poles and wires), where `binarize`
/// looks for them. The models are in the order of their archives, each archive is unpacked once.
///
/// # Errors
/// [`CatalogReadError::MissingArchive`] naming the first model whose archive is not in the `server` install,
/// [`CatalogReadError::Dayzmake`] if an archive cannot be unpacked.
pub fn unpack_used<'a>(
    server: &Path,
    models: impl IntoIterator<Item = &'a str>,
    dest: &Path,
) -> Result<(), CatalogReadError> {
    let used: Vec<String> = models.into_iter().map(model_key).collect();
    for extra in &EXTRA_ARCHIVES {
        let Some(model) = used.iter().find(|m| m.starts_with(extra.models)) else {
            continue;
        };
        let Some(pbo) = find_ci(server, extra.pbo) else {
            return Err(CatalogReadError::MissingArchive {
                model: model.clone(),
                pbo: extra
                    .pbo
                    .iter()
                    .fold(server.to_path_buf(), |p, c| p.join(c)),
            });
        };
        unpack_archive(
            &pbo,
            &extra.to.iter().fold(dest.to_path_buf(), |p, c| p.join(c)),
        )?;
    }
    Ok(())
}

/// How far a pole model of the install may be off the table, in metres, in half its height and in half its base.
const POWER_SIZE_TOLERANCE_M: f64 = 0.05;

/// The archive of the game's wooden poles and wires.
const POWER_PBO: [&str; 2] = ["addons", "structures_industrial_bliss.pbo"];

/// The archive of the game's tower.
const TOWER_PBO: [&str; 2] = ["addons", "structures_industrial.pbo"];

/// The archive that holds the pole model `path`.
fn power_archive(path: &str) -> [&'static str; 2] {
    if path == HV_TOWER.path {
        TOWER_PBO
    } else {
        POWER_PBO
    }
}

fn power_needs(path: &str) -> Need {
    let used = MODELS.iter().any(|m| {
        m.path
            .strip_suffix(path)
            .is_some_and(|folder| folder.ends_with('\\'))
    });
    if used && path.starts_with("power\\") {
        Need::Piece
    } else {
        Need::No
    }
}

/// Checks the pole and tower models the build places against the table of their sizes and attachment points
/// ([`naves_core::power::models`]): a game update that changes a model must not leave the wires beside the poles.
/// `used` holds game paths, lower case with `\`; those that are not in the table are not looked at, and only the
/// archives that hold one of the others are read.
///
/// Every side of the model's bounding box is compared with the measured one: width (x), height and depth (z).
///
/// # Errors
/// [`CatalogReadError::MissingArchive`] if the archive or a model in it is not in the `server` install,
/// [`CatalogReadError::ModelSize`] if a model is more than 5 cm off the table, and the errors of reading the archive.
pub fn check_power_models(server: &Path, used: &BTreeSet<String>) -> Result<(), CatalogReadError> {
    let used: Vec<_> = used.iter().filter_map(|path| pole_model(path)).collect();
    let missing = |model: &str| CatalogReadError::MissingArchive {
        model: model.to_string(),
        pbo: power_archive(model)
            .iter()
            .fold(server.to_path_buf(), |p, c| p.join(c)),
    };
    let mut models = BTreeMap::new();
    for archive in [POWER_PBO, TOWER_PBO] {
        let Some(first) = used.iter().find(|m| power_archive(m.path) == archive) else {
            continue;
        };
        let pbo = find_ci(server, &archive).ok_or_else(|| missing(first.path))?;
        // every model here is a piece: one that cannot be read is an error, so there is nothing to warn of
        read_archive(&pbo, power_needs, &mut models, &mut Vec::new())?;
    }
    for known in used {
        let model = models.get(known.path).ok_or_else(|| missing(known.path))?;
        let half = |axis: usize| {
            let low = model.bbox_min.get(axis).copied().unwrap_or_default();
            let high = model.bbox_max.get(axis).copied().unwrap_or_default();
            f64::from(high - low) / 2.0
        };
        let [x, y, z] = known.half_box_m;
        let sizes = [
            (half(0), x, "wide"),
            (half(1), y, "tall"),
            (half(2), z, "deep"),
        ];
        for (found, expected, measure) in sizes {
            // a size that is no number fails too
            let off = (found - expected).abs();
            if off.is_nan() || off > POWER_SIZE_TOLERANCE_M {
                return Err(CatalogReadError::ModelSize {
                    path: known.path,
                    found: 2.0 * found,
                    known: 2.0 * expected,
                    measure,
                });
            }
        }
    }
    Ok(())
}

/// How far a side of a forest object's box may be off the table, in metres.
const FOREST_SIZE_TOLERANCE_M: f64 = 0.05;

/// Checks the models of the forest objects, rocks and crosses the build places against the tables of their boxes
/// ([`naves_core::forestry::models`], [`naves_core::rocks`], [`naves_core::crosses::CROSS_MODELS`]): the build stands
/// them on the ground by those tables,
/// so a game update that changes a model must not leave them in the air or in the ground. `used` holds game paths,
/// lower case with `\`; those that are in neither table are not looked at.
///
/// Every side of the box around the author's zero is compared with the measured one.
///
/// # Errors
/// [`CatalogReadError::ForestModel`] if a model is in no archive of `files` or cannot be read,
/// [`CatalogReadError::ForestModelSize`] if a side is more than 5 cm off the table.
pub fn check_forest_models(
    files: &GameFiles,
    used: &BTreeSet<String>,
) -> Result<(), CatalogReadError> {
    let used: Vec<(&'static str, ModelBox)> = used
        .iter()
        .filter_map(|path| {
            forest_model(path)
                .map(|m| (m.path, m.shape))
                .or_else(|| rock_model(path).map(|m| (m.path, m.shape)))
                .or_else(|| cross_model(path).map(|m| (m.path, m.shape)))
        })
        .collect();
    let paths: Vec<&str> = used.iter().map(|m| m.0).collect();
    for ((_, read), (path, table)) in files.read_many(&paths).into_iter().zip(used) {
        let unreadable = |why: String| CatalogReadError::ForestModel { path, why };
        let bytes = read.map_err(|e| unreadable(e.to_string()))?;
        let shape = ModelShape::read(&bytes).map_err(|e| unreadable(e.to_string()))?;
        let visual = measure(&shape, &|_| 0.0)
            .visual
            .ok_or_else(|| unreadable("it has no visible mesh".to_string()))?;
        // an ODOL box lies around the bounding centre; an MLOD box is in the author's coordinates already
        let centre = shape.center.unwrap_or_default();
        let around_zero = |corner: [f32; 3]| -> [f64; 3] {
            std::array::from_fn(|axis| {
                let at = |v: [f32; 3]| f64::from(v.get(axis).copied().unwrap_or_default());
                at(corner) + at(centre)
            })
        };
        let found = ModelBox {
            min: around_zero(visual.min),
            max: around_zero(visual.max),
        };
        // a side that is no number fails too
        let same = |a: [f64; 3], b: [f64; 3]| {
            a.iter()
                .zip(b)
                .all(|(a, b)| (a - b).abs() <= FOREST_SIZE_TOLERANCE_M)
        };
        if !(same(found.min, table.min) && same(found.max, table.max)) {
            return Err(CatalogReadError::ForestModelSize {
                path,
                found: box_text(&found),
                known: box_text(&table),
            });
        }
    }
    Ok(())
}

/// The size of a box and where it lies around the author's zero: width (x), height and depth (z).
fn box_text(shape: &ModelBox) -> String {
    let ([x0, y0, z0], [x1, y1, z1]) = (shape.min, shape.max);
    format!(
        "{:.2} x {:.2} x {:.2} m from ({x0:.2}, {y0:.2}, {z0:.2})",
        x1 - x0,
        y1 - y0,
        z1 - z0
    )
}

/// A path inside an archive that is safe to name: relative, no `..`, no drive.
pub(crate) fn safe_entry(name: &str) -> bool {
    !name.is_empty()
        && !name.starts_with(['\\', '/'])
        && !name.contains(':')
        && name
            .split(['\\', '/'])
            .all(|part| !part.is_empty() && part != "..")
}

/// Reads the models of `pbo` that `needs` names into `models`, keyed by the archive's prefix and their path in
/// it (lower case). Only the archive's header and those entries are read, not the whole file. A road piece that
/// cannot be read is an error, a bridge part a warning.
pub(crate) fn read_archive(
    pbo: &Path,
    needs: fn(&str) -> Need,
    models: &mut BTreeMap<String, OdolModel>,
    warnings: &mut Vec<String>,
) -> Result<(), CatalogReadError> {
    let mut file = std::fs::File::open(pbo).map_err(io(pbo))?;
    let selection = PBO::read_entries_tolerant(
        &mut file,
        |name| safe_entry(name) && needs(&model_key(name)) != Need::No,
        &TolerantRead::new(MAX_BYTES),
    )
    .map_err(core("cannot read", pbo))?;
    let prefix = selection
        .header_extensions()
        .find(|(key, _)| key.eq_ignore_ascii_case("prefix"))
        .map(|(_, value)| {
            value
                .trim_matches(['\\', '/'])
                .replace('/', "\\")
                .to_ascii_lowercase()
        })
        .filter(|p| !p.is_empty())
        .ok_or_else(|| CatalogReadError::NoPrefix(pbo.to_path_buf()))?;
    for entry in selection.into_entries() {
        let path = model_key(entry.name());
        let need = needs(&path);
        let key = format!("{prefix}\\{path}");
        let name = entry.name().to_string();
        if entry.is_over_limit() {
            warnings.push(format!(
                "{key}: not read, the archive's models are over the {} MiB limit, it is not used",
                MAX_BYTES >> 20
            ));
            continue;
        }
        let model = entry
            .into_data()
            .map_err(core("cannot read an entry of", pbo))
            .and_then(|bytes| {
                read_odol(&bytes).map_err(|source| CatalogReadError::Model {
                    model: name,
                    source,
                })
            });
        match (model, need) {
            (Ok(model), _) => {
                models.insert(key, model);
            }
            (Err(e), Need::Piece) => return Err(e),
            (Err(e), _) => warnings.push(format!("{key}: cannot be read, it is not used: {e}")),
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn entries_that_leave_the_archive_are_not_named() {
        for bad in [
            "",
            "\\a.p3d",
            "/a.p3d",
            "c:\\a.p3d",
            "a\\..\\b.p3d",
            "a\\\\b.p3d",
        ] {
            assert!(!safe_entry(bad), "{bad}");
        }
        assert!(safe_entry("Parts\\asf1_10 100.p3d"));
    }

    #[test]
    fn only_the_parts_the_catalog_uses_are_needed() {
        assert_eq!(roads_needs("parts\\asf1_25.p3d"), Need::Piece);
        assert_eq!(roads_needs("parts\\runway_main.p3d"), Need::No);
        assert_eq!(roads_needs("bridges\\bridge_wood_50.p3d"), Need::Part);
        assert_eq!(roads_needs("bridges\\data\\x.p3d"), Need::No);
        assert_eq!(roads_needs("panels\\panel_concrete_1.p3d"), Need::Part);
        assert_eq!(roads_needs("panels\\panel_concrete_dam.p3d"), Need::No);
        assert_eq!(roads_needs("panels\\panel_concrete_1_legacy.p3d"), Need::No);
        assert_eq!(roads_needs("readme"), Need::No);
        assert_eq!(sakhal_needs("roads\\bridges\\bridge_wood2.p3d"), Need::Part);
        assert_eq!(
            sakhal_needs("roads\\bridges\\bridge_wood2_snow.p3d"),
            Need::No
        );
        assert_eq!(
            sakhal_needs("roads\\bridges\\bridge_wood2_pillar.p3d"),
            Need::No
        );
        // the grey 7 m road; its winter twin and other parts are not used
        assert_eq!(sakhal_needs("roads\\parts\\asf3sakhal_25.p3d"), Need::Part);
        assert_eq!(
            sakhal_needs("roads\\parts\\asf3sakhal_6konec.p3d"),
            Need::Part
        );
        assert_eq!(
            sakhal_needs("roads\\parts\\asf3sakhal_snow_25.p3d"),
            Need::No
        );
        assert_eq!(sakhal_needs("roads\\parts\\data\\x.p3d"), Need::No);
        assert_eq!(rail_needs("tracks\\rail_tracke_25.p3d"), Need::Part);
        assert_eq!(rail_needs("bridges\\rail_bridge_15.p3d"), Need::Part);
        assert_eq!(rail_needs("misc\\rail_signals.p3d"), Need::Part);
        assert_eq!(rail_needs("tracks\\rail_track_25.p3d"), Need::No);
        assert_eq!(rail_needs("tracks\\rail_tracke_25_lc.p3d"), Need::No);
        assert_eq!(rail_needs("houses\\rail_station_big.p3d"), Need::No);
        assert_eq!(rail_needs("tracks\\data\\rail_tracke_25.p3d"), Need::No);
        assert_eq!(industrial_needs("misc\\misc_concretepipe.p3d"), Need::Part);
        assert_eq!(
            industrial_needs("misc\\misc_concretepipe_gate.p3d"),
            Need::No
        );
    }

    #[test]
    fn an_extra_archive_is_unpacked_into_the_folder_its_models_name() {
        for extra in &EXTRA_ARCHIVES {
            assert_eq!(format!("{}\\", extra.to.join("\\")), extra.models);
        }
    }

    #[test]
    fn every_archive_the_catalog_reads_is_unpacked_for_binarize() {
        // a model of an archive that is not unpacked cannot be opened by binarize, which fails the build
        for archive in ARCHIVES.iter().filter(|a| !a.required) {
            assert!(
                EXTRA_ARCHIVES.iter().any(|e| e.pbo == archive.path),
                "{:?} is read but not unpacked",
                archive.path
            );
        }
    }

    #[test]
    fn an_optional_archive_that_cannot_be_stated_is_absent_with_a_warning() {
        // found by its name and gone (or unreadable) when its size and time are read
        let dir = tempfile::tempdir().unwrap();
        let gone = dir.path().join("structures_sakhal.pbo");
        let label = "sakhal/addons/structures_sakhal.pbo";
        let (file, stamped, warning) =
            archive_stamp(Some(gone.clone()), false, label, "the parts").unwrap();
        assert_eq!((file, stamped), (None, None));
        let warning = warning.unwrap();
        assert!(
            warning.starts_with(label) && warning.contains("cannot be read"),
            "{warning}"
        );
        // the road archive is needed: the same is an error
        assert!(archive_stamp(Some(gone), true, label, "the parts").is_err());
        // an archive that is there is stamped, one that is not is no stamp, both without a warning
        let there = dir.path().join("there.pbo");
        std::fs::write(&there, b"pbo").unwrap();
        let (file, stamped, warning) =
            archive_stamp(Some(there.clone()), false, label, "the parts").unwrap();
        assert_eq!(file, Some(there));
        assert_eq!(stamped.map(|s| s.size), Some(3));
        assert_eq!(warning, None);
        assert_eq!(
            archive_stamp(None, false, label, "the parts").unwrap(),
            (None, None, None)
        );
    }
}
