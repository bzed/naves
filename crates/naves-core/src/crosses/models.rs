// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The game's models of a summit cross and of the wayside crosses, with their boxes around the author's zero
//! measured on the installed game (issue #140).
//!
//! The build finds the model by its path in the install, in any letter case (see [`crate::keep`]'s caller
//! `naves_export::catalog_read::check_forest_models`), and scales it to the size the map asks for. Its zero is the
//! foot of the model: [`SUMMIT_CROSS`] stands from 0 to its height above it, the calvaries carry their plinth below.

use crate::seat::ModelBox;

/// The game's model of a cross and its box around the author's zero.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CrossModel {
    /// The game path of the model, lower case, with `\`.
    pub path: &'static str,
    /// Its box around the author's zero, in metres: x, y up and z.
    pub shape: ModelBox,
}

impl CrossModel {
    /// How tall the model stands, in metres.
    #[must_use]
    pub fn height(&self) -> f64 {
        self.shape.max[1] - self.shape.min[1]
    }
}

/// The straight grave cross of the game, which a summit gets scaled to its size.
pub const SUMMIT_CROSS: CrossModel = CrossModel {
    path: "dz\\structures\\specific\\cemeteries\\cemetery_smallcross.p3d",
    shape: ModelBox {
        min: [-0.28, 0.0, -0.05],
        max: [0.29, 0.87, -0.03],
    },
};

/// The calvaries of the game, for the wayside crosses and shrines, at scale 1.
pub const WAYSIDE_MODELS: [CrossModel; 3] = [
    CrossModel {
        path: "dz\\structures_bliss\\specific\\cultural\\misc_calvary1.p3d",
        shape: ModelBox {
            min: [-0.40, -0.40, -0.37],
            max: [0.40, 3.28, 0.36],
        },
    },
    CrossModel {
        path: "dz\\structures_bliss\\specific\\cultural\\misc_calvary2.p3d",
        shape: ModelBox {
            min: [-0.38, -0.63, -0.38],
            max: [0.38, 3.35, 0.38],
        },
    },
    CrossModel {
        path: "dz\\structures_bliss\\specific\\cultural\\misc_calvary3.p3d",
        shape: ModelBox {
            min: [-0.38, -0.63, -0.38],
            max: [0.38, 3.35, 0.38],
        },
    },
];

/// Every model of the stage.
pub const ALL: [&CrossModel; 4] = [
    &SUMMIT_CROSS,
    &WAYSIDE_MODELS[0],
    &WAYSIDE_MODELS[1],
    &WAYSIDE_MODELS[2],
];

/// The table entry for a game path (any letter case, `/` or `\`); `None` for a model that is not in the table.
#[must_use]
pub fn cross_model(path: &str) -> Option<&'static CrossModel> {
    let key = path.replace('/', "\\");
    ALL.into_iter().find(|m| m.path.eq_ignore_ascii_case(&key))
}
