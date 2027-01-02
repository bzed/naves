// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Buildings: the models of the game as plain data, and the buildings of OpenStreetMap that they are chosen for.
//!
//! The models are read from the files of the game and kept in the cache. The buildings of OpenStreetMap are read
//! ([`read_sites`]), put into groups ([`groups`]), given their roles ([`roles`]), a category ([`category`]) and a
//! model ([`provisional`], [`vary`]). What the user decided of them is [`user_sites`]. Nothing of this is in a build
//! while [`BUILDINGS_ENABLED`] is off.
//!
//! In a model, lengths are metres in the frame of the model's author: x and z are the plane, y is up, and zero is the
//! author's zero. A [`Point`] is (x, z).

mod choose;
mod face;
mod findings;
mod ground;
mod group;
mod look;
mod models;
pub mod network;
mod place;
mod plan;
mod quarter;
mod read;
pub mod report;
mod rows;
mod sides;
mod space;
mod spread;
mod stage;
mod street;
mod suit;

use serde::{Deserialize, Serialize};

use crate::flat::{Point, Rect};
use crate::objects::ObjectId;

mod edits;

pub use choose::{Candidate, GAP_M, built_up_m2, choose, front_m, settle};
pub use edits::{UserSite, UserSites, user_sites};
pub use face::{
    LANDMARK_FRONT_M, best_yaw, centre_at, footprint, fronts, landmark_fronts, palace_places,
    palace_shape, zero_at,
};
pub use findings::{FindingsInput, findings, kind_words};
pub use ground::{
    EarthReport, Ground, GroundFault, MOVE_MAX_LANDMARK_M, MOVE_MAX_M, NoHeight, PAD_M, Placed,
    ROAD_HOLD_M, SEA_M, SLOPE, SLOPE_REACH_M, Seat, check, held_ground, move_max_m, pads_moved,
};
pub use group::{GROUP_M, Group, GroupKind, Role, apart_m, groups, groups_at, roles};
pub use look::{HouseSet, ModelClimate, PlaceKind, Purpose, purposes};
pub use models::{
    LANDMARK_MOST, LEAST_OF_REAL, MOST_OF_REAL, ModelSet, Part, Standing, category, fits,
    neighbours, palace, provisional, shorter, smaller, smaller_palace, stand_ins, touching, vary,
    whole,
};
pub use place::{Behind, Build, Built, GroupItem, NoPlace, last_resort, place_group};
pub use plan::{BuildingPlan, Chosen, DropReason, PlanInput, Put, plan};
pub use read::{Landuse, ReadSites, Setting, Site, SkippedSites, read_sites};
pub use report::{BuildingReport, ReportInput, report};
pub use rows::{Front, NoStand, RowHouse, RowItem, Stand, front, places, row};
pub use sides::{Foot, SideId, feet, side_lengths};
pub use space::{Obstacle, Space};
pub use spread::{Cross, Fate, Item, LEFT_M, NearRoad, WhyDropped, spread, worth};
pub use stage::{
    BuildingsBuilt, Fault, PlaceInput, PlacedBuilding, REACH_M, StepTimes, YARD_REACH_M,
    check_built, place,
};
pub use street::{HouseWish, SideHouse, place_side};
pub use suit::{Suits, SuitsInput, any_height, suits};

/// Whether a build places buildings. Off until the maintainer has seen the result in the game.
pub const BUILDINGS_ENABLED: bool = false;

/// The preset of the object ids of buildings.
pub const BUILDING_PRESET: &str = "building";

/// The OpenStreetMap element a building comes from. In order: ways before relations, then by number.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum BuildingId {
    /// A way.
    Way(i64),
    /// A relation.
    Relation(i64),
}

/// The name of a building in a finding, in a warning and in the report: `way/7` or `relation/7`, as OpenStreetMap
/// writes it.
#[must_use]
pub fn name_of(building: BuildingId) -> String {
    match building {
        BuildingId::Way(n) => format!("way/{n}"),
        BuildingId::Relation(n) => format!("relation/{n}"),
    }
}

impl BuildingId {
    /// The id of the building's object: `building/way/<n>/0` or `building/relation/<n>/0`.
    #[must_use]
    pub fn object(self) -> ObjectId {
        self.part(0)
    }

    /// The id of one part of the building: slot 0 is the whole building, which for a palace is its first part, and 1
    /// and up are its other parts (design 6.5). [`BuildingId::of`] knows only slot 0, so an edit of a part is told
    /// rather than taken for the building.
    #[must_use]
    pub fn part(self, slot: u32) -> ObjectId {
        let feature = match self {
            Self::Way(n) => format!("way/{n}"),
            Self::Relation(n) => format!("relation/{n}"),
        };
        ObjectId {
            feature,
            preset: BUILDING_PRESET.to_string(),
            slot,
        }
    }

    /// The building an object id names; None for the id of anything else, also for another spelling of a number.
    #[must_use]
    pub fn of(id: &ObjectId) -> Option<BuildingId> {
        if id.slot != 0 {
            return None;
        }
        Self::named(id)
    }

    /// The building an object id names, whatever its slot: the whole building (0) or one part of a palace. Use
    /// [`BuildingId::of`] where only the whole building counts, as for an edit to apply.
    #[must_use]
    pub fn named(id: &ObjectId) -> Option<BuildingId> {
        if id.preset != BUILDING_PRESET {
            return None;
        }
        let (kind, number) = id.feature.split_once('/')?;
        let n: i64 = number.parse().ok()?;
        if n.to_string() != number {
            return None;
        }
        match kind {
            "way" => Some(Self::Way(n)),
            "relation" => Some(Self::Relation(n)),
            _ => None,
        }
    }
}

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
    /// A castle, a fort or a ruin of one.
    Castle,
    /// A palace: a representative castle. It is built of several models ([`palace`]), none of this category.
    Palace,
    /// Anything else; never chosen by itself.
    Special,
}

impl Category {
    /// The name of the category in a finding and in the report, as snake case.
    #[must_use]
    pub const fn id(self) -> &'static str {
        match self {
            Self::House => "house",
            Self::RowHouse => "row_house",
            Self::Apartment => "apartment",
            Self::Shop => "shop",
            Self::Office => "office",
            Self::Hotel => "hotel",
            Self::Church => "church",
            Self::Chapel => "chapel",
            Self::School => "school",
            Self::Hospital => "hospital",
            Self::FireStation => "fire_station",
            Self::Police => "police",
            Self::Barn => "barn",
            Self::Stable => "stable",
            Self::Greenhouse => "greenhouse",
            Self::Workshop => "workshop",
            Self::Warehouse => "warehouse",
            Self::Industrial => "industrial",
            Self::Garage => "garage",
            Self::Shed => "shed",
            Self::Hut => "hut",
            Self::Station => "station",
            Self::Castle => "castle",
            Self::Palace => "palace",
            Self::Special => "special",
        }
    }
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

/// The part a model can play in a palace, beside its own category.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PalaceSize {
    /// Stands in a row with others of its kind, wall to wall.
    Big,
    /// Is a small palace by itself.
    Small,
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
    /// The part it can play in a palace.
    #[serde(default)]
    pub palace: Option<PalaceSize>,
    /// The houses it goes with.
    #[serde(default)]
    pub set: Option<HouseSet>,
    /// The places it may stand in; none for all.
    #[serde(default)]
    pub places: Vec<PlaceKind>,
    /// The climate it is made for; none for all.
    #[serde(default)]
    pub climate: Option<ModelClimate>,
    /// The one thing it is made for.
    #[serde(default)]
    pub purpose: Option<Purpose>,
    /// The loot usages of its class in `mapgroupproto.xml`, in the order of the file.
    pub usage: Vec<String>,
    /// Whether the mission spawns loot in it: its class is a group of `mapgroupproto.xml`.
    pub loot: bool,
    /// The file name of the archive it was read from, for messages.
    pub archive: String,
}
