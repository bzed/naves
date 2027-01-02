// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The building models of the game, read from the user's install.
//!
//! The models are the buildings ([`is_building`]) of the archives of the DayZ Server, with their shape
//! ([`shape`]), the loot of their class in the mission's `mapgroupproto.xml` and our tags (`data/buildings.toml`).
//! What has no tag gets category, style and storeys by rules. The result is cached per user as JSON; the models are
//! game data and are never kept or distributed.

mod category;
mod entrances;
mod filter;
mod grid;
mod house;
mod openings;
pub mod shape;
mod tags;

use std::collections::{BTreeMap, BTreeSet};
use std::io::Cursor;
use std::path::{Path, PathBuf};

use dayzmake_core::index::files::{FileIndexOptions, pbo_files_with};
use dayzmake_core::odol::{Odol, ReadOptions};
use dayzmake_core::warning::Warnings;
use naves_core::buildings::BuildingModel;
use naves_core::climate::Climate;
use naves_core::osmcopy::sha256_hex_of;
use rayon::prelude::*;
use serde::{Deserialize, Serialize};

pub use filter::{is_building, may_be_named};
pub use house::is_house;
pub use tags::{Tag, Tags, parse_tags};

use crate::catalog_read::{
    CatalogReadError, Stamp, cached, core, find_path_ci, io, stamp, write_cache,
};
use crate::game_files::GameFiles;
use crate::mission::{PROTO_PATH, parse_loot_usage};

/// Bumped when the models are read or judged differently, so that caches are rebuilt.
const EPOCH: u32 = 10;
/// How many models are read at a time.
const CHUNK: usize = 60;
/// A building is at most this long and wide.
const MAX_SIDE_M: f64 = 150.0;

/// Errors from building the catalogue.
#[derive(Debug, thiserror::Error)]
pub enum BuildingCatalogError {
    /// The server install has no archives with building models.
    #[error(
        "no building models in {}; they are read from the DayZ Server install (set DAYZ_SERVER or Settings, External tools)",
        .0.display()
    )]
    NoModels(PathBuf),
    /// The tag file is wrong.
    #[error("the tag file of the buildings, line {line}: {why}")]
    Tags {
        /// The line, from 1.
        line: usize,
        /// What is wrong there.
        why: String,
    },
    /// The tag file has too many entries.
    #[error("the tag file of the buildings has more than {limit} entries")]
    TooManyTags {
        /// The most entries.
        limit: usize,
    },
    /// The tag file is too large.
    #[error("the tag file of the buildings is larger than {limit} bytes")]
    TagsTooLarge {
        /// The most bytes.
        limit: usize,
    },
    /// The mission's `mapgroupproto.xml` is damaged.
    #[error("{}: {message}", path.display())]
    Proto {
        /// The file.
        path: PathBuf,
        /// What is wrong with it.
        message: String,
    },
    /// The game cannot be read, or the cache cannot be written.
    #[error(transparent)]
    Read(#[from] CatalogReadError),
}

/// What is cached.
#[derive(Debug, Serialize, Deserialize)]
struct Content {
    /// Sorted by path.
    models: Vec<BuildingModel>,
    warnings: Vec<String>,
}

/// The building models of the game.
#[derive(Debug)]
pub struct BuildingCatalog {
    content: Content,
}

impl BuildingCatalog {
    /// From the cache in `cache_dir` (`Tools::cache_dir`), else read from the server install in `server`.
    ///
    /// # Errors
    /// [`BuildingCatalogError::NoModels`] for an install without building models, [`BuildingCatalogError::Proto`] for
    /// a damaged `mapgroupproto.xml`, and [`BuildingCatalogError::Read`] if the install cannot be read or the cache
    /// cannot be written. A model that cannot be read is a warning.
    pub fn open(server: &Path, cache_dir: &Path) -> Result<BuildingCatalog, BuildingCatalogError> {
        Self::open_with_tags(server, cache_dir, tags::SHIPPED)
    }

    /// [`BuildingCatalog::open`] with the text of another tag file.
    ///
    /// # Errors
    /// Also those of [`parse_tags`].
    pub fn open_with_tags(
        server: &Path,
        cache_dir: &Path,
        tag_text: &str,
    ) -> Result<BuildingCatalog, BuildingCatalogError> {
        let tags = parse_tags(tag_text)?;
        let mut stamps = archive_stamps(server)?;
        let (proto_path, proto) = read_proto(server)?;
        stamps.push((
            format!(
                "mapgroupproto.xml:{}",
                proto.as_deref().map_or_else(String::new, sha256_hex_of)
            ),
            None,
        ));
        stamps.push((
            format!("buildings.toml:{}", sha256_hex_of(tag_text.as_bytes())),
            None,
        ));

        let cache_file = cache_dir.join("buildings").join("catalog.json");
        if let Some(content) = cached::<Content>(&cache_file, EPOCH, &stamps) {
            return Ok(BuildingCatalog { content });
        }

        let mut warnings = Vec::new();
        let usage = if let Some(bytes) = &proto {
            parse_loot_usage(&String::from_utf8_lossy(bytes)).map_err(|message| {
                BuildingCatalogError::Proto {
                    path: proto_path,
                    message,
                }
            })?
        } else {
            warnings.push(format!(
                "{} is not there: no building has loot",
                proto_path.display()
            ));
            BTreeMap::new()
        };
        let (files, listing) = GameFiles::open(server, &[])?;
        // what could not be listed or read may be there again next time
        let mut complete = listing.is_empty();
        warnings.extend(listing);

        let by_tag = (tags.models.keys())
            .filter(|path| may_be_named(path) && files.get(path).is_some())
            .cloned();
        let mut names: Vec<String> = files
            .lookup()
            .iter()
            .filter(|entry| is_building(&entry.path))
            .map(|entry| entry.path.to_ascii_lowercase())
            .chain(by_tag)
            .collect();
        names.sort_unstable();
        if names.is_empty() {
            return Err(BuildingCatalogError::NoModels(server.join("addons")));
        }
        for path in tags.models.keys() {
            if names.binary_search(path).is_ok() {
                continue;
            }
            warnings.push(if files.get(path).is_none() {
                format!(
                    "the tag file of the buildings names {path}, which the install does not have"
                )
            } else {
                without_effect(path, "its path says it is no building")
            });
        }

        let chunks: Vec<Chunk> = names
            .par_chunks(CHUNK)
            .map(|chunk| read_chunk(&files, chunk, &tags, &usage))
            .collect();
        let mut models = Vec::new();
        for chunk in chunks {
            models.extend(chunk.models);
            warnings.extend(chunk.warnings);
            complete &= chunk.complete;
        }
        if !complete {
            warnings.push(
                "the catalogue of the buildings is not cached, as some files could not be read; \
                 it is made again each time"
                    .to_string(),
            );
        }
        for warning in &warnings {
            tracing::warn!("{warning}");
        }
        let content = Content { models, warnings };
        if complete {
            write_cache(&cache_file, EPOCH, &stamps, &content)?;
        }
        Ok(BuildingCatalog { content })
    }

    /// All models, sorted by path.
    #[must_use]
    pub fn models(&self) -> &[BuildingModel] {
        &self.content.models
    }

    /// The model at `path`; case and `/` or `\` do not count.
    #[must_use]
    pub fn get(&self, path: &str) -> Option<&BuildingModel> {
        let path = path.to_ascii_lowercase().replace('/', r"\");
        let models = &self.content.models;
        let at = models.binary_search_by(|m| m.path.cmp(&path)).ok()?;
        models.get(at)
    }

    /// What could not be read, and what the tag file names in vain.
    #[must_use]
    pub fn warnings(&self) -> &[String] {
        &self.content.warnings
    }

    /// Leaves out the models whose archive the install at `root` has not, and names the archives that are missing, once
    /// each and sorted, with how many models they held.
    ///
    /// The catalogue is read from the DayZ Server install and kept in a cache, while the build copies the file of every
    /// model of the world from the game install that `binarize` reads them from (`StagedModels`). An archive that went
    /// since — a game file that was removed, an install that is not complete — would stop that build with the name of
    /// one model; here its models are left out before the plan chooses, so that a building that would have taken one is
    /// built of another.
    ///
    /// A model that is made for another climate than `climate` is none the map would get: its archive is not missed.
    ///
    /// `root` is no install and nothing is left out when it does not exist or holds no archive at all: a generation of
    /// the map alone needs no game install, and the staging names the model it cannot find.
    pub fn keep_installed(&mut self, root: &Path, climate: Climate) -> Vec<String> {
        if !root.is_dir() {
            return Vec::new();
        }
        let mut listing = Warnings::new();
        let options = FileIndexOptions::default().without_mod_folders();
        // the archives cannot be listed: the staging says more about a model it cannot find than this check could
        let Ok(archives) = pbo_files_with(root, &options, &mut listing) else {
            return Vec::new();
        };
        let there: BTreeSet<String> = archives
            .iter()
            .filter_map(|archive| archive.file_name())
            .map(|name| name.to_string_lossy().to_ascii_lowercase())
            .collect();
        if there.is_empty() {
            return Vec::new();
        }
        let mut left_out = 0_usize;
        let mut missing: BTreeSet<String> = BTreeSet::new();
        self.content.models.retain(|model| {
            let here = there.contains(&model.archive.to_ascii_lowercase());
            if !here && model.climate.is_none_or(|of| of.suits(climate)) {
                left_out += 1;
                missing.insert(model.archive.clone());
            }
            here
        });
        if missing.is_empty() {
            return Vec::new();
        }
        let names: Vec<String> = missing.into_iter().collect();
        let (which, is) = if names.len() == 1 {
            ("the archive", "is")
        } else {
            ("the archives", "are")
        };
        let models = if left_out == 1 {
            "one model of the buildings is".to_string()
        } else {
            format!("{left_out} models of the buildings are")
        };
        let warning = format!(
            "{which} {} of the buildings {is} not in {}, which the models of the world are read from: {models} not \
             used, and the buildings that would have taken one are built of another; verify the game files of DayZ in \
             Steam",
            names.join(", "),
            root.display()
        );
        tracing::warn!("{warning}");
        vec![warning]
    }
}

/// Path below the install, size and time of every archive that [`GameFiles::open`] reads.
fn archive_stamps(server: &Path) -> Result<Vec<(String, Option<Stamp>)>, BuildingCatalogError> {
    let missing = || BuildingCatalogError::NoModels(server.join("addons"));
    if !server.is_dir() {
        return Err(missing());
    }
    let options = FileIndexOptions::default().without_mod_folders();
    // what the walk cannot list is told by the listing of `GameFiles::open`
    let archives = pbo_files_with(server, &options, &mut Warnings::new())
        .map_err(core("cannot list the archives in", server))?;
    if archives.is_empty() {
        return Err(missing());
    }
    let mut stamps = Vec::with_capacity(archives.len());
    for archive in archives {
        let below = archive.strip_prefix(server).unwrap_or(&archive);
        let label: Vec<_> = below.iter().map(|part| part.to_string_lossy()).collect();
        stamps.push((label.join("/"), Some(stamp(&archive)?)));
    }
    Ok(stamps)
}

/// Where the mission's `mapgroupproto.xml` is (or should be), and its bytes if it is there.
fn read_proto(server: &Path) -> Result<(PathBuf, Option<Vec<u8>>), BuildingCatalogError> {
    let Some(path) = find_path_ci(server, &PROTO_PATH) else {
        return Ok((server.join(PROTO_PATH.join("/")), None));
    };
    let bytes = std::fs::read(&path).map_err(io(&path))?;
    Ok((path, Some(bytes)))
}

/// What came of the models that were read together.
struct Chunk {
    models: Vec<BuildingModel>,
    warnings: Vec<String>,
    /// Whether the bytes of every model were there.
    complete: bool,
}

/// The warning of a tag that changes nothing.
fn without_effect(path: &str, why: &str) -> String {
    format!("the tag file of the buildings names {path} without effect: {why}")
}

/// The building models of `names` (paths in lower case), and what could not be read.
fn read_chunk(
    files: &GameFiles,
    names: &[String],
    tags: &Tags,
    usage: &BTreeMap<String, Vec<String>>,
) -> Chunk {
    let paths: Vec<&str> = names.iter().map(String::as_str).collect();
    let mut chunk = Chunk {
        models: Vec::new(),
        warnings: Vec::new(),
        complete: true,
    };
    for (path, bytes) in files.read_many(&paths) {
        let tag = tags.models.get(&path);
        let read = match bytes {
            Ok(bytes) => read_model(&path, &bytes, tag, usage),
            Err(why) => {
                chunk.complete = false;
                Err(why.to_string())
            }
        };
        match read {
            Ok(Ok(mut model)) => {
                if let Some(entry) = files.get(&path) {
                    let archive = &entry.pbo.pbo;
                    model.archive = archive.rsplit('/').next().unwrap_or(archive).to_string();
                }
                if !tag.is_some_and(|tag| tag.exclude) {
                    chunk.models.push(model);
                }
            }
            Ok(Err(why)) => {
                tracing::debug!("the model {path} is no building: {why}");
                if tag.is_some() {
                    chunk.warnings.push(without_effect(&path, why));
                }
            }
            Err(why) => chunk
                .warnings
                .push(format!("the model {path} is not used: {why}")),
        }
    }
    chunk
}

/// The catalogue entry of one model, or why it is no building.
fn read_model(
    path: &str,
    bytes: &[u8],
    tag: Option<&Tag>,
    usage: &BTreeMap<String, Vec<String>>,
) -> Result<Result<BuildingModel, &'static str>, String> {
    let Some(meshes) = shape::meshes(bytes)? else {
        return Ok(Err("it has no collision mesh, so no shape"));
    };
    let Some(mut shape) = shape::checked_shape_of(&meshes).map_err(|e| e.to_string())? else {
        return Ok(Err("its shape is that of no building"));
    };
    let (long, wide) = shape.rect.half;
    if 2.0 * long.max(wide) > MAX_SIDE_M {
        return Ok(Err("it is longer or wider than 150 m"));
    }
    let listing =
        Odol::read_with(&mut Cursor::new(bytes), &ReadOptions::new()).map_err(|e| e.to_string())?;
    let properties = listing.geometry_properties();
    let map = properties
        .iter()
        .find(|(name, _)| name.eq_ignore_ascii_case("map"))
        .map(|(_, value)| value.as_str());

    let file = path.rsplit('\\').next().unwrap_or(path);
    let stem = file.strip_suffix(".p3d").unwrap_or(file);
    let class = format!("land_{stem}");
    let group = usage.get(&class);
    let usage = group.cloned().unwrap_or_default();

    let default = Tag::default();
    let tag = tag.unwrap_or(&default);
    if let Some(entrances) = &tag.entrances {
        shape.enterable = !entrances.is_empty();
        shape.entrances.clone_from(entrances);
    }
    if let Some(enterable) = tag.enterable {
        shape.enterable = enterable;
    }
    shape.floor = tag.floor.or(shape.floor);
    let by_height = category::storeys(stem, shape.height);
    let area = shape::area(&shape.outline);
    let category = tag
        .category
        .unwrap_or_else(|| category::category(path, map, area, tag.storeys.unwrap_or(by_height)));
    let one_floor = category::is_hall(category);
    let storeys = tag.storeys.unwrap_or(if one_floor { 1 } else { by_height });
    Ok(Ok(BuildingModel {
        path: path.to_string(),
        category,
        style: tag.style.unwrap_or_else(|| category::style(path, &usage)),
        weight: tag.weight.unwrap_or(1.0),
        storeys,
        palace: tag.palace,
        set: tag.set,
        places: tag.places.clone(),
        climate: tag.climate,
        purpose: tag.purpose,
        usage,
        loot: group.is_some(),
        archive: String::new(),
        shape,
    }))
}
