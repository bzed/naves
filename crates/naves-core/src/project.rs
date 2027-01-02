// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The project file `naves.toml`.

use std::collections::BTreeMap;
use std::io::Write;
use std::ops::RangeInclusive;
use std::path::{Component, Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::climate::Climate;
use crate::ident::world_ident;
pub use crate::modref::ModRef;
use crate::modref::validate_mods;
use crate::weather::{DEFAULT_MAX_TEMP_C, DEFAULT_MIN_TEMP_C, WeatherSettings};

/// File name of the project file inside a project directory.
pub const PROJECT_FILE: &str = "naves.toml";

/// A Náves project.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Project {
    /// Display name.
    pub name: String,
    /// ASCII world identifier (class name, PBO prefix); matches `^[a-z][a-z0-9_]*$`.
    pub world: String,
    /// The climate of the world: its weather and the default ground material of every ground class.
    #[serde(default, skip_serializing_if = "Climate::is_temperate")]
    pub climate: Climate,
    /// The real-world area.
    pub area: Area,
    /// Scale factors from the real world to the map.
    pub scale: Scale,
    /// Heightmap and material grid sizes.
    pub grid: Grid,
    /// Input data.
    pub sources: Sources,
    /// How the satellite images are drawn.
    #[serde(default, skip_serializing_if = "ImagerySettings::is_default")]
    pub imagery: ImagerySettings,
    /// How the terrain is fitted to the roads.
    #[serde(default, skip_serializing_if = "RoadSettings::is_default")]
    pub roads: RoadSettings,
    /// How railways are built (`[rail]`).
    #[serde(default, skip_serializing_if = "RailSettings::is_default")]
    pub rail: RailSettings,
    /// How the water is built (`[water]`).
    #[serde(default, skip_serializing_if = "WaterSettings::is_default")]
    pub water: WaterSettings,
    /// How the ground is decided where no source says anything.
    #[serde(default, skip_serializing_if = "GroundSettings::is_default")]
    pub ground: GroundSettings,
    /// The weather: the temperature limits of the map and, once fetched, its real monthly weather. A project
    /// without the section keeps the weather of its climate.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub weather: Option<WeatherSettings>,
    /// The seed and the overall density of the vegetation fills. Always written, so that a map's seed is visible
    /// and does not change with a later default.
    #[serde(default)]
    pub vegetation: VegetationSettings,
    /// Vegetation presets of the project (`[[fill]]`): each replaces the default preset with the same `id`.
    #[serde(default, rename = "fill", skip_serializing_if = "Vec::is_empty")]
    pub fills: Vec<FillSetting>,
    /// How many forest objects the map gets (`[forest_objects]`).
    #[serde(default, skip_serializing_if = "ForestObjectSettings::is_default")]
    pub forest_objects: ForestObjectSettings,
    /// How the summit crosses, wayside crosses and shrines are built (`[crosses]`).
    #[serde(default, skip_serializing_if = "CrossSettings::is_default")]
    pub crosses: CrossSettings,
    /// How many rocks the map gets and which big ones (`[rocks]`).
    #[serde(default, skip_serializing_if = "RockSettings::is_default")]
    pub rocks: RockSettings,
    /// How the buildings are built (`[buildings]`). The stage is off in this release.
    #[serde(default, skip_serializing_if = "BuildingSettings::is_default")]
    pub buildings: BuildingSettings,
    /// The mods the models may come from (`[[mods]]`), in load order.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub mods: Vec<ModRef>,
}

/// How many forest objects of each kind the map gets, per km² of forest, each 0 to 50; 0 for none. It counts the
/// random ones: what OpenStreetMap maps is placed anyway and taken off the number.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
#[serde(default, deny_unknown_fields)]
pub struct ForestObjectSettings {
    /// Hunting stands.
    pub hunting_stand: f64,
    /// Big feeding shacks.
    pub feed_shack: f64,
    /// Small feeding racks.
    pub feed_rack: f64,
    /// Beetle traps.
    pub beetle_trap: f64,
    /// Anthills (hills, not groups of them).
    pub anthill: f64,
    /// Rows of wood piles.
    pub wood_piles: f64,
}

/// The values a density of [`ForestObjectSettings`] accepts.
pub const FOREST_OBJECT_DENSITY: RangeInclusive<f64> = 0.0..=50.0;

impl Default for ForestObjectSettings {
    fn default() -> Self {
        ForestObjectSettings {
            hunting_stand: 2.0,
            feed_shack: 1.2,
            feed_rack: 3.0,
            beetle_trap: 1.7,
            anthill: 10.0,
            wood_piles: 2.0,
        }
    }
}

impl ForestObjectSettings {
    fn is_default(&self) -> bool {
        *self == ForestObjectSettings::default()
    }

    /// The setting and the density of each kind.
    fn densities(&self) -> [(&'static str, f64); 6] {
        [
            ("hunting_stand", self.hunting_stand),
            ("feed_shack", self.feed_shack),
            ("feed_rack", self.feed_rack),
            ("beetle_trap", self.beetle_trap),
            ("anthill", self.anthill),
            ("wood_piles", self.wood_piles),
        ]
    }

    fn validate(&self) -> Result<(), ProjectError> {
        for (name, density) in self.densities() {
            // a number that is none is in no range
            if !FOREST_OBJECT_DENSITY.contains(&density) {
                return invalid(format!(
                    "forest_objects.{name} must be between 0 and 50 (per km² of forest)"
                ));
            }
        }
        Ok(())
    }
}

/// How many rocks the map gets, and their colour. The seed is that of `[vegetation]`.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
#[serde(default, deny_unknown_fields)]
pub struct RockSettings {
    /// A factor on the number of rocks, 0 to 4; 0 for none.
    pub density: f64,
    /// Which of the game's rock models are used.
    pub colour: RockColour,
}

/// The colour of the rocks of a map.
#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum RockColour {
    /// Grey rock.
    #[default]
    Grey,
    /// Bright grey rock, as limestone.
    Bright,
}

/// The values [`RockSettings::density`] accepts.
pub const ROCK_DENSITY: RangeInclusive<f64> = 0.0..=4.0;

impl Default for RockSettings {
    fn default() -> Self {
        RockSettings {
            density: 1.0,
            colour: RockColour::Grey,
        }
    }
}

impl RockSettings {
    fn is_default(&self) -> bool {
        *self == RockSettings::default()
    }

    fn validate(&self) -> Result<(), ProjectError> {
        // a number that is none is in no range
        if !ROCK_DENSITY.contains(&self.density) {
            return invalid("rocks.density must be between 0 and 4");
        }
        Ok(())
    }
}

/// How the buildings of OpenStreetMap are built.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
#[serde(default, deny_unknown_fields)]
pub struct BuildingSettings {
    /// Whether the map gets buildings.
    pub enabled: bool,
    /// The share of the built-up ground of a village or town that its buildings may cover, 0 to 0.4.
    pub density: f64,
    /// The seed: the same seed and the same inputs give the same buildings. At most `i64::MAX`.
    pub seed: u64,
}

/// The values [`BuildingSettings::density`] accepts.
pub const BUILDING_DENSITY: RangeInclusive<f64> = 0.0..=0.4;

impl Default for BuildingSettings {
    fn default() -> Self {
        BuildingSettings {
            enabled: true,
            density: 0.155,
            seed: 0,
        }
    }
}

impl BuildingSettings {
    fn is_default(&self) -> bool {
        *self == BuildingSettings::default()
    }

    fn validate(&self) -> Result<(), ProjectError> {
        // a number that is none is in no range
        if !BUILDING_DENSITY.contains(&self.density) {
            return invalid("buildings.density must be between 0 and 0.4");
        }
        if i64::try_from(self.seed).is_err() {
            return invalid("buildings.seed must be at most 9223372036854775807");
        }
        Ok(())
    }
}

/// The seed every random choice of the vegetation fills starts from, and their overall density.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct VegetationSettings {
    /// The seed: the same seed and the same inputs give the same trees. At most `i64::MAX`, the largest integer
    /// a TOML file holds.
    #[serde(default)]
    pub seed: u64,
    /// Factor on every fill's density; 0 plants nothing, 1 is the default density of each fill.
    #[serde(default = "default_vegetation_density")]
    pub density: f64,
    /// How much the density of the forest varies across the map, 0 to 1 (design 9.8): a noise gives every place a
    /// factor between `1 - density_variation` and 1 on the density of the forest edge, the undergrowth and the scrub,
    /// and of a `[[fill]]` of `forest` or `tree_group`. The default forest and tree groups use it for the closeness of
    /// their stands instead (design 9.9). 0 gives the same density everywhere.
    #[serde(default = "default_density_variation")]
    pub density_variation: f64,
    /// How deep the small Scots pines of the dwarf-pine belt stand in the ground, in metres below the terrain
    /// (design 9.8): the smallest and the largest depth, `0 <= smallest <= largest <= 20`, on top of the sink by the
    /// slope. Each pine gets a depth in the range from the seed and its place. `[0, 0]` sinks nothing. Default
    /// `[2.5, 2.9]`.
    #[serde(
        default = "default_belt_pine_sink_m",
        skip_serializing_if = "is_default_belt_pine_sink_m"
    )]
    pub belt_pine_sink_m: (f64, f64),
    /// The scale of the belt's small Scots pines (design 9.8): the smallest and largest. Default
    /// `[1.0, 1.0]`.
    #[serde(
        default = "default_belt_pine_scale",
        skip_serializing_if = "is_default_belt_pine_scale"
    )]
    pub belt_pine_scale: (f64, f64),
    /// The altitude bands (`[[vegetation.band]]`); when there are any they replace the defaults of the climate.
    #[serde(default, rename = "band", skip_serializing_if = "Vec::is_empty")]
    pub bands: Vec<BandSetting>,
    /// How the tree line wanders, thins out and ends (`"alpine"`, `"boreal"` or `"dry"`; design 9.6); without it
    /// the climate decides (temperate: alpine, cold: boreal, dry: dry).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tree_line_profile: Option<crate::vegetation::bands::TreeLineProfile>,
}

/// One altitude band of `[[vegetation.band]]`: which trees grow below a real height.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct BandSetting {
    /// The band reaches up to this real height in metres (the next band starts there).
    pub below_m: f64,
    /// The share of broadleaved trees, 0 to 1; 0.5 or more makes a forest floor without an OSM leaf type
    /// deciduous.
    #[serde(default)]
    pub broadleaved: f64,
    /// Factor on the density of the forest in this band, 0 to 1.
    #[serde(default = "default_band_density")]
    pub density: f64,
    /// Tree species prefixes and their shares (any positive numbers; only the proportions count). A band without
    /// trees but with bushes is a belt of bushes (the dwarf pines above the tree line).
    #[serde(default)]
    pub trees: BTreeMap<String, f64>,
    /// Bush species prefixes and their shares.
    #[serde(default)]
    pub bushes: BTreeMap<String, f64>,
}

fn default_band_density() -> f64 {
    1.0
}

/// The values [`VegetationSettings::density`] accepts (a factor on every fill).
pub const VEGETATION_DENSITY: RangeInclusive<f64> = 0.0..=4.0;

/// The default of [`VegetationSettings::belt_pine_sink_m`], in metres.
pub const BELT_PINE_SINK_DEFAULT_M: (f64, f64) = (2.5, 2.9);
/// The default of [`VegetationSettings::belt_pine_scale`].
pub const BELT_PINE_SCALE_DEFAULT: (f64, f64) = (1.0, 1.0);

fn default_belt_pine_sink_m() -> (f64, f64) {
    BELT_PINE_SINK_DEFAULT_M
}

fn default_belt_pine_scale() -> (f64, f64) {
    BELT_PINE_SCALE_DEFAULT
}

fn is_default_belt_pine_sink_m(v: &(f64, f64)) -> bool {
    same_pair(*v, BELT_PINE_SINK_DEFAULT_M)
}

fn is_default_belt_pine_scale(v: &(f64, f64)) -> bool {
    same_pair(*v, BELT_PINE_SCALE_DEFAULT)
}

fn same_pair(a: (f64, f64), b: (f64, f64)) -> bool {
    (a.0 - b.0).abs() < f64::EPSILON && (a.1 - b.1).abs() < f64::EPSILON
}

/// The deepest [`VegetationSettings::belt_pine_sink_m`] accepts, in metres.
pub const BELT_PINE_SINK_MAX_M: f64 = 20.0;

fn default_vegetation_density() -> f64 {
    1.0
}

fn default_density_variation() -> f64 {
    0.5
}

impl Default for VegetationSettings {
    fn default() -> Self {
        VegetationSettings {
            seed: 0,
            density: 1.0,
            density_variation: default_density_variation(),
            belt_pine_sink_m: BELT_PINE_SINK_DEFAULT_M,
            belt_pine_scale: BELT_PINE_SCALE_DEFAULT,
            bands: Vec::new(),
            tree_line_profile: None,
        }
    }
}

/// What grows: the keep-free distances of a preset follow from it.
#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum FillForm {
    /// A tree.
    Tree,
    /// A bush.
    Bush,
}

/// One `[[fill]]` of the project file: a vegetation preset that replaces the default one with the same `id`.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct FillSetting {
    /// The preset it replaces (one of [`crate::vegetation::fills::PRESET_IDS`]).
    pub id: String,
    /// Whether the preset places trees or bushes.
    pub form: FillForm,
    /// No two objects of the preset are nearer than this, in map metres (at least 0.5); along a row (orchard,
    /// vineyard, tree row, hedge) it is the distance between the objects.
    pub spacing_m: f64,
    /// Objects per hectare of map at density 1; 0 for none.
    pub density_per_ha: f64,
    /// Steeper ground gets nothing, in degrees (0 to 90).
    #[serde(default = "default_max_slope")]
    pub max_slope_deg: f64,
    /// From this slope the density is halved, in degrees (0 to 90).
    #[serde(default = "default_half_density_slope")]
    pub half_density_from_deg: f64,
    /// The smallest and largest scale of a model.
    #[serde(default = "default_fill_scale")]
    pub scale: (f64, f64),
    /// The largest tilt of a bush in degrees (0 to 90).
    #[serde(default)]
    pub tilt_deg: f64,
    /// Models and their weights. Without any, the preset picks its models from the tag file.
    #[serde(default)]
    pub models: BTreeMap<String, f64>,
}

fn default_max_slope() -> f64 {
    45.0
}

fn default_half_density_slope() -> f64 {
    35.0
}

fn default_fill_scale() -> (f64, f64) {
    (0.9, 1.1)
}

/// The steepest grade a railway may have when a project does not say: 4 % (see [`crate::rail::RAIL_MAX_GRADE`]).
pub const DEFAULT_RAIL_MAX_GRADE: f64 = crate::rail::RAIL_MAX_GRADE;

/// The smallest `rail.max_grade` a project may ask for: 0.5 %.
pub const MIN_RAIL_MAX_GRADE: f64 = 0.005;

/// The largest `rail.max_grade` a project may ask for: 10 %.
pub const MAX_RAIL_MAX_GRADE: f64 = 0.10;

/// How railways are built.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct RailSettings {
    /// Whether railways are built: `true` by default. With `false` the build has no track, no trackbed, no platform, no
    /// level crossing, no rail bridge, and no road gives way to a railway.
    #[serde(default = "default_rail_build", skip_serializing_if = "is_built")]
    pub build: bool,
    /// The steepest grade of a railway, rise over run, in map metres after both scales: `0.005..=0.10`, 0.04 by
    /// default. The height solve keeps the track at or below it where the ground allows and cuts or fills where not.
    #[serde(default = "default_rail_max_grade")]
    pub max_grade: f64,
}

/// How the summit crosses, the wayside crosses and the shrines are built.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct CrossSettings {
    /// Whether the summit crosses, wayside crosses and shrines of OpenStreetMap are built: `true` by default. With
    /// `false` the build has none, and the edits of crosses wait in their file.
    #[serde(default = "default_rail_build", skip_serializing_if = "is_built")]
    pub build: bool,
}

impl Default for CrossSettings {
    fn default() -> Self {
        CrossSettings {
            build: default_rail_build(),
        }
    }
}

impl CrossSettings {
    fn is_default(&self) -> bool {
        *self == CrossSettings::default()
    }
}

fn default_rail_build() -> bool {
    true
}

#[expect(
    clippy::trivially_copy_pass_by_ref,
    reason = "the signature serde asks for"
)]
fn is_built(build: &bool) -> bool {
    *build
}

fn default_rail_max_grade() -> f64 {
    DEFAULT_RAIL_MAX_GRADE
}

impl Default for RailSettings {
    fn default() -> Self {
        RailSettings {
            build: default_rail_build(),
            max_grade: DEFAULT_RAIL_MAX_GRADE,
        }
    }
}

impl RailSettings {
    fn is_default(&self) -> bool {
        *self == RailSettings::default()
    }
}

/// The shallowest `water.lake_depth_m` a project may ask for, in metres: the depth a player swims in
/// ([`crate::water::SWIM_DEPTH_M`]), below which no lake holds enough water to swim in at all.
pub const MIN_LAKE_DEPTH_M: f64 = crate::water::SWIM_DEPTH_M;

/// The deepest `water.lake_depth_m` a project may ask for, in metres: deeper than this a lake is a hole in the map, not
/// a lake.
pub const MAX_LAKE_DEPTH_M: f64 = 30.0;

/// How the water is built.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct WaterSettings {
    /// Whether the rivers, streams and lakes of OpenStreetMap are built: `true` by default. With `false` the build has no
    /// bed, no water, no culvert mouth and no bridge that only a waterway asks for, and nothing makes room for water.
    #[serde(default = "default_water_build", skip_serializing_if = "is_built")]
    pub build: bool,
    /// How far a lake's bed lies below its level, in metres: `1.5..=30`, 3 by default. The bed is dug inside the lake's
    /// outline and its shore runs down to it, at 1:5 for its first 5 m from the outline — which drop 1 m — and at 1:2
    /// from there, so a 3 m bed is reached 9 m inside and a lake with no place that far in has less than the depth a
    /// player swims in ([`crate::validate::Rule::LakeTooShallow`]).
    #[serde(default = "default_lake_depth_m")]
    pub lake_depth_m: f64,
}

fn default_water_build() -> bool {
    true
}

fn default_lake_depth_m() -> f64 {
    crate::water::DEFAULT_LAKE_DEPTH_M
}

impl Default for WaterSettings {
    fn default() -> Self {
        WaterSettings {
            build: default_water_build(),
            lake_depth_m: default_lake_depth_m(),
        }
    }
}

impl WaterSettings {
    fn is_default(&self) -> bool {
        *self == WaterSettings::default()
    }
}

/// How the terrain is fitted to the roads.
#[derive(Serialize, Deserialize, Debug, Clone, Default, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct RoadSettings {
    /// Which height solve the build uses.
    #[serde(default)]
    pub height_solve: HeightSolve,
}

impl RoadSettings {
    fn is_default(&self) -> bool {
        *self == RoadSettings::default()
    }
}

/// Which height solve the build uses to fit the terrain to the roads.
///
/// [`HeightSolve::Grid`] is experimental: it solves the heights of the terrain grid vertices around the roads as one
/// problem, so that what it returns is the terrain the game gets, but it is slower and uses more memory than the
/// per-joint solve. The findings of the build's rules say where a rule had to give way. The default may change once
/// the two solves have been measured and driven against each other; until then [`HeightSolve::Joints`] stays the
/// default.
#[derive(Serialize, Deserialize, Debug, Clone, Copy, Default, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum HeightSolve {
    /// Today's solve: a height per road joint, and the terrain shaped to the roads afterwards.
    #[default]
    Joints,
    /// The experimental grid solve: the heights of the terrain vertices around the roads, solved as one problem
    /// (see [`crate::gridsolve`]).
    Grid,
}

impl HeightSolve {
    /// The name of the solve in the project file and in `build/report.json`: `"joints"` or `"grid"`.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            HeightSolve::Joints => "joints",
            HeightSolve::Grid => "grid",
        }
    }
}

/// The grass line of a project that does not set one, in real metres. Measured with ESA `WorldCover` around
/// Berchtesgaden: 27 % of the ground is bare at 1900 to 2100 m, 58 % at 2100 to 2300 m, 87 % at 2300 to 2500 m.
pub const DEFAULT_GRASS_LINE_M: f64 = 2100.0;

/// The width of the soft band between two ground classes of a project that does not set one, in map metres.
pub const DEFAULT_EDGE_M: f64 = 8.0;

/// The widths [`GroundSettings::edge_m`] accepts, in map metres: 0 is a hard edge, 32 the widest band the grid
/// stores (it clamps to 31.875 m, its finest step).
pub const EDGE_M: RangeInclusive<f64> = 0.0..=32.0;

/// How the ground is decided where neither OpenStreetMap nor the land cover says anything: from the height, and
/// from the slope for rock. Both lines are real metres; the map height they are compared with is the real height
/// times [`Scale::height`].
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct GroundSettings {
    /// Real altitude above which snow covers the ground; `None` is the snow line of the climate
    /// ([`Climate::snow_line_m`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub snow_line_m: Option<f64>,
    /// Real altitude above which bare ground takes over from grass.
    #[serde(default = "default_grass_line_m")]
    pub grass_line_m: f64,
    /// Width of the soft band between two ground classes, in map metres: how far a class fades into its
    /// neighbour. 0 is a hard edge. Paths and road beds are always hard.
    #[serde(default = "default_edge_m")]
    pub edge_m: f64,
}

fn default_grass_line_m() -> f64 {
    DEFAULT_GRASS_LINE_M
}

fn default_edge_m() -> f64 {
    DEFAULT_EDGE_M
}

impl Default for GroundSettings {
    fn default() -> Self {
        GroundSettings {
            snow_line_m: None,
            grass_line_m: DEFAULT_GRASS_LINE_M,
            edge_m: DEFAULT_EDGE_M,
        }
    }
}

impl GroundSettings {
    /// The snow line in real metres: the project's own, or else the default of `climate`.
    #[must_use]
    pub fn snow_line(&self, climate: Climate) -> f64 {
        self.snow_line_m.unwrap_or_else(|| climate.snow_line_m())
    }

    fn is_default(&self) -> bool {
        *self == GroundSettings::default()
    }
}

/// The brightness factor applied to imagery when a project does not set one.
pub const DEFAULT_BRIGHTNESS: f64 = 1.3;

/// How imagery is drawn into the satellite images.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct ImagerySettings {
    /// Factor on the image colours, `0.25..=4`. Satellite images are dark for a terrain.
    #[serde(default = "default_brightness")]
    pub brightness: f64,
}

fn default_brightness() -> f64 {
    DEFAULT_BRIGHTNESS
}

impl Default for ImagerySettings {
    fn default() -> Self {
        ImagerySettings {
            brightness: DEFAULT_BRIGHTNESS,
        }
    }
}

impl ImagerySettings {
    fn is_default(&self) -> bool {
        *self == ImagerySettings::default()
    }
}

/// One imagery GeoTIFF of the project and the terms it comes with.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct ImageryFile {
    /// The file, relative to the project directory.
    pub path: PathBuf,
    /// The credit line the source asks for; it is written into the finished map.
    pub attribution: String,
    /// The licence in words, for example `CC BY 4.0`.
    pub licence: String,
    /// The licence does not allow commercial use; the finished map says so.
    #[serde(default)]
    pub non_commercial: bool,
}

/// One tree cover GeoTIFF of the project and the terms it comes with: one 8-bit band in EPSG:4326, 0 to 100 percent
/// of the ground under crowns, everything above 100 is no measurement ([`crate::treecover`]).
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct TreeCoverFile {
    /// The file, relative to the project directory.
    pub path: PathBuf,
    /// The credit line the source asks for.
    pub attribution: String,
    /// The licence in words, for example `CC BY 4.0`.
    pub licence: String,
    /// The licence does not allow commercial use.
    #[serde(default)]
    pub non_commercial: bool,
    /// The data also counts growth under 5 m: where it measures, no belt is assumed.
    #[serde(default)]
    pub low_growth: bool,
}

/// A square real-world area.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Area {
    /// Centre latitude in degrees (WGS84).
    pub center_lat: f64,
    /// Centre longitude in degrees (WGS84).
    pub center_lon: f64,
    /// Side length of the square in real metres.
    pub real_extent_m: f64,
}

/// Scale factors.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Scale {
    /// Map metres per real metre, `0 < horizontal <= 1`.
    pub horizontal: f64,
    /// Height multiplier, `0 < height <= 2`.
    pub height: f64,
}

/// Terrain cells per land cell. The game client needs 8 (Livonia and Chernarus have it): with fewer it
/// overflows a fixed 128-height buffer while it builds the land segments and crashes.
pub const LAND_RATIO: u32 = 8;

/// The shortest terrain cell, in metres, that the game client renders. A surface tile is 8 land cells of
/// [`LAND_RATIO`] terrain cells; the client takes the tile as its land segment only when the tile is 256 to
/// 1024 m long, and otherwise picks a segment from the view distance (two tiles at the default view of
/// 10 km). Such a segment has a terrain level more than the land cell can hold, the client never creates its
/// texture and crashes a few seconds after it enters the world (measured on 1.30, see
/// `docs/research/2026-11-05-reference-terrains.md`).
pub const MIN_TERRAIN_CELL_M: f64 = 4.0;
/// The longest terrain cell, in metres, for the same reason (tiles of at most 1024 m).
pub const MAX_TERRAIN_CELL_M: f64 = 16.0;

/// Grid sizes.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Grid {
    /// Heightmap vertices per side (power of two, 256..=8192).
    pub terrain_size: u32,
    /// Land (material) grid cells per side: always `terrain_size / LAND_RATIO`, as on Livonia.
    pub land_size: u32,
}

/// Input data files.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Sources {
    /// DEM GeoTIFF files, relative to the project directory.
    pub dem: Vec<PathBuf>,
    /// ESA `WorldCover` GeoTIFF files (land cover classes), relative to the project directory.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub land_cover: Vec<PathBuf>,
    /// OpenStreetMap `.osm.pbf` extracts, relative to the project directory.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub osm: Vec<PathBuf>,
    /// Satellite or aerial images (GeoTIFF) with their licences, in priority order.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub imagery: Vec<ImageryFile>,
    /// Tree cover density files (GeoTIFF) with their licences, in priority order.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tree_cover: Vec<TreeCoverFile>,
}

/// Errors loading, validating or saving a project.
#[derive(Debug, thiserror::Error)]
pub enum ProjectError {
    /// Reading or writing the file failed.
    #[error("{path}: {source}")]
    Io {
        /// The file concerned.
        path: PathBuf,
        /// The underlying error.
        source: std::io::Error,
    },
    /// The file is not valid TOML for a project.
    #[error("cannot parse project file: {0}")]
    Parse(#[from] toml::de::Error),
    /// The project cannot be written as TOML.
    #[error("cannot serialise project: {0}")]
    Serialize(#[from] toml::ser::Error),
    /// A field is out of range; the message names it.
    #[error("invalid project: {0}")]
    Invalid(String),
}

impl ProjectError {
    fn io(path: &Path, source: std::io::Error) -> Self {
        Self::Io {
            path: path.to_path_buf(),
            source,
        }
    }
}

/// Gives the temporary file (private by default) the mode of the file it replaces, or an ordinary mode for a new one.
#[cfg(unix)]
fn keep_file_mode(tmp: &std::fs::File, path: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    let permissions = match std::fs::metadata(path) {
        Ok(old) => old.permissions(),
        Err(_) => std::fs::Permissions::from_mode(0o644), // no old file: nothing to keep
    };
    tmp.set_permissions(permissions)
}

#[cfg(not(unix))]
fn keep_file_mode(_tmp: &std::fs::File, _path: &Path) -> std::io::Result<()> {
    Ok(())
}

/// The terrain sizes a project may have, smallest first.
const TERRAIN_SIZES: [u32; 6] = [256, 512, 1024, 2048, 4096, 8192];

/// The largest terrain size whose cells on a map of `map_m` metres are at least [`MIN_TERRAIN_CELL_M`]
/// long; 256 for maps too small for any.
#[must_use]
pub fn finest_game_grid(map_m: f64) -> u32 {
    TERRAIN_SIZES
        .into_iter()
        .rev()
        .find(|&n| map_m / f64::from(n) >= MIN_TERRAIN_CELL_M)
        .unwrap_or(256)
}

pub(crate) fn invalid<T>(msg: impl Into<String>) -> Result<T, ProjectError> {
    Err(ProjectError::Invalid(msg.into()))
}

fn is_world_ident(s: &str) -> bool {
    let mut chars = s.chars();
    chars.next().is_some_and(|c| c.is_ascii_lowercase())
        && chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
}

impl Project {
    /// Whether the densities of the plants, the random forest objects and the rocks are all 0: the map gets none of
    /// them, only the hunting stands and feeding places that OpenStreetMap maps.
    #[must_use]
    pub fn plants_nothing(&self) -> bool {
        self.vegetation.density <= 0.0
            && self.rocks.density <= 0.0
            && self
                .forest_objects
                .densities()
                .iter()
                .all(|&(_, density)| density <= 0.0)
    }

    /// A project with the default scale and grid and no DEM files.
    #[must_use]
    pub fn new(name: &str, center_lat: f64, center_lon: f64, real_extent_m: f64) -> Project {
        Project {
            name: name.to_string(),
            world: world_ident(name),
            climate: Climate::default(),
            area: Area {
                center_lat,
                center_lon,
                real_extent_m,
            },
            scale: Scale {
                horizontal: 0.5,
                height: 0.5,
            },
            grid: {
                let terrain_size = finest_game_grid(real_extent_m * 0.5);
                Grid {
                    terrain_size,
                    land_size: terrain_size / LAND_RATIO,
                }
            },
            sources: Sources {
                dem: Vec::new(),
                land_cover: Vec::new(),
                osm: Vec::new(),
                imagery: Vec::new(),
                tree_cover: Vec::new(),
            },
            imagery: ImagerySettings::default(),
            roads: RoadSettings::default(),
            rail: RailSettings::default(),
            water: WaterSettings::default(),
            ground: GroundSettings::default(),
            weather: None,
            vegetation: VegetationSettings::default(),
            fills: Vec::new(),
            forest_objects: ForestObjectSettings::default(),
            crosses: CrossSettings::default(),
            rocks: RockSettings::default(),
            buildings: BuildingSettings::default(),
            mods: Vec::new(),
        }
    }

    /// Reads `<dir>/naves.toml` and validates it.
    ///
    /// # Errors
    ///
    /// [`ProjectError::Io`] if the file cannot be read, otherwise as [`Project::parse`].
    pub fn load(dir: &Path) -> Result<Project, ProjectError> {
        let path = dir.join(PROJECT_FILE);
        let text = std::fs::read_to_string(&path).map_err(|e| ProjectError::io(&path, e))?;
        Project::parse(&text)
    }

    /// Parses and validates project TOML.
    ///
    /// # Errors
    ///
    /// [`ProjectError::Parse`] for malformed input, [`ProjectError::Invalid`] (naming the field)
    /// for out-of-range values.
    pub fn parse(toml: &str) -> Result<Project, ProjectError> {
        let project: Project = toml::from_str(toml)?;
        project.validate()?;
        Ok(project)
    }

    /// Writes `<dir>/naves.toml` atomically (temporary file in `dir`, then rename).
    ///
    /// # Errors
    ///
    /// [`ProjectError::Invalid`] if the project does not validate, [`ProjectError::Io`] if writing
    /// fails.
    pub fn save(&self, dir: &Path) -> Result<(), ProjectError> {
        self.validate()?;
        let text = toml::to_string_pretty(self)?;
        let path = dir.join(PROJECT_FILE);
        let mut tmp = tempfile::Builder::new()
            .prefix(".naves-")
            .suffix(".tmp")
            .tempfile_in(dir)
            .map_err(|e| ProjectError::io(dir, e))?;
        tmp.write_all(text.as_bytes())
            .and_then(|()| tmp.flush())
            .and_then(|()| keep_file_mode(tmp.as_file(), &path))
            .and_then(|()| tmp.as_file().sync_all())
            .map_err(|e| ProjectError::io(tmp.path(), e))?;
        tmp.persist(&path)
            .map_err(|e| ProjectError::io(&path, e.error))?;
        Ok(())
    }

    /// Side length of the map in metres: `real_extent_m * scale.horizontal`.
    #[must_use]
    pub fn map_size_m(&self) -> f64 {
        self.area.real_extent_m * self.scale.horizontal
    }

    /// Distance between heightmap vertices in metres.
    #[must_use]
    pub fn terrain_cell_m(&self) -> f64 {
        self.map_size_m() / f64::from(self.grid.terrain_size)
    }

    /// Checks that the game client can show a world of this map size and grid: its terrain cells must be
    /// [`MIN_TERRAIN_CELL_M`] to [`MAX_TERRAIN_CELL_M`] long. This is not part of [`Project::parse`], so
    /// that a project can be edited into shape; `naves build` refuses a world that fails it.
    ///
    /// # Errors
    ///
    /// [`ProjectError::Invalid`] with the cell length and a terrain size or map size that works.
    pub fn check_game_grid(&self) -> Result<(), ProjectError> {
        let cell = self.terrain_cell_m();
        if (MIN_TERRAIN_CELL_M..=MAX_TERRAIN_CELL_M).contains(&cell) {
            return Ok(());
        }
        let map = self.map_size_m();
        let size = self.grid.terrain_size;
        let fits =
            |n: u32| (MIN_TERRAIN_CELL_M..=MAX_TERRAIN_CELL_M).contains(&(map / f64::from(n)));
        let other = TERRAIN_SIZES.into_iter().rev().find(|&n| fits(n));
        let advice = match other {
            Some(n) => format!("use grid.terrain_size = {n} for this map, or "),
            None => String::new(),
        };
        let lo = MIN_TERRAIN_CELL_M * f64::from(size);
        let hi = MAX_TERRAIN_CELL_M * f64::from(size);
        Err(ProjectError::Invalid(format!(
            "a map of {map:.0} m with grid.terrain_size = {size} has terrain cells of {cell:.3} m; the DayZ \
             client crashes unless they are {MIN_TERRAIN_CELL_M} to {MAX_TERRAIN_CELL_M} m long (surface \
             tiles of 256 to 1024 m): {advice}make the map {lo:.0} to {hi:.0} m wide (area.real_extent_m \
             times scale.horizontal)"
        )))
    }

    /// A copy of the project with the field at the dotted `path` (for example `scale.height`) set to
    /// `value`, validated like [`Project::parse`]. Only existing fields can be set. This is the entry
    /// point for `project_set` requests of the MCP server, so `path` and `value` are untrusted.
    ///
    /// # Errors
    ///
    /// [`ProjectError::Invalid`] naming the path for an unknown field, a value of the wrong type or an
    /// out-of-range value.
    pub fn with_value(
        &self,
        path: &str,
        value: serde_json::Value,
    ) -> Result<Project, ProjectError> {
        let bad = |why: &str| ProjectError::Invalid(format!("{path}: {why}"));
        let mut document = serde_json::to_value(self).map_err(|e| bad(&e.to_string()))?;
        // Fields that are left out of the file while empty or default can be set all the same.
        if let Some(root) = document.as_object_mut() {
            root.entry("mods").or_insert_with(|| serde_json::json!([]));
            root.entry("imagery")
                .or_insert_with(|| serde_json::json!({ "brightness": DEFAULT_BRIGHTNESS }));
            root.entry("roads")
                .or_insert_with(|| serde_json::json!({ "height_solve": HeightSolve::Joints }));
            root.entry("rail")
                .or_insert_with(|| serde_json::json!({ "max_grade": DEFAULT_RAIL_MAX_GRADE }));
            if let Some(rail) = root.get_mut("rail").and_then(|r| r.as_object_mut()) {
                rail.entry("build")
                    .or_insert_with(|| serde_json::json!(true));
            }
            root.entry("water").or_insert_with(
                || serde_json::json!({ "lake_depth_m": crate::water::DEFAULT_LAKE_DEPTH_M }),
            );
            if let Some(water) = root.get_mut("water").and_then(|w| w.as_object_mut()) {
                water
                    .entry("build")
                    .or_insert_with(|| serde_json::json!(true));
            }
            // the crosses are built unless the project says otherwise, and their section leaves `build` out while it
            // is true: setting it on a project whose file has none has to find the field
            root.entry("crosses")
                .or_insert_with(|| serde_json::json!({ "build": true }));
            root.entry("climate")
                .or_insert_with(|| serde_json::json!(Climate::Temperate));
            root.entry("ground").or_insert_with(|| {
                serde_json::json!({
                    "snow_line_m": serde_json::Value::Null,
                    "grass_line_m": DEFAULT_GRASS_LINE_M,
                    "edge_m": DEFAULT_EDGE_M,
                })
            });
            for (key, defaults) in [
                (
                    "forest_objects",
                    serde_json::to_value(ForestObjectSettings::default()),
                ),
                ("rocks", serde_json::to_value(RockSettings::default())),
                (
                    "buildings",
                    serde_json::to_value(BuildingSettings::default()),
                ),
            ] {
                let defaults = defaults.map_err(|e| bad(&e.to_string()))?;
                root.entry(key).or_insert(defaults);
            }
            // A map has no weather table until one is set or fetched: an entry here would give a map that never
            // asked for one a weather of its own, and change what the mission script does.
            if path == "weather" || path.starts_with("weather.") {
                root.entry("weather").or_insert_with(|| {
                    serde_json::json!({
                        "min_temp_c": DEFAULT_MIN_TEMP_C,
                        "max_temp_c": DEFAULT_MAX_TEMP_C,
                    })
                });
            }
            if let Some(sources) = root.get_mut("sources").and_then(|s| s.as_object_mut()) {
                for key in ["land_cover", "osm", "imagery", "tree_cover"] {
                    sources.entry(key).or_insert_with(|| serde_json::json!([]));
                }
            }
        }
        let mut node = &mut document;
        let mut keys = path.split('.').peekable();
        if path.is_empty() {
            return Err(bad("empty path"));
        }
        while let Some(key) = keys.next() {
            let serde_json::Value::Object(map) = node else {
                return Err(bad("not a section of the project"));
            };
            let Some(next) = map.get_mut(key) else {
                return Err(bad(&format!("unknown field {key:?}")));
            };
            if keys.peek().is_none() {
                if next.is_object() != value.is_object() {
                    return Err(bad("a whole section cannot be replaced by a single value"));
                }
                *next = value;
                break;
            }
            node = next;
        }
        let mut project: Project =
            serde_json::from_value(document).map_err(|e| bad(&e.to_string()))?;
        if path == "grid.terrain_size" {
            // the land grid is not a free choice, it follows the terrain grid
            project.grid.land_size = project.grid.terrain_size / LAND_RATIO;
        }
        project.validate()?;
        Ok(project)
    }

    fn validate(&self) -> Result<(), ProjectError> {
        let g = &self.grid;
        if !(256..=8192).contains(&g.terrain_size) || !g.terrain_size.is_power_of_two() {
            return invalid("grid.terrain_size must be a power of two in 256..=8192");
        }
        if g.land_size.checked_mul(LAND_RATIO) != Some(g.terrain_size) {
            return Err(ProjectError::Invalid(format!(
                "grid.land_size must be grid.terrain_size / {LAND_RATIO} (DayZ needs {LAND_RATIO} terrain cells per \
                 land cell); for terrain_size = {} use land_size = {}",
                g.terrain_size,
                g.terrain_size / LAND_RATIO
            )));
        }
        let s = &self.scale;
        if !(s.horizontal > 0.0 && s.horizontal <= 1.0) {
            return invalid("scale.horizontal must be in (0, 1]");
        }
        if !(s.height > 0.0 && s.height <= 2.0) {
            return invalid("scale.height must be in (0, 2]");
        }
        if !is_world_ident(&self.world) {
            return invalid("world must match ^[a-z][a-z0-9_]*$");
        }
        let a = &self.area;
        if !(-90.0..=90.0).contains(&a.center_lat) {
            return invalid("area.center_lat must be in -90..=90");
        }
        if !(-180.0..=180.0).contains(&a.center_lon) {
            return invalid("area.center_lon must be in -180..=180");
        }
        if !(a.real_extent_m.is_finite() && a.real_extent_m > 0.0) {
            return invalid("area.real_extent_m must be positive and finite");
        }
        let src = &self.sources;
        for (name, list) in [
            ("dem", &src.dem),
            ("land_cover", &src.land_cover),
            ("osm", &src.osm),
        ] {
            for p in list {
                check_inside_project(name, p)?;
            }
        }
        for file in &src.imagery {
            check_inside_project("imagery", &file.path)?;
            file.validate()?;
        }
        for file in &src.tree_cover {
            check_inside_project("tree_cover", &file.path)?;
            file.validate()?;
        }
        let ground = &self.ground;
        if !(ground.grass_line_m.is_finite() && ground.grass_line_m > 0.0) {
            return invalid("ground.grass_line_m must be positive and finite");
        }
        if let Some(snow) = ground.snow_line_m
            && !(snow.is_finite() && snow > 0.0)
        {
            return invalid("ground.snow_line_m must be positive and finite");
        }
        if !EDGE_M.contains(&ground.edge_m) {
            return invalid("ground.edge_m must be between 0 and 32");
        }
        let b = self.imagery.brightness;
        if !(b.is_finite() && (0.25..=4.0).contains(&b)) {
            return invalid("imagery.brightness must be in 0.25..=4");
        }
        let rail_grade = self.rail.max_grade;
        if !(rail_grade.is_finite()
            && (MIN_RAIL_MAX_GRADE..=MAX_RAIL_MAX_GRADE).contains(&rail_grade))
        {
            return invalid("rail.max_grade must be in 0.005..=0.10 (rise over run)");
        }
        let lake_depth = self.water.lake_depth_m;
        if !(lake_depth.is_finite() && (MIN_LAKE_DEPTH_M..=MAX_LAKE_DEPTH_M).contains(&lake_depth))
        {
            return invalid("water.lake_depth_m must be in 1.5..=30 (metres)");
        }
        if let Some(weather) = &self.weather {
            weather.validate()?;
        }
        validate_vegetation(&self.vegetation)?;
        validate_fills(&self.fills)?;
        self.forest_objects.validate()?;
        self.rocks.validate()?;
        self.buildings.validate()?;
        validate_mods(&self.mods)?;
        Ok(())
    }
}

/// Checks the numbers of `[vegetation]` and its bands.
fn validate_vegetation(vegetation: &VegetationSettings) -> Result<(), ProjectError> {
    if i64::try_from(vegetation.seed).is_err() {
        return invalid("vegetation.seed must be at most 9223372036854775807");
    }
    if !VEGETATION_DENSITY.contains(&vegetation.density) {
        return invalid("vegetation.density must be between 0 and 4");
    }
    if !(0.0..=1.0).contains(&vegetation.density_variation) {
        return invalid("vegetation.density_variation must be between 0 and 1");
    }
    let (shallow, deep) = vegetation.belt_pine_sink_m;
    if !(shallow >= 0.0 && shallow <= deep && deep <= BELT_PINE_SINK_MAX_M) {
        return invalid(
            "vegetation.belt_pine_sink_m must be two numbers 0 <= smallest <= largest <= 20",
        );
    }
    let (low, high) = vegetation.belt_pine_scale;
    if !(low > 0.0 && low <= high && high <= 10.0) {
        return invalid(
            "vegetation.belt_pine_scale must be two numbers 0 < smallest <= largest <= 10",
        );
    }
    validate_bands(&vegetation.bands)
}

/// Checks `[[vegetation.band]]`: every band has trees, heights ascend (a band may lie at or below 0 m, for a map below sea level), numbers are finite and shares are not negative.
fn validate_bands(bands: &[BandSetting]) -> Result<(), ProjectError> {
    let mut last = f64::NEG_INFINITY;
    for (index, band) in bands.iter().enumerate() {
        let number = index + 1;
        if !(band.below_m.is_finite() && band.below_m > last) {
            return invalid(format!(
                "vegetation.band {number}: below_m must be finite and above the one before it"
            ));
        }
        last = band.below_m;
        if !(0.0..=1.0).contains(&band.broadleaved) {
            return invalid(format!(
                "vegetation.band {number}: broadleaved must be between 0 and 1"
            ));
        }
        if !(0.0..=1.0).contains(&band.density) {
            return invalid(format!(
                "vegetation.band {number}: density must be between 0 and 1"
            ));
        }
        let any_share = |m: &BTreeMap<String, f64>| m.values().any(|v| *v > 0.0);
        if !any_share(&band.trees) && !any_share(&band.bushes) {
            return invalid(format!(
                "vegetation.band {number}: a band needs trees or bushes with a share above 0 (a band with trees only \
                 is a forest, one with bushes only is a belt of dwarf pines; a band with neither would place trees of \
                 any species; above the last band nothing grows)"
            ));
        }
        for (what, shares) in [("trees", &band.trees), ("bushes", &band.bushes)] {
            if shares.keys().any(|name| name.trim().is_empty()) {
                return invalid(format!(
                    "vegetation.band {number}: a species in {what} has no name"
                ));
            }
            if shares.values().any(|v| !(v.is_finite() && *v >= 0.0)) {
                return invalid(format!(
                    "vegetation.band {number}: the shares in {what} must be finite and not negative"
                ));
            }
        }
    }
    Ok(())
}

/// Checks `[[fill]]`: a known preset, finite numbers in range, and every preset at most once.
fn validate_fills(fills: &[FillSetting]) -> Result<(), ProjectError> {
    for (index, fill) in fills.iter().enumerate() {
        let number = index + 1;
        if !crate::vegetation::fills::PRESET_IDS.contains(&fill.id.as_str()) {
            return invalid(format!(
                "fill {number}: id \"{}\" is not a preset (one of {})",
                fill.id,
                crate::vegetation::fills::PRESET_IDS.join(", ")
            ));
        }
        if fills.iter().take(index).any(|other| other.id == fill.id) {
            return invalid(format!(
                "fill {number}: the preset {} is replaced twice",
                fill.id
            ));
        }
        if !(fill.spacing_m.is_finite() && (0.5..=1000.0).contains(&fill.spacing_m)) {
            return invalid(format!(
                "fill {number}: spacing_m must be between 0.5 and 1000"
            ));
        }
        if !(fill.density_per_ha.is_finite() && (0.0..=1.0e6).contains(&fill.density_per_ha)) {
            return invalid(format!(
                "fill {number}: density_per_ha must be between 0 and 1000000"
            ));
        }
        for (name, degrees) in [
            ("max_slope_deg", fill.max_slope_deg),
            ("half_density_from_deg", fill.half_density_from_deg),
            ("tilt_deg", fill.tilt_deg),
        ] {
            if !(degrees.is_finite() && (0.0..=90.0).contains(&degrees)) {
                return invalid(format!("fill {number}: {name} must be between 0 and 90"));
            }
        }
        let (low, high) = fill.scale;
        if !(low.is_finite() && high.is_finite() && 0.0 < low && low <= high && high <= 10.0) {
            return invalid(format!(
                "fill {number}: scale must be two numbers 0 < smallest <= largest <= 10"
            ));
        }
        for (model, weight) in &fill.models {
            if model.trim().is_empty() || model.chars().any(char::is_control) {
                return invalid(format!(
                    "fill {number}: a model name is empty or has control characters"
                ));
            }
            if !(weight.is_finite() && *weight >= 0.0) {
                return invalid(format!(
                    "fill {number}: the weights of the models must be finite and not negative"
                ));
            }
        }
    }
    Ok(())
}

/// The longest credit line; it ends up in `mod.cpp` and `ATTRIBUTION.txt`.
const MAX_ATTRIBUTION_CHARS: usize = 500;

impl ImageryFile {
    fn validate(&self) -> Result<(), ProjectError> {
        check_terms(
            "imagery",
            &self.path,
            &self.attribution,
            &self.licence,
            self.non_commercial,
        )
    }
}

impl TreeCoverFile {
    fn validate(&self) -> Result<(), ProjectError> {
        check_terms(
            "tree_cover",
            &self.path,
            &self.attribution,
            &self.licence,
            self.non_commercial,
        )
    }
}

/// The credit and licence rules of a file of `sources.<name>`.
fn check_terms(
    name: &str,
    path: &Path,
    attribution: &str,
    licence: &str,
    non_commercial: bool,
) -> Result<(), ProjectError> {
    let one_line = |field: &str, text: &str| -> Result<(), ProjectError> {
        if text.trim().is_empty() {
            return invalid(format!("sources.{name} {field} must not be empty"));
        }
        if text.chars().any(char::is_control) {
            return invalid(format!(
                "sources.{name} {field} must be one line without control characters"
            ));
        }
        if text.chars().count() > MAX_ATTRIBUTION_CHARS {
            return invalid(format!(
                "sources.{name} {field} is longer than {MAX_ATTRIBUTION_CHARS} characters"
            ));
        }
        Ok(())
    };
    one_line("attribution", attribution)?;
    one_line("licence", licence)?;
    let says_nc = licence
        .split(|c: char| !c.is_alphanumeric())
        .any(|token| token.eq_ignore_ascii_case("nc"));
    if says_nc && !non_commercial {
        return invalid(format!(
            "sources.{name} non_commercial must be true for {}: its licence {licence:?} says NC",
            path.display()
        ));
    }
    Ok(())
}

fn check_inside_project(name: &str, p: &Path) -> Result<(), ProjectError> {
    // A rooted path ("/etc/x") is not absolute on Windows (no drive), so check the root too.
    let escapes = p.is_absolute()
        || p.has_root()
        || p.components().any(|c| {
            matches!(
                c,
                Component::ParentDir | Component::Prefix(_) | Component::RootDir
            )
        });
    if escapes || p.as_os_str().is_empty() {
        return invalid(format!(
            "sources.{name} entries must be relative paths inside the project"
        ));
    }
    Ok(())
}
