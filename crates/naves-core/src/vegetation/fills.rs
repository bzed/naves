// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The fill table (design 5.5, 9): the presets and the code that turns forest, OpenStreetMap features and land cover
//! into fills.

mod choose;
mod shapes;

pub use choose::ModelCache;
pub(super) use choose::{band_species, has_tree_model, stand_weights};

use std::collections::{BTreeMap, BTreeSet};

use naves_formats::osm::OsmData;
use rayon::prelude::*;

use crate::climate::Climate;
use crate::fill::{
    CrownSpacing, FillArea, FillContext, FillLine, FillMode, FillPoint, FillPreset, Form,
    StandSpacing, TILE_M, fill, hash_of,
};
use crate::heightmap::{Heightmap, MapGeo};
use crate::objects::GeneratedObject;
use crate::osmkind::{self, ElementRef, Kind};
use crate::project::{FillForm, Project};
use crate::stop::Stop;
use crate::surface::{ROCK_SLOPE_DEG, SurfaceClass, SurfaceGrid, osm_leaf, species_key};
use crate::surround::{
    Earthwork, ExclusionMask, Followed, Followers, KeepKind, LineKind, Outline, Surroundings,
    follow_line, follow_point,
};
use crate::vegetation::bands::{
    Band, DWARF_PINE_SPECIES, StandRule, TRANSITION_M, TreeLine, TreeLineProfile, Wander,
    band_index_for, belt_may_hold_between, clump_noise, clumped_factor, density_variation_factor,
    dwarf_patch_around, dwarf_patch_depth_real_m, edge_shift_real_m, effective_height_m,
    effective_margin_m, effective_shift_around_m, faces_away_from_sun, has_trees, horizontal,
    in_deep_gap, in_dense_stand, in_dwarf_patch, in_edge_clump, is_belt, position_roll,
    real_height_m, size_line_m, tree_line_at, tree_line_m, unit_of,
};
use crate::vegetation::belt::{self, BeltPlants};
use crate::vegetation::forest::Forest;
use crate::vegetation::measured::{self, MeasuredCover, spacing_for_cover};
use crate::vegetation::mountain::{
    MountainGround, PINE_GAPS_UNDER_LINE_M, PINE_SCRUB_UNDER_LINE_M,
};
use crate::vegetation::stands::{self, CLOSEST, PATCH_FACTOR_MAX};
use crate::vegetation::tags::{Kind as PlantKind, Leaf, Stand, TreeTags};
use crate::vegetation::tree_line::TreeLineFrom;

/// The steepest ground with forest, its edge and its undergrowth (degrees) ...
const WOOD_MAX_SLOPE_DEG: f64 = 60.0;
/// ... the slope up to which they have their whole density (degrees) ...
const WOOD_THINS_FROM_DEG: f64 = 40.0;
/// ... and the part of it that is left on the steepest.
const WOOD_AT_MAX_SLOPE: f64 = 0.25;
/// Rows of an orchard are this far apart (map metres, design 5.5); the distance in a row is the preset's spacing.
const ORCHARD_ROW_M: f64 = 8.0;
/// Rows of a vineyard are this far apart (map metres).
const VINEYARD_ROW_M: f64 = 2.0;
/// The plants of a hedge stand this far to either side of its line (map metres).
const HEDGE_SIDE_M: f64 = 0.3;
/// The forest's own trees grow from this shifted distance inside the outline (real metres, design 9.9) ...
const FOREST_FROM_REAL_M: f64 = 10.0;
/// ... and are at their full share from this one.
const FOREST_FULL_REAL_M: f64 = 18.0;
/// The hedge outside the forest begins this far outside the shifted outline (real metres).
const HEDGE_OUT_REAL_M: f64 = 10.0;
/// The edge of the forest holds its full share up to this distance inside (real metres), then it fades out until
/// [`FOREST_FULL_REAL_M`].
const EDGE_FULL_REAL_M: f64 = 10.0;
/// Inside the forest cells the shifted distance is never below the plain one or this, whichever is smaller (real
/// metres, design 9.9): a narrow wood keeps its trees.
const NARROW_WOOD_REAL_M: f64 = 4.0;
/// The riparian strip is this wide (real metres).
const RIPARIAN_REAL_M: f64 = 10.0;
/// A power line or cable car counts as crossing forest where forest lies this near (map metres).
const CORRIDOR_FOREST_M: f64 = 20.0;
/// A tree group of at least this many square map metres gets a disc of trees around its centre tree.
const GROUP_POINT_BELOW_M2: f64 = 100.0;
/// The density factor of the disc of a tree group of a preset without crowns: above 1 so that every candidate of the
/// disc is kept. A crowned preset has no density thinning and its disc has factor 1.
const GROUP_FACTOR: f64 = 2.0;
/// The least distance between two trees of the forest and of the tree groups (map metres, design 9.9).
const CROWNED_SPACING_M: f64 = 3.0;
/// The least distance between two trees where only trees of size 1 may stand (alpine profile): their crowns are too
/// small to cover the ground 3 m apart.
const SMALL_SPACING_M: f64 = 2.0;

/// The density of a forest and its tree groups under `climate`, as a part of the temperate one. The numbers are the
/// trees per hectare of design 5.5 that crown spacing replaced: 250 temperate, 200 cold (200/250 = 0.8) and 120 dry
/// (120/250 = 0.48) (maintainer 2026-12-22: cold and dry forests are thinner). It acts like `density`: the closeness
/// `k` of a crown spaced stand is divided by its square root (design 9.9). Dense stands (9.6) and a `[[fill]]` of
/// the project do not use it.
const fn climate_density(climate: Climate) -> f64 {
    match climate {
        Climate::Temperate => 1.0,
        Climate::Cold => 0.8,
        Climate::Dry => 0.48,
    }
}

/// The ids of the presets.
pub const PRESET_IDS: [&str; 14] = [
    "forest",
    "forest_edge",
    "undergrowth",
    "scrub",
    "corridor_scrub",
    "orchard",
    "vineyard",
    "park",
    "tree_row",
    "hedge",
    "tree_group",
    "single_tree",
    "riparian",
    "dwarf_pine",
];

/// The default presets of a climate (the spacings are minimum distances, so that the density asked for is within
/// what the spacing allows, about `0.62 / spacing²` per square metre); `overrides` replace the preset with the same
/// id. `forest` and `tree_group` are spaced by their crowns (`crowns`, design 9.9): their spacing is the least
/// distance of 3 m and their density is not used (the climate thins them through the closeness of their stands, to
/// 0.8 of the temperate density in a cold climate and 0.48 in a dry one); an override of them in `overrides` is not spaced by crowns and
/// keeps its own spacing and density. Along a line or a row the spacing is the distance between objects, and the
/// density is not used.
#[must_use]
pub fn presets(climate: Climate, overrides: &[FillPreset]) -> BTreeMap<String, FillPreset> {
    let forest_density = 250.0 * climate_density(climate);
    let undergrowth_density = match climate {
        Climate::Temperate | Climate::Cold => 50.0,
        Climate::Dry => 25.0,
    };
    let make = |id: &str, form: Form, spacing_m: f64, density_per_ha: f64| FillPreset {
        id: id.to_owned(),
        form,
        models: Vec::new(),
        spacing_m,
        density_per_ha,
        max_slope_deg: 45.0,
        half_density_from_deg: 35.0,
        at_max_slope: None,
        scale: (0.9, 1.1),
        tilt_deg: if form == Form::Bush { 8.0 } else { 0.0 },
        crowns: false,
    };
    let mut out: BTreeMap<String, FillPreset> = [
        // spaced by the crowns (design 9.9); the spacing is the least distance, the density is not used
        make("forest", Form::Tree, CROWNED_SPACING_M, forest_density),
        make("forest_edge", Form::Tree, 2.5, 800.0),
        // one bush per 200 m2
        make("undergrowth", Form::Bush, 3.0, undergrowth_density),
        make("scrub", Form::Bush, 3.0, 400.0),
        make("corridor_scrub", Form::Bush, 3.0, 200.0),
        // rows 8 m apart and 6 m in the row
        make("orchard", Form::Tree, 6.0, 10_000.0 / (ORCHARD_ROW_M * 6.0)),
        make(
            "vineyard",
            Form::Bush,
            VINEYARD_ROW_M,
            10_000.0 / (VINEYARD_ROW_M * VINEYARD_ROW_M),
        ),
        // one tree per 600 m2
        make("park", Form::Tree, 12.0, 10_000.0 / 600.0),
        make("tree_row", Form::Tree, 8.0, 0.0),
        make("hedge", Form::Bush, 1.5, 0.0),
        make("tree_group", Form::Tree, CROWNED_SPACING_M, forest_density),
        make("single_tree", Form::Tree, 1.0, 0.0),
        // one tree per 150 m2
        make("riparian", Form::Tree, 6.0, 10_000.0 / 150.0),
        // the dwarf-pine belt: the spacing of the forest edge, in patches (design 9.5)
        make("dwarf_pine", Form::Bush, 2.5, 400.0),
    ]
    .into_iter()
    .map(|p| (p.id.clone(), p))
    .collect();
    for id in ["forest", "tree_group"] {
        if let Some(p) = out.get_mut(id) {
            p.crowns = true;
        }
    }
    // woods reach up steep slopes (mountain forest design 3)
    for id in ["forest", "forest_edge", "undergrowth"] {
        if let Some(p) = out.get_mut(id) {
            p.max_slope_deg = WOOD_MAX_SLOPE_DEG;
            p.half_density_from_deg = WOOD_THINS_FROM_DEG;
            p.at_max_slope = Some(WOOD_AT_MAX_SLOPE);
        }
    }
    for o in overrides {
        if PRESET_IDS.contains(&o.id.as_str()) {
            out.insert(o.id.clone(), o.clone());
        }
    }
    out
}

/// The presets of a project: the defaults of its climate with its `[[fill]]` entries in place of the default with
/// the same id.
#[must_use]
pub fn project_presets(project: &Project) -> BTreeMap<String, FillPreset> {
    let overrides: Vec<FillPreset> = project
        .fills
        .iter()
        .map(|f| FillPreset {
            id: f.id.clone(),
            form: match f.form {
                FillForm::Tree => Form::Tree,
                FillForm::Bush => Form::Bush,
            },
            models: f.models.iter().map(|(m, w)| (m.clone(), *w)).collect(),
            spacing_m: f.spacing_m,
            density_per_ha: f.density_per_ha,
            max_slope_deg: f.max_slope_deg,
            half_density_from_deg: f.half_density_from_deg,
            at_max_slope: None,
            scale: f.scale,
            tilt_deg: f.tilt_deg,
            crowns: false,
        })
        .collect();
    presets(project.climate, &overrides)
}

/// What the fill table makes of a map: feed it to [`crate::fill::fill`] (or [`place_fills`]) with the presets of
/// [`project_presets`] and `extra_presets`.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Fills {
    /// The areas: the map-wide ones of the forest, its edge, the undergrowth and the scrub (cut to their places by
    /// [`share_at`]), and the strips, discs and parks.
    pub areas: Vec<FillArea>,
    /// The rows of orchards and vineyards, the hedges and the tree rows.
    pub lines: Vec<FillLine>,
    /// The single trees and the small tree groups.
    pub points: Vec<FillPoint>,
    /// The presets that lines and points name besides those of [`project_presets`]: a single tree or a tree row
    /// with a species or a leaf type of its own (`single_tree/quercusrobur`).
    pub extra_presets: BTreeMap<String, FillPreset>,
    /// How many hedges, rows and single trees moved with the road, rail or waterway beside them.
    pub followers_moved: usize,
    /// How many hedges, rows and single trees lost a part or all of themselves for want of a free place.
    pub followers_dropped: usize,
    /// The longest length (map metres) that was dropped at one place and where it began; a dropped single tree
    /// counts as length 0. `None` when nothing was dropped.
    pub worst_follower_drop: Option<(f64, (f64, f64))>,
}

/// Everything the fill table reads.
pub struct VegetationInput<'a> {
    /// The project: climate, scale, seed, `[[fill]]`.
    pub project: &'a Project,
    /// The OpenStreetMap data of the map, if there is any.
    pub osm: Option<&'a OsmData>,
    /// The map frame.
    pub frame: &'a MapGeo,
    /// The forest outline.
    pub forest: &'a Forest,
    /// The ground classes.
    pub surfaces: &'a SurfaceGrid,
    /// What the build placed.
    pub surroundings: &'a Surroundings,
    /// What is kept free.
    pub mask: &'a ExclusionMask,
    /// The roads, rails and waterways that hedges, rows and trees follow.
    pub followers: &'a Followers,
    /// How far the build moved the ground.
    pub earth: &'a Earthwork,
    /// The finished ground.
    pub heightmap: &'a Heightmap,
    /// The altitude bands.
    pub bands: &'a [Band],
    /// Per band whether a dense stand can grow in it ([`stand_bands`] of the same bands and tags).
    pub stand_bands: &'a [bool],
    /// What each model is that the automatic choice may use ([`crate::vegetation::belt::split_belt`]).
    pub tags: &'a BTreeMap<String, TreeTags>,
    /// What every model is, the marked ones included: to look up a plant that something names (a `[[fill]]`).
    pub named_tags: &'a BTreeMap<String, TreeTags>,
    /// The belt's own plants ([`crate::vegetation::belt::split_belt`]).
    pub belt_plants: Option<&'a BeltPlants>,
    /// The crown radius of every model at scale 1 in metres, by the model's path in lower case (half the larger
    /// horizontal side of its bounding box). A model without an entry has an unknown radius, and the fill then
    /// takes half the spacing.
    pub crowns: &'a BTreeMap<String, f64>,
    /// The measured tree cover of the forest; `None` without tree cover files, the density is random then.
    pub measured: Option<&'a MeasuredCover>,
    /// What the mountain pine follows (mountain forest design 2); `None` for a map without such ground, whose belt is
    /// the one of its bands.
    pub mountain: Option<&'a MountainGround>,
    /// Asked, the placement ends early with a part of the plants: the caller throws them away.
    pub stop: Stop,
}

/// Per band whether a dense stand (design 9.6) can grow in it: the band has a tree that the profile's stand rule
/// accepts and that the tag file has a model for under the project's climate. A band without one never has stands,
/// so a place there thins like the rest of the forest, and the stand never plants a species the band does not name.
#[must_use]
pub fn stand_bands(
    project: &Project,
    bands: &[Band],
    tags: &BTreeMap<String, TreeTags>,
) -> Vec<bool> {
    let rule = Wander::of(project).profile.data().stand_rule;
    bands
        .iter()
        .map(|band| {
            let named: Vec<String> = band
                .trees
                .iter()
                .filter(|(_, share)| *share > 0.0)
                .map(|(name, _)| name.to_ascii_lowercase())
                .collect();
            tags.values().any(|t| {
                t.kind == PlantKind::Tree
                    && t.variant.is_none()
                    && t.climate.contains(&project.climate)
                    && match rule {
                        StandRule::Conifers => t.leaf == Leaf::Needleleaved,
                        StandRule::Species(prefix) => t.species.starts_with(prefix),
                    }
                    && named.iter().any(|n| t.species.starts_with(n.as_str()))
            })
        })
        .collect()
}

fn area(id: String, rings: Vec<Vec<(f64, f64)>>, preset: &str, factor: f64) -> FillArea {
    FillArea {
        id,
        rings,
        preset: preset.to_owned(),
        density_factor: factor,
        mode: FillMode::Add,
        tiles: None,
    }
}

/// A coordinate in whole centimetres, for names.
fn centimetres(v: f64) -> i64 {
    #[expect(
        clippy::cast_possible_truncation,
        reason = "a map position in centimetres, rounded, far inside i64"
    )]
    let cm = (v * 100.0).round() as i64;
    cm
}

fn element_name(e: ElementRef) -> String {
    match e {
        ElementRef::Node(id) => format!("node/{id}"),
        ElementRef::Way(id) => format!("way/{id}"),
        ElementRef::Relation(id) => format!("relation/{id}"),
    }
}

fn tags_of(data: &OsmData, e: ElementRef) -> Option<&BTreeMap<String, String>> {
    match e {
        ElementRef::Node(id) => data.nodes.get(&id).map(|n| &n.tags),
        ElementRef::Way(id) => data.ways.get(&id).map(|w| &w.tags),
        ElementRef::Relation(id) => data.relations.get(&id).map(|r| &r.tags),
    }
}

/// The suffix of the preset of a single tree or a row: its species, genus and leaf type (`quercusrobur,quercus,
/// needleleaved`), empty when its tags name none of them.
fn tree_suffix(tags: &BTreeMap<String, String>) -> String {
    let mut tokens: Vec<String> = Vec::new();
    for key in ["species", "genus"] {
        if let Some(name) = tags.get(key).and_then(|t| species_key(t))
            && !tokens.contains(&name)
        {
            tokens.push(name);
        }
    }
    match osm_leaf(tags) {
        Some(Leaf::Broadleaved) => tokens.push("broadleaved".to_owned()),
        Some(Leaf::Needleleaved) => tokens.push("needleleaved".to_owned()),
        None => {}
    }
    tokens.join(",")
}

struct Builder<'a, 'b> {
    input: &'a VegetationInput<'b>,
    base: BTreeMap<String, FillPreset>,
    scale_h: f64,
    out: Fills,
}

impl Builder<'_, '_> {
    /// The key of a preset that has `suffix` after its id: the preset itself when the suffix is empty, else a copy
    /// of it that [`Fills::extra_presets`] holds.
    fn preset_key(&mut self, id: &str, suffix: &str) -> String {
        if suffix.is_empty() {
            return id.to_owned();
        }
        let key = format!("{id}/{suffix}");
        if !self.out.extra_presets.contains_key(&key)
            && let Some(base) = self.base.get(id)
        {
            let mut copy = base.clone();
            copy.id.clone_from(&key);
            self.out.extra_presets.insert(key.clone(), copy);
        }
        key
    }

    fn spacing(&self, id: &str) -> f64 {
        self.base.get(id).map_or(1.0, |p| p.spacing_m)
    }

    fn map_wide(&mut self) {
        let size = self.input.frame.map_size_m();
        let in_tiles = |id: &str, tiles: BTreeSet<(i32, i32)>| FillArea {
            tiles: Some(tiles),
            ..area(id.to_owned(), vec![shapes::square(size)], id, 1.0)
        };
        let forest = ForestTiles::of(self.input);
        self.out.areas.push(in_tiles("forest", forest.inside));
        for id in ["forest_edge", "undergrowth"] {
            self.out
                .areas
                .push(in_tiles(id, forest.with_the_edge.clone()));
        }
        let belt_tiles = belt_tiles(self.input);
        if !belt_tiles.is_empty() {
            let belt = BeltTiles::among(self.input, &belt_tiles);
            if !belt.low.is_empty()
                && let Some(base) = self.base.get("dwarf_pine")
            {
                // the single low pines above the belt (mountain forest design 2)
                let mut low = base.clone();
                LOW_PINE_PRESET.clone_into(&mut low.id);
                low.spacing_m = LOW_PINE_SPACING_M;
                low.density_per_ha = LOW_PINES_PER_HA * base.density_per_ha / DWARF_PINE_PER_HA;
                if belt::belt_plants(self.input).is_some() {
                    low.scale = own_plant_scale(base.scale);
                }
                self.out
                    .extra_presets
                    .insert(LOW_PINE_PRESET.to_owned(), low);
                self.out.areas.push(in_tiles(LOW_PINE_PRESET, belt.low));
            }
            if self.input.mountain.is_some()
                && let Some(base) = self.base.get("dwarf_pine")
            {
                // the few single trees of the Kampfzone at a density of their own: a twentieth of the belt's points
                // would stay, and the others would only have been looked at
                let mut tree = base.clone();
                KAMPF_TREE_PRESET.clone_into(&mut tree.id);
                tree.spacing_m = base.spacing_m.max(KAMPF_TREE_SPACING_M);
                tree.density_per_ha = base.density_per_ha * KAMPF_TREE_ACCEPT;
                self.out
                    .extra_presets
                    .insert(KAMPF_TREE_PRESET.to_owned(), tree);
                self.out
                    .areas
                    .push(in_tiles(KAMPF_TREE_PRESET, belt.ground));
            } else {
                self.out.areas.push(in_tiles("dwarf_pine", belt.ground));
            }
            if Wander::of(self.input.project).profile.data().belt_thickets {
                // the closed thickets of the belt (design 9.6): the plants touch, at the spacing of a hedge
                let key = THICKET_PRESET;
                if let Some(base) = self.base.get("dwarf_pine") {
                    let mut thicket = base.clone();
                    key.clone_into(&mut thicket.id);
                    // the density follows the spacing: the plants close up to the distance of a hedge's plants
                    // (never sparser than a patch, whatever a `[[fill]]` makes of the hedge)
                    // and closer (design 9.7): the plants are larger, so their crowns touch at a smaller spacing
                    let hedge = self.spacing("hedge").min(base.spacing_m);
                    let spacing =
                        (hedge * THICKET_SPACING_FACTOR).max(crate::fill::poisson::MIN_SPACING_M);
                    let close = spacing / base.spacing_m;
                    thicket.scale = thicket_scale(base.scale);
                    thicket.spacing_m = spacing;
                    thicket.density_per_ha = base.density_per_ha / (close * close);
                    let fills = &self.input.project.fills;
                    if self.input.mountain.is_some() && !fills.iter().any(|f| f.id == "dwarf_pine")
                    {
                        // the drawn thickets are closed on every slope that they stand on
                        thicket.half_density_from_deg = thicket.max_slope_deg;
                    }
                    if let Some(plants) = belt::belt_plants(self.input) {
                        self.belt_density(&mut thicket, base, plants, THICKET_COVER);
                    }
                    self.out.extra_presets.insert(key.to_owned(), thicket);
                }
                self.out.areas.push(in_tiles(key, belt.thickets));
            }
            // the plants of the patches have a fill of their own, at 2.4 to 4.8 times the density of the belt
            // (measured density design 10), so that the single trees of the Kampfzone and the thickets stay as they are
            if let Some(base) = self.base.get("dwarf_pine") {
                let mut patch = base.clone();
                PATCH_PRESET.clone_into(&mut patch.id);
                // the most plants of a patch (4.8 times) need this spacing; the plants may stand in one another
                patch.spacing_m = (base.spacing_m / PATCH_FACTOR_MAX.sqrt())
                    .max(crate::fill::poisson::MIN_SPACING_M);
                patch.density_per_ha = base.density_per_ha * PATCH_FACTOR_MAX;
                if let Some(plants) = belt::belt_plants(self.input) {
                    self.belt_density(&mut patch, base, plants, PATCH_COVER);
                }
                self.out
                    .extra_presets
                    .insert(PATCH_PRESET.to_owned(), patch);
                self.out.areas.push(in_tiles(PATCH_PRESET, belt.patches));
            }
        }
        let grid = self.input.surfaces;
        let scrub = tiles_where(size, |low, high| {
            cells_between(grid, low, high).any(|(class, low, high)| {
                class == SurfaceClass::Scrub && scrub_may_stand(self.input, low, high)
            })
        });
        if !scrub.is_empty() {
            self.out.areas.push(in_tiles("scrub", scrub));
        }
    }

    /// Sets the scale, density and spacing of `preset`, a patch or thicket of the belt, for the belt's own `plants`: as
    /// many flat ones as have `cover` times the area of the ground, in proportion to the scale and the density of
    /// `base` (the `dwarf_pine` preset). The spacing follows from the density, that of `base` is not used. The fill
    /// multiplies the density by the project's; a factor above 1 needs more candidates, so the spacing knows it.
    fn belt_density(
        &self,
        preset: &mut FillPreset,
        base: &FillPreset,
        plants: &BeltPlants,
        cover: f64,
    ) {
        preset.scale = own_plant_scale(base.scale);
        preset.density_per_ha = belt::plants_per_ha(cover, plants.flat_radius_m, preset.scale)
            * (base.density_per_ha / DWARF_PINE_PER_HA);
        let most_per_ha = preset.density_per_ha * self.input.project.vegetation.density.max(1.0);
        preset.spacing_m = (BELT_SPACING_SHARE * (10_000.0 / most_per_ha).sqrt())
            .max(crate::fill::poisson::MIN_SPACING_M);
    }

    /// A tree group: the tree at its centre, which no density can thin out (so a group always has a tree), and for
    /// a larger one a disc of trees around it. With crowns (design 9.9) the disc has no hole: the centre tree keeps
    /// its own crown free. Without them (a `[[fill]]` of the project) the disc keeps the spacing away from the
    /// centre tree and a density factor above 1, so that every candidate of the disc is kept.
    fn groups(&mut self) {
        let spacing = self.spacing("tree_group");
        let crowned = self.base.get("tree_group").is_some_and(|p| p.crowns);
        for group in self.input.forest.groups() {
            // named by its place (centimetres), not by its number among the groups, which any group elsewhere shifts
            let name = format!(
                "tree_group/{}_{}",
                centimetres(group.at.0),
                centimetres(group.at.1)
            );
            let radius = (group.area_m2 / std::f64::consts::PI).sqrt();
            // the sides of the hole's polygon are the spacing from the centre (the circle that touches them has the
            // radius of the spacing), its corners further out
            let hole = spacing / (std::f64::consts::PI / 16.0).cos();
            if group.area_m2 >= GROUP_POINT_BELOW_M2 && radius > hole {
                let (rings, factor) = if crowned {
                    (vec![shapes::disc(group.at, radius)], 1.0)
                } else {
                    (
                        vec![shapes::disc(group.at, radius), shapes::disc(group.at, hole)],
                        GROUP_FACTOR,
                    )
                };
                self.out
                    .areas
                    .push(area(name.clone(), rings, "tree_group", factor));
            }
            self.out.points.push(FillPoint {
                id: format!("{name}/centre"),
                at: group.at,
                preset: "tree_group".to_owned(),
            });
        }
    }

    /// Scrub under power lines and cable cars (half the scrub's density), and the riparian strips.
    fn strips(&mut self) {
        let s = self.input.surroundings;
        for kept in &s.kept {
            if !matches!(
                kept.kind,
                KeepKind::PowerLine | KeepKind::MinorPowerLine | KeepKind::Aerialway
            ) {
                continue;
            }
            if let Outline::Strip { line, half_m } = &kept.outline
                && let Some(ring) = shapes::strip_ring(line, half_m + kept.trees_m)
            {
                // named by the way, not by the place in the list of kept shapes (which every road edit shifts)
                self.out.areas.push(area(
                    kept.way.map_or_else(
                        || {
                            // a shape of no way (made by hand): by its first point
                            let (x, y) = line.first().copied().unwrap_or_default();
                            format!("corridor_scrub/at/{}_{}", centimetres(x), centimetres(y))
                        },
                        |way| format!("corridor_scrub/way/{way}"),
                    ),
                    vec![ring],
                    "corridor_scrub",
                    1.0,
                ));
            }
        }
        for line in s.lines.iter().filter(|l| l.kind == LineKind::Water) {
            for (k, run) in line.built.iter().enumerate() {
                let half = line.half_width_m + RIPARIAN_REAL_M * self.scale_h;
                if let Some(ring) = shapes::strip_ring(run, half) {
                    self.out.areas.push(area(
                        format!("riparian/{}/{k}", line.id),
                        vec![ring],
                        "riparian",
                        1.0,
                    ));
                }
            }
        }
    }

    fn osm(&mut self, data: &OsmData) {
        let projected = crate::surround::Projected {
            data,
            frame: self.input.frame,
        };
        let index = osmkind::index(data);
        let of_kind = |kind: Kind| index.get(&kind).map_or(&[][..], Vec::as_slice);

        // OSM trees, moved with the roads; the ones that are kept keep a park from getting trees of its own
        let mut trees: Vec<((f64, f64), i64)> = Vec::new();
        for &e in of_kind(Kind::Tree) {
            if let ElementRef::Node(id) = e
                && let Some(node) = data.nodes.get(&id)
                && let Ok(at) = self.input.frame.to_map(node.lat, node.lon)
                && let Some(place) = self.single_tree(node, at)
            {
                trees.push((place, id));
            }
        }
        for &e in of_kind(Kind::Ground) {
            self.ground_area(data, &projected, e, &trees);
        }
        for &e in of_kind(Kind::TreeLine) {
            self.tree_line(data, &projected, e);
        }
    }

    /// A park, orchard or vineyard: a park becomes an area unless OSM maps a tree inside it, the others rows.
    fn ground_area(
        &mut self,
        data: &OsmData,
        projected: &crate::surround::Projected<'_>,
        e: ElementRef,
        trees: &[((f64, f64), i64)],
    ) {
        let Some(tags) = tags_of(data, e) else { return };
        let get = |key: &str| tags.get(key).map_or("", String::as_str);
        let preset = match (get("landuse"), get("leisure")) {
            ("orchard", _) => "orchard",
            ("vineyard", _) => "vineyard",
            ("cemetery", _) | (_, "park" | "garden") => "park",
            _ => return,
        };
        for (i, (outer, holes)) in projected.rings(e).into_iter().enumerate() {
            let name = format!("{preset}/{}/{i}", element_name(e));
            let mut rings = vec![outer];
            rings.extend(holes);
            if preset == "park" {
                let mapped = trees.iter().any(|(at, _)| {
                    rings.first().is_some_and(|o| shapes::in_ring(o, *at))
                        && !rings.iter().skip(1).any(|h| shapes::in_ring(h, *at))
                });
                if !mapped {
                    self.out.areas.push(area(name, rings, "park", 1.0));
                }
                continue;
            }
            let row_m = if preset == "orchard" {
                ORCHARD_ROW_M
            } else {
                VINEYARD_ROW_M
            };
            let interval = self.spacing(preset);
            for (k, row) in shapes::rows(&rings, row_m, interval / 2.0)
                .into_iter()
                .enumerate()
            {
                self.out.lines.push(FillLine {
                    id: format!("{name}/{k}"),
                    points: row,
                    preset: preset.to_owned(),
                    interval_m: interval,
                    side_jitter_m: 0.0,
                });
            }
        }
    }

    /// Remembers the place of the longest drop so far (the first of equals).
    fn note_drop(&mut self, length_m: f64, at: Option<(f64, f64)>) {
        let Some(at) = at else { return };
        if self
            .out
            .worst_follower_drop
            .is_none_or(|(worst, _)| length_m > worst)
        {
            self.out.worst_follower_drop = Some((length_m, at));
        }
    }

    /// A hedge or a row of trees, moved with the road, rail or waterway beside it.
    fn tree_line(
        &mut self,
        data: &OsmData,
        projected: &crate::surround::Projected<'_>,
        e: ElementRef,
    ) {
        let (ElementRef::Way(id), Some(tags)) = (e, tags_of(data, e)) else {
            return;
        };
        let (preset, form, jitter) = if tags.get("barrier").map(String::as_str) == Some("hedge") {
            ("hedge", Form::Bush, HEDGE_SIDE_M)
        } else {
            ("tree_row", Form::Tree, 0.0)
        };
        let Some(line) = projected.line(id) else {
            return;
        };
        let followed = follow_line(
            &line,
            form,
            self.input.followers,
            self.input.mask,
            self.scale_h,
        );
        self.out.followers_moved += usize::from(followed.moved_m > 0.0);
        if followed.dropped_m > 0.0 {
            self.out.followers_dropped += 1;
            self.note_drop(followed.dropped_m, line.first().copied());
        }
        let suffix = if preset == "tree_row" {
            tree_suffix(tags)
        } else {
            String::new()
        };
        let key = self.preset_key(preset, &suffix);
        let interval = self.spacing(preset);
        for (k, run) in followed.runs.into_iter().enumerate() {
            self.out.lines.push(FillLine {
                id: format!("{preset}/way/{id}/{k}"),
                points: run,
                preset: key.clone(),
                interval_m: interval,
                side_jitter_m: jitter,
            });
        }
    }

    /// A tree that OSM maps, moved with the road, rail or waterway beside it: where it stands, `None` if it found no
    /// free place.
    fn single_tree(
        &mut self,
        node: &naves_formats::osm::Node,
        at: (f64, f64),
    ) -> Option<(f64, f64)> {
        let place = match follow_point(
            at,
            Form::Tree,
            self.input.followers,
            self.input.mask,
            self.scale_h,
        ) {
            Followed::Moved(to) => {
                self.out.followers_moved += 1;
                to
            }
            Followed::Stays => at,
            Followed::Dropped => {
                self.out.followers_dropped += 1;
                self.note_drop(0.0, Some(at));
                return None;
            }
        };
        let key = self.preset_key("single_tree", &tree_suffix(&node.tags));
        self.out.points.push(FillPoint {
            id: format!("single_tree/node/{}", node.id),
            at: place,
            preset: key,
        });
        Some(place)
    }
}

/// The tiles in which the dwarf-pine belt can have a plant: those where the real heights, moved by the most that the
/// noise and the aspect add, meet the range that a belt band can hold (design 9.5). The belt and its thickets are
/// areas as large as the map, and a tile that cannot reach a belt would still draw their candidates (the thicket's at
/// a hedge's spacing, tens of thousands a tile).
fn belt_tiles(input: &VegetationInput<'_>) -> BTreeSet<(i32, i32)> {
    let hm = input.heightmap;
    let scale = if input.project.scale.height > 0.0 {
        input.project.scale.height
    } else {
        1.0
    };
    let margin = effective_margin_m(Wander::of(input.project).profile);
    let cell = f64::from(hm.cell_m);
    let side = input.frame.map_size_m();
    let mut tiles = BTreeSet::new();
    let may_hold = |lowest: f64, highest: f64| {
        belt_may_hold_between(input.bands, lowest, highest)
            || input
                .mountain
                .is_some_and(|m| highest >= m.line_m() - PINE_SCRUB_UNDER_LINE_M)
    };
    if !(input.bands.iter().any(is_belt) && cell > 0.0 && side > 0.0 && side.is_finite()) {
        return tiles;
    }
    let n = u32::try_from(cell_floor(side / TILE_M - 1.0e-9) + 1).unwrap_or(0);
    for tx in 0..n {
        for ty in 0..n {
            let from = (f64::from(tx) * TILE_M, f64::from(ty) * TILE_M);
            // (the vertices around the tile: the height inside it is between them)
            if let Some((low, high)) = heights_between(hm, from, (from.0 + TILE_M, from.1 + TILE_M))
                && may_hold(
                    f64::from(low) / scale - margin,
                    f64::from(high) / scale + margin,
                )
                && let (Ok(x), Ok(y)) = (i32::try_from(tx), i32::try_from(ty))
            {
                tiles.insert((x, y));
            }
        }
    }
    tiles
}

/// `v` rounded down, as an integer in `0..` (negative and not a number count as 0).
fn cell_floor(v: f64) -> i64 {
    #[expect(
        clippy::cast_possible_truncation,
        reason = "clamped to a range far beyond any map"
    )]
    let i = v.floor().clamp(0.0, 1.0e9) as i64;
    i
}

/// The tiles of a map of `size` x `size` metres for whose box, from its south-west to its north-east corner, `holds`
/// says yes.
///
/// The areas as large as the map are drawn only in the tiles where a plant of theirs can stand: the candidates are most
/// of the work of a fill, and a tile where the share of every place is 0 draws them, and those of its neighbours, for
/// nothing. A set may hold a tile too many, never one too few.
fn tiles_where(
    size: f64,
    holds: impl Fn((f64, f64), (f64, f64)) -> bool + Sync,
) -> BTreeSet<(i32, i32)> {
    let n = if size > 0.0 && size.is_finite() {
        i32::try_from(cell_floor(size / TILE_M).saturating_add(1)).unwrap_or(0)
    } else {
        0
    };
    let found: Vec<(i32, i32)> = (0..n)
        .into_par_iter()
        .flat_map_iter(|x| (0..n).map(move |y| (x, y)))
        .filter(|&(x, y)| {
            let low = (f64::from(x) * TILE_M, f64::from(y) * TILE_M);
            holds(low, (low.0 + TILE_M, low.1 + TILE_M))
        })
        .collect();
    found.into_iter().collect()
}

/// The ground cells that meet the box from `low` to `high`: the class and the corners of each.
fn cells_between(
    grid: &SurfaceGrid,
    low: (f64, f64),
    high: (f64, f64),
) -> impl Iterator<Item = (SurfaceClass, (f64, f64), (f64, f64))> + '_ {
    let ((c0, r0), (c1, r1)) = (grid.cell_at(low.0, low.1), grid.cell_at(high.0, high.1));
    let cell = grid.cell_m;
    (r0..=r1).flat_map(move |row| {
        (c0..=c1).filter_map(move |col| {
            let class = grid.class_of(grid.cell_index(col, row)?)?;
            let low = (f64::from(col) * cell, f64::from(row) * cell);
            Some((class, low, (low.0 + cell, low.1 + cell)))
        })
    })
}

/// The tiles in which the forest can have a plant.
struct ForestTiles {
    /// Those with forest cells or right beside them: the trees of the forest stand 10 m real or more inside the shifted
    /// outline, farther than the noise moves it.
    inside: BTreeSet<(i32, i32)>,
    /// Those that the edge and its hedge can reach too.
    with_the_edge: BTreeSet<(i32, i32)>,
}

impl ForestTiles {
    fn of(input: &VegetationInput<'_>) -> ForestTiles {
        /// More than any rounding of a distance.
        const ROUNDING_M: f64 = 0.01;
        let reach = (HEDGE_OUT_REAL_M + crate::vegetation::bands::EDGE_SHIFT_REAL_M)
            * horizontal(&input.project.scale);
        let from = |least_m: f64| {
            tiles_where(input.frame.map_size_m(), |low, high| {
                input.forest.most_signed_edge_m(low, high) >= least_m - ROUNDING_M
            })
        };
        ForestTiles {
            inside: from(0.0),
            with_the_edge: from(-reach),
        }
    }
}

/// The tiles in which the dwarf-pine belt can have a plant, by its fills: a tile of the closed thickets draws tens of
/// thousands of candidates, so it is worth a close look.
struct BeltTiles {
    /// Those with ground that the belt grows on.
    ground: BTreeSet<(i32, i32)>,
    /// Those where the belt can have a patch there.
    patches: BTreeSet<(i32, i32)>,
    /// Those where it can have a closed thicket there.
    thickets: BTreeSet<(i32, i32)>,
    /// Those where single low pines can stand above it.
    low: BTreeSet<(i32, i32)>,
}

impl BeltTiles {
    /// The tiles among those that the heights allow ([`belt_tiles`]).
    fn among(input: &VegetationInput<'_>, tiles: &BTreeSet<(i32, i32)>) -> BeltTiles {
        let scale = &input.project.scale;
        let with = |fill: BeltFill| -> BTreeSet<(i32, i32)> {
            let found: Vec<(i32, i32)> = tiles
                .par_iter()
                .copied()
                .filter(|&(x, y)| {
                    let low = (f64::from(x) * TILE_M, f64::from(y) * TILE_M);
                    let high = (low.0 + TILE_M, low.1 + TILE_M);
                    if let Some(mountain) = input.mountain {
                        return pine_may_stand_in_tile(input, mountain, fill, low);
                    }
                    cells_between(input.surfaces, low, high).any(|(class, low, high)| {
                        belt_class(input, class) && belt_fill_may_stand(input, fill, low, high)
                    })
                })
                .collect();
            found.into_iter().collect()
        };
        // the thresholds of the patches are made once, not by the first of many threads while the others wait
        let _ = in_dwarf_patch(0, scale, 0.5, (0.0, 0.0));
        BeltTiles {
            ground: with(BeltFill::Singles),
            patches: with(BeltFill::Patches),
            thickets: with(BeltFill::Thickets),
            low: if input.mountain.is_some() {
                with(BeltFill::Low)
            } else {
                BTreeSet::new()
            },
        }
    }
}

/// Whether [`dwarf_pine_share`] can be above 0 in the ground cell from `low` to `high`, by its cover, its height and the
/// noises.
fn belt_fill_may_stand(
    input: &VegetationInput<'_>,
    fill: BeltFill,
    low: (f64, f64),
    high: (f64, f64),
) -> bool {
    /// More than any rounding of the border of a cell or of a height.
    const ROUNDING_M: f64 = 0.001;
    let low = (low.0 - ROUNDING_M, low.1 - ROUNDING_M);
    let high = (high.0 + ROUNDING_M, high.1 + ROUNDING_M);
    let cover = || input.measured.and_then(|m| m.most_belt_cover(low, high));
    // (without a cover a noise decides, which can be anything)
    let covered = match fill {
        BeltFill::Low => false,
        BeltFill::Singles => true,
        BeltFill::Thickets => cover().is_none_or(|c| c >= measured::THICKET_FROM),
        BeltFill::Patches => cover().is_none_or(|c| {
            c > 0.0
                && dwarf_patch_around(
                    input.project.vegetation.seed,
                    &input.project.scale,
                    c,
                    middle(low, high),
                    apart_m(low, high),
                )
        }),
    };
    covered && belt_may_hold_in(input, low, high)
}

/// Whether [`pine_may_stand`] holds for a ground cell of the tile with the south-west corner `from`. The tile is looked
/// at in squares: the heights of most of them allow nothing, and then their cells need not be asked.
fn pine_may_stand_in_tile(
    input: &VegetationInput<'_>,
    mountain: &MountainGround,
    fill: BeltFill,
    from: (f64, f64),
) -> bool {
    const SQUARES: u32 = 32;
    let side = TILE_M / f64::from(SQUARES);
    (0..SQUARES)
        .flat_map(|x| (0..SQUARES).map(move |y| (x, y)))
        .any(|(x, y)| {
            let low = (from.0 + f64::from(x) * side, from.1 + f64::from(y) * side);
            let high = (low.0 + side, low.1 + side);
            // (a cell on the border of the square reaches out of it)
            let cell = input.surfaces.cell_m;
            let wide = ((low.0 - cell, low.1 - cell), (high.0 + cell, high.1 + cell));
            pine_heights_allow(input, mountain, fill, wide.0, wide.1)
                && cells_between(input.surfaces, low, high).any(|(class, low, high)| {
                    belt_class(input, class)
                        && pine_may_stand(input, mountain, fill, class, low, high)
                })
        })
}

/// Whether the heights between `low` and `high` allow a plant of `fill` on any ground.
fn pine_heights_allow(
    input: &VegetationInput<'_>,
    mountain: &MountainGround,
    fill: BeltFill,
    low: (f64, f64),
    high: (f64, f64),
) -> bool {
    effective_between(input, low, high).is_some_and(|(lowest, highest)| match fill {
        BeltFill::Thickets => highest >= mountain.line_m() - PINE_SCRUB_UNDER_LINE_M,
        BeltFill::Low => above_the_belt(input, highest),
        BeltFill::Singles | BeltFill::Patches => {
            belt_may_hold_between(input.bands, lowest, highest)
        }
    })
}

/// Whether a place of an effective height of up to `highest` can lie above the last band.
fn above_the_belt(input: &VegetationInput<'_>, highest: f64) -> bool {
    /// A place picks no band from less than this under the top of the last one (the transition is half of it).
    const FROM_M: f64 = 100.0;
    (input.bands.last()).is_none_or(|top| highest >= top.below_m - FROM_M)
}

/// Whether [`dwarf_pine_share`] can be above 0 in the ground cell of `class` from `low` to `high` on a map with
/// [`MountainGround`]: [`pine_at`] asks the same questions of a place.
fn pine_may_stand(
    input: &VegetationInput<'_>,
    mountain: &MountainGround,
    fill: BeltFill,
    class: SurfaceClass,
    low: (f64, f64),
    high: (f64, f64),
) -> bool {
    let wide = widened(low, high);
    let soft = is_pine_ground(class);
    let thickets = fill == BeltFill::Thickets;
    let scrub = thickets && mountain.scrub_within(wide.0, wide.1);
    // (a place counts as forest up to half a cell outside the cells of the forest)
    let gaps = thickets
        && soft
        && input.forest.most_signed_edge_m(wide.0, wide.1) >= -2.0 * input.forest.cell_m();
    let above = fill == BeltFill::Low && soft;
    // without measured low growth the belt has nothing but single trees where the map draws it, and the cover that is
    // assumed above drawn wood is never a thicket
    let belt = fill != BeltFill::Low
        && (soft || class == SurfaceClass::Scrub)
        && (fill == BeltFill::Singles
            || input
                .measured
                .is_some_and(|m| m.belt_is_measured_in(wide.0, wide.1))
            || !(mountain.has_drawn_belt()
                || (thickets && mountain.line_from() == TreeLineFrom::DrawnWood)));
    if !(scrub || gaps || above || belt) {
        return false;
    }
    let Some((lowest, highest)) = effective_between(input, wide.0, wide.1) else {
        return false;
    };
    let line = mountain.line_m();
    (scrub && highest >= line - PINE_SCRUB_UNDER_LINE_M)
        || (gaps && highest > line - PINE_GAPS_UNDER_LINE_M)
        || (above && above_the_belt(input, highest))
        || (belt
            && belt_may_hold_between(input.bands, lowest, highest)
            && (fill != BeltFill::Singles || lowest < line + kampfzone_m(input))
            && belt_fill_may_stand(input, fill, low, high))
}

/// How deep the Kampfzone of the profile is (real metres).
fn kampfzone_m(input: &VegetationInput<'_>) -> f64 {
    Wander::of(input.project).profile.data().kampfzone_m
}

/// Whether ordinary scrub can stand in the cell of scrub from `low` to `high`: on a map with [`MountainGround`] only
/// where not all of it is left to the mountain pine ([`mountain_has_scrub`]).
fn scrub_may_stand(input: &VegetationInput<'_>, low: (f64, f64), high: (f64, f64)) -> bool {
    let Some(mountain) = input.mountain else {
        return true;
    };
    let wide = widened(low, high);
    !mountain.is_scrub(middle(low, high))
        || effective_between(input, wide.0, wide.1)
            .is_none_or(|(lowest, _)| !mountain.all_scrub_is_pine_from(lowest))
}

/// The box from `low` to `high` and a little more than any rounding of its border.
fn widened(low: (f64, f64), high: (f64, f64)) -> ((f64, f64), (f64, f64)) {
    const ROUNDING_M: f64 = 0.001;
    (
        (low.0 - ROUNDING_M, low.1 - ROUNDING_M),
        (high.0 + ROUNDING_M, high.1 + ROUNDING_M),
    )
}

fn middle(low: (f64, f64), high: (f64, f64)) -> (f64, f64) {
    (f64::midpoint(low.0, high.0), f64::midpoint(low.1, high.1))
}

/// The distances from the middle of a box to its corner along the two axes, summed up.
fn apart_m(low: (f64, f64), high: (f64, f64)) -> f64 {
    f64::midpoint(high.0 - low.0, high.1 - low.1)
}

/// Whether the effective height of a place in the box from `low` to `high` can lie in a belt of bushes.
fn belt_may_hold_in(input: &VegetationInput<'_>, low: (f64, f64), high: (f64, f64)) -> bool {
    effective_between(input, low, high)
        .is_some_and(|(lowest, highest)| belt_may_hold_between(input.bands, lowest, highest))
}

/// A range that holds the effective height of every place in the box from `low` to `high`.
fn effective_between(
    input: &VegetationInput<'_>,
    low: (f64, f64),
    high: (f64, f64),
) -> Option<(f64, f64)> {
    let (lowest, highest) = heights_between(input.heightmap, low, high)?;
    let scale = if input.project.scale.height > 0.0 {
        input.project.scale.height
    } else {
        1.0
    };
    let (down, up) = effective_shift_around_m(
        &input.project.scale,
        middle(low, high),
        apart_m(low, high),
        Wander::of(input.project),
    );
    // (a centimetre for the rounding of the interpolation)
    Some((
        (f64::from(lowest) - 0.01) / scale + down,
        (f64::from(highest) + 0.01) / scale + up,
    ))
}

/// The lowest and the highest vertex around the box from `low` to `high`: the ground in it lies between them. `None`
/// without a height that is a number.
fn heights_between(hm: &Heightmap, low: (f64, f64), high: (f64, f64)) -> Option<(f32, f32)> {
    let cell = f64::from(hm.cell_m);
    let last = hm.size.saturating_sub(1);
    let at = |m: f64| u32::try_from(cell_floor(m / cell)).unwrap_or(0).min(last);
    let range = |from: f64, to: f64| at(from)..=at(to).saturating_add(1).min(last);
    let (mut lowest, mut highest) = (f32::INFINITY, f32::NEG_INFINITY);
    for row in range(low.1, high.1) {
        for col in range(low.0, high.0) {
            let h = hm.at(col, row);
            lowest = lowest.min(h);
            highest = highest.max(h);
        }
    }
    (lowest <= highest).then_some((lowest, highest))
}

/// The share of the candidates of the dwarf-pine belt outside its patches that stay, in the lowest Kampfzone of the
/// belt (single small trees of the last tree band).
const KAMPF_TREE_ACCEPT: f64 = 0.05;

/// The fill of these trees on a mountain map, where they have a density of their own.
pub(super) const KAMPF_TREE_PRESET: &str = "dwarf_pine/tree";

/// The least distance of two of them there, in metres.
const KAMPF_TREE_SPACING_M: f64 = 6.0;
/// The share of the plants inside a patch of the belt's Kampfzone that are small trees.
pub(super) const KAMPF_TREE_SHARE: f64 = 0.04;
/// The factor on the scale of the small trees of the belt (the spec says 0.5 to 0.7; the scale of a plant is 0.9 to
/// 1.1 of this).
const DWARF_TREE_SCALE: f64 = 0.6;
/// The key of the preset of the belt's closed thickets: the dwarf-pine preset with the spacing of a hedge.
pub(super) const THICKET_PRESET: &str = "dwarf_pine/thicket";
/// The key of the preset of the belt's patches: the dwarf-pine preset with the spacing and the density of the
/// largest factor of a patch (4.8).
const PATCH_PRESET: &str = "dwarf_pine/patch";
/// The key of the preset of the single low pines above the belt: the dwarf-pine preset, at [`LOW_PINES_PER_HA`].
pub(super) const LOW_PINE_PRESET: &str = "dwarf_pine/low";
/// The single low pines above the belt, per hectare of hollow grass of the map: at most 2, so a little less on average ...
const LOW_PINES_PER_HA: f64 = 1.5;
/// ... and the least distance between two of them (map metres).
const LOW_PINE_SPACING_M: f64 = 15.0;
/// The plants of a patch thin over this many real metres towards its edge ...
const PATCH_FRINGE_REAL_M: f64 = 15.0;
/// ... down to this chance of a plant at the edge.
const PATCH_EDGE_CHANCE: f64 = 0.2;
/// The scale of the plants of a closed thicket (design 9.7): the bush models are too small to read as a thicket.
const THICKET_SCALE: (f64, f64) = (1.4, 1.8);
/// The scale of the plants of a thicket for the scale `patch` of the belt's plants (a `[[fill]] dwarf_pine` may set
/// another than the default 0.9 to 1.1): larger in the proportion of [`THICKET_SCALE`] to the default.
fn thicket_scale(patch: (f64, f64)) -> (f64, f64) {
    (
        patch.0 / DEFAULT_SCALE.0 * THICKET_SCALE.0,
        patch.1 / DEFAULT_SCALE.1 * THICKET_SCALE.1,
    )
}

/// The crown area of the belt's own plants per area of ground (plant models design 5.6) in a closed thicket ...
const THICKET_COVER: f64 = 1.1;
/// ... and in a patch whose factor is the largest.
const PATCH_COVER: f64 = 1.0;
/// The scale of the belt's own plants for the default scale of the `dwarf_pine` preset.
const BELT_PLANT_SCALE: (f64, f64) = (0.85, 1.15);
/// The density of the default `dwarf_pine` preset; another one changes the belt's own plants in proportion.
const DWARF_PINE_PER_HA: f64 = 400.0;
/// The spacing of the belt's own plants as a share of the side of the square that each has: small enough that the
/// spacing leaves more candidates than the density needs.
const BELT_SPACING_SHARE: f64 = 0.7;

/// The default scale of a plant (0.9 to 1.1; the presets').
const DEFAULT_SCALE: (f64, f64) = (0.9, 1.1);

/// The mean of the scale range of a preset (1 for none).
fn mean_scale(preset: Option<&FillPreset>) -> f64 {
    preset.map_or(1.0, |p| f64::midpoint(p.scale.0, p.scale.1))
}

/// The spacing of a thicket as a share of the hedge spacing (design 9.7: about 0.8 of the scaled crown). The tags
/// carry no crown radius, so this is a factor on the spacing the thicket had before.
const THICKET_SPACING_FACTOR: f64 = 0.8;

/// The scale of the belt's own plants for the scale `patch` of the `dwarf_pine` preset.
fn own_plant_scale(patch: (f64, f64)) -> (f64, f64) {
    (
        BELT_PLANT_SCALE.0 * patch.0 / DEFAULT_SCALE.0,
        BELT_PLANT_SCALE.1 * patch.1 / DEFAULT_SCALE.1,
    )
}

/// Whether the altitude band at `at` is a belt of bushes.
fn in_belt(input: &VegetationInput<'_>, at: (f64, f64)) -> bool {
    site(input, at)
        .band
        .and_then(|i| input.bands.get(i))
        .is_some_and(is_belt)
}

/// The fills of a map, in the order they take their places: the map-wide forest, edge, undergrowth and scrub,
/// the tree groups, the strips (scrub under power lines, riparian), the parks, then the rows, hedges and trees.
///
/// Features that follow a road, a rail or a waterway (hedges, tree rows, single trees; design 9.2 rule 3) are put
/// beside the line as built; `followers_moved` and `followers_dropped` count them.
#[must_use]
pub fn vegetation_fills(input: &VegetationInput<'_>) -> Fills {
    let mut b = Builder {
        input,
        base: project_presets(input.project),
        scale_h: input.project.scale.horizontal,
        out: Fills::default(),
    };
    b.map_wide();
    b.groups();
    b.strips();
    if let Some(data) = input.osm {
        b.osm(data);
    }
    b.out
}

/// Where a plant stands for the altitude bands: its effective height (design 9.5) and the band it picks there. A pure
/// function of the project seed and the place, so that the share of a fill and its choice of model agree.
#[derive(Clone, Copy)]
pub(crate) struct Site {
    /// The effective height in real metres.
    pub effective_m: f64,
    /// The index of the band; `None` above the last band.
    pub band: Option<usize>,
}

pub(super) fn site(input: &VegetationInput<'_>, at: (f64, f64)) -> Site {
    site_of(input.project, input.heightmap, input.bands, at)
}

/// [`site`] without a [`VegetationInput`], for the forest floor.
pub(crate) fn site_of(p: &Project, hm: &Heightmap, bands: &[Band], at: (f64, f64)) -> Site {
    let wander = Wander::of(p);
    let effective_m = effective_height_m(hm, &p.scale, at, wander);
    Site {
        effective_m,
        band: band_index_for(bands, effective_m, position_roll(wander.seed, at)),
    }
}

/// Whether `site` lies in the Kampfzone of the profile (the lowest 100 m of the alpine one) of a belt of bushes that
/// has a band with trees under it.
pub(super) fn in_kampfzone(input: &VegetationInput<'_>, site: Site) -> bool {
    let kampf_m = Wander::of(input.project).profile.data().kampfzone_m;
    let Some(i) = site.band else { return false };
    let Some(under) = i.checked_sub(1).and_then(|k| input.bands.get(k)) else {
        return false;
    };
    kampf_m > 0.0
        && input.bands.get(i).is_some_and(is_belt)
        && has_trees(under)
        && site.effective_m < under.below_m + kampf_m
}

/// Whether `site` lies less than the profile's `thin_over_m` below the tree line, or above it (where the forest thins
/// out); false without a tree line.
fn near_tree_line(project: &Project, bands: &[Band], site: Site) -> bool {
    let thin_over = Wander::of(project).profile.data().thin_over_m;
    tree_line_m(bands).is_some_and(|top| top - site.effective_m < thin_over)
}

/// The effect of the tree line on the size and the scale of a tree at an effective height: on the alpine profile
/// that of the size line ([`size_line_m`], measured density design 10), else that of the tree line of the bands.
pub(super) fn size_tree_line(input: &VegetationInput<'_>, effective_m: f64) -> TreeLine {
    let profile = Wander::of(input.project).profile;
    if profile != TreeLineProfile::Alpine {
        return tree_line_at(input.bands, profile, effective_m);
    }
    TreeLine::below_for(profile, below_size_line_m(input, effective_m))
}

/// How far an effective height lies below the size line, real metres (negative above it); infinite without a line.
pub(super) fn below_size_line_m(input: &VegetationInput<'_>, effective_m: f64) -> f64 {
    let highest = input.measured.and_then(MeasuredCover::highest_trees_m);
    size_line_m(input.bands, highest).map_or(f64::INFINITY, |line| line - effective_m)
}

/// The measured cover of the belt at `at` (measured density design 5.5); `None` where its noise decides.
///
/// Above a tree line that the drawn wood gives the cover is assumed as above measured trees.
fn belt_cover(input: &VegetationInput<'_>, at: (f64, f64), effective_m: f64) -> Option<f64> {
    let project = input.project;
    if let Some(mountain) = input.mountain
        && mountain.line_from() == TreeLineFrom::DrawnWood
        && !input.measured.is_some_and(|m| m.belt_is_measured(at))
    {
        return Some(measured::assumed_cover(
            project,
            at,
            effective_m,
            mountain.line_m(),
        ));
    }
    input.measured?.belt_cover(project, at, effective_m)
}

/// Whether `at`, of the effective height `effective_m`, lies in a patch of the dwarf-pine belt: the patches cover the
/// measured share of the ground where there is one, else the profile's.
pub(super) fn in_patch(input: &VegetationInput<'_>, at: (f64, f64), effective_m: f64) -> bool {
    in_dwarf_patch(
        input.project.vegetation.seed,
        &input.project.scale,
        patch_cover(input, at, effective_m),
        at,
    )
}

fn patch_cover(input: &VegetationInput<'_>, at: (f64, f64), effective_m: f64) -> f64 {
    belt_cover(input, at, effective_m)
        .unwrap_or_else(|| Wander::of(input.project).profile.data().patch_cover)
}

/// The chance of a plant of a patch at `at` by how near the patch's edge it is: 1 from [`PATCH_FRINGE_REAL_M`] inside,
/// falling evenly to [`PATCH_EDGE_CHANCE`] at the edge, so that a patch does not end in a hard line at bare ground.
fn patch_fringe(input: &VegetationInput<'_>, at: (f64, f64), effective_m: f64) -> f64 {
    let depth = dwarf_patch_depth_real_m(
        input.project.vegetation.seed,
        &input.project.scale,
        patch_cover(input, at, effective_m),
        at,
    );
    PATCH_EDGE_CHANCE + (1.0 - PATCH_EDGE_CHANCE) * (depth / PATCH_FRINGE_REAL_M).clamp(0.0, 1.0)
}

/// Whether `at` lies in a dense stand of the profile (design 9.6), without regard to the height.
fn in_stand_noise(project: &Project, at: (f64, f64)) -> bool {
    let share = Wander::of(project).profile.data().stand_share;
    in_dense_stand(project.vegetation.seed, &project.scale, share, at)
}

/// Whether the forest at `at` stands in a dense stand (design 9.6): in the last stretch below the tree line where
/// the forest thins out, in the stand noise and, on a dry map, on a slope that faces away from the sun.
pub(super) fn in_forest_stand(input: &VegetationInput<'_>, site: Site, at: (f64, f64)) -> bool {
    dense_stand(
        input.project,
        input.heightmap,
        input.bands,
        input.stand_bands,
        site,
        at,
    )
}

/// [`in_forest_stand`] without a [`VegetationInput`], for the forest floor.
pub(super) fn dense_stand(
    project: &Project,
    hm: &Heightmap,
    bands: &[Band],
    stand_bands: &[bool],
    site: Site,
    at: (f64, f64),
) -> bool {
    let wander = Wander::of(project);
    let data = wander.profile.data();
    // (only where the band has a tree that the stand rule accepts)
    site.band
        .is_some_and(|i| stand_bands.get(i).copied().unwrap_or(false))
        && near_tree_line(project, bands, site)
        && in_stand_noise(project, at)
        && (!data.stands_on_shade_only
            || faces_away_from_sun(hm, &project.scale, wander.southern, at))
}

/// Whether the belt at `at` has a closed thicket (design 9.6): the profile has them, and the measured cover is 60 %
/// or more, or, where there is none, the place is in the stand noise.
fn in_thicket(input: &VegetationInput<'_>, at: (f64, f64), effective_m: f64) -> bool {
    Wander::of(input.project).profile.data().belt_thickets
        && belt_cover(input, at, effective_m).map_or_else(
            || in_stand_noise(input.project, at),
            |cover| cover >= measured::THICKET_FROM,
        )
}

/// The stand of a forest tree or tree group of the preset `base` at `at` (design 9.9): the wood's or the cell of the
/// grid for the forest, the cell of the grid for a tree group (it has no wood). The spacing and the choice of the
/// model ask this one function, so that they agree.
pub(super) fn stand_for(input: &VegetationInput<'_>, base: &str, at: (f64, f64)) -> stands::Stand {
    stands::stand_of(stand_key_of_place(input.project, input.forest, base, at))
}

/// The key of the [`stand_for`] a place, without a [`VegetationInput`], for the forest floor.
pub(super) fn stand_key_of_place(
    project: &Project,
    forest: &Forest,
    base: &str,
    at: (f64, f64),
) -> u64 {
    let wood = if base == "forest" {
        forest.wood(at)
    } else {
        None
    };
    stands::stand_key(project.vegetation.seed, &project.scale, wood, at)
}

/// The measured cover that the default forest follows at `at` (measured density design 5.4), at least 10 % near the
/// edge of the outline (25 m real) unless the place is near or above the tree line; `None` where the density is random (no file, no measurement, or a
/// `[[fill]]` of `forest` in the project).
fn measured_cover(input: &VegetationInput<'_>, place: &Place<'_, '_>) -> Option<f64> {
    if !crowned(input, "forest") {
        return None;
    }
    let cover = input.measured?.forest_cover(place.at)?;
    let inside = input.forest.signed_edge_m(place.at) / horizontal(&input.project.scale);
    Some(measured::floored(cover, inside, || {
        near_tree_line(input.project, input.bands, place.site())
    }))
}

/// A place and its [`site`], which is made when it is first asked for and then kept: it costs several noises, and the
/// questions about one place mostly need it more than once.
struct Place<'a, 'b> {
    input: &'a VegetationInput<'b>,
    at: (f64, f64),
    site: std::cell::OnceCell<Site>,
}

impl<'a, 'b> Place<'a, 'b> {
    fn new(input: &'a VegetationInput<'b>, at: (f64, f64)) -> Self {
        Place {
            input,
            at,
            site: std::cell::OnceCell::new(),
        }
    }

    fn site(&self) -> Site {
        *self.site.get_or_init(|| site(self.input, self.at))
    }
}

/// The stand of a place and how closely its trees stand, for the preset key `key` (`forest`, `tree_group`): the
/// closeness that gives the measured cover where the forest has one ([`measured_cover`]); else the
/// stand's closeness with the project's `density_variation`, divided by the square root of the climate's density
/// ([`climate_density`]); the closest one, without that factor, in a dense stand of design 9.6; and 0 (nothing
/// grows) where the forest has no share at all.
fn spacing_at(input: &VegetationInput<'_>, key: &str, at: (f64, f64)) -> StandSpacing {
    let base = key.split('/').next().unwrap_or(key);
    let in_forest = base == "forest";
    if in_forest && zone(input, at).real_m < FOREST_FROM_REAL_M {
        // nothing grows here: the rest is not asked
        return StandSpacing {
            key: 0,
            closeness: 0.0,
            measured: false,
            shrink: 1.0,
            least_m: None,
        };
    }
    let place = Place::new(input, at);
    let stand = stand_for(input, base, at);
    let thinned = || {
        stand.closeness(input.project.vegetation.density_variation)
            / climate_density(input.project.climate).sqrt()
    };
    let measured = if in_forest {
        measured_cover(input, &place)
    } else {
        None
    };
    let closeness = if let Some(cover) = measured {
        spacing_for_cover(cover).closeness
    } else if in_forest && in_forest_stand(input, place.site(), at) {
        CLOSEST
    } else {
        thinned()
    };
    let line = size_tree_line(input, place.site().effective_m);
    let small_only =
        Wander::of(input.project).profile == TreeLineProfile::Alpine && line.max_size == 1;
    StandSpacing {
        least_m: small_only.then_some(SMALL_SPACING_M),
        key: stand.key,
        closeness,
        measured: measured.is_some(),
        // where the cover is measured, smaller trees towards the size line stand closer (design 10)
        shrink: if measured.is_some() { line.scale } else { 1.0 },
    }
}

/// The distance from the forest's outline at `at` in real metres, shifted by noise (design 9.9): positive inside,
/// negative outside, `signed_edge_m / scale.horizontal` plus up to 6 m either way (two octaves of 45 m and 17 m
/// real). In a wood narrower than about 33 m real (the widest plain inside distance within 18 m real is
/// `w < 16.6`) the plain inside distance is multiplied by `f = 18 / max(w, 4)` before the shift is added: the zones
/// of the edge shrink with the wood, so that its middle is forest and the outline still wanders by the full 6 m.
/// Inside the forest cells the distance is never below the smaller of the plain distance and 4 m, times `f`, so that
/// a narrow wood keeps its trees. The forest, its edge and its undergrowth are cut by this distance, so that the
/// outline wanders.
#[must_use]
pub fn edge_real_m(input: &VegetationInput<'_>, at: (f64, f64)) -> f64 {
    let signed = input.forest.signed_edge_m(at);
    let scale = &input.project.scale;
    let plain = signed / horizontal(scale);
    let shift = edge_shift_real_m(input.project.vegetation.seed, scale, at);
    if signed < 0.0 {
        return plain + shift;
    }
    let f = narrow_wood_factor(input, at, plain);
    (plain * f + shift).max(plain.min(NARROW_WOOD_REAL_M) * f)
}

/// A wood whose `w` (see [`narrow_wood_factor`]) reaches this is wide: 18 m real times the cosine of 22.5 degrees,
/// the least that the eight directions find at a straight outline at any angle.
const WIDE_WOOD_REAL_M: f64 = 16.6;

/// The factor `18 / max(w, 4)` (1 for a wide wood) of a place inside the forest cells at the plain distance `plain`
/// from the outline: `w` is the largest plain inside distance at the place and at 24 points around it, on rings of 6,
/// 12 and 18 m real in 8 directions (the width of a wood is the inside distance at its middle). A place at
/// [`WIDE_WOOD_REAL_M`] or more from the outline is in a wide wood, without a look around.
fn narrow_wood_factor(input: &VegetationInput<'_>, at: (f64, f64), plain: f64) -> f64 {
    if plain >= WIDE_WOOD_REAL_M {
        return 1.0;
    }
    let h = horizontal(&input.project.scale);
    let mut w = plain;
    'rings: for ring in [6.0, 12.0, 18.0] {
        for (dx, dy) in RING_DIRECTIONS {
            let d = ring * h;
            let d_plain = input.forest.signed_edge_m((at.0 + dx * d, at.1 + dy * d)) / h;
            w = w.max(d_plain);
            if w >= WIDE_WOOD_REAL_M {
                break 'rings;
            }
        }
    }
    if w >= WIDE_WOOD_REAL_M {
        1.0
    } else {
        FOREST_FULL_REAL_M / w.max(NARROW_WOOD_REAL_M)
    }
}

/// The eight directions of the rings of [`narrow_wood_factor`] (unit vectors; the diagonals are 0.7071 long).
const RING_DIRECTIONS: [(f64, f64); 8] = [
    (1.0, 0.0),
    (0.707_106_781_186_547_5, 0.707_106_781_186_547_5),
    (0.0, 1.0),
    (-0.707_106_781_186_547_5, 0.707_106_781_186_547_5),
    (-1.0, 0.0),
    (-0.707_106_781_186_547_5, -0.707_106_781_186_547_5),
    (0.0, -1.0),
    (0.707_106_781_186_547_5, -0.707_106_781_186_547_5),
];

/// Where a place lies to the forest's shifted outline.
#[derive(Clone, Copy)]
pub(super) struct Zone {
    /// [`edge_real_m`], but the unshifted distance where the noise cannot change any share or choice (farther than
    /// the noise reaches from every limit of a zone).
    pub real_m: f64,
    /// The place is outside the forest cells, whatever the noise says.
    pub outside: bool,
}

pub(super) fn zone(input: &VegetationInput<'_>, at: (f64, f64)) -> Zone {
    let signed = input.forest.signed_edge_m(at);
    let plain = signed / horizontal(&input.project.scale);
    let reach = crate::vegetation::bands::EDGE_SHIFT_REAL_M;
    let real_m = if plain < -(HEDGE_OUT_REAL_M + reach) || plain > FOREST_FULL_REAL_M + reach {
        plain
    } else {
        edge_real_m(input, at)
    };
    Zone {
        real_m,
        outside: signed < 0.0,
    }
}

/// Whether the ground at `at` lets the edge and its hedge grow outside the forest cells: grass and meadow (scrub has
/// its own fill).
fn open_ground(input: &VegetationInput<'_>, at: (f64, f64)) -> bool {
    matches!(
        input.surfaces.at(at.0, at.1),
        SurfaceClass::Grass | SurfaceClass::Meadow
    )
}

/// The share of the forest's own trees at the shifted distance `real_m`: 0 up to 10 m, linear to 1 at 18 m.
fn forest_zone(real_m: f64) -> f64 {
    ((real_m - FOREST_FROM_REAL_M) / (FOREST_FULL_REAL_M - FOREST_FROM_REAL_M)).clamp(0.0, 1.0)
}

/// The share of the forest edge at the shifted distance `real_m`, without the clumps and the band: linear from 0 at
/// 10 m outside to 1 at the outline, 1 up to 10 m inside, linear to 0 at 18 m.
fn edge_zone(real_m: f64) -> f64 {
    if real_m < 0.0 {
        ((real_m + HEDGE_OUT_REAL_M) / HEDGE_OUT_REAL_M).clamp(0.0, 1.0)
    } else {
        ((FOREST_FULL_REAL_M - real_m) / (FOREST_FULL_REAL_M - EDGE_FULL_REAL_M)).clamp(0.0, 1.0)
    }
}

/// The density of the altitude band of `site`; 0 above the last band with trees.
fn tree_band_density(input: &VegetationInput<'_>, site: Site) -> f64 {
    site.band
        .and_then(|i| input.bands.get(i))
        .filter(|b| has_trees(b))
        .map_or(0.0, |b| b.density)
}

/// The density factor of the altitude band at `at`, times the thinning of the tree line (design 9.5: from 250 m below
/// the line the density falls to 0.3, in clumps; design 9.6: not in a dense stand, which keeps the full density);
/// 0 above the last band (no trees).
fn band_density(input: &VegetationInput<'_>, at: (f64, f64)) -> f64 {
    band_density_by(input, at, true)
}

/// [`band_density`]; without `varied` the density that varies across the map (design 9.8) is left out: the crowned
/// forest has its closeness from the stand instead (design 9.9).
fn band_density_by(input: &VegetationInput<'_>, at: (f64, f64), varied: bool) -> f64 {
    let site = site(input, at);
    // a belt of bushes is no forest
    let Some(band) = site
        .band
        .and_then(|i| input.bands.get(i))
        .filter(|b| has_trees(b))
    else {
        return 0.0;
    };
    if in_forest_stand(input, site, at) {
        return band.density;
    }
    let profile = Wander::of(input.project).profile;
    let line = tree_line_at(input.bands, profile, site.effective_m);
    let clump = clump_noise(input.project.vegetation.seed, &input.project.scale, at);
    let varied = if varied {
        varied_density(input, at)
    } else {
        1.0
    };
    band.density * clumped_factor(line.factor_density, clump) * varied
}

/// Whether the preset `id` is the default, crowned one: the project has no `[[fill]]` of that id (an override
/// keeps its fixed spacing and the density that varies, design 9.9).
fn crowned(input: &VegetationInput<'_>, id: &str) -> bool {
    !input.project.fills.iter().any(|f| f.id == id)
}

/// The factor of the density that varies across the map (design 9.8) at `at`; the forest edge, the undergrowth, the
/// scrub and the forest and tree groups of a project's `[[fill]]` multiply their share by it. The default forest and
/// tree groups have their closeness from the stand instead (design 9.9), a dense stand and the belt's thickets do not ask.
fn varied_density(input: &VegetationInput<'_>, at: (f64, f64)) -> f64 {
    density_variation_factor(
        input.project.vegetation.seed,
        &input.project.scale,
        input.project.vegetation.density_variation,
        at,
    )
}

/// Whether the altitude band at `at` has trees (and a density above 0): a place below the tree line. Parks and tree
/// groups ask this, not the density of the forest, which thins to nothing in the gaps of the tree line.
fn has_tree_band(input: &VegetationInput<'_>, at: (f64, f64)) -> bool {
    site(input, at)
        .band
        .and_then(|i| input.bands.get(i))
        .is_some_and(|b| has_trees(b) && b.density > 0.0)
}

/// The share of scrub that stays at `at` (design 9.7): scrub ground, nothing above the last band, all of it in a belt
/// of bushes, and in a band with trees the thinning of the tree line (the forest's, in clumps, without the exemption
/// of a stand: scrub is no part of a stand).
fn scrub_share(input: &VegetationInput<'_>, at: (f64, f64)) -> f64 {
    if input.surfaces.at(at.0, at.1) != SurfaceClass::Scrub {
        return 0.0;
    }
    let site = site(input, at);
    if input
        .mountain
        .is_some_and(|mountain| mountain_has_scrub(input, mountain, site, at))
    {
        return 0.0;
    }
    let Some(band) = site.band.and_then(|i| input.bands.get(i)) else {
        return 0.0;
    };
    if !has_trees(band) {
        return varied_density(input, at);
    }
    let profile = Wander::of(input.project).profile;
    let line = tree_line_at(input.bands, profile, site.effective_m);
    let clump = clump_noise(input.project.vegetation.seed, &input.project.scale, at);
    clumped_factor(line.factor_density, clump) * varied_density(input, at)
}

/// Whether the dwarf-pine belt grows on ground of `class` at `at` (design 9.5): on grass, meadow, scrub and forest
/// ground, and on rock where the ground rises no more than [`ROCK_SLOPE_DEG`] (35°, the slope above which the ground
/// counts as rock: real mountain pine grows on limestone and scree, steeper rock stays bare), but not on tarmac,
/// settlement ground, water beds, farmland, orchard ground, sand or bare soil, and not on snow either, except on a cold
/// map or with the boreal profile, whose belt lies above its snow line (the snow line and the top of the cold tree band
/// are both 1200 m).
fn belt_ground(input: &VegetationInput<'_>, class: SurfaceClass, at: (f64, f64)) -> bool {
    belt_class(input, class)
        && (class != SurfaceClass::Rock
            || input.heightmap.sample(at.0, at.1).slope_deg() <= ROCK_SLOPE_DEG)
}

/// Whether the dwarf-pine belt can grow on ground of `class` ([`belt_ground`]), on rock where it is not too steep.
fn belt_class(input: &VegetationInput<'_>, class: SurfaceClass) -> bool {
    let tundra = || {
        input.project.climate == Climate::Cold
            || Wander::of(input.project).profile == TreeLineProfile::Boreal
    };
    matches!(
        class,
        SurfaceClass::Grass
            | SurfaceClass::Meadow
            | SurfaceClass::Scrub
            | SurfaceClass::ForestConifer
            | SurfaceClass::ForestDeciduous
            | SurfaceClass::Rock
    ) || (class == SurfaceClass::Snow && tundra())
}

/// Which of the fills of the dwarf-pine belt asks: the single trees of the Kampfzone, the patches, the thickets or the
/// single low pines above the belt.
#[derive(Clone, Copy, PartialEq, Eq)]
enum BeltFill {
    Singles,
    Patches,
    Thickets,
    Low,
}

/// The mountain pine that stands at a place of a map with [`MountainGround`] (mountain forest design 2).
#[derive(Clone, Copy)]
enum Pine {
    /// None.
    Nothing,
    /// A closed thicket.
    Thicket,
    /// A patch.
    Patch,
    /// A small tree between the patches, in the Kampfzone.
    Tree,
    /// A single low pine above the belt.
    Low,
}

/// The ground that mountain pine has where no scrub is drawn: grass and the floor of the forest, never rock, scree or
/// snow.
fn is_pine_ground(class: SurfaceClass) -> bool {
    matches!(
        class,
        SurfaceClass::Grass
            | SurfaceClass::Meadow
            | SurfaceClass::ForestConifer
            | SurfaceClass::ForestDeciduous
    )
}

/// Whether the belt of bushes at `site` follows measured low growth.
fn in_measured_belt(input: &VegetationInput<'_>, site: Site, at: (f64, f64)) -> bool {
    site.band
        .and_then(|i| input.bands.get(i))
        .is_some_and(is_belt)
        && input.measured.is_some_and(|m| m.belt_is_measured(at))
}

/// Whether the ground at `at` is drawn scrub that is mountain pine instead: from 500 m below the tree line up, but not
/// where measured low growth says how much of the belt is covered.
fn is_drawn_pine(
    input: &VegetationInput<'_>,
    mountain: &MountainGround,
    site: Site,
    at: (f64, f64),
) -> bool {
    mountain.scrub_is_pine(input.project.vegetation.seed, at, site.effective_m)
        && !in_measured_belt(input, site, at)
}

/// Whether the plants of the mountain pine are all that drawn scrub at `at` has, so that no ordinary scrub stands there:
/// where it is mountain pine ([`is_drawn_pine`]), and in the belt where measured low growth says how much grows.
fn mountain_has_scrub(
    input: &VegetationInput<'_>,
    mountain: &MountainGround,
    site: Site,
    at: (f64, f64),
) -> bool {
    in_measured_belt(input, site, at) || is_drawn_pine(input, mountain, site, at)
}

/// What mountain pine stands at `at`: thickets on drawn scrub, cut by narrow gaps; patches in the gaps between the last
/// trees; above the tree line what the low growth of a file measures, else nothing more where the map draws its belt,
/// else the assumed belt; single low pines in the hollows above. Without drawn scrub none stands on rock or on a crest.
fn pine_at(
    input: &VegetationInput<'_>,
    mountain: &MountainGround,
    site: Site,
    at: (f64, f64),
) -> Pine {
    let (project, effective_m) = (input.project, site.effective_m);
    let seed = project.vegetation.seed;
    let class = input.surfaces.at(at.0, at.1);
    if !belt_class(input, class) {
        return Pine::Nothing;
    }
    if is_drawn_pine(input, mountain, site, at) {
        return if stands::in_thicket_gap(seed, &project.scale, at) {
            Pine::Nothing
        } else {
            Pine::Thicket
        };
    }
    let scrub = class == SurfaceClass::Scrub;
    if !scrub && (!is_pine_ground(class) || mountain.is_crest(at)) {
        return Pine::Nothing;
    }
    let Some(band) = site.band.and_then(|i| input.bands.get(i)) else {
        return if !scrub && mountain.is_hollow(at) {
            Pine::Low
        } else {
            Pine::Nothing
        };
    };
    if has_trees(band) {
        return if !scrub && in_pine_gap(input, mountain, site, at) {
            Pine::Thicket
        } else {
            Pine::Nothing
        };
    }
    if !is_belt(band) {
        return Pine::Nothing;
    }
    let measured = in_measured_belt(input, site, at);
    let tree = || {
        if in_kampfzone(input, site) {
            Pine::Tree
        } else {
            Pine::Nothing
        }
    };
    if !measured && mountain.has_drawn_belt() {
        return tree();
    }
    if in_thicket(input, at, effective_m) {
        Pine::Thicket
    } else if in_patch(input, at, effective_m) {
        Pine::Patch
    } else {
        tree()
    }
}

/// Whether [`pine_at`] can have a plant of `fill` at `at`, by the ground and the real height alone: the effective height
/// of a place costs several noises, and most candidates of a tile are not on such ground.
fn pine_may_grow(
    input: &VegetationInput<'_>,
    mountain: &MountainGround,
    fill: BeltFill,
    at: (f64, f64),
) -> bool {
    let class = input.surfaces.at(at.0, at.1);
    let soft = is_pine_ground(class);
    let scrub = mountain.is_scrub(at);
    if !(soft || scrub || class == SurfaceClass::Scrub) {
        return false;
    }
    let profile = Wander::of(input.project).profile;
    let highest = real_height_m(input.heightmap, input.project.scale.height, at)
        + effective_margin_m(profile);
    let line = mountain.line_m();
    let in_belt = || {
        highest >= line - TRANSITION_M / 2.0
            && (fill == BeltFill::Singles
                || !mountain.has_drawn_belt()
                || input.measured.is_some_and(|m| m.belt_is_measured(at)))
    };
    match fill {
        BeltFill::Low => soft && highest >= line && mountain.is_hollow(at),
        BeltFill::Thickets => {
            (scrub && highest >= line - PINE_SCRUB_UNDER_LINE_M)
                || (soft && highest >= line - PINE_GAPS_UNDER_LINE_M && input.forest.is_forest(at))
                || in_belt()
        }
        BeltFill::Patches | BeltFill::Singles => in_belt(),
    }
}

/// Whether a place in a band with trees lies in a gap of the thinning forest that mountain pine fills: the gaps that open
/// first, on a share of the forest's ground that rises from 0 at 300 m below the tree line to 30 % at it, but never more
/// than the measured cover leaves open. A dense stand has no gaps.
fn in_pine_gap(
    input: &VegetationInput<'_>,
    mountain: &MountainGround,
    site: Site,
    at: (f64, f64),
) -> bool {
    let share = mountain.gap_share(site.effective_m);
    if share <= 0.0 || !input.forest.is_forest(at) {
        return false;
    }
    let (seed, scale) = (input.project.vegetation.seed, &input.project.scale);
    // by the noise that thins the trees there: that of the measured cover or that of the tree line
    if let Some(cover) = measured_cover(input, &Place::new(input, at)) {
        let open = 1.0 - spacing_for_cover(cover).share;
        return in_deep_gap(measured::clump(seed, scale, at), share.min(open));
    }
    !in_forest_stand(input, site, at) && in_deep_gap(clump_noise(seed, scale, at), share)
}

/// The share of a fill of the dwarf-pine belt that stays at `at`, in a band with bushes and no trees and on the ground
/// of [`belt_ground`] only. The thickets take all their candidates where the belt has a closed thicket; the patches
/// take the factor of their place (2.4 to 4.8, measured density design 10) out of 4.8 in a patch outside a thicket; the
/// singles stand outside both, in the Kampfzone. Thickets and patches of the belt's own plants are thinner where the
/// larger ones stand ([`belt::place_factor`]).
fn dwarf_pine_share(input: &VegetationInput<'_>, fill: BeltFill, at: (f64, f64)) -> f64 {
    if input
        .mountain
        .is_some_and(|mountain| !pine_may_grow(input, mountain, fill, at))
    {
        return 0.0;
    }
    let site = site(input, at);
    let crowns =
        || belt::belt_plants(input).map_or(1.0, |plants| belt::place_factor(input, plants, site));
    if let Some(mountain) = input.mountain {
        return match (pine_at(input, mountain, site, at), fill) {
            (Pine::Thicket, BeltFill::Thickets) => crowns(),
            (Pine::Patch, BeltFill::Patches) => patch_share(input, site, at) * crowns(),
            (Pine::Tree, BeltFill::Singles) | (Pine::Low, BeltFill::Low) => 1.0,
            _ => 0.0,
        };
    }
    if !site
        .band
        .and_then(|i| input.bands.get(i))
        .is_some_and(is_belt)
        || !belt_ground(input, input.surfaces.at(at.0, at.1), at)
    {
        return 0.0;
    }
    if in_thicket(input, at, site.effective_m) {
        return if fill == BeltFill::Thickets {
            crowns()
        } else {
            0.0
        };
    }
    let patch = in_patch(input, at, site.effective_m);
    match fill {
        BeltFill::Patches if patch => patch_share(input, site, at) * crowns(),
        BeltFill::Singles if !patch && in_kampfzone(input, site) => KAMPF_TREE_ACCEPT,
        _ => 0.0,
    }
}

/// The share of the candidates of the patches that stay at `at` in a patch: the factor of the place out of the largest,
/// less towards the edge of the patch.
fn patch_share(input: &VegetationInput<'_>, site: Site, at: (f64, f64)) -> f64 {
    stands::patch_factor(input.project.vegetation.seed, &input.project.scale, at) / PATCH_FACTOR_MAX
        * patch_fringe(input, at, site.effective_m)
}

/// The share of the candidates of `preset` that stay at `at`, 0 to 1 (only the fills of areas ask). The default
/// `forest` at a measured place (measured density design 5.4) takes the share that its cover asks, in clumps, instead
/// of the thinning of the tree line.
///
/// The edge is cut by the shifted distance to the outline ([`edge_real_m`], design 9.9). `forest`: 0 up to 10 m real
/// inside, linear to 1 at 18 m, times the density of the altitude band, nothing above the last band; `forest_edge`:
/// outside the outline a hedge in clumps (0 at 10 m outside, 1 at the outline, on grass and meadow only), 1 up
/// to 10 m inside, linear to 0 at 18 m, times the band; `undergrowth`: from the outline inward (outside the forest
/// cells on grass and meadow only);
/// `scrub`: on scrub ground; `corridor_scrub`: where forest lies on or within 20 m of the strip; `riparian`: outside
/// forest; `tree_group` and `park`: where the band has trees; `dwarf_pine`: the few single trees in the lowest 100 m of a belt
/// of bushes, `dwarf_pine/patch` in its patches (a half to all of the candidates, see the factor of the patch),
/// `dwarf_pine/thicket` in its thickets (both fewer where the belt's own full-grown plants stand).
#[must_use]
pub fn share_at(input: &VegetationInput<'_>, preset: &str, at: (f64, f64)) -> f64 {
    let base = preset.split('/').next().unwrap_or(preset);
    let forest = input.forest;
    match base {
        "forest" => {
            // (outside the forest cells the shifted distance is below 10 m: no tree stands there)
            let ramp = forest_zone(zone(input, at).real_m);
            let place = Place::new(input, at);
            if ramp <= 0.0 {
                0.0
            } else if let Some(cover) = measured_cover(input, &place) {
                // the data holds the tree line, the climate and the gaps already: only the band's density and, in
                // open woods, the clumps of its own thinning
                let clump =
                    measured::clump(input.project.vegetation.seed, &input.project.scale, at);
                ramp * tree_band_density(input, place.site())
                    * clumped_factor(spacing_for_cover(cover).share, clump)
            } else {
                ramp * band_density_by(input, at, !crowned(input, "forest"))
            }
        }
        "forest_edge" => {
            let z = zone(input, at);
            let share = edge_zone(z.real_m);
            // outside the forest cells only on open ground, and outside the outline in clumps
            let blocked = share <= 0.0
                || (z.outside && !open_ground(input, at))
                || (z.real_m < 0.0
                    && !in_edge_clump(input.project.vegetation.seed, &input.project.scale, at));
            if blocked {
                0.0
            } else {
                share * band_density(input, at)
            }
        }
        "undergrowth" => {
            let z = zone(input, at);
            if z.real_m < 0.0 || (z.outside && !open_ground(input, at)) {
                0.0
            } else {
                band_density(input, at)
            }
        }
        "scrub" => scrub_share(input, at),
        "corridor_scrub" => {
            let d = CORRIDOR_FOREST_M;
            let near = [
                (0.0, 0.0),
                (d, 0.0),
                (-d, 0.0),
                (0.0, d),
                (0.0, -d),
                (d, d),
                (d, -d),
                (-d, d),
                (-d, -d),
            ];
            near.iter()
                .map(|(dx, dy)| forest.share((at.0 + dx, at.1 + dy)))
                .fold(0.0, f64::max)
        }
        "riparian" => 1.0 - forest.share(at),
        "dwarf_pine" => {
            let fill = match preset {
                THICKET_PRESET => BeltFill::Thickets,
                PATCH_PRESET => BeltFill::Patches,
                LOW_PINE_PRESET => BeltFill::Low,
                _ => BeltFill::Singles,
            };
            dwarf_pine_share(input, fill, at)
        }
        "tree_group" => {
            let varied = if crowned(input, "tree_group") {
                1.0
            } else {
                varied_density(input, at)
            };
            f64::from(has_tree_band(input, at)) * varied
        }
        "park" => f64::from(has_tree_band(input, at)),
        _ => 1.0,
    }
}

/// The model for a candidate of `preset` at `at`; `r` in `0..1` decides among the possible ones.
///
/// For `forest`, `forest_edge`, `undergrowth`, `tree_group`, `tree_row`, `park` and `single_tree` without a
/// species the choice follows the altitude band at the place (its real height), the leaf type that OSM gives the
/// forest there, the preset's size classes and stand, and the climate. The default `forest` and `tree_group` (with
/// `crowns`) choose by the stand of the place instead (design 9.9): the species from the stand's weights over the
/// band's trees and the species OpenStreetMap names, the size from the stand's age, a dense stand (design 9.6) by its
/// conifer recipe, and the recipe above where no species has a model. The trees of `forest_edge` (design 9.9) take the
/// species of the same stand weights with models of sizes 1 and 2 at 50:50 and a crown radius of at most 5 m (else the
/// smallest crown of the band's trees of the leaf type); in the lowest band of a temperate map 6 % of them (20 % near
/// settlement ground) are wild fruit trees. Its bushes are 90 % of its plants at the shifted outline, falling to 30 % at
/// 15 m inside, and all of them outside it. Only models without a variant are chosen,
/// except `Winter` and `Frozen` on snow under a cold climate. Where the build moved the ground by one metre or
/// more only trees of size 1 and 2 stand (design 9.4, rule 6, switched in one place). A single tree takes a model
/// of its `species` or `genus` if the tag file has one. Under a dry climate palms, figs and oleander stand only
/// within 200 m of water or settlement ground. The other presets pick among the models of their role (`hedge`,
/// `orchard`: fruit, `riparian`). A preset with models of its own (a `[[fill]]` with `models`) picks among them.
/// No tree stands above the last band.
#[must_use]
pub fn choose_model(
    input: &VegetationInput<'_>,
    preset: &FillPreset,
    at: (f64, f64),
    r: f64,
) -> Option<String> {
    choose::choose(input, None, preset, at, r)
}

/// [`choose_model`] with the lists of candidate models taken from `cache` (made for the same `input`): the same
/// model, faster when many places are asked.
#[must_use]
pub fn choose_model_with(
    input: &VegetationInput<'_>,
    cache: &ModelCache,
    preset: &FillPreset,
    at: (f64, f64),
    r: f64,
) -> Option<String> {
    choose::choose(input, Some(cache), preset, at, r)
}

/// The objects of `fills`: [`crate::fill::fill`] with the project's seed and density, the exclusion mask, and
/// [`share_at`] and [`choose_model`]. `tiles` asks for some tiles only (all when `None`).
#[must_use]
pub fn place_fills(
    input: &VegetationInput<'_>,
    fills: &Fills,
    tiles: Option<&[(i32, i32)]>,
) -> Vec<GeneratedObject> {
    let mut all = project_presets(input.project);
    all.extend(fills.extra_presets.clone());
    let blocked = |at: (f64, f64), form: Form| input.mask.blocked(at, form);
    let share = |preset: &str, at: (f64, f64)| share_at(input, preset, at);
    // the lists of candidate models are made once per combination, not once per tree
    let cache = ModelCache::new(input);
    let choose = |preset: &FillPreset, at: (f64, f64), r: f64| {
        choose::choose(input, Some(&cache), preset, at, r)
    };
    let stand = |key: &str, at: (f64, f64)| spacing_at(input, key, at);
    let radius = |model: &str| {
        input
            .crowns
            .get(model)
            .or_else(|| input.crowns.get(&model.to_lowercase()))
            .copied()
            .unwrap_or(f64::NAN)
    };
    let ctx = FillContext {
        seed: input.project.vegetation.seed,
        density: input.project.vegetation.density,
        map_size_m: input.frame.map_size_m(),
        heightmap: input.heightmap,
        presets: &all,
        blocked: &blocked,
        share: &share,
        choose: &choose,
        crowns: Some(CrownSpacing {
            stand: &stand,
            radius_m: &radius,
        }),
        stop: input.stop.clone(),
    };
    let mut objects = fill(&ctx, &fills.areas, &fills.lines, &fills.points, tiles);
    let is_tree = |model: &str| {
        input
            .named_tags
            .get(&model.to_lowercase())
            .is_some_and(|t| t.kind == PlantKind::Tree)
    };
    // a tree of a preset of bushes (the single trees of scrub and of the dwarf-pine belt) keeps the distances of a
    // tree: the mask was asked for a bush before the model was chosen
    objects.retain(|o| {
        let base = o.id.feature.split([':', '/']).next().unwrap_or_default();
        let bush_preset = all.get(base).is_some_and(|p| p.form == Form::Bush);
        !(bush_preset && is_tree(&o.model) && input.mask.blocked((o.x, o.y), Form::Tree))
    });
    // no tree on drawn rock and scree near the tree line, whichever fill asks for one (mountain forest design 2)
    if let Some(mountain) = input.mountain {
        objects.retain(|o| {
            !(is_tree(&o.model) && mountain.is_treeless(input.project, input.heightmap, (o.x, o.y)))
        });
    }
    // trees get smaller towards the tree line, and the small trees of the belt are small (design 9.5); the factor
    // belongs to the place only, so it is the same whichever tiles are asked for
    let own_plants = belt::belt_plants(input).is_some();
    for o in &mut objects {
        if !is_tree(&o.model) {
            continue;
        }
        let feature = o.id.feature.as_str();
        let belt_key = [THICKET_PRESET, PATCH_PRESET]
            .into_iter()
            .find(|key| feature.starts_with(key));
        if is_belt_pine_object(input, o) {
            // a small Scots pine of the belt is the forest model, whichever recipe chose it (the Kampfzone, a
            // mapped tree); this changes the model only, so no other choice moves
            if let Some(model) = belt_forest_model(input, &o.model) {
                o.model = model;
            }
            let key =
                belt_key.unwrap_or_else(|| feature.split([':', '/']).next().unwrap_or_default());
            o.scale = scale_in(
                input.project.vegetation.belt_pine_scale,
                o.scale,
                all.get(key),
            );
            continue;
        }
        if own_plants && let Some(key) = belt_key {
            // the range of the patches and thickets is that of the belt's own plants: a small tree of the Kampfzone
            // among them keeps the range of the `dwarf_pine` preset
            let range = all.get("dwarf_pine").map_or(DEFAULT_SCALE, |p| p.scale);
            o.scale = DWARF_TREE_SCALE * scale_in(range, o.scale, all.get(key));
            continue;
        }
        o.scale *= if o.id.feature.starts_with(THICKET_PRESET) {
            // a small tree of a thicket is as small as one of a patch: the larger scale is for the bushes
            DWARF_TREE_SCALE * mean_scale(all.get("dwarf_pine"))
                / mean_scale(all.get(THICKET_PRESET))
        } else if o.id.feature.starts_with("dwarf_pine") {
            // (another tree in a belt of bushes, a mapped one in the Kampfzone, has the scale of the tree line)
            DWARF_TREE_SCALE
        } else {
            size_tree_line(input, site(input, (o.x, o.y)).effective_m).scale
        };
    }
    // no crown over a power line (power line design 5.7): by the model and the size the tree has in the end
    objects.retain(|o| {
        !(is_tree(&o.model)
            && input
                .mask
                .crown_blocked((o.x, o.y), radius(&o.model) * o.scale))
    });
    objects
}

/// The preset key of every fill id of `fills`.
#[must_use]
pub fn preset_by_fill(fills: &Fills) -> BTreeMap<&str, &str> {
    let mut out = BTreeMap::new();
    for (id, preset) in (fills.areas.iter())
        .map(|a| (a.id.as_str(), a.preset.as_str()))
        .chain((fills.lines.iter()).map(|l| (l.id.as_str(), l.preset.as_str())))
        .chain((fills.points.iter()).map(|q| (q.id.as_str(), q.preset.as_str())))
    {
        out.entry(id).or_insert(preset);
    }
    out
}

/// The fill id and the tile of an id of an object that a fill made: `<fill id>:<tile x>:<tile y>`.
#[must_use]
pub fn split_fill_id(feature: &str) -> Option<(&str, (i32, i32))> {
    let mut parts = feature.rsplitn(3, ':');
    let ty = parts.next()?.parse().ok()?;
    let tx = parts.next()?.parse().ok()?;
    Some((parts.next()?, (tx, ty)))
}

/// What a plant of `model` is to the distances kept free: a bush when its model is tagged as one, or when its preset
/// places bushes and the model is not tagged as a tree. So a dead or untagged model of a preset of trees keeps the
/// distance of a tree.
#[must_use]
pub fn plant_form(tags: &BTreeMap<String, TreeTags>, model: &str, bush_preset: bool) -> Form {
    match tags.get(&model.to_lowercase()).map(|t| t.kind) {
        Some(PlantKind::Bush) => Form::Bush,
        Some(PlantKind::Tree) => Form::Tree,
        _ if bush_preset => Form::Bush,
        _ => Form::Tree,
    }
}

/// The forest model (`1f`) of the same variant as the small Scots pine `model`, when `model` is not one and the
/// catalogue has one for the climate; `None` keeps the model.
fn belt_forest_model(input: &VegetationInput<'_>, model: &str) -> Option<String> {
    let own = input.named_tags.get(&model.to_lowercase())?;
    if own.stand == Stand::Forest {
        return None;
    }
    input
        .tags
        .iter()
        .find(|(_, t)| {
            t.kind == PlantKind::Tree
                && t.species == DWARF_PINE_SPECIES
                && t.size == 1
                && t.stand == Stand::Forest
                && t.variant == own.variant
                && t.climate.contains(&input.project.climate)
        })
        .map(|(m, _)| m.clone())
}

/// Whether `o` is one of the small Scots pines of the dwarf-pine belt (design 9.8): a tree of
/// [`DWARF_PINE_SPECIES`] of size 1 that belongs to the belt's own fill or stands in a belt of bushes.
fn is_belt_pine_object(input: &VegetationInput<'_>, o: &GeneratedObject) -> bool {
    is_belt_pine(input, &o.model, &o.id.feature, (o.x, o.y))
}

/// [`is_belt_pine_object`] for a plant of `model` of the fill `feature` standing at `at`.
fn is_belt_pine(input: &VegetationInput<'_>, model: &str, feature: &str, at: (f64, f64)) -> bool {
    is_small_scots_pine(input, model) && (feature.starts_with("dwarf_pine") || in_belt(input, at))
}

/// Whether `model` is a tree of [`DWARF_PINE_SPECIES`] of size 1.
fn is_small_scots_pine(input: &VegetationInput<'_>, model: &str) -> bool {
    input
        .named_tags
        .get(&model.to_lowercase())
        .is_some_and(|t| {
            t.kind == PlantKind::Tree && t.species == DWARF_PINE_SPECIES && t.size == 1
        })
}

/// How deep `object` stands in the ground below the terrain, in metres, besides the sink by the slope
/// (design 9.8): for the small Scots pines of the dwarf-pine belt a depth in `[vegetation] belt_pine_sink_m` that
/// follows from the seed and the place ([`belt_pine_depth_at`]), 0 for every other plant.
#[must_use]
pub fn belt_pine_sink_m(input: &VegetationInput<'_>, object: &GeneratedObject) -> f64 {
    if is_belt_pine_object(input, object) {
        belt_pine_depth_at(input, (object.x, object.y))
    } else {
        0.0
    }
}

/// The sink of a plant of `model` that an edit moved or replaced, now standing at `at` (design 9.8): a small Scots
/// pine standing in the belt is sunk by the depth of its place ([`belt_pine_depth_at`]), any other plant, or a pine
/// anywhere else, is not. Unlike [`belt_pine_sink_m`] this looks only at what the plant is and where it stands, not at the fill
/// its id names.
#[must_use]
pub fn belt_pine_sink_for(input: &VegetationInput<'_>, model: &str, at: (f64, f64)) -> f64 {
    if is_small_scots_pine(input, model) && in_belt(input, at) {
        belt_pine_depth_at(input, at)
    } else {
        0.0
    }
}

/// The depth of a belt pine standing at `at`, uniform in `[vegetation] belt_pine_sink_m`: from a hash of the
/// vegetation seed and the place (to a centimetre, so that an edit that carries the place through a file hashes the
/// same), with a key of its own. Generated and edited pines use this one function.
#[must_use]
pub fn belt_pine_depth_at(input: &VegetationInput<'_>, at: (f64, f64)) -> f64 {
    let (shallow, deep) = input.project.vegetation.belt_pine_sink_m;
    let cm = |v: f64| {
        #[expect(
            clippy::cast_possible_truncation,
            reason = "a place is far inside the range of an i32 in centimetres, and the cast saturates"
        )]
        let c = (v * 100.0).round() as i32;
        c
    };
    let hash = hash_of(
        input.project.vegetation.seed,
        &[BELT_PINE_DEPTH_KEY],
        (cm(at.0), cm(at.1)),
        0,
    );
    shallow + unit_of(hash) * (deep - shallow)
}

/// The hash key of [`belt_pine_depth_at`], shared with no other random choice.
const BELT_PINE_DEPTH_KEY: &str = "belt_pine_depth";

/// The scale in `range` at the place that the rolled scale `rolled` has in the scale range of its preset: for a belt
/// pine (`[vegetation] belt_pine_scale`) and a small tree among the belt's own plants.
fn scale_in(range: (f64, f64), rolled: f64, preset: Option<&FillPreset>) -> f64 {
    let (low, high) = preset.map_or(DEFAULT_SCALE, |p| p.scale);
    let at = if high > low {
        ((rolled - low) / (high - low)).clamp(0.0, 1.0)
    } else {
        0.5
    };
    range.0 + at * (range.1 - range.0)
}
