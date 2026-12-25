// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Rocks (design `docs/superpowers/specs/2026-12-24-forest-objects-design.md`, 5.8): how many, where and how deep.
//! [`big_rocks`] places the big ones, before the trees; [`stones`] places the small ones, between the trunks;
//! [`apply_rock_edits`] applies the user's edits. The build of a map calls them when [`ROCKS_ENABLED`] is on.

mod amount;
mod edits;
mod place;
mod report;

use std::sync::OnceLock;

use crate::forestry::ForestryInput;
use crate::objects::ObjectId;
use crate::seat::{ModelBox, Seat};
use crate::vegetation::bands::Wander;

pub use amount::{NaturalGrass, RockGround, amount, ground_at, patch_factor, table};
pub use edits::{
    EditedRocks, apply_rock_edits, big_rock_shapes, is_big_rock, under_replaced_stones,
};
pub use place::{big_rocks, stones};
pub use report::{GroundCounts, RockReport, rock_report};

/// The rock model of the game path `path` (any case, `/` or `\`), if it is one of the stones or big rocks.
#[must_use]
pub fn rock_model(path: &str) -> Option<&'static RockModel> {
    let key = path.to_ascii_lowercase().replace('/', "\\");
    STONE_MODELS
        .iter()
        .chain(&BIG_ROCK_MODELS)
        .find(|m| m.path == key)
}

/// The preset of the ids of rocks, as in `rock/stone:3:4/0`.
pub const ROCK_PRESET: &str = "rock";

/// Whether the rock stage runs in a build. On since 2026-12-25 (maintainer decision); it needs the vegetation
/// stage.
pub const ROCKS_ENABLED: bool = true;

/// Everything the rock stage reads.
pub struct RockInput<'a> {
    /// What the forest object stage reads too; its surroundings already hold the forest objects.
    pub ground: &'a ForestryInput<'a>,
    /// How the tree line of the map wanders.
    pub wander: Wander,
    /// Where the grass is natural, for the ground above the tree line.
    natural_grass: Option<&'a NaturalGrass>,
    /// The real height of the lowest forest, found once.
    lowest_forest_m: OnceLock<f64>,
}

impl<'a> RockInput<'a> {
    /// The input of the map of `ground`, with the tree line of `wander`.
    #[must_use]
    pub fn new(ground: &'a ForestryInput<'a>, wander: Wander) -> RockInput<'a> {
        RockInput {
            ground,
            wander,
            natural_grass: None,
            lowest_forest_m: OnceLock::new(),
        }
    }
}

impl<'a> RockInput<'a> {
    /// The same input, with the natural grass of the map.
    #[must_use]
    pub fn with_natural_grass(mut self, grass: &'a NaturalGrass) -> RockInput<'a> {
        self.natural_grass = Some(grass);
        self
    }
}

/// How a rock looks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Look {
    /// A stone with moss.
    Mossy,
    /// A bare stone.
    Bare,
    /// Covered with snow.
    Snow,
    /// A grey big rock.
    Grey,
    /// A bright big rock.
    Bright,
}

/// A model of a rock.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RockModel {
    /// The game path of the model, lower case, with `\`.
    pub path: &'static str,
    /// Its box around the author's zero.
    pub shape: ModelBox,
    /// How deep the zero lies under the ground at scale 1.
    pub zero_sink_m: f64,
    /// How it looks.
    pub look: Look,
    /// The steepest ground it is put on, degrees: its mesh stands clear of a steeper one.
    pub steepest_deg: f32,
    /// The greatest scale it is placed at.
    pub greatest_scale: f64,
    /// Of the bright set, for a map of limestone: the grey bare stones, the wall rocks, and the brown rocks under
    /// snow.
    pub bright: bool,
}

/// One rock of the map.
#[derive(Debug, Clone, PartialEq)]
pub struct Rock {
    /// Its identity: the kind, the tile and its number in the tile.
    pub id: ObjectId,
    /// Its model.
    pub model: &'static RockModel,
    /// Where the author's zero is, in map metres.
    pub at: (f64, f64),
    /// Rotation in radians clockwise from north.
    pub yaw: f64,
    /// The factor on the size of the model.
    pub scale: f64,
    /// Height, lean and buried depth.
    pub seat: Seat,
}

const fn model(
    path: &'static str,
    min: [f64; 3],
    max: [f64; 3],
    zero_sink_m: f64,
    look: Look,
) -> RockModel {
    RockModel {
        path,
        shape: ModelBox { min, max },
        zero_sink_m,
        look,
        steepest_deg: 45.0,
        greatest_scale: 1.3,
        bright: false,
    }
}

/// `model` of the bright set.
const fn bright(mut model: RockModel) -> RockModel {
    model.bright = true;
    model
}

/// `model` at a scale of at most `scale`.
const fn at_most(mut model: RockModel, scale: f64) -> RockModel {
    model.greatest_scale = scale;
    model
}

/// `model` on ground of at most `degrees`.
const fn up_to(mut model: RockModel, degrees: f32) -> RockModel {
    model.steepest_deg = degrees;
    model
}

/// The greatest slope of `stone8`: on a steeper one an end of its mesh stands more than 0.15 m clear of the
/// ground at scale 1.
const STONE8_DEG: f32 = 22.0;

/// The stones, 1 to 4 m, their boxes measured on the installed game.
pub static STONE_MODELS: [RockModel; 20] = [
    model(
        "dz\\rocks_bliss\\stone6_moss.p3d",
        [-0.516, -0.236, -0.734],
        [0.514, 0.496, 0.734],
        0.0,
        Look::Mossy,
    ),
    model(
        "dz\\rocks_bliss\\stone7_moss.p3d",
        [-0.552, -0.182, -0.506],
        [0.505, 0.420, 0.470],
        0.0,
        Look::Mossy,
    ),
    up_to(
        model(
            "dz\\rocks_bliss\\stone8_moss.p3d",
            [-0.794, -0.311, -1.019],
            [0.645, 0.589, 1.038],
            0.0,
            Look::Mossy,
        ),
        STONE8_DEG,
    ),
    model(
        "dz\\rocks_bliss\\stone9_moss.p3d",
        [-1.821, -0.303, -0.746],
        [1.315, 0.680, 0.534],
        0.0,
        Look::Mossy,
    ),
    model(
        "dz\\rocks_bliss\\stone10_moss.p3d",
        [-0.962, -0.459, -0.809],
        [0.962, 1.486, 0.809],
        0.0,
        Look::Mossy,
    ),
    model(
        "dz\\rocks\\stone1.p3d",
        [-1.151, -0.719, -1.032],
        [1.699, 1.350, 2.160],
        0.0,
        Look::Bare,
    ),
    model(
        "dz\\rocks\\stone2.p3d",
        [-1.483, -1.177, -1.810],
        [2.275, 1.521, 1.928],
        0.0,
        Look::Bare,
    ),
    model(
        "dz\\rocks\\stone3.p3d",
        [-0.841, -0.681, -0.486],
        [0.920, 1.093, 1.254],
        0.0,
        Look::Bare,
    ),
    model(
        "dz\\rocks\\stone4.p3d",
        [-1.948, -0.830, -1.708],
        [1.948, 0.830, 1.688],
        0.0,
        Look::Bare,
    ),
    model(
        "dz\\rocks\\stone5.p3d",
        [-1.021, -0.525, -0.877],
        [0.549, 0.575, 0.599],
        0.0,
        Look::Bare,
    ),
    bright(model(
        "dz\\rocks_bliss\\stone6.p3d",
        [-0.516, -0.236, -0.734],
        [0.514, 0.496, 0.734],
        0.0,
        Look::Bare,
    )),
    bright(model(
        "dz\\rocks_bliss\\stone7.p3d",
        [-0.552, -0.182, -0.506],
        [0.505, 0.420, 0.470],
        0.0,
        Look::Bare,
    )),
    bright(up_to(
        model(
            "dz\\rocks_bliss\\stone8.p3d",
            [-0.794, -0.311, -1.019],
            [0.645, 0.589, 1.038],
            0.0,
            Look::Bare,
        ),
        STONE8_DEG,
    )),
    bright(model(
        "dz\\rocks_bliss\\stone9.p3d",
        [-1.821, -0.303, -0.746],
        [1.315, 0.680, 0.534],
        0.0,
        Look::Bare,
    )),
    bright(model(
        "dz\\rocks_bliss\\stone10.p3d",
        [-0.962, -0.459, -0.809],
        [0.962, 1.486, 0.809],
        0.0,
        Look::Bare,
    )),
    model(
        "dz\\rocks\\snow_rocks\\snow_stone1.p3d",
        [-1.151, -0.719, -1.032],
        [1.699, 1.350, 2.160],
        0.0,
        Look::Snow,
    ),
    model(
        "dz\\rocks\\snow_rocks\\snow_stone2.p3d",
        [-1.483, -1.177, -1.810],
        [2.275, 1.521, 1.928],
        0.0,
        Look::Snow,
    ),
    model(
        "dz\\rocks\\snow_rocks\\snow_stone3.p3d",
        [-0.841, -0.681, -0.486],
        [0.920, 1.093, 1.254],
        0.0,
        Look::Snow,
    ),
    model(
        "dz\\rocks\\snow_rocks\\snow_stone4.p3d",
        [-1.948, -0.830, -1.708],
        [1.948, 0.830, 1.688],
        0.0,
        Look::Snow,
    ),
    model(
        "dz\\rocks\\snow_rocks\\snow_stone5.p3d",
        [-1.021, -0.525, -0.877],
        [0.549, 0.575, 0.599],
        0.0,
        Look::Snow,
    ),
];

/// The big rocks, 8 to 20 m: grey, bright grey, and under snow a grey and a brown set (a bright map takes the brown
/// one there, as the bright models have no snow version). `rock_wallh4` and `rock_wallh6` are closed piles of
/// boulders made for cliff walls, whose sides lean out over their foot. They are sunk by the least that leaves no more
/// than about 0.5 m of overhang on flat ground, but never by so much that less than 2.5 m of the smallest one shows. The
/// height decides for both. The random extra depth ([`big_rocks`]) comes on top: with all of it about 1.9 m shows. `rock_wallh6` is 19.7 m long and is placed smaller.
pub static BIG_ROCK_MODELS: [RockModel; 14] = [
    model(
        "dz\\rocks\\rock_apart1.p3d",
        [-7.028, -1.524, -6.004],
        [5.760, 6.639, 7.735],
        1.8,
        Look::Grey,
    ),
    model(
        "dz\\rocks\\rock_apart2.p3d",
        [-4.757, -2.645, -4.215],
        [4.722, 2.228, 3.946],
        0.0,
        Look::Grey,
    ),
    model(
        "dz\\rocks\\rock_monolith3.p3d",
        [-6.382, -1.360, -4.988],
        [3.508, 4.028, 6.027],
        1.5,
        Look::Grey,
    ),
    model(
        "dz\\rocks\\rock_monolith4.p3d",
        [-4.363, -1.117, -4.988],
        [3.508, 4.028, 5.595],
        1.5,
        Look::Grey,
    ),
    bright(model(
        "dz\\rocks_bliss\\rock_wallh4.p3d",
        [-6.432, -3.681, -5.736],
        [6.962, 4.573, 7.544],
        1.0,
        Look::Bright,
    )),
    at_most(
        bright(model(
            "dz\\rocks_bliss\\rock_wallh6.p3d",
            [-9.849, -4.469, -7.730],
            [9.849, 4.469, 7.730],
            0.89,
            Look::Bright,
        )),
        0.9,
    ),
    model(
        "dz\\rocks\\snow_rocks\\snow_rock_apart1.p3d",
        [-7.028, -1.524, -6.004],
        [5.760, 6.639, 7.735],
        1.8,
        Look::Snow,
    ),
    model(
        "dz\\rocks\\snow_rocks\\snow_rock_apart2.p3d",
        [-4.757, -2.645, -4.215],
        [4.722, 2.228, 3.946],
        0.0,
        Look::Snow,
    ),
    model(
        "dz\\rocks\\snow_rocks\\snow_rock_monolith3.p3d",
        [-6.382, -1.360, -4.988],
        [3.508, 4.028, 6.027],
        1.5,
        Look::Snow,
    ),
    model(
        "dz\\rocks\\snow_rocks\\snow_rock_monolith4.p3d",
        [-4.363, -1.117, -4.988],
        [3.508, 4.028, 5.595],
        1.5,
        Look::Snow,
    ),
    bright(model(
        "dz\\rocks\\snow_rocks\\snow_rock_bright_apart1.p3d",
        [-7.028, -1.524, -6.004],
        [5.760, 6.639, 7.735],
        1.8,
        Look::Snow,
    )),
    bright(model(
        "dz\\rocks\\snow_rocks\\snow_rock_bright_apart2.p3d",
        [-4.757, -2.645, -4.215],
        [4.722, 2.228, 3.946],
        0.0,
        Look::Snow,
    )),
    bright(model(
        "dz\\rocks\\snow_rocks\\snow_rock_bright_monolith3.p3d",
        [-6.382, -1.360, -4.988],
        [3.508, 4.028, 6.027],
        1.5,
        Look::Snow,
    )),
    bright(model(
        "dz\\rocks\\snow_rocks\\snow_rock_bright_monolith4.p3d",
        [-4.363, -1.117, -4.988],
        [3.508, 4.028, 5.595],
        1.5,
        Look::Snow,
    )),
];
