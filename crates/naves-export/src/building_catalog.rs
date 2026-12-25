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
mod openings;
pub mod shape;
mod tags;

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::io::Cursor;
use std::path::{Path, PathBuf};

use dayzmake_core::odol::{Odol, ReadOptions};
use naves_core::buildings::BuildingModel;
use rayon::prelude::*;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

pub use filter::is_building;
pub use tags::{Tag, Tags, parse_tags};

use crate::catalog_read::{CatalogReadError, Stamp, cached, find_path_ci, io, stamp, write_cache};
use crate::game_files::GameFiles;
use crate::mission::{PROTO_PATH, parse_loot_usage};

/// Bumped when the models are read or judged differently, so that caches are rebuilt.
const EPOCH: u32 = 1;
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
        let (mut stamps, addons) = archive_stamps(server)?;
        let (proto_path, proto) = read_proto(server)?;
        stamps.push((
            format!(
                "mapgroupproto.xml:{}",
                proto.as_deref().map_or_else(String::new, hash)
            ),
            None,
        ));
        stamps.push((
            format!("buildings.toml:{}", hash(tag_text.as_bytes())),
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
        warnings.extend(listing);
        for path in tags.models.keys() {
            if files.get(path).is_none() {
                warnings.push(format!(
                    "the tag file of the buildings names {path}, which the install does not have"
                ));
            }
        }

        let mut names: Vec<String> = files
            .lookup()
            .iter()
            .filter(|entry| is_building(&entry.path))
            .map(|entry| entry.path.to_ascii_lowercase())
            .collect();
        names.sort_unstable();
        if names.is_empty() {
            return Err(BuildingCatalogError::NoModels(addons));
        }
        names.retain(|name| !tags.models.get(name).is_some_and(|tag| tag.exclude));

        let chunks: Vec<(Vec<BuildingModel>, Vec<String>)> = names
            .par_chunks(CHUNK)
            .map(|chunk| read_chunk(&files, chunk, &tags, &usage))
            .collect();
        let mut models = Vec::new();
        for (some, notes) in chunks {
            models.extend(some);
            warnings.extend(notes);
        }
        for warning in &warnings {
            tracing::warn!("{warning}");
        }
        let content = Content { models, warnings };
        write_cache(&cache_file, EPOCH, &stamps, &content)?;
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
}

fn hash(bytes: &[u8]) -> String {
    let mut hex = String::new();
    for byte in Sha256::digest(bytes) {
        // writing into a String cannot fail
        let _ = write!(hex, "{byte:02x}");
    }
    hex
}

/// Name, size and time of every archive of the server's `addons`, and that folder.
#[expect(clippy::type_complexity, reason = "the stamps as the cache takes them")]
fn archive_stamps(
    server: &Path,
) -> Result<(Vec<(String, Option<Stamp>)>, PathBuf), BuildingCatalogError> {
    let missing = || BuildingCatalogError::NoModels(server.join("addons"));
    let addons = find_path_ci(server, &["addons"])
        .filter(|path| path.is_dir())
        .ok_or_else(missing)?;
    let mut archives = Vec::new();
    for entry in std::fs::read_dir(&addons).map_err(io(&addons))? {
        let path = entry.map_err(io(&addons))?.path();
        if path
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("pbo"))
        {
            archives.push(path);
        }
    }
    if archives.is_empty() {
        return Err(missing());
    }
    archives.sort_unstable();
    let mut stamps = Vec::with_capacity(archives.len());
    for archive in archives {
        let name = archive
            .file_name()
            .map_or_else(String::new, |n| n.to_string_lossy().into_owned());
        stamps.push((name, Some(stamp(&archive)?)));
    }
    Ok((stamps, addons))
}

/// Where the mission's `mapgroupproto.xml` is (or should be), and its bytes if it is there.
fn read_proto(server: &Path) -> Result<(PathBuf, Option<Vec<u8>>), BuildingCatalogError> {
    let Some(path) = find_path_ci(server, &PROTO_PATH) else {
        return Ok((server.join(PROTO_PATH.join("/")), None));
    };
    let bytes = std::fs::read(&path).map_err(io(&path))?;
    Ok((path, Some(bytes)))
}

/// The building models of `names` (paths in lower case), and what could not be read.
fn read_chunk(
    files: &GameFiles,
    names: &[String],
    tags: &Tags,
    usage: &BTreeMap<String, Vec<String>>,
) -> (Vec<BuildingModel>, Vec<String>) {
    let paths: Vec<&str> = names.iter().map(String::as_str).collect();
    let mut models = Vec::new();
    let mut warnings = Vec::new();
    for (path, bytes) in files.read_many(&paths) {
        let read = bytes
            .map_err(|e| e.to_string())
            .and_then(|bytes| read_model(&path, &bytes, tags.models.get(&path), usage));
        match read {
            Ok(Some(model)) => models.push(model),
            // no building: no collision mesh, or too small or too large
            Ok(None) => {}
            Err(why) => warnings.push(format!("the model {path} is not used: {why}")),
        }
    }
    (models, warnings)
}

/// The catalogue entry of one model, None when it is no building.
fn read_model(
    path: &str,
    bytes: &[u8],
    tag: Option<&Tag>,
    usage: &BTreeMap<String, Vec<String>>,
) -> Result<Option<BuildingModel>, String> {
    let Some(meshes) = shape::meshes(bytes)? else {
        return Ok(None);
    };
    let Some(mut shape) = shape::checked_shape_of(&meshes).map_err(|e| e.to_string())? else {
        return Ok(None);
    };
    let (long, wide) = shape.rect.half;
    if 2.0 * long.max(wide) > MAX_SIDE_M {
        return Ok(None);
    }
    let listing =
        Odol::read_with(&mut Cursor::new(bytes), &ReadOptions::new()).map_err(|e| e.to_string())?;
    let properties = listing.geometry_properties();
    let map = properties
        .iter()
        .find(|(name, _)| name.eq_ignore_ascii_case("map"))
        .map(|(_, value)| value.as_str());

    let file = path.rsplit('\\').next().unwrap_or(path);
    let class = format!("land_{}", file.strip_suffix(".p3d").unwrap_or(file));
    let group = usage.get(&class);
    let usage = group.cloned().unwrap_or_default();

    let default = Tag::default();
    let tag = tag.unwrap_or(&default);
    if let Some(entrances) = &tag.entrances {
        shape.enterable = !entrances.is_empty();
        shape.entrances.clone_from(entrances);
    }
    let storeys = tag
        .storeys
        .unwrap_or_else(|| category::storeys(shape.height));
    let area = shape::area(&shape.outline);
    Ok(Some(BuildingModel {
        path: path.to_string(),
        category: tag
            .category
            .unwrap_or_else(|| category::category(path, map, area, storeys)),
        style: tag.style.unwrap_or_else(|| category::style(path, &usage)),
        weight: tag.weight.unwrap_or(1.0),
        storeys,
        usage,
        loot: group.is_some(),
        shape,
    }))
}
