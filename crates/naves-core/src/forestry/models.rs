// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The game's models of the forest objects, their boxes around the author's zero measured on the installed game
//! (design 3.2).

use crate::heightmap::Heightmap;
use crate::seat::{ModelBox, Seat, seat_leaning, seat_upright};

/// The most an anthill leans with the ground.
const ANTHILL_LEAN_DEG: f64 = 15.0;

/// What a model is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ObjectKind {
    /// A hunting stand.
    Stand,
    /// The big feeding shack.
    Shack,
    /// The small feeding rack.
    Rack,
    /// A wood pile.
    WoodPile,
    /// A beetle trap.
    Trap,
    /// An anthill.
    Anthill,
}

/// A model of a forest object.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ForestModel {
    /// The game path of the model, lower case, with `\`.
    pub path: &'static str,
    /// What it is.
    pub kind: ObjectKind,
    /// Its box around the author's zero.
    pub shape: ModelBox,
    /// The way the ladder points in model axes (x, z).
    pub ladder: Option<(f64, f64)>,
    /// The class with loot in `mapgroupproto.xml`.
    pub loot_class: Option<&'static str>,
}

/// All models of the forest objects.
pub static FOREST_MODELS: [ForestModel; 11] = [
    ForestModel {
        path: "dz\\structures\\residential\\misc\\misc_deerstand1.p3d",
        kind: ObjectKind::Stand,
        shape: ModelBox {
            min: [-2.308, -0.151, -1.298],
            max: [0.266, 7.057, 1.366],
        },
        ladder: Some((0.0, 1.0)),
        loot_class: Some("Land_Misc_DeerStand1"),
    },
    ForestModel {
        path: "dz\\structures\\residential\\misc\\misc_deerstand2.p3d",
        kind: ObjectKind::Stand,
        shape: ModelBox {
            min: [-2.348, -1.252, -1.816],
            max: [1.634, 6.087, 1.619],
        },
        ladder: Some((0.0, 1.0)),
        loot_class: Some("Land_Misc_DeerStand2"),
    },
    ForestModel {
        path: "dz\\structures\\residential\\misc\\misc_feedshack.p3d",
        kind: ObjectKind::Shack,
        shape: ModelBox {
            min: [-5.378, -0.933, -2.226],
            max: [2.244, 5.621, 2.227],
        },
        ladder: Some((-1.0, 0.0)),
        loot_class: Some("Land_Misc_FeedShack"),
    },
    ForestModel {
        path: "dz\\structures\\residential\\misc\\misc_feedrack.p3d",
        kind: ObjectKind::Rack,
        shape: ModelBox {
            min: [-0.944, -0.341, -0.769],
            max: [0.978, 1.859, 0.754],
        },
        ladder: None,
        loot_class: None,
    },
    ForestModel {
        path: "dz\\structures_bliss\\specific\\forest\\forest_beetletrap1.p3d",
        kind: ObjectKind::Trap,
        shape: ModelBox {
            min: [-0.057, -0.307, -0.320],
            max: [0.053, 1.307, 0.329],
        },
        ladder: None,
        loot_class: None,
    },
    ForestModel {
        path: "dz\\structures_bliss\\specific\\forest\\forest_beetletrap2.p3d",
        kind: ObjectKind::Trap,
        shape: ModelBox {
            min: [-0.067, -0.197, -0.535],
            max: [0.067, 1.397, 0.535],
        },
        ladder: None,
        loot_class: None,
    },
    ForestModel {
        path: "dz\\structures_bliss\\specific\\forest\\forest_beetletrap3.p3d",
        kind: ObjectKind::Trap,
        shape: ModelBox {
            min: [-0.288, -0.103, -1.102],
            max: [0.286, 1.803, 1.102],
        },
        ladder: None,
        loot_class: None,
    },
    ForestModel {
        path: "dz\\structures_bliss\\specific\\forest\\forest_anthill.p3d",
        kind: ObjectKind::Anthill,
        shape: ModelBox {
            min: [-1.422, -0.122, -1.405],
            max: [1.374, 0.990, 1.336],
        },
        ladder: None,
        loot_class: None,
    },
    ForestModel {
        path: "dz\\structures\\industrial\\misc\\misc_woodpile_forest1.p3d",
        kind: ObjectKind::WoodPile,
        shape: ModelBox {
            min: [-1.479, -0.017, -0.778],
            max: [1.243, 1.576, 1.236],
        },
        ladder: None,
        loot_class: None,
    },
    ForestModel {
        path: "dz\\structures\\industrial\\misc\\misc_woodpile_forest2.p3d",
        kind: ObjectKind::WoodPile,
        shape: ModelBox {
            min: [-1.232, -0.017, -0.766],
            max: [1.312, 1.530, 1.246],
        },
        ladder: None,
        loot_class: None,
    },
    ForestModel {
        path: "dz\\structures\\industrial\\misc\\misc_woodpile_forest3.p3d",
        kind: ObjectKind::WoodPile,
        shape: ModelBox {
            min: [-1.369, -0.029, -0.893],
            max: [1.088, 1.469, 1.443],
        },
        ladder: None,
        loot_class: None,
    },
];

/// The model of the table with the path `path`, in any case and with `/` or `\`.
#[must_use]
pub fn forest_model(path: &str) -> Option<&'static ForestModel> {
    let wanted = path.replace('/', "\\");
    FOREST_MODELS
        .iter()
        .find(|m| m.path.eq_ignore_ascii_case(&wanted))
}

/// Height, lean and buried depth of a model of the table by the rule of its kind: an anthill leans with the
/// ground, a wood pile has its zero on the ground (the engine leans it), everything else stands upright with no
/// corner hanging.
#[must_use]
pub fn seat_of(model: &ForestModel, at: (f64, f64), yaw: f64, hm: &Heightmap) -> Seat {
    match model.kind {
        ObjectKind::Stand | ObjectKind::Shack | ObjectKind::Rack | ObjectKind::Trap => {
            seat_upright(&model.shape, at, yaw, hm)
        }
        ObjectKind::Anthill => seat_leaning(
            &model.shape,
            at,
            yaw,
            1.0,
            ANTHILL_LEAN_DEG.to_radians(),
            0.0,
            hm,
        ),
        ObjectKind::WoodPile => {
            let zero_m = hm.sample_game(at.0, at.1);
            let highest = model
                .shape
                .outline(at, yaw, 1.0)
                .into_iter()
                .map(|(x, y)| hm.sample_game(x, y))
                .fold(f64::NEG_INFINITY, f64::max);
            Seat {
                zero_m,
                buried_m: highest - zero_m,
                tilt: crate::objects::Tilt::default(),
            }
        }
    }
}
