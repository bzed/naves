// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Forest objects (hunting stands, feeding places, wood piles, beetle traps and anthills) and rocks
//! (design `docs/superpowers/specs/2026-12-24-forest-objects-design.md`). So far the models of the game, how
//! they sit on the ground, the free places, the hunting stands and feeding places of OpenStreetMap and the random
//! hunting stands; the build places nothing yet.

pub mod mapped;
pub mod models;
pub mod random;
pub mod space;

use naves_formats::osm::OsmData;

use crate::heightmap::{Heightmap, MapGeo};
use crate::objects::ObjectId;
use crate::project::Project;
use crate::seat::Seat;
use crate::surface::SurfaceGrid;
use crate::surround::{Earthwork, Surroundings};
use crate::vegetation::bands::Band;
use crate::vegetation::forest::Forest;
use models::ForestModel;

/// The preset of the ids of forest objects, as in `forest/node/123/0`.
pub const FOREST_PRESET: &str = "forest";

/// Everything the forest object stage reads.
pub struct ForestryInput<'a> {
    /// The project: scale, seed.
    pub project: &'a Project,
    /// The OpenStreetMap data of the map, if there is any.
    pub osm: Option<&'a OsmData>,
    /// From OpenStreetMap to the map.
    pub frame: &'a MapGeo,
    /// The forest outline.
    pub forest: &'a Forest,
    /// The altitude bands.
    pub bands: &'a [Band],
    /// How far the build moved the terrain.
    pub earth: &'a Earthwork,
    /// The ground classes.
    pub surfaces: &'a SurfaceGrid,
    /// What the build placed.
    pub surroundings: &'a Surroundings,
    /// The finished terrain.
    pub heightmap: &'a Heightmap,
    /// Species weights of the place, as the vegetation uses them.
    pub conifer_share: &'a dyn Fn((f64, f64)) -> f64,
}

/// One forest object of the map.
#[derive(Debug, Clone, PartialEq)]
pub struct ForestObject {
    /// Its identity.
    pub id: ObjectId,
    /// Its model.
    pub model: &'static ForestModel,
    /// Where the author's zero is, in map metres.
    pub at: (f64, f64),
    /// Rotation in radians clockwise from north.
    pub yaw: f64,
    /// Height, lean and buried depth.
    pub seat: Seat,
}

/// Whether the forest object stage runs in a build. Off until the maintainer has seen it in the game; it needs
/// the vegetation stage.
pub const FOREST_OBJECTS_ENABLED: bool = false;

/// Whether the rock stage runs in a build. Off like [`FOREST_OBJECTS_ENABLED`]; it needs the vegetation stage.
pub const ROCKS_ENABLED: bool = false;
