// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Summit crosses, wayside crosses and shrines (issue #140): which summits get a cross, where it stands, how big it
//! is, and the wayside crosses and shrines of OpenStreetMap.
//!
//! # Which summits get a cross
//!
//! A summit (`natural=peak`) gets one when OpenStreetMap says so (`summit:cross=yes`) or when a `man_made=cross` is
//! mapped within [`CROSS_POINT_REAL_M`] real metres of it, or on the summit itself: that point *is* the summit's cross,
//! so there is one cross and not two. `summit:cross=no` says there is none.
//!
//! A summit that says nothing gets one only where crosses are common in the data of this map: at least
//! [`COMMON_LEAST`] summits have one (by tag or by a point), and they are at least [`COMMON_SHARE`] of the named
//! summits. And only a summit that has a name and is prominent (its place stands [`PROMINENT_REAL_M`] real metres
//! over the mean height of the ring of [`RING_REAL_M`] around it); of two such summits nearer than
//! [`RING_REAL_M`] only the higher one, and none that near to a summit whose cross the data shows. There is no list of countries: the data of the map decides.
//!
//! # Where
//!
//! At the highest place of the built terrain within [`SEARCH_REAL_M`] real metres of the mapped summit, but not on or
//! within [`KEEP_M`] metres of a road, a rail bed, a building, a water bank or a lot, and not on a path; a cross that
//! finds no place is left out and counted. A `man_made=cross` that belongs to no summit stands where it is mapped, or
//! at the free place nearest to it.
//!
//! A wayside cross or shrine (`historic=wayside_cross`, `historic=wayside_shrine`) stands where it is mapped; one
//! that stands on a road or a path moves [`BESIDE_M`] metres beside its edge, at most [`AWAY_M`] metres from the
//! mapped place, and faces it; one that reaches onto a way, a rail bed, a building or another cross moves to the
//! nearest free place. One drawn as a building is the buildings' stage's.
//!
//! # How big
//!
//! The `height` of OpenStreetMap where it is a sane size of a cross, times the map's height scale and never under
//! [`LEAST_M`] metres; else [`LEAST_M`] to [`SEEDED_MOST_M`] by the seed of the place, and [`TALL_LEAST_M`] to
//! [`TALL_MOST_M`] for the summits that stand [`EXALTED_REAL_M`] real metres over their ring and are among the
//! highest tenth of the map's named summits.
//!
//! # The ground
//!
//! No plant and no rock of our stages within [`KEEP_OFF_M`] metres of a cross (the shape is in
//! [`CrossBuilt::kept`]), and two to four small stones of the rock stage's set at its foot. The terrain is not
//! changed.

mod edits;
mod models;
mod place;
mod report;
mod size;
mod summits;

use crate::forestry::models::forest_model;
use crate::heightmap::{Heightmap, MapGeo};
use crate::keep::KeepGrid;
use crate::objects::{Leaning, PinnedEdit, PlacedObject, Tilt};
use crate::project::Project;
use crate::rocks::rock_model;
use crate::seat::{ModelBox, Seat};
use crate::surround::{KeepKind, KeptShape, Outline, Surroundings};

pub use edits::{EditedCrosses, apply_cross_edits, is_cross};
pub use models::{ALL as CROSS_MODELS, CrossModel, SUMMIT_CROSS, WAYSIDE_MODELS, cross_model};
pub use report::CrossReport;
pub use size::{LEAST_M, SANE_HEIGHT_M, SEEDED_MOST_M, TALL_LEAST_M, TALL_MOST_M};

/// Whether the crosses stage runs in a build. On since 2027-01-02 (maintainer decision): most mountains of Europe
/// have a summit cross.
pub const CROSSES_ENABLED: bool = true;

/// The preset of the ids of the crosses and of the stones at their feet (`cross/node/1234/0`).
pub const CROSS_PRESET: &str = "cross";

/// A `man_made=cross` this near to a summit is that summit's cross, in real metres.
pub const CROSS_POINT_REAL_M: f64 = 120.0;

/// The fewest summits with a cross for crosses to be common in the data of a map.
pub const COMMON_LEAST: usize = 5;

/// The least share of the named summits that have a cross, for crosses to be common.
pub const COMMON_SHARE: f64 = 0.1;

/// A summit stands this far, in real metres, over the mean height of its ring to be prominent.
pub const PROMINENT_REAL_M: f64 = 30.0;

/// The radius of the ring around a summit, in real metres.
pub const RING_REAL_M: f64 = 300.0;

/// A cross stands at the highest place within this many real metres of the mapped one.
pub const SEARCH_REAL_M: f64 = 60.0;

/// How far a cross keeps off a road, a rail bed, a building, a water bank and a lot, in metres.
pub const KEEP_M: f64 = 4.0;

/// What plants and rocks of our stages keep off a cross, in metres.
pub const KEEP_OFF_M: f64 = 3.0;

/// A summit cross looks at the nearest road or path within this many real metres, else down the steepest side.
pub const FACING_REAL_M: f64 = 150.0;

/// How far beside the edge of the road or path a wayside cross stands, in metres.
pub const BESIDE_M: f64 = 1.5;

/// How far from its mapped place a wayside cross may be put, in metres.
pub const AWAY_M: f64 = 15.0;

/// How far the foot of a cross is set into the ground, as a share of its scale.
pub const SINK_SHARE: f64 = 0.1;

/// A summit this far, in real metres, over its ring may get a tall cross.
pub const EXALTED_REAL_M: f64 = 150.0;

/// Which of the stage's models the install has: what needs a model that is not there is not built.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Models {
    /// The straight grave cross of the summits ([`SUMMIT_CROSS`]).
    pub summit: bool,
    /// The calvaries of the wayside crosses and shrines ([`WAYSIDE_MODELS`]).
    pub wayside: bool,
}

impl Models {
    /// Every model of the stage.
    pub const ALL: Models = Models {
        summit: true,
        wayside: true,
    };
}

/// What the stage reads.
pub struct CrossInput<'a> {
    /// The project: its seed, its scales and the size of its map.
    pub project: &'a Project,
    /// The OpenStreetMap data; `None` builds nothing.
    pub osm: Option<&'a naves_formats::osm::OsmData>,
    /// The projection of the map.
    pub frame: &'a MapGeo,
    /// The terrain as built: the heights the crosses stand on.
    pub heightmap: &'a Heightmap,
    /// The roads, rail beds, buildings, water and lots a cross keeps off.
    pub surroundings: &'a Surroundings,
    /// The user's edits of objects; those of other presets are not looked at.
    pub edits: &'a [PinnedEdit],
    /// Whether the stones at the feet are wanted: the rock stage is on and places stones (`[rocks] density`).
    pub stones: bool,
    /// What the install has of the models: what is missing is not built.
    pub models: Models,
}

/// What the stage built.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct CrossBuilt {
    /// The crosses, then the stones at their feet, after the user's edits, in the order of their ids.
    pub objects: Leaning,
    /// What plants and rocks of our stages keep off, to be added to the map as built before they are placed: one
    /// [`KeepKind::Cross`] shape per cross, [`KEEP_OFF_M`] metres from its outline.
    pub kept: Vec<KeptShape>,
    /// What became of the user's edits.
    pub edited: EditedCrosses,
    /// The numbers.
    pub report: CrossReport,
}

/// Builds the crosses of the map: the summits' crosses, the wayside crosses and shrines, the stones at their feet,
/// and the user's edits.
#[must_use]
pub fn build(input: &CrossInput<'_>) -> CrossBuilt {
    let mut report = CrossReport::default();
    let mut objects: Vec<(PlacedObject, Seat)> = Vec::new();
    let Some(plan) = summits::plan(input) else {
        return CrossBuilt::default();
    };
    let mut grid = KeepGrid::new(input.project.map_size_m(), &input.surroundings.kept);
    for cross in plan.summit.iter().filter(|_| input.models.summit) {
        let model = &SUMMIT_CROSS;
        let height_m = size::height_m(input, cross.height.as_deref(), &cross.feature, cross.tall);
        let scale = height_m / model.height();
        let from = (cross.at, cross.own_place);
        let Some(at) = place::free_place(input, &grid, from, model.shape, scale) else {
            report.left_out += 1;
            continue;
        };
        let yaw = place::facing(input, &grid, at, FACING_REAL_M);
        let zero_m = input.heightmap.sample_game(at.0, at.1) - SINK_SHARE * scale;
        // the next cross keeps off this one
        grid.add(KeepKind::Cross, ring_of(&model.shape, at, yaw, scale));
        objects.push((
            PlacedObject {
                id: Some(cross.id(0)),
                model: model.path.to_owned(),
                x: at.0,
                y: at.1,
                yaw,
                scale,
            },
            Seat {
                zero_m,
                buried_m: 0.0,
                tilt: Tilt::default(),
            },
        ));
        if cross.shown {
            report.summit_shown += 1;
        } else {
            report.summit_assumed += 1;
        }
        if input.stones {
            report.stones += place::stones(input, &grid, &mut objects, &cross.feature, at);
        }
    }
    for wayside in plan.wayside.iter().filter(|_| input.models.wayside) {
        let model = wayside.model;
        let Some(found) = place::wayside(input, &grid, wayside.at, &model.shape) else {
            report.left_out += 1;
            continue;
        };
        objects.push((
            PlacedObject {
                id: Some(wayside.id(0)),
                model: model.path.to_owned(),
                x: found.at.0,
                y: found.at.1,
                yaw: found.yaw,
                scale: 1.0,
            },
            Seat {
                zero_m: input.heightmap.sample_game(found.at.0, found.at.1),
                buried_m: 0.0,
                tilt: Tilt::default(),
            },
        ));
        grid.add(
            KeepKind::Cross,
            ring_of(&model.shape, found.at, found.yaw, 1.0),
        );
        match wayside.kind {
            summits::WaysideKind::Cross => report.wayside_cross += 1,
            summits::WaysideKind::Shrine => report.wayside_shrine += 1,
        }
    }
    let edited = apply_cross_edits(&objects, input.edits, input.heightmap);
    let kept = edited.objects.objects.iter().filter_map(kept_of).collect();
    CrossBuilt {
        objects: edited.objects.clone(),
        kept,
        report,
        edited,
    }
}

/// What plants and rocks keep off of `object` after the user's edits: a cross where it stands now, and whatever the user
/// put in the place of one, by the box of its own model where one of our tables has it. `None` for the stones at the
/// feet.
fn kept_of(object: &PlacedObject) -> Option<KeptShape> {
    let cross = cross_model(&object.model).map(|m| &m.shape);
    let is_one = cross.is_some() || object.id.as_ref().is_some_and(|id| id.slot == 0);
    let shape = cross
        .or_else(|| forest_model(&object.model).map(|m| &m.shape))
        .or_else(|| rock_model(&object.model).map(|m| &m.shape))
        .unwrap_or(&SUMMIT_CROSS.shape);
    is_one.then(|| kept_shape(shape, (object.x, object.y), object.yaw, object.scale))
}

/// The ground outline of a model of `shape` at `at`, turned by `yaw` and scaled by `scale`.
fn ring_of(shape: &ModelBox, at: (f64, f64), yaw: f64, scale: f64) -> Outline {
    Outline::Ring {
        outer: shape.outline(at, yaw, scale).to_vec(),
        holes: Vec::new(),
    }
}

/// What plants and rocks keep off a cross of `shape` at `at`, turned by `yaw` and scaled by `scale`.
fn kept_shape(shape: &ModelBox, at: (f64, f64), yaw: f64, scale: f64) -> KeptShape {
    KeptShape {
        kind: KeepKind::Cross,
        outline: ring_of(shape, at, yaw, scale),
        trees_m: KEEP_OFF_M,
        bushes_m: KEEP_OFF_M,
        crown_air_m: None,
        way: None,
    }
}
