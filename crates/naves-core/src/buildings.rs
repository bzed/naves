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

/// What a building is used as.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Category {
    /// A house for a family.
    House,
    /// A house made to stand wall to wall.
    RowHouse,
    /// A block of flats.
    Apartment,
    /// A shop, a pub or a market stand.
    Shop,
    /// Offices, also a town hall.
    Office,
    /// A hotel.
    Hotel,
    /// A church.
    Church,
    /// A chapel.
    Chapel,
    /// A school.
    School,
    /// A hospital or a doctor's house.
    Hospital,
    /// A fire station.
    FireStation,
    /// A police station.
    Police,
    /// A barn.
    Barn,
    /// A stable or cowshed.
    Stable,
    /// A greenhouse.
    Greenhouse,
    /// A workshop.
    Workshop,
    /// A warehouse.
    Warehouse,
    /// An industrial building.
    Industrial,
    /// A garage.
    Garage,
    /// A shed.
    Shed,
    /// A hut.
    Hut,
    /// A railway station.
    Station,
    /// Anything else; never chosen by itself.
    Special,
}

/// Where a building looks at home.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Style {
    /// In a town or city.
    City,
    /// In a village.
    Village,
    /// On a farm or in the open country.
    Rural,
    /// Anywhere.
    Any,
}

/// One building model of the game, as the catalogue knows it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BuildingModel {
    /// The path of the model in the game, in lower case, with `\`.
    pub path: String,
    /// Outline, foundation and entrances.
    pub shape: Shape,
    /// What it is used as.
    pub category: Category,
    /// Where it looks at home.
    pub style: Style,
    /// How often it is chosen against others, 1 is normal.
    pub weight: f64,
    /// Number of storeys, at least 1.
    pub storeys: u8,
    /// The loot usages of its class in `mapgroupproto.xml`, in the order of the file.
    pub usage: Vec<String>,
    /// Whether the mission spawns loot in it: its class is a group of `mapgroupproto.xml`.
    pub loot: bool,
    /// The file name of the archive it was read from, for messages.
    pub archive: String,
}
