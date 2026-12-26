// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The files of the game and the chosen mods, by the path the game opens them with.
//!
//! The catalog ([`crate::model_catalog`]) makes a [`GameFiles`]; whatever needs a texture or a material of
//! the same sources reads it here, so that it sees the same files as the catalog. What needs only the files,
//! such as the build, makes one with [`GameFiles::open`].

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use dayzmake_core::index::files::{FileEntry, FileLookup, ReadEntriesOptions, read_entries};

use crate::catalog_read::CatalogReadError;
use crate::model_catalog::{ResolvedMod, files_of};

/// Why a file of the game or a mod cannot be read.
#[derive(Debug, thiserror::Error)]
pub enum GameFilesError {
    /// No PBO that the game mounts holds the path.
    #[error("{0}: no mounted PBO holds this file")]
    NotFound(String),
    /// The PBO that holds the file cannot be read.
    #[error("cannot read {path}: {source}")]
    Read {
        /// The path that was asked for.
        path: String,
        /// What dayzmake-core says.
        source: std::io::Error,
    },
}

/// The file the game opens for each path, over the game and the mods, and the folder of each source.
#[derive(Debug)]
pub struct GameFiles {
    lookup: FileLookup,
    /// The folder of each source, by the source name of its entries.
    roots: BTreeMap<String, PathBuf>,
}

impl GameFiles {
    /// The files of the game in `game` (without the mod folders inside it) and of `mods`, in load order, and what
    /// went wrong while listing them. Only the headers of the PBOs are read; no model and no config.
    ///
    /// # Errors
    ///
    /// Fails when the game cannot be read. A mod that cannot be read is left out with a warning.
    pub fn open(
        game: &Path,
        mods: &[ResolvedMod],
    ) -> Result<(GameFiles, Vec<String>), CatalogReadError> {
        files_of(game, mods).map(|listed| (listed.files, listed.warnings))
    }

    pub(crate) fn new(lookup: FileLookup, roots: BTreeMap<String, PathBuf>) -> Self {
        Self { lookup, roots }
    }

    /// The lookup the catalogue of the models is made with.
    pub(crate) fn lookup(&self) -> &FileLookup {
        &self.lookup
    }

    /// The folder of each source, by the name of the source.
    pub(crate) fn roots(&self) -> BTreeMap<String, PathBuf> {
        self.roots.clone()
    }

    /// The entry the game opens for `path`; case and `/` or `\` do not count.
    #[must_use]
    pub fn get(&self, path: &str) -> Option<&FileEntry> {
        self.lookup.get(path)
    }

    /// The bytes of each of `paths`, in the order of the input. A path that no mounted PBO holds, and a file
    /// that cannot be read, is the error of that path only. Each PBO is opened once per source.
    #[must_use]
    pub fn read_many(&self, paths: &[&str]) -> Vec<(String, Result<Vec<u8>, GameFilesError>)> {
        let found: Vec<Option<&FileEntry>> = paths.iter().map(|path| self.get(path)).collect();
        // one call of read_entries per source, and each file once
        let mut by_source: BTreeMap<&str, BTreeMap<&str, FileEntry>> = BTreeMap::new();
        for entry in found.iter().flatten() {
            by_source
                .entry(entry.pbo.source.as_str())
                .or_default()
                .insert(entry.path.as_str(), (*entry).clone());
        }
        let mut data: BTreeMap<(&str, String), Result<Vec<u8>, std::io::Error>> = BTreeMap::new();
        for (source, entries) in by_source {
            let Some(root) = self.roots.get(source) else {
                continue;
            };
            let entries: Vec<FileEntry> = entries.into_values().collect();
            for (entry, result) in read_entries(root, &entries, &ReadEntriesOptions::default()) {
                data.insert((source, entry.path), result);
            }
        }
        paths
            .iter()
            .zip(found)
            .map(|(path, entry)| {
                let path = (*path).to_string();
                let result = match entry {
                    None => Err(GameFilesError::NotFound(path.clone())),
                    Some(entry) => {
                        match data.get(&(entry.pbo.source.as_str(), entry.path.clone())) {
                            Some(Ok(bytes)) => Ok(bytes.clone()),
                            // the same file can be asked for twice, so the error is copied
                            Some(Err(why)) => Err(GameFilesError::Read {
                                path: path.clone(),
                                source: std::io::Error::new(why.kind(), why.to_string()),
                            }),
                            None => Err(GameFilesError::NotFound(path.clone())),
                        }
                    }
                };
                (path, result)
            })
            .collect()
    }
}
