// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The dwarf-pine belt's own plants (plant models design 5.6): the models that the tag file marks with `belt` are
//! out of the automatic choice, and the two of *Pinus mugo* among them are what the belt is planted with.

use std::collections::BTreeMap;

use crate::climate::Climate;
use crate::project::Project;
use crate::vegetation::bands::{Band, TreeLineProfile, Wander, place_roll};
use crate::vegetation::fills::{Site, VegetationInput};
use crate::vegetation::tags::{Kind, TreeTags};

/// The species of the belt's plants.
const MUGO_SPECIES: &str = "pinusmugo";
/// The preset of the belt; a `[[fill]]` of this id with models names the belt's plants itself.
const BELT_FILL: &str = "dwarf_pine";

/// Up to this part of the belt's height all plants are full-grown ...
const FLAT_FROM_PART: f64 = 0.25;
/// ... and from this one all are flat.
const ALL_FLAT_PART: f64 = 0.70;
/// The key of the roll that chooses between the two, shared with no other random choice.
const MODEL_KEY: &str = "belt_model";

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

/// The share of flat plants at the part `t` (0 bottom, 1 top) of the belt's height: 0 to 0.25, 1 from 0.70, rising
/// evenly between them; 0 for a `t` that is no number.
#[must_use]
pub fn flat_share(t: f64) -> f64 {
    if t.is_nan() {
        return 0.0;
    }
    ((t - FLAT_FROM_PART) / (ALL_FLAT_PART - FLAT_FROM_PART)).clamp(0.0, 1.0)
}

/// Plants per hectare whose crowns, of `radius_m` at scale 1, have `cover` times the area of the ground. The scales
/// are spread evenly over the range `scale`, so the mean of the square of the scale counts. 0 where the numbers give
/// no crown area.
#[must_use]
pub fn plants_per_ha(cover: f64, radius_m: f64, scale: (f64, f64)) -> f64 {
    let (low, high) = scale;
    let mean_square = (low * low + low * high + high * high) / 3.0;
    let crown_m2 = crown_area(radius_m) * mean_square;
    let plants = 10_000.0 * cover / crown_m2;
    if crown_m2 > 0.0 && plants.is_finite() {
        plants.max(0.0)
    } else {
        0.0
    }
}

fn crown_area(radius_m: f64) -> f64 {
    std::f64::consts::PI * radius_m * radius_m
}

/// The part of the belt's height at an effective height, clamped to 0..1: between the top of the band below (0.0 m
/// without one) and the top of the belt.
///
/// On a map with [`super::mountain::MountainGround`] the part of the height between the tree line and the top of the
/// belt: its pines also stand below and above the belt.
pub(super) fn belt_part(input: &VegetationInput<'_>, site: Site) -> f64 {
    input.mountain.map_or_else(
        || part_of(input.bands, site),
        |mountain| mountain.belt_part(site.effective_m),
    )
}

/// [`belt_part`] of the belt `site.band` of `bands`; 0 for a place in no band and a height that is no number.
fn part_of(bands: &[Band], site: Site) -> f64 {
    let Some((i, belt)) = site.band.and_then(|i| Some((i, bands.get(i)?))) else {
        return 0.0;
    };
    let bottom = i
        .checked_sub(1)
        .and_then(|k| bands.get(k))
        .map_or(0.0, |under| under.below_m);
    let part = (site.effective_m - bottom) / (belt.below_m - bottom);
    if part.is_nan() {
        0.0
    } else {
        part.clamp(0.0, 1.0)
    }
}

/// The model at `at`: flat if the roll of seed and place (a key of its own, [`place_roll`]) is below the share.
pub(super) fn belt_model(
    input: &VegetationInput<'_>,
    plants: &BeltPlants,
    site: Site,
    at: (f64, f64),
) -> String {
    let flat = place_roll(input.project.vegetation.seed, MODEL_KEY, at)
        < flat_share(belt_part(input, site));
    if flat { &plants.flat } else { &plants.full }.clone()
}

/// The factor on the density of the belt's fills at `site`. That density is for flat plants; where full-grown ones
/// stand among them, fewer plants have the same crown area. At most 1, as a share of the candidates cannot be more: a
/// full-grown model with a smaller crown than the flat one leaves the bottom of the belt thinner than asked.
pub(super) fn place_factor(input: &VegetationInput<'_>, plants: &BeltPlants, site: Site) -> f64 {
    mixed_factor(plants, flat_share(belt_part(input, site)))
}

/// [`place_factor`] for the share `flat` of flat plants.
fn mixed_factor(plants: &BeltPlants, flat: f64) -> f64 {
    let (flat_m2, full_m2) = (
        crown_area(plants.flat_radius_m),
        crown_area(plants.full_radius_m),
    );
    (flat_m2 / (flat * flat_m2 + (1.0 - flat) * full_m2)).min(1.0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::project::{BandSetting, FillForm, FillSetting};
    use crate::vegetation::bands::project_bands;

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
    fn the_part_of_the_belt_stays_between_0_and_1() {
        let bands = project_bands(&temperate());
        let belt = bands.len() - 1;
        let part = |bands: &[Band], band: Option<usize>, effective_m: f64| {
            part_of(bands, Site { effective_m, band })
        };
        // 2000 to 2300 m; the noise and the mixing of the bands reach below and above that
        for (height, want) in [
            (1960.0, 0.0),
            (2000.0, 0.0),
            (2075.0, 0.25),
            (2210.0, 0.7),
            (2300.0, 1.0),
            (2340.0, 1.0),
            (f64::NAN, 0.0),
        ] {
            let got = part(&bands, Some(belt), height);
            assert!((got - want).abs() < 1e-9, "{height}: {got}");
        }
        // without a band below, the belt begins at 0 m
        let alone = &bands[belt..];
        for (height, want) in [(-50.0, 0.0), (1150.0, 0.5), (2400.0, 1.0)] {
            let got = part(alone, Some(0), height);
            assert!((got - want).abs() < 1e-9, "alone, {height}: {got}");
        }
        // a belt without a height, and no band at all
        let mut no_height = bands[belt..].to_vec();
        no_height[0].below_m = 0.0;
        for height in [-1.0, 0.0, 1.0] {
            assert!((0.0..=1.0).contains(&part(&no_height, Some(0), height)));
        }
        assert!(part(&bands, None, 2400.0).abs() < 1e-9);
    }

    #[test]
    fn full_grown_plants_stand_further_apart() {
        let mut plants = BeltPlants {
            flat: "flat".to_owned(),
            full: "full".to_owned(),
            flat_radius_m: 1.5,
            full_radius_m: 1.75,
        };
        let fewest = (1.5_f64 / 1.75).powi(2);
        assert!((mixed_factor(&plants, 0.0) - fewest).abs() < 1e-9);
        assert!((mixed_factor(&plants, 1.0) - 1.0).abs() < 1e-9);
        // half of each: the mean of the two crown areas
        let half = 1.5 * 1.5 / f64::midpoint(1.5 * 1.5, 1.75 * 1.75);
        assert!((mixed_factor(&plants, 0.5) - half).abs() < 1e-9);
        // a share of the candidates is never above 1
        plants.full_radius_m = 1.0;
        assert!((mixed_factor(&plants, 0.0) - 1.0).abs() < 1e-9);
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
