// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The dwarf-pine belt's own plants (plant models design 5.6): the models that the tag file marks with `belt` are
//! out of the automatic choice, and the two of *Pinus mugo* among them are what the belt is planted with.

use std::collections::BTreeMap;

use crate::climate::Climate;
use crate::project::Project;
use crate::vegetation::bands::{TreeLineProfile, Wander};
use crate::vegetation::fills::VegetationInput;
use crate::vegetation::tags::{Kind, TreeTags};

/// The species of the belt's plants.
const MUGO_SPECIES: &str = "pinusmugo";
/// The preset of the belt; a `[[fill]]` of this id with models names the belt's plants itself.
const BELT_FILL: &str = "dwarf_pine";

/// The two models of the belt.
#[derive(Debug, Clone, PartialEq)]
pub struct BeltPlants {
    /// The model that lies flat on the ground (size class 1).
    pub flat: String,
    /// The full-grown model (size class 2).
    pub full: String,
    /// The crown radius of [`BeltPlants::flat`] at scale 1 in metres.
    pub flat_radius_m: f64,
    /// The crown radius of [`BeltPlants::full`] at scale 1 in metres.
    pub full_radius_m: f64,
}

/// The tags that the automatic choice may use, and the belt's plants: marked bushes of the species `pinusmugo` for
/// `climate`, size 1 flat and size 2 full-grown (the first by name). A model with a variant is not one of them (a
/// variant is never chosen by default). `None` unless both are there with a finite radius above 0 in `crowns`.
#[must_use]
pub fn split_belt(
    tags: &BTreeMap<String, TreeTags>,
    crowns: &BTreeMap<String, f64>,
    climate: Climate,
) -> (BTreeMap<String, TreeTags>, Option<BeltPlants>) {
    let automatic = tags
        .iter()
        .filter(|(_, t)| !t.belt)
        .map(|(model, t)| (model.clone(), t.clone()))
        .collect();
    let plant = |size: u8| {
        let (model, _) = tags.iter().find(|(_, t)| {
            t.belt
                && t.species == MUGO_SPECIES
                && t.kind == Kind::Bush
                && t.size == size
                && t.variant.is_none()
                && t.climate.contains(&climate)
        })?;
        let radius = *crowns.get(model)?;
        (radius.is_finite() && radius > 0.0).then(|| (model.clone(), radius))
    };
    let plants =
        plant(1).zip(plant(2)).map(
            |((flat, flat_radius_m), (full, full_radius_m))| BeltPlants {
                flat,
                full,
                flat_radius_m,
                full_radius_m,
            },
        );
    (automatic, plants)
}

/// The plants of the belt, if this project's belt uses them (see [`uses_belt_plants`]).
#[expect(dead_code, reason = "the belt is planted with them in the next step")]
pub(super) fn belt_plants<'a>(input: &VegetationInput<'a>) -> Option<&'a BeltPlants> {
    input
        .belt_plants
        .filter(|_| uses_belt_plants(input.project))
}

/// Whether the belt of `project` is planted with the belt's own plants: the alpine tree line on a temperate map with
/// the default bands, and no `[[fill]]` of `dwarf_pine` that names models.
fn uses_belt_plants(project: &Project) -> bool {
    Wander::of(project).profile == TreeLineProfile::Alpine
        && project.climate == Climate::Temperate
        && project.vegetation.bands.is_empty()
        && !project
            .fills
            .iter()
            .any(|f| f.id == BELT_FILL && !f.models.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::project::{BandSetting, FillForm, FillSetting};

    fn temperate() -> Project {
        Project::new("t", 47.585, 12.965, 2000.0)
    }

    #[test]
    fn the_belt_plants_need_the_alpine_profile_and_a_temperate_map() {
        assert!(uses_belt_plants(&temperate()));
        for profile in [TreeLineProfile::Boreal, TreeLineProfile::Dry] {
            let mut p = temperate();
            p.vegetation.tree_line_profile = Some(profile);
            assert!(!uses_belt_plants(&p), "{profile:?}");
        }
        for climate in [Climate::Cold, Climate::Dry] {
            let mut p = temperate();
            p.climate = climate;
            p.vegetation.tree_line_profile = Some(TreeLineProfile::Alpine);
            assert!(!uses_belt_plants(&p), "{climate:?}");
        }
    }

    #[test]
    fn own_bands_keep_todays_plants() {
        let mut p = temperate();
        p.vegetation.bands = vec![BandSetting {
            below_m: 1500.0,
            broadleaved: 0.5,
            density: 1.0,
            trees: BTreeMap::new(),
            bushes: BTreeMap::new(),
        }];
        assert!(!uses_belt_plants(&p));
    }

    #[test]
    fn a_fill_with_models_keeps_its_plants() {
        let fill = |id: &str, models: &[&str]| FillSetting {
            id: id.to_owned(),
            form: FillForm::Bush,
            spacing_m: 2.5,
            density_per_ha: 400.0,
            max_slope_deg: 45.0,
            half_density_from_deg: 35.0,
            scale: (0.9, 1.1),
            tilt_deg: 8.0,
            models: models.iter().map(|m| ((*m).to_owned(), 1.0)).collect(),
        };
        let with = |f| {
            let mut p = temperate();
            p.fills.push(f);
            uses_belt_plants(&p)
        };
        assert!(!with(fill("dwarf_pine", &["a.p3d"])));
        // a fill without models sets numbers only, and another fill names other places
        assert!(with(fill("dwarf_pine", &[])));
        assert!(with(fill("forest", &["a.p3d"])));
    }
}
