// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The forest floor (design 5.4 and 9.9): the ground class under the trees of a forest cell.
//!
//! The floor follows the stand. It asks the functions that the choice of the trees asks: `site_of` for the
//! altitude band, `dense_stand` for the conifer stands of design 9.6, `stand_key_of_place` for the stand and
//! `stand_weights` for the shares of its species, so that the two cannot drift apart. The floor is painted before
//! the plant catalogue of the install is read, and before the lots and road beds are painted: it takes the leaf type
//! of a species from the tags alone, so where a species has no model in the install the trees may differ from the
//! floor. For the same reason the water rule of the dry climate is not asked (palms, figs and oleander do not count
//! there).

use std::collections::BTreeMap;

use rayon::prelude::*;

use crate::heightmap::Heightmap;
use crate::project::Project;
use crate::surface::{SurfaceClass, SurfaceGrid};

use super::bands::{Band, has_trees};
use super::fills::{
    band_species, dense_stand, has_tree_model, project_presets, site_of, stand_bands,
    stand_key_of_place, stand_weights,
};
use super::forest::{Forest, is_forest_class};
use super::stands;
use super::tags::{Leaf, TreeTags};

/// What [`paint_forest_floor`] reads.
pub struct FloorInput<'a> {
    /// The project: climate, seed, scale, tree-line profile and the `[[fill]]` presets.
    pub project: &'a Project,
    /// The forest outline.
    pub forest: &'a Forest,
    /// The altitude bands.
    pub bands: &'a [Band],
    /// The finished terrain.
    pub heightmap: &'a Heightmap,
    /// What each model is that the automatic choice may use ([`super::belt::split_belt`]).
    pub tags: &'a BTreeMap<String, TreeTags>,
    /// What each model is ([`super::tags::project_tags`]): for the models that a `[[fill]]` names.
    pub named_tags: &'a BTreeMap<String, TreeTags>,
}

/// What decides the floor of a place besides the place itself, made once.
struct Floor<'a> {
    input: &'a FloorInput<'a>,
    stand_bands: Vec<bool>,
    /// The default forest preset is used: its trees grow in stands.
    crowned: bool,
    /// The forest preset has models of its own: no recipe of a conifer stand chooses its trees.
    own_models: bool,
    /// The share of the conifers by the weights of those models; `None` without models of a known leaf type.
    own_conifers: Option<f64>,
}

/// The answers by stand, band and species list of OpenStreetMap: the leaf type of most of the trees.
type Cache = BTreeMap<(u64, usize, u16), Option<Leaf>>;

impl Floor<'_> {
    /// The floor of the forest cell at `at`.
    fn class_at(&self, cache: &mut Cache, at: (f64, f64)) -> SurfaceClass {
        let input = self.input;
        let by_leaf = |leaf| match leaf {
            Leaf::Broadleaved => SurfaceClass::ForestDeciduous,
            Leaf::Needleleaved => SurfaceClass::ForestConifer,
        };
        if let Some(leaf) = input.forest.osm_leaf(at) {
            return by_leaf(leaf);
        }
        let site = site_of(input.project, input.heightmap, input.bands, at);
        if !self.own_models
            && dense_stand(
                input.project,
                input.heightmap,
                input.bands,
                &self.stand_bands,
                site,
                at,
            )
        {
            return SurfaceClass::ForestConifer;
        }
        let Some((index, band)) = site.band.and_then(|i| Some((i, input.bands.get(i)?))) else {
            return SurfaceClass::ForestConifer;
        };
        if self.crowned && has_trees(band) {
            // the stand's rolls are only needed for a key that the cache does not know
            let key = stand_key_of_place(input.project, input.forest, "forest", at);
            let species = input.forest.osm_species_id(at);
            let leaf = *cache.entry((key, index, species)).or_insert_with(|| {
                let stand = stands::stand_of(key);
                self.majority(&stand, band, input.forest.osm_species(at))
            });
            if let Some(leaf) = leaf {
                return by_leaf(leaf);
            }
        }
        if band.broadleaved >= 0.5 {
            SurfaceClass::ForestDeciduous
        } else {
            SurfaceClass::ForestConifer
        }
    }

    /// The leaf type with the larger share of the stand's weights; `None` for a tie and where no species has one
    /// leaf type.
    fn majority(&self, stand: &stands::Stand, band: &Band, named: &[String]) -> Option<Leaf> {
        let (broad, needle) = self.leaf_weights(stand, band, named);
        match broad.total_cmp(&needle) {
            std::cmp::Ordering::Greater => Some(Leaf::Broadleaved),
            std::cmp::Ordering::Less => Some(Leaf::Needleleaved),
            std::cmp::Ordering::Equal => None,
        }
    }

    /// The share of the conifers of the forest at `at`: that of the preset's own models, which are planted whatever
    /// the place says, else decided as [`Floor::class_at`] decides the floor.
    fn conifer_share(&self, at: (f64, f64)) -> f64 {
        if let Some(share) = self.own_conifers {
            return share;
        }
        let input = self.input;
        if let Some(leaf) = input.forest.osm_leaf(at) {
            return f64::from(u8::from(leaf == Leaf::Needleleaved));
        }
        let site = site_of(input.project, input.heightmap, input.bands, at);
        if !self.own_models
            && dense_stand(
                input.project,
                input.heightmap,
                input.bands,
                &self.stand_bands,
                site,
                at,
            )
        {
            return 1.0;
        }
        let Some(band) = site.band.and_then(|i| input.bands.get(i)) else {
            return 1.0;
        };
        if self.crowned && has_trees(band) {
            let key = stand_key_of_place(input.project, input.forest, "forest", at);
            let stand = stands::stand_of(key);
            let (broad, needle) = self.leaf_weights(&stand, band, input.forest.osm_species(at));
            if broad + needle > 0.0 {
                return needle / (broad + needle);
            }
        }
        (1.0 - band.broadleaved).clamp(0.0, 1.0)
    }

    /// The weights of the broadleaved and of the needleleaved species of the stand.
    fn leaf_weights(&self, stand: &stands::Stand, band: &Band, named: &[String]) -> (f64, f64) {
        let has = |name: &str, leaf: Option<Leaf>| {
            has_tree_model(self.input.project.climate, self.input.tags, name, leaf)
        };
        let weights = stand_weights(stand, &band_species(band), named, |n| has(n, None));
        let (mut broad, mut needle) = (0.0_f64, 0.0_f64);
        for (name, weight) in &weights {
            match (
                has(name, Some(Leaf::Broadleaved)),
                has(name, Some(Leaf::Needleleaved)),
            ) {
                (true, false) => broad += weight,
                (false, true) => needle += weight,
                _ => {}
            }
        }
        (broad, needle)
    }
}

/// The share of the conifers in `models` by their weights; models without tags do not count.
fn conifers_of(models: &[(String, f64)], tags: &BTreeMap<String, TreeTags>) -> Option<f64> {
    let (mut broad, mut needle) = (0.0_f64, 0.0_f64);
    for (model, weight) in models.iter().filter(|(_, w)| w.is_finite() && *w > 0.0) {
        match tags.get(&model.to_lowercase()).map(|t| t.leaf) {
            Some(Leaf::Broadleaved) => broad += weight,
            Some(Leaf::Needleleaved) => needle += weight,
            None => {}
        }
    }
    (broad + needle > 0.0).then(|| needle / (broad + needle))
}

/// What decides the floor, made from `input`.
fn floor_of<'a>(input: &'a FloorInput<'a>) -> Floor<'a> {
    let presets = project_presets(input.project);
    let preset = presets.get("forest");
    Floor {
        input,
        stand_bands: stand_bands(input.project, input.bands, input.tags),
        crowned: preset.is_some_and(|p| p.crowns),
        own_models: preset.is_some_and(|p| !p.models.is_empty()),
        own_conifers: preset.and_then(|p| conifers_of(&p.models, input.named_tags)),
    }
}

/// The share of conifers, 0 to 1, of the species the vegetation draws from at a place of the forest: the models of a
/// `[[fill]]` of `forest` by their weights, else what OpenStreetMap says of the leaf type, a dense conifer stand, else the weights of the species of the stand, else
/// the broadleaved share of the altitude band.
pub fn conifer_shares<'a>(input: &'a FloorInput<'a>) -> impl Fn((f64, f64)) -> f64 + 'a {
    let floor = floor_of(input);
    move |at| floor.conifer_share(at)
}

/// Paints the forest floor. A forest cell gets the deciduous or the conifer floor:
///
/// 1. where OpenStreetMap says broadleaved or needleleaved, that one;
/// 2. else in a dense conifer stand of design 9.6, the conifer floor (not when the forest preset has models of its
///    own);
/// 3. else the floor of the leaf type with the larger share of the weights of the species of the stand at the cell
///    (design 9.9);
/// 4. else (a tie, species of unknown leaf type only, a band without trees, or a `[[fill]]` of `forest`, which has no
///    stands) the deciduous floor where the altitude band of the cell has a `broadleaved` share of 0.5 or more, else
///    the conifer floor (also above the last band).
///
/// A cell of a forest class that is no forest (a tree group, a cleared forest) becomes grass. Edited cells are not
/// touched. Returns the number of cells that changed.
pub fn paint_forest_floor(surfaces: &mut SurfaceGrid, input: &FloorInput<'_>) -> usize {
    let floor = floor_of(input);
    let side = surfaces.size;
    let cell_m = surfaces.cell_m;
    let same_grid = usize::try_from(side).is_ok_and(|s| s == input.forest.size());
    let grid: &SurfaceGrid = surfaces;
    // (the cache only saves work: a cell's class does not depend on which thread has it)
    let changes: Vec<(usize, SurfaceClass)> = (0..side)
        .into_par_iter()
        .map_init(Cache::new, |cache, row| {
            let mut changes = Vec::new();
            for col in 0..side {
                let Some(index) = grid.cell_index(col, row) else {
                    continue;
                };
                if grid.is_edited(index) {
                    continue;
                }
                let Some(current) = grid.class_of(index) else {
                    continue;
                };
                let centre = (
                    (f64::from(col) + 0.5) * cell_m,
                    (f64::from(row) + 0.5) * cell_m,
                );
                let inside = if same_grid {
                    input.forest.is_forest_cell(col, row)
                } else {
                    input.forest.is_forest(centre)
                };
                let wanted = if inside {
                    floor.class_at(cache, centre)
                } else if is_forest_class(current) {
                    SurfaceClass::Grass
                } else {
                    continue;
                };
                if wanted != current {
                    changes.push((index, wanted));
                }
            }
            changes
        })
        .flatten_iter()
        .collect();
    for &(index, class) in &changes {
        surfaces.set_class(index, class);
    }
    changes.len()
}
