// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Forest objects (hunting stands, feeding places, wood piles, beetle traps and anthills)
//! (design `docs/superpowers/specs/2026-12-24-forest-objects-design.md`). [`build`] places the mapped and the
//! random forest objects; the build of a map calls it when [`FOREST_OBJECTS_ENABLED`] is on. The rocks are in
//! [`crate::rocks`].

pub mod edits;
pub mod mapped;
pub mod models;
pub mod random;
pub mod space;

use naves_formats::osm::OsmData;
use serde::Serialize;

use crate::heightmap::{Heightmap, MapGeo};
use crate::objects::ObjectId;
use crate::project::Project;
use crate::seat::Seat;
use crate::surface::SurfaceGrid;
use crate::surround::{Earthwork, Surroundings};
use crate::vegetation::bands::Band;
use crate::vegetation::forest::Forest;
use mapped::LeftOut;
use models::{ForestModel, ObjectKind};
use space::Space;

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

/// The numbers of one kind of forest object.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub struct KindReport {
    /// Placed from OpenStreetMap.
    pub mapped: usize,
    /// Placed at random; for wood piles the rows, for anthills the hills.
    pub random: usize,
    /// Random ones asked for.
    pub wanted: usize,
    /// Mapped ones that do not stand at their mapped place.
    pub moved: usize,
    /// Mapped ones without a free place; a feeding place counts as a rack.
    pub left_out: usize,
}

/// The numbers of the forest objects, per kind, named as in `[forest_objects]`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub struct ForestryReport {
    /// Hunting stands.
    pub hunting_stand: KindReport,
    /// Big feeding shacks.
    pub feed_shack: KindReport,
    /// Small feeding racks.
    pub feed_rack: KindReport,
    /// Wood piles.
    pub wood_piles: KindReport,
    /// Beetle traps.
    pub beetle_trap: KindReport,
    /// Anthills.
    pub anthill: KindReport,
}

impl ForestryReport {
    /// The numbers of `kind`.
    fn of_mut(&mut self, kind: ObjectKind) -> &mut KindReport {
        match kind {
            ObjectKind::Stand => &mut self.hunting_stand,
            ObjectKind::Shack => &mut self.feed_shack,
            ObjectKind::Rack => &mut self.feed_rack,
            ObjectKind::WoodPile => &mut self.wood_piles,
            ObjectKind::Trap => &mut self.beetle_trap,
            ObjectKind::Anthill => &mut self.anthill,
        }
    }
}

/// What the forest object stage places.
#[derive(Debug, Clone, PartialEq)]
pub struct ForestryBuilt {
    /// The mapped objects, then the random ones kind by kind.
    pub objects: Vec<ForestObject>,
    /// Mapped objects without a free place.
    pub left_out: Vec<LeftOut>,
    /// The numbers.
    pub report: ForestryReport,
}

/// Places the forest objects of the map: the mapped ones, then the random stands, shacks, racks, rows of wood piles,
/// beetle traps and anthills (design 5.1).
#[must_use]
pub fn build(input: &ForestryInput<'_>) -> ForestryBuilt {
    let mut space = Space::new(input);
    let (mut objects, left_out, moved) = mapped::mapped(input, &mut space);
    let count = |kind: ObjectKind| {
        let mapped = objects.iter().filter(|o| o.model.kind == kind).count();
        KindReport {
            mapped,
            moved: moved.iter().filter(|&&k| k == kind).count(),
            left_out: left_out.iter().filter(|l| l.kind == kind).count(),
            ..KindReport::default()
        }
    };
    let mut report = ForestryReport {
        hunting_stand: count(ObjectKind::Stand),
        feed_shack: count(ObjectKind::Shack),
        feed_rack: count(ObjectKind::Rack),
        wood_piles: count(ObjectKind::WoodPile),
        beetle_trap: count(ObjectKind::Trap),
        anthill: count(ObjectKind::Anthill),
    };
    random::place_all(input, &mut space, &mut report, &mut objects);
    ForestryBuilt {
        objects,
        left_out,
        report,
    }
}
