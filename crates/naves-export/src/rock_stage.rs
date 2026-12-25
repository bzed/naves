// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The rock stage of the build (forest objects design 5.8): the big rocks before the trees, which keep off them,
//! and the stones after them, between the trunks, each with the user's edits.

use std::collections::BTreeMap;

use naves_core::forestry::ForestryInput;
use naves_core::heightmap::{Heightmap, MapGeo};
use naves_core::objects::{PinnedEdit, PlacedObject};
use naves_core::project::Project;
use naves_core::rocks::{
    EditedRocks, RockInput, RockReport, apply_rock_edits, big_rocks, is_big_rock, rock_report,
    stones,
};
use naves_core::surface::SurfaceGrid;
use naves_core::surround::Surroundings;
use naves_core::vegetation::bands::Wander;
use naves_core::vegetation::tags::{Kind, TreeTags};
use naves_formats::osm::OsmData;

use crate::vegetation_stage::VegetationGround;

/// What both rock steps read.
pub(crate) struct RockStage<'a> {
    pub project: &'a Project,
    pub osm: Option<&'a OsmData>,
    pub frame: &'a MapGeo,
    pub ground: &'a VegetationGround,
    pub surfaces: &'a SurfaceGrid,
    pub heightmap: &'a Heightmap,
    /// The edits of the preset `rock`.
    pub edits: &'a [PinnedEdit],
}

impl RockStage<'_> {
    /// Runs `f` on the input of the core stage with `surroundings`.
    fn with<T>(&self, surroundings: &Surroundings, f: impl FnOnce(&RockInput<'_>) -> T) -> T {
        let input = ForestryInput {
            project: self.project,
            osm: self.osm,
            frame: self.frame,
            forest: &self.ground.forest,
            bands: &self.ground.bands,
            earth: &self.ground.earth,
            surfaces: self.surfaces,
            surroundings,
            heightmap: self.heightmap,
            // the rocks ask for no species
            conifer_share: &|_| 0.0,
        };
        f(&RockInput::new(&input, Wander::of(self.project)))
    }

    /// The edits of the big rocks, or those of the stones.
    fn edits_of(&self, big: bool) -> Vec<PinnedEdit> {
        self.edits
            .iter()
            .filter(|edit| is_big_rock(&edit.id) == big)
            .cloned()
            .collect()
    }

    /// The big rocks, which keep off what `surroundings` holds.
    pub fn big(&self, surroundings: &Surroundings) -> EditedRocks {
        let _span = tracing::debug_span!("stage.big_rocks").entered();
        let rocks = self.with(surroundings, big_rocks);
        apply_rock_edits(&rocks, &self.edits_of(true), self.heightmap)
    }

    /// The stones between the trunks of `plants`: of those that `tags` does not call a bush. `surroundings` holds
    /// what the big rocks keep free.
    pub fn stones(
        &self,
        surroundings: &Surroundings,
        plants: &[PlacedObject],
        tags: &BTreeMap<String, TreeTags>,
    ) -> EditedRocks {
        let _span = tracing::debug_span!("stage.stones").entered();
        let trunks: Vec<(f64, f64)> = plants
            .iter()
            .filter(|plant| {
                tags.get(&plant.model.to_lowercase())
                    .is_none_or(|t| t.kind != Kind::Bush)
            })
            .map(|plant| (plant.x, plant.y))
            .collect();
        let rocks = self.with(surroundings, |input| stones(input, &trunks));
        apply_rock_edits(&rocks, &self.edits_of(false), self.heightmap)
    }

    /// The numbers of the `rocks` that stand.
    pub fn report(&self, surroundings: &Surroundings, rocks: &[PlacedObject]) -> RockReport {
        self.with(surroundings, |input| rock_report(input, rocks))
    }
}

/// The big rocks, then the stones, as one.
pub(crate) fn join(mut big: EditedRocks, stones: EditedRocks) -> EditedRocks {
    big.objects.objects.extend(stones.objects.objects);
    big.objects.zeros_m.extend(stones.objects.zeros_m);
    big.objects.tilts.extend(stones.objects.tilts);
    big.orphans.extend(stones.orphans);
    big.applied.extend(stones.applied);
    big
}
