// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The one transform of an object: what the world file has and what the 3D view draws.
//!
//! **Axes.** A model has x to the right, y up and z forward. The world file has east, height, north, so an object with
//! no turn has its model's axes on these. The 3D view has x east, y north, z up: [`object_matrix`] swaps the last two,
//! and nothing else differs.
//!
//! **Turns.** The roll is made first, about the model's z axis (positive: the right side goes down), then the pitch,
//! about its x axis (positive: nose up), then the yaw (clockwise from north). The scale is uniform.
//!
//! **Position.** A world file positions the bounding centre of a model, not the zero of its author
//! (`docs/formats/binarize-world.md`, "Where a world file puts a model"). The object turns about the author's zero,
//! which stays at the object's `x`, `y` and height; the position is that point plus the turned and scaled centre.

use naves_core::catalog::{PieceCatalog, same_model};
use naves_core::edits::objects::HeightMode;
use naves_core::heightmap::Heightmap;
use naves_core::objects::{PlacedObject, piece_transform, piece_transform_pitched};

use crate::build::{RAIL_PRESET, is_water_preset};
use crate::building_catalog::is_house;
use crate::vegetation_stage::{Tilt, plant_transform};

/// How an object is turned besides its yaw.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Orientation {
    /// Its up axis is vertical: houses, and road parts, junctions and panels, which the engine lays on the ground
    /// itself.
    Upright,
    /// Turned as given, in radians: track, water and the models the user placed.
    Free {
        /// Nose up.
        pitch_rad: f64,
        /// Right side down.
        roll_rad: f64,
    },
    /// Leaning from the vertical: the plants, the forest objects and the rocks (see [`crate::build::leans`]).
    Leaning(Tilt),
}

/// How an object of the world is turned: `pitch_rad` and `roll_rad` as given, and [`Orientation::Upright`] for a
/// house and for a road part, a junction, a panel or a bridge of the road catalogue (see [`built_upright`]). The
/// pieces the rail and water stages made keep their pitch whatever their model, because it is that of their profile.
/// `preset` is the one that generated the object, [`None`] for a model the user placed; `catalog` is [`None`] where
/// no object can be a part of it. The plants, the forest objects and the rocks are not asked for here: they lean.
#[must_use]
pub fn orientation_of(
    preset: Option<&str>,
    model: &str,
    catalog: Option<&PieceCatalog>,
    pitch_rad: f64,
    roll_rad: f64,
) -> Orientation {
    let of_a_profile = preset.is_some_and(|p| p == RAIL_PRESET || is_water_preset(p));
    if !of_a_profile && built_upright(catalog, model) {
        Orientation::Upright
    } else {
        Orientation::Free {
            pitch_rad,
            roll_rad,
        }
    }
}

/// The transform of `object` standing with the zero of its author at `height`: the images of the model's x, y and z
/// axes, each multiplied by the scale, then the position x, height, y, as the world file holds it.
///
/// `centre` is the bounding centre of the model in the author's coordinates, which the position is moved to; [`None`]
/// for a model with an origin rule of its own (see [`crate::build::has_own_origin`]) and for a centre of zero.
#[must_use]
pub fn object_transform(
    object: &PlacedObject,
    height: f32,
    orientation: Orientation,
    centre: Option<[f32; 3]>,
) -> [f32; 12] {
    let transform = match orientation {
        Orientation::Upright => piece_transform(object, height),
        Orientation::Free {
            pitch_rad,
            roll_rad,
        } if roll_rad.abs() <= f64::EPSILON => piece_transform_pitched(object, height, pitch_rad),
        Orientation::Free {
            pitch_rad,
            roll_rad,
        } => rolled(object, height, pitch_rad, roll_rad),
        Orientation::Leaning(tilt) => plant_transform(object, height, tilt),
    };
    match centre {
        Some(centre) => to_centre(transform, centre),
        None => transform,
    }
}

/// The matrix of `transform` for the renderer, column by column, in the view's axes (east, north, up). It takes a point
/// of the model as the model file has it, around the bounding centre, to the map.
#[must_use]
pub fn object_matrix(transform: &[f32; 12]) -> [[f32; 4]; 4] {
    let [xe, xh, xn, ye, yh, yn, ze, zh, zn, east, height, north] = *transform;
    [
        [xe, xn, xh, 0.0],
        [ye, yn, yh, 0.0],
        [ze, zn, zh, 0.0],
        [east, north, height, 1.0],
    ]
}

/// The height of the zero of a placed model at the map position (`x`, `y`): the height the game reads there, plus the
/// offset of `mode` in real metres, `height_scale` map metres each.
#[must_use]
pub fn placed_height(
    heightmap: &Heightmap,
    x: f64,
    y: f64,
    mode: HeightMode,
    height_scale: f64,
) -> f32 {
    let offset = match mode {
        HeightMode::Ground => 0.0,
        HeightMode::Offset(metres) => metres * height_scale,
    };
    narrow(heightmap.sample_game(x, y) + offset)
}

/// Whether `model` is built upright wherever it stands: a house (see [`is_house`]), or a road part, a junction, a panel
/// or a bridge of the road `catalog`.
#[must_use]
pub fn built_upright(catalog: Option<&PieceCatalog>, model: &str) -> bool {
    is_house(model)
        || catalog.is_some_and(|catalog| {
            catalog.is_road_part(model)
                || catalog
                    .bridges()
                    .iter()
                    .any(|bridge| same_model(&bridge.model, model))
        })
}

/// The roll of a piece that is pitched by `pitch_rad` and whose plane rises by `bank` for every metre to the right of its
/// heading on the map.
#[must_use]
pub fn roll_of_bank(pitch_rad: f64, bank: f64) -> f64 {
    if bank.is_finite() && bank.abs() > f64::EPSILON {
        -(bank * pitch_rad.cos()).atan()
    } else {
        0.0
    }
}

/// The transform of an object with a roll.
fn rolled(object: &PlacedObject, height: f32, pitch: f64, roll: f64) -> [f32; 12] {
    let (yaw_sin, yaw_cos) = object.yaw.sin_cos();
    let (pitch_sin, pitch_cos) = pitch.sin_cos();
    let (roll_sin, roll_cos) = roll.sin_cos();
    // the images of the model's x, y and z axes after the roll and the pitch, as (right, up, forward)
    let axes = [
        [roll_cos, -roll_sin * pitch_cos, roll_sin * pitch_sin],
        [roll_sin, roll_cos * pitch_cos, -roll_cos * pitch_sin],
        [0.0, pitch_sin, pitch_cos],
    ];
    let mut out = piece_transform(object, height);
    for (column, [x, y, z]) in out.as_chunks_mut::<3>().0.iter_mut().zip(axes) {
        // the yaw; adding 0.0 keeps a negative zero out of the world file
        *column = [x * yaw_cos + z * yaw_sin, y, z * yaw_cos - x * yaw_sin]
            .map(|v| narrow(v * object.scale + 0.0));
    }
    out
}

/// Moves the position of `transform` from the author's zero of a model to its bounding `centre`, turned and scaled
/// as `transform` turns and scales the model.
fn to_centre(mut transform: [f32; 12], centre: [f32; 3]) -> [f32; 12] {
    // column by column: the images of the model's x, y and z axes, then the position
    let (axes, position) = transform.split_at_mut(9);
    for (row, at) in position.iter_mut().enumerate() {
        *at += axes
            .as_chunks::<3>()
            .0
            .iter()
            .zip(centre)
            .map(|(axis, c)| axis.get(row).copied().unwrap_or_default() * c)
            .sum::<f32>();
    }
    transform
}

fn narrow(v: f64) -> f32 {
    #[expect(
        clippy::cast_possible_truncation,
        reason = "world file values are 32 bit floats"
    )]
    let narrowed = v as f32;
    narrowed
}
