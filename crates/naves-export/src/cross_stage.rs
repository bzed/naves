// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The crosses stage of the build (issue #140): the summits' crosses, the wayside crosses and the shrines of
//! OpenStreetMap, on the finished terrain and before the plants, which keep off them.

use std::path::Path;

use naves_core::crosses::{
    CROSS_MODELS, CrossBuilt, CrossInput, Models, SUMMIT_CROSS, WAYSIDE_MODELS, build, cross_model,
};
use naves_core::heightmap::{Heightmap, MapGeo};
use naves_core::objects::{Override, PinnedEdit};
use naves_core::project::Project;
use naves_core::surround::Surroundings;
use naves_formats::osm::OsmData;

use crate::catalog_read::CatalogReadError;
use crate::game_files::GameFiles;

/// What the stage reads.
pub(crate) struct CrossStage<'a> {
    pub project: &'a Project,
    pub osm: Option<&'a OsmData>,
    pub frame: &'a MapGeo,
    pub heightmap: &'a Heightmap,
    pub surroundings: &'a Surroundings,
    /// The edits of the preset `cross`.
    pub edits: &'a [PinnedEdit],
    /// Whether the stones at the feet are wanted: the rock stage is on and places stones.
    pub stones: bool,
    /// What the install has of the models.
    pub models: Models,
}

impl CrossStage<'_> {
    /// The crosses of the map, after the user's edits.
    pub fn build(&self) -> CrossBuilt {
        let _span = tracing::debug_span!("stage.crosses").entered();
        build(&CrossInput {
            project: self.project,
            osm: self.osm,
            frame: self.frame,
            heightmap: self.heightmap,
            surroundings: self.surroundings,
            edits: self.edits,
            stones: self.stones,
            models: self.models,
        })
    }
}

/// Whether the map has any element the stage could build a cross of: a `natural=peak`, a `man_made=cross`, a wayside
/// cross or a shrine. It says nothing about whether one gets a cross; it says whether the install has to be asked for
/// the models at all, and whether a map without such an element warns about a missing model.
#[must_use]
pub(crate) fn mapped(data: &OsmData) -> bool {
    data.nodes.values().any(|node| {
        let tags = &node.tags;
        tags.get("natural").map(String::as_str) == Some("peak")
            || tags.get("man_made").map(String::as_str) == Some("cross")
            || matches!(
                tags.get("historic").map(String::as_str),
                Some("wayside_cross" | "wayside_shrine")
            )
    })
}

/// Which of the stage's models the install holds, looked up by their paths in any letter case: a game update that
/// renames a model leaves the crosses out rather than in the air.
///
/// # Errors
/// [`CatalogReadError`] if the install cannot be listed.
pub(crate) fn installed(game: &Path) -> Result<(Models, Vec<String>), CatalogReadError> {
    let (files, listing) = GameFiles::open(game, &[])?;
    let there = |model: &str| files.get(model).is_some();
    let models = Models {
        summit: there(SUMMIT_CROSS.path),
        wayside: WAYSIDE_MODELS.iter().all(|m| there(m.path)),
    };
    Ok((models, listing))
}

/// Whether `edit` puts a model of the stage on the map that `models` says is not installed: a moved cross brings its own,
/// a replaced one the chosen one.
#[must_use]
pub(crate) fn needs_missing(edit: &PinnedEdit, models: Models) -> bool {
    let model = match &edit.edit {
        Override::Deleted => return false,
        Override::Moved { .. } => &edit.generated_model,
        Override::Replaced { model } => model,
    };
    cross_model(model).is_some_and(|model| {
        if model.path == SUMMIT_CROSS.path {
            !models.summit
        } else {
            !models.wayside
        }
    })
}

/// The models of `models` that are not installed, by their game paths, for the warning.
#[must_use]
pub(crate) fn missing(models: Models) -> Vec<&'static str> {
    CROSS_MODELS
        .iter()
        .filter(|model| {
            if model.path == SUMMIT_CROSS.path {
                !models.summit
            } else {
                !models.wayside
            }
        })
        .map(|model| model.path)
        .collect()
}
