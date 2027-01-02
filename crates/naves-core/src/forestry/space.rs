// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Where a forest object may stand (design 5.4), and what it keeps free of plants (5.5).
//!
//! The shapes that are in the way lie in a grid of cells: every edge is entered into the cells that its bounding
//! box, widened by its reach, touches, and every area also into the cells that its box covers. A test looks only
//! at the cells under the outline of the model.

use super::models::{ForestModel, ObjectKind, seat_of};
use super::{ForestObject, ForestryInput};
use crate::keep::{KeepGrid, foot_of};
use crate::power::LineClass;
use crate::power::clearance::arm_reach_m;
use crate::seat::Seat;
use crate::surround::{KeepKind, KeptShape, Outline, keep_free_m};

/// How far an aerialway reaches beside its line, in metres.
pub(crate) const AERIALWAY_REACH_M: f64 = 3.0;
/// What an object keeps from anything in the way.
const MARGIN_M: f64 = 1.0;
/// From a road or a rail bed.
const WAY_MARGIN_M: f64 = 2.0;
/// The least distance an object keeps from the ground in front of a door: its outline may touch that ground and not
/// reach into it. No distance of 0 does it, because a margin is met with `<`.
const TOUCH_M: f64 = 0.01;
/// The most slope under an object, in degrees.
const SLOPE_DEG: f32 = 15.0;
/// Under a feeding shack.
const SHACK_SLOPE_DEG: f32 = 12.0;
/// The most the ground at a corner may stand above the zero.
const BURIED_M: f64 = 0.6;
/// No random object stands where the build moved the ground by more.
pub(crate) const MOVED_M: f64 = 1.0;
/// The view of a hunting stand: how far, and half its opening in degrees.
const VIEW_M: f64 = 30.0;
const VIEW_HALF_DEG: f64 = 40.0;
/// The steps of the arc of the view.
const ARC_STEPS: u32 = 16;
/// The strip in front of the ladder of a feeding shack: its length and half its width.
const LADDER_M: f64 = 5.0;
const LADDER_HALF_M: f64 = 1.5;

type Point = (f64, f64);

/// What an object keeps from a shape of this kind; `None` for one it does not mind.
fn margin(kind: KeepKind, model: ObjectKind) -> Option<f64> {
    let tall = matches!(model, ObjectKind::Stand | ObjectKind::Shack);
    match kind {
        KeepKind::Road if model == ObjectKind::WoodPile => Some(MARGIN_M),
        KeepKind::Road | KeepKind::RailBed => Some(WAY_MARGIN_M),
        KeepKind::Path
        | KeepKind::WaterBank
        | KeepKind::Lot
        | KeepKind::Building
        | KeepKind::Deck
        | KeepKind::PlacedModel
        | KeepKind::Piste
        | KeepKind::Aeroway
        | KeepKind::PowerPole
        | KeepKind::ForestObject
        | KeepKind::Rock => Some(MARGIN_M),
        KeepKind::Cross => Some(crate::crosses::KEEP_OFF_M),
        // wires in the air and views: only what is tall minds them; the lines are drawn without their width
        KeepKind::MinorPowerLine => tall.then(|| arm_reach_m(LineClass::Minor) + MARGIN_M),
        KeepKind::PowerLine => tall.then(|| arm_reach_m(LineClass::High) + MARGIN_M),
        KeepKind::Aerialway => tall.then_some(AERIALWAY_REACH_M + MARGIN_M),
        KeepKind::StandView => tall.then_some(MARGIN_M),
        // a cutline's width is in `trees_m`
        KeepKind::Cutline => None,
        // no object reaches into the ground in front of a door, and none keeps a distance from it
        KeepKind::Entrance => Some(TOUCH_M),
    }
}

/// The shapes that are in the way of forest objects, and the objects placed so far.
pub struct Space<'a> {
    input: &'a ForestryInput<'a>,
    grid: KeepGrid,
    /// Where the objects of this stage stand.
    taken: Vec<(ObjectKind, Point)>,
}

impl<'a> Space<'a> {
    /// The free places of the map of `input`.
    #[must_use]
    pub fn new(input: &'a ForestryInput<'a>) -> Space<'a> {
        Space {
            input,
            grid: KeepGrid::new(input.project.map_size_m(), &input.surroundings.kept),
            taken: Vec::new(),
        }
    }

    /// Whether the outline of a model of `model` comes too near to anything.
    fn blocked(&self, outline: &[Point; 4], model: ObjectKind) -> bool {
        self.grid.blocked_by(outline, |kind| margin(kind, model))
    }

    /// Whether `outline` comes nearer to a shape than `keep` says for its kind, `None` for a kind that does not
    /// matter.
    pub(crate) fn blocked_by(
        &self,
        outline: &[Point; 4],
        keep: impl Fn(KeepKind) -> Option<f64>,
    ) -> bool {
        self.grid.blocked_by(outline, keep)
    }

    /// Whether the ground at `at` is open: on the map, no forest, water, lot or building.
    pub(super) fn is_open(&self, at: (f64, f64)) -> bool {
        self.grid.on_map(at)
            && !self.input.forest.is_forest(at)
            && !self.grid.blocked_at(at, |kind| {
                matches!(
                    kind,
                    KeepKind::WaterBank | KeepKind::Lot | KeepKind::Building
                )
                .then_some(0.0)
            })
    }

    /// The nearest point of the middle of a road or path within `reach_m` of `at`.
    pub(super) fn nearest_way(&self, at: (f64, f64), reach_m: f64) -> Option<(f64, f64)> {
        let mut best: Option<(f64, Point)> = None;
        for (kind, a, b, _) in self.grid.sides_near(at, reach_m) {
            if !matches!(kind, KeepKind::Road | KeepKind::Path) {
                continue;
            }
            let p = foot_of(at, a, b);
            let d = (p.0 - at.0).hypot(p.1 - at.1);
            if d <= reach_m && best.is_none_or(|(best, _)| d < best) {
                best = Some((d, p));
            }
        }
        best.map(|(_, p)| p)
    }

    pub(crate) fn on_map(&self, at: Point) -> bool {
        self.grid.on_map(at)
    }

    /// The seat of `model` at `at`, turned by `yaw`, when the place is free (design 5.4): on the map and the
    /// margins kept, and for an object that is not `mapped` no moved ground. The slope and the buried depth are
    /// limited too, except for a mapped stand or rack.
    #[must_use]
    pub fn fits(
        &self,
        model: &ForestModel,
        at: (f64, f64),
        yaw: f64,
        mapped: bool,
    ) -> Option<Seat> {
        if !(at.0.is_finite() && at.1.is_finite() && yaw.is_finite()) {
            return None;
        }
        let outline = model.shape.outline(at, yaw, 1.0);
        if !outline.iter().all(|&c| self.on_map(c)) || self.blocked(&outline, model.kind) {
            return None;
        }
        let moved = |p: Point| self.input.earth.moved_m(p) > MOVED_M;
        if !mapped && (moved(at) || outline.iter().any(|&c| moved(c))) {
            return None;
        }
        let limited = !mapped || model.kind == ObjectKind::Shack;
        let slope = if model.kind == ObjectKind::Shack {
            SHACK_SLOPE_DEG
        } else {
            SLOPE_DEG
        };
        if limited && self.input.heightmap.sample(at.0, at.1).slope_deg() > slope {
            return None;
        }
        let seat = seat_of(model, at, yaw, self.input.heightmap);
        (!limited || seat.buried_m <= BURIED_M).then_some(seat)
    }

    /// Whether an object of `kind` that was taken stands less than `metres` from `at`.
    pub(super) fn has_within(&self, kind: ObjectKind, at: Point, metres: f64) -> bool {
        self.taken
            .iter()
            .any(|&(k, p)| k == kind && (p.0 - at.0).hypot(p.1 - at.1) < metres)
    }

    /// The pieces of the sides of the shapes of `kind` that may come within `reach_m` of `at`, each with the half
    /// width of what stands on it; a piece may come more than once.
    pub(super) fn edges_near(
        &self,
        kind: KeepKind,
        at: Point,
        reach_m: f64,
    ) -> impl Iterator<Item = (Point, Point, f64)> + '_ {
        self.grid.edges_near(kind, at, reach_m)
    }

    /// Whether a shape of `kind` lies on `at`.
    pub(super) fn covers(&self, kind: KeepKind, at: Point) -> bool {
        self.grid.covers(kind, at)
    }

    /// The nearest shape of one of `kinds` whose edge is within `reach_m` of `at`: the distance to that edge, 0 on
    /// the shape, and the nearest point of its line (of its side, for an area).
    pub(super) fn nearest_shape(
        &self,
        kinds: &[KeepKind],
        at: Point,
        reach_m: f64,
    ) -> Option<(f64, Point)> {
        self.grid.nearest_shape(kinds, at, reach_m)
    }

    /// From now on `object`, and what it keeps open, is in the way.
    pub fn take(&mut self, object: &ForestObject) {
        self.taken.push((object.model.kind, object.at));
        for shape in kept_free(object) {
            self.grid.add(shape.kind, shape.outline);
        }
    }
}

/// How far around its outline an object keeps trees and bushes off (design 5.5).
fn clearance_m(kind: ObjectKind) -> (f64, f64) {
    match kind {
        ObjectKind::Stand => (2.0, 1.0),
        ObjectKind::Shack => (2.5, 2.5),
        ObjectKind::Rack | ObjectKind::Trap => (1.5, 1.0),
        ObjectKind::Anthill => (0.5, 0.5),
        ObjectKind::WoodPile => (1.0, 0.5),
    }
}

/// The point `(x, z)` of the model of `o` on the map.
fn on_map_of(o: &ForestObject, x: f64, z: f64) -> Point {
    let (sin, cos) = o.yaw.sin_cos();
    (o.at.0 + x * cos + z * sin, o.at.1 + z * cos - x * sin)
}

/// The middle of the face of the box of `o` that looks the way `(dx, dz)`, an axis of the model.
fn face(o: &ForestObject, (dx, dz): (f64, f64)) -> (f64, f64) {
    let ([x0, _, z0], [x1, _, z1]) = (o.model.shape.min, o.model.shape.max);
    let pick = |d: f64, low: f64, high: f64| {
        if d > 0.5 {
            high
        } else if d < -0.5 {
            low
        } else {
            f64::midpoint(low, high)
        }
    };
    (pick(dx, x0, x1), pick(dz, z0, z1))
}

/// What a stand keeps open: the sector in front of the side opposite to the ladder.
fn view(o: &ForestObject, (lx, lz): (f64, f64)) -> Vec<Point> {
    let (x, z) = face(o, (-lx, -lz));
    let apex = on_map_of(o, x, z);
    // the bearing of the view on the map, clockwise from north
    let bearing = (-lx).atan2(-lz) + o.yaw;
    let arc = (0..=ARC_STEPS).map(|k| {
        let part = f64::from(k) / f64::from(ARC_STEPS);
        let angle = bearing + VIEW_HALF_DEG.to_radians() * (2.0 * part - 1.0);
        (apex.0 + VIEW_M * angle.sin(), apex.1 + VIEW_M * angle.cos())
    });
    std::iter::once(apex).chain(arc).collect()
}

/// The strip in front of the foot of a ladder.
fn ladder_strip(o: &ForestObject, (lx, lz): (f64, f64)) -> Vec<Point> {
    let (x, z) = face(o, (lx, lz));
    [(0.0, -1.0), (1.0, -1.0), (1.0, 1.0), (0.0, 1.0)]
        .map(|(along, side)| {
            on_map_of(
                o,
                x + lx * along * LADDER_M - lz * side * LADDER_HALF_M,
                z + lz * along * LADDER_M + lx * side * LADDER_HALF_M,
            )
        })
        .to_vec()
}

/// What an object keeps free of plants (design 5.5): its outline with its distances, and for a stand the view, for
/// a shack the strip in front of its ladder.
#[must_use]
pub fn kept_free(o: &ForestObject) -> Vec<KeptShape> {
    let shape = |kind: KeepKind, outer: Vec<Point>, trees_m: f64, bushes_m: f64| KeptShape {
        kind,
        outline: Outline::Ring {
            outer,
            holes: Vec::new(),
        },
        trees_m,
        bushes_m,
        crown_air_m: None,
        way: None,
    };
    let (trees, bushes) = clearance_m(o.model.kind);
    let outline = o.model.shape.outline(o.at, o.yaw, 1.0).to_vec();
    let mut out = vec![shape(KeepKind::ForestObject, outline, trees, bushes)];
    let open = keep_free_m(KeepKind::StandView, crate::fill::Form::Tree);
    match (o.model.kind, o.model.ladder) {
        // bushes stay in the view
        (ObjectKind::Stand, Some(ladder)) => {
            out.push(shape(KeepKind::StandView, view(o, ladder), open, 0.0));
        }
        (ObjectKind::Shack, Some(ladder)) => {
            out.push(shape(
                KeepKind::StandView,
                ladder_strip(o, ladder),
                open,
                open,
            ));
        }
        _ => {}
    }
    out
}
