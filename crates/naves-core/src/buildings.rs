// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Building models as plain data: what is read from the files of the game and kept in the cache.
//!
//! Lengths are metres in the frame of the model's author: x and z are the plane, y is up, and zero is the
//! author's zero. A [`Point`] is (x, z).

use serde::{Deserialize, Serialize};

use crate::flat::{Point, Rect};

/// How one gets in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum EntranceKind {
    /// Through a door.
    Door,
    /// Through an open side or a gap in the wall.
    Opening,
}

/// A way into a building from outside.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Entrance {
    /// The middle of the door or of the opening.
    pub at: Point,
    /// Unit vector out of the building.
    pub dir: Point,
    /// The width.
    pub width: f64,
    /// Height of the lower edge of the door, or of the floor in an opening.
    pub sill: f64,
    /// Whether the model has steps or a ramp of its own in front: a place to stand on that is at least 0.15 m over the
    /// zero and under the sill. Not for a level slab, however high its edge is.
    pub stairs: bool,
    /// Door or opening.
    pub kind: EntranceKind,
}

/// The shape of a building model.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Shape {
    /// The smallest rectangle around `outline`.
    pub rect: Rect,
    /// The convex outline of the body near the ground, counter-clockwise.
    pub outline: Vec<Point>,
    /// Height of the highest point.
    pub height: f64,
    /// How far the foundation reaches below the zero; never below 0.
    pub depth: f64,
    /// Height of the lowest floor inside. When none is known there, that of the floor just behind a door, which
    /// can be only its threshold. None when no floor is known at all.
    pub floor: Option<f64>,
    /// The ways in: the doors, then the openings.
    pub entrances: Vec<Entrance>,
    /// Whether an entrance leads to a floor.
    pub enterable: bool,
}
