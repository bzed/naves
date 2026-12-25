// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! How many rocks a place gets (design 5.8): the table by ground, the rise with the height in the forest, the
//! patches and the doubling below rock faces.

use std::collections::BTreeMap;
use std::sync::OnceLock;

use super::RockInput;
use crate::climate::Climate;
use crate::heightmap::Heightmap;
use crate::osm::{LandPolygon, OsmLand};
use crate::project::Project;
use crate::surface::{GroundLayer, SurfaceClass, SurfaceError, SurfaceGrid, osm_ground_class};
use crate::vegetation::bands::{
    Band, Wander, effective_height_m, is_belt, tree_line_m, value_noise,
};
use crate::vegetation::forest::Forest;

/// The wavelength of the patches, map metres.
const PATCH_WAVE_M: f64 = 60.0;
/// The lattice of the patch noise, one no other noise uses.
const PATCH_LATTICE: u32 = 48;
/// The share of the ground with no rocks; the rest rises evenly to three times the number, so the mean is 1.
const EMPTY_SHARE: f64 = 1.0 / 3.0;
const PATCH_SLOPE: f64 = 4.5;
/// How far above a place a rock face is looked for, and from what slope it is one.
const FACE_REACH_M: f64 = 40.0;
const FACE_STEP_M: f64 = 4.0;
const FACE_DEG: f32 = 40.0;
/// Open grass gets stones when it is steeper than this.
const STEEP_GRASS_DEG: f32 = 25.0;
/// The spacing of the samples of the lowest forest, map metres.
const LOWEST_STEP_M: f64 = 16.0;

type Point = (f64, f64);

/// The ground of a rock, a row of the table of design 5.8.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RockGround {
    /// Forest nearer to the lowest forest of the map than to the tree line.
    ForestLow,
    /// Forest nearer to the tree line.
    ForestHigh,
    /// The dwarf-pine belt.
    Belt,
    /// Grass above the belt.
    HighGrass,
    /// Rock or scree above the belt.
    HighRock,
    /// Rock or scree below the tree line.
    LowRock,
    /// Snow above the belt.
    HighSnow,
    /// Open grass below the tree line, steeper than 25 degrees.
    SteepGrass,
}

/// Where OpenStreetMap has natural grassland (`natural=grassland`), as against ground that is farmed. The ground
/// classes do not tell: a grassland is painted as a meadow.
pub struct NaturalGrass {
    areas: Option<GroundLayer<bool>>,
    /// The last column and row.
    last_cell: u32,
    cell_m: f64,
}

impl NaturalGrass {
    /// The natural grass of `land` on a grid of `cells` x `cells` cells of `cell_m`. As for the ground classes,
    /// the smallest area that covers a cell decides.
    ///
    /// # Errors
    ///
    /// [`SurfaceError::Projection`] if a position cannot be converted.
    pub fn new(
        project: &Project,
        land: &OsmLand,
        cells: u32,
        cell_m: f64,
    ) -> Result<NaturalGrass, SurfaceError> {
        let areas: Vec<(LandPolygon, bool)> = land
            .ground
            .iter()
            .filter_map(|area| {
                let class = osm_ground_class(&area.tags, project.climate)?;
                let natural = is_natural_grass(&area.tags, project.climate);
                let polygon = LandPolygon {
                    class,
                    priority: 0,
                    outer: area.outer.clone(),
                    holes: area.holes.clone(),
                };
                Some((polygon, natural))
            })
            .collect();
        Ok(NaturalGrass {
            areas: GroundLayer::new(project, &areas, cells, cell_m, false)?,
            last_cell: cells.saturating_sub(1),
            cell_m,
        })
    }

    fn at(&self, at: Point) -> bool {
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "clamped to the cells of the map"
        )]
        let cell = |v: f64| {
            (v / self.cell_m)
                .floor()
                .clamp(0.0, f64::from(self.last_cell)) as u32
        };
        self.areas
            .as_ref()
            .and_then(|areas| areas.at(cell(at.0), cell(at.1)))
            .unwrap_or(false)
    }
}

/// Whether an area with these tags is grassland that nobody farms, mows or builds on: a pasture is not, and neither is
/// one with another tag that has a ground class of its own (a meadow, an orchard, a settlement, a golf course).
/// `landuse=grass` says no more than the grassland does.
fn is_natural_grass(tags: &BTreeMap<String, String>, climate: Climate) -> bool {
    let is = |key: &str, values: &[&str]| tags.get(key).is_some_and(|v| values.contains(&&**v));
    if !is("natural", &["grassland"])
        || is("landuse", &["pasture"])
        || is("grassland", &["meadow", "pasture"])
    {
        return false;
    }
    let mut others = tags.clone();
    others.remove("natural");
    if is("landuse", &["grass"]) {
        others.remove("landuse");
    }
    osm_ground_class(&others, climate).is_none()
}

/// Stones and big rocks per hectare of map at density 1. The forest rows are the ends of the rise with the height.
#[must_use]
pub fn table(ground: RockGround) -> (f64, f64) {
    match ground {
        RockGround::ForestLow => (4.0, 0.0),
        RockGround::ForestHigh => (15.0, 0.2),
        RockGround::Belt => (20.0, 0.5),
        RockGround::HighGrass => (15.0, 0.7),
        RockGround::HighRock => (40.0, 2.0),
        RockGround::LowRock => (25.0, 1.0),
        RockGround::HighSnow => (25.0, 2.0),
        RockGround::SteepGrass => (3.0, 0.0),
    }
}

/// The factor of the patches at a place, 0 to 3 with a mean of 1: a noise of about 60 m, turned into an even
/// spread by its quantiles.
#[must_use]
pub fn patch_factor(seed: u64, at: (f64, f64)) -> f64 {
    static SORTED: OnceLock<Vec<f64>> = OnceLock::new();
    let noise = |seed, at| value_noise(seed, PATCH_LATTICE, at, PATCH_WAVE_M);
    let sorted = SORTED.get_or_init(|| {
        // 256 x 256 places, a fifth of a wave apart, of a fixed seed
        let mut values: Vec<f64> = (0..256_u32)
            .flat_map(|i| {
                (0..256_u32).map(move |j| {
                    let step = PATCH_WAVE_M / 5.0;
                    noise(0x5eed, (f64::from(i) * step, f64::from(j) * step))
                })
            })
            .collect();
        values.sort_by(f64::total_cmp);
        values
    });
    let value = noise(seed, at);
    let below = u32::try_from(sorted.partition_point(|v| *v < value)).unwrap_or(u32::MAX);
    let share = f64::from(below) / 65_536.0;
    (PATCH_SLOPE * (share - EMPTY_SHARE)).clamp(0.0, 3.0)
}

/// What the amount reads; unlike [`RockInput`] it can be shared between threads.
#[derive(Clone, Copy)]
pub(super) struct Land<'a> {
    project: &'a Project,
    forest: &'a Forest,
    surfaces: &'a SurfaceGrid,
    bands: &'a [Band],
    heightmap: &'a Heightmap,
    wander: Wander,
    natural_grass: Option<&'a NaturalGrass>,
    lowest_forest_m: f64,
}

/// The effective height of the lowest forest of the map, 0 without forest.
fn lowest_forest_m(input: &RockInput<'_>) -> f64 {
    let (forest, hm) = (input.ground.forest, input.ground.heightmap);
    let cell = forest.cell_m();
    let side = u32::try_from(forest.size()).unwrap_or(u32::MAX);
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "a positive step of a few cells; a cell of 0 gives the largest, clamped below"
    )]
    let step = ((LOWEST_STEP_M / cell).floor().clamp(1.0, 64.0)) as usize;
    let scale = &input.ground.project.scale;
    let lowest = (0..side)
        .step_by(step)
        .flat_map(|row| (0..side).step_by(step).map(move |col| (col, row)))
        .filter(|&(col, row)| forest.is_forest_cell(col, row))
        .map(|(col, row)| {
            let at = ((f64::from(col) + 0.5) * cell, (f64::from(row) + 0.5) * cell);
            effective_height_m(hm, scale, at, input.wander)
        })
        .fold(f64::INFINITY, f64::min);
    if lowest.is_finite() { lowest } else { 0.0 }
}

impl<'a> Land<'a> {
    pub(super) fn of(input: &RockInput<'a>) -> Land<'a> {
        let ground = input.ground;
        Land {
            project: ground.project,
            forest: ground.forest,
            surfaces: ground.surfaces,
            bands: ground.bands,
            heightmap: ground.heightmap,
            wander: input.wander,
            natural_grass: input.natural_grass,
            lowest_forest_m: *input.lowest_forest_m.get_or_init(|| lowest_forest_m(input)),
        }
    }

    pub(super) fn heightmap(&self) -> &'a Heightmap {
        self.heightmap
    }

    /// The top of the belt above the tree line at `line`; the line itself without a belt.
    fn belt_top_m(&self, line: f64) -> f64 {
        self.bands
            .iter()
            .find(|b| is_belt(b) && b.below_m > line)
            .map_or(line, |b| b.below_m)
    }

    /// The row of the table of a place, and for forest how far up it is, 0 at the lowest forest of the map and 1
    /// at the tree line.
    pub(super) fn classify(&self, at: Point) -> Option<(RockGround, f64)> {
        use RockGround as G;
        use SurfaceClass as C;
        let class = self.surfaces.at(at.0, at.1);
        if matches!(class, C::Tarmac | C::Settlement | C::WaterBed) {
            return None;
        }
        let line = tree_line_m(self.bands);
        // only the heights need the tree line's wander
        let effective =
            line.map(|_| effective_height_m(self.heightmap, &self.project.scale, at, self.wander));
        if let (Some(line), Some(h)) = (line, effective)
            && h >= line
        {
            // a meadow that nobody farms is grass
            let grass = class == C::Meadow && self.natural_grass.is_some_and(|g| g.at(at));
            let ground = match class {
                C::Farmland | C::Meadow | C::Soil | C::Orchard | C::Sand if !grass => return None,
                _ if h < self.belt_top_m(line) => G::Belt,
                C::Snow => G::HighSnow,
                C::Rock => G::HighRock,
                _ => G::HighGrass,
            };
            return Some((ground, 0.0));
        }
        if self.forest.is_forest(at) {
            if matches!(class, C::Farmland | C::Meadow | C::Orchard) {
                return None;
            }
            let rise = line.zip(effective).map_or(0.0, |(line, h)| {
                let low = self.lowest_forest_m;
                if line > low {
                    ((h - low) / (line - low)).clamp(0.0, 1.0)
                } else {
                    1.0
                }
            });
            let ground = if rise < 0.5 {
                G::ForestLow
            } else {
                G::ForestHigh
            };
            return Some((ground, rise));
        }
        match class {
            C::Rock => Some((G::LowRock, 0.0)),
            C::Grass if self.heightmap.sample(at.0, at.1).slope_deg() > STEEP_GRASS_DEG => {
                Some((G::SteepGrass, 0.0))
            }
            _ => None,
        }
    }

    /// Whether higher ground within [`FACE_REACH_M`] is steeper than a rock face.
    fn below_a_face(&self, at: Point) -> bool {
        const WAYS: [(f64, f64); 8] = [
            (1.0, 0.0),
            (0.707, 0.707),
            (0.0, 1.0),
            (-0.707, 0.707),
            (-1.0, 0.0),
            (-0.707, -0.707),
            (0.0, -1.0),
            (0.707, -0.707),
        ];
        let here = self.heightmap.sample(at.0, at.1).height;
        WAYS.iter().any(|&(dx, dy)| {
            let mut distance = FACE_STEP_M;
            while distance <= FACE_REACH_M {
                let there = self
                    .heightmap
                    .sample(at.0 + dx * distance, at.1 + dy * distance);
                if there.height > here && there.slope_deg() > FACE_DEG {
                    return true;
                }
                distance += FACE_STEP_M;
            }
            false
        })
    }

    /// Stones and big rocks per hectare at density 1.
    pub(super) fn amount(&self, at: Point) -> (f64, f64) {
        self.classify(at).map_or((0.0, 0.0), |(ground, rise)| {
            self.amount_on(at, ground, rise)
        })
    }

    /// [`Land::amount`] of a place that [`Land::classify`] has already looked at.
    pub(super) fn amount_on(&self, at: Point, ground: RockGround, rise: f64) -> (f64, f64) {
        let (stones, big) = if matches!(ground, RockGround::ForestLow | RockGround::ForestHigh) {
            let (low, high) = (table(RockGround::ForestLow), table(RockGround::ForestHigh));
            (
                low.0 + rise * (high.0 - low.0),
                low.1 + rise * (high.1 - low.1),
            )
        } else {
            table(ground)
        };
        let patch = patch_factor(self.project.vegetation.seed, at);
        if patch <= 0.0 {
            return (0.0, 0.0);
        }
        let factor = if self.below_a_face(at) {
            2.0 * patch
        } else {
            patch
        };
        (stones * factor, big * factor)
    }
}

/// The row of the table that the ground at `at` belongs to; `None` where there are no rocks (fields, meadows,
/// settlements, water, other open ground).
#[must_use]
pub fn ground_at(input: &RockInput<'_>, at: (f64, f64)) -> Option<RockGround> {
    Land::of(input).classify(at).map(|(ground, _)| ground)
}

/// Per hectare of map at density 1: (stones, big rocks), with the rise in the forest, the patches and the doubling
/// below rock faces.
#[must_use]
pub fn amount(input: &RockInput<'_>, at: (f64, f64)) -> (f64, f64) {
    Land::of(input).amount(at)
}

/// Whether rocks at `at` are under snow: on snow, and everywhere in the cold climate.
pub(super) fn snowy(project: &Project, surfaces: &SurfaceGrid, at: Point) -> bool {
    project.climate == Climate::Cold || surfaces.at(at.0, at.1) == SurfaceClass::Snow
}
