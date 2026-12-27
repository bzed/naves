// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! A model of the [catalog](crate::model_catalog) as a scene for the 3D view: its shape and its textures.
//!
//! The work is that of the core ([`dayzmake_core::render::model_scene`]): the triangles of the first visual
//! LOD with their textures, and the attached parts (windows, doors, fittings) in place. The options are those
//! of the entry that a world-file object of the model has
//! ([`ModelCatalog::map_entry`](crate::model_catalog::ModelCatalog::map_entry)), so that the textures of its
//! class and its start state are right.
//!
//! The scene is in the coordinates of its author, as the file has them. What an instance of the 3D view needs
//! is [`ModelScene::centre`] taken off, once, when the model is read.
//!
//! Nothing is written: a model is read again rather than kept on disk.

use dayzmake_core::measure::reversed_point;
use dayzmake_core::render::{Assets, LookupAssets, Scene, entry_scene_options, model_scene};
use dayzmake_core::warning::Warnings;

use crate::model_catalog::ModelCatalog;

/// The most triangles of one model. The 3D view draws the box of a model that has more.
pub const MAX_TRIANGLES: usize = 1_000_000;

/// The shape and the textures of a model.
#[derive(Debug)]
pub struct ModelScene {
    /// The triangles with their textures, of the model and of the attached parts, in the coordinates of the
    /// author.
    pub scene: Scene,
    /// What is taken off every point of [`ModelScene::scene`] so that the matrix of an instance applies:
    /// [`ModelInfo::centre`](crate::model_catalog::ModelInfo::centre) of the model, turned for a class with
    /// `reversed` as the scene is.
    pub centre: [f32; 3],
}

/// Why a model cannot be read.
#[derive(Debug, thiserror::Error)]
pub enum ModelSceneError {
    /// The catalog has no model at this path, or the file of the model is not there.
    #[error("{0}: the catalog has no such model")]
    NotFound(String),
    /// The file is there but cannot be read, or it does not hold a model that draws.
    #[error("cannot read the model {path}: {source}")]
    Read {
        /// The path that was asked for.
        path: String,
        /// What reading it gave.
        source: std::io::Error,
    },
}

/// Reads the models of a [`ModelCatalog`], one after the other, and keeps the headers of the archives that
/// it read. One reader per thread: it borrows the catalog.
pub struct ModelReader<'a> {
    /// The catalog that the models, their sources and the config come from.
    catalog: &'a ModelCatalog,
    /// The files of the game and of the mods, as the catalog sees them.
    assets: LookupAssets<'a>,
}

impl ModelCatalog {
    /// A reader of the models of this catalog.
    #[must_use]
    pub fn reader(&self) -> ModelReader<'_> {
        ModelReader {
            catalog: self,
            assets: LookupAssets::new(self.files().lookup(), self.files().roots()),
        }
    }
}

impl ModelReader<'_> {
    /// The scene of the model at `path`; case and `/` or `\` do not count.
    ///
    /// # Errors
    ///
    /// [`ModelSceneError::NotFound`] for a path that the catalog has no model for, and
    /// [`ModelSceneError::Read`] for a model file that is missing or damaged, or one that draws more than
    /// [`MAX_TRIANGLES`] triangles.
    pub fn read(&mut self, path: &str) -> Result<ModelScene, ModelSceneError> {
        let missing = || ModelSceneError::NotFound(path.to_string());
        let entry = self.catalog.map_entry(path).ok_or_else(missing)?;
        // the file and the centre of the model, whatever class the map places it as
        let info = self.catalog.model(path).ok_or_else(missing)?;
        let mut options =
            entry_scene_options(self.catalog.catalogue(), self.catalog.config(), &entry);
        options.max_triangles = MAX_TRIANGLES;
        let model = match self.assets.read(&info.path) {
            None => return Err(missing()),
            Some(Err(source)) => {
                return Err(ModelSceneError::Read {
                    path: path.to_string(),
                    source,
                });
            }
            Some(Ok(bytes)) => bytes,
        };
        let mut warnings = Warnings::new();
        let scene =
            model_scene(&model, &mut self.assets, &options, &mut warnings).map_err(|source| {
                ModelSceneError::Read {
                    path: path.to_string(),
                    source,
                }
            })?;
        // a missing texture is grey and no error, so these are for the log only
        for warning in warnings.warnings() {
            tracing::debug!("reading a model: {warning}");
        }
        let centre = if entry.reversed {
            reversed_point(info.centre)
        } else {
            info.centre
        };
        Ok(ModelScene { scene, centre })
    }
}
