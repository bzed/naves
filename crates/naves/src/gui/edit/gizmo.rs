// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The gizmo of the 3D view: the arrows, rings and the handle that move, turn and scale the selected object. This is
//! its mathematics: where the handles are on the screen, which one is under the pointer and what a drag of it asks for.
//! It knows neither the object nor the window: the view holds the pointer and the camera, the editor makes the edit
//! (`gizmo_tool`).
//!
//! **Axes** are those of the view: x east, y north, z up. A turn is counted counter-clockwise as seen from the tip of
//! its axis. A drag is measured from its press, never from the frame before, so that nothing adds up.

use eframe::egui::{Pos2, Rect, Vec2};
use naves_core::objects::PlacedObject;
use naves_export::transform::{Orientation, object_matrix, object_transform};
use naves_render::{Camera, DVec2, DVec3, Ray};

use super::place::{SNAP_DEG, turned_yaw, wrap_yaw};
use crate::gui::viewport::terrain::{ndc, screen_of};

/// How long an arrow is and how wide a ring from the middle, in points of the screen.
pub const SIZE_PT: f32 = 90.0;
/// How near to a handle the pointer grabs it, in points.
pub const GRAB_PT: f32 = 8.0;
/// The radius of the disc with the letter of a handle, in points. All of it belongs to the handle.
pub const TAG_PT: f32 = 8.5;
/// How far the disc of an arrow is from its tip, in points.
const TAG_GAP_PT: f32 = 4.0;
/// Where the arrows begin, as a share of their length: the middle is left to the object.
const START: f64 = 0.2;
/// An axis nearer to the line of sight than this has no arrow, and a ring this near to its edge turns by the way along
/// it: 10 degrees. The body is not dragged in a plane that is nearer to the line of sight either.
const NARROW: f64 = 10.0 * std::f64::consts::PI / 180.0;
/// The parts a ring is drawn and picked with.
const RING_PARTS: u32 = 64;
/// The shortest distance a scale is measured from, in points: it would divide by zero.
const SCALE_ARM_PT: f64 = 8.0;
/// Where the scale handle points on the screen.
const SCALE_WAY: Vec2 = Vec2::new(
    std::f32::consts::FRAC_1_SQRT_2,
    -std::f32::consts::FRAC_1_SQRT_2,
);
/// The axes of the world: east, north, up.
pub const WORLD_AXES: [DVec3; 3] = [DVec3::X, DVec3::Y, DVec3::Z];

/// An axis of the gizmo.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Axis {
    /// East, or to the right of the model.
    X,
    /// North, or forward.
    Y,
    /// Up.
    Z,
}

/// A part of the gizmo that can be dragged.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Handle {
    /// The arrow along an axis.
    Move(Axis),
    /// The ring around an axis.
    Turn(Axis),
    /// The one handle of the uniform scale.
    Scale,
}

/// What a drag asks for, measured from its press.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Pull {
    /// So many map metres east and north.
    Level(DVec2),
    /// So many map metres up.
    Lift(f64),
    /// A turn.
    Around {
        /// The unit vector it goes around.
        axis: DVec3,
        /// Degrees, counter-clockwise seen from the tip of the axis.
        deg: f64,
    },
    /// So many times as large.
    Times(f64),
}

/// How the 3D view looks at the world.
#[derive(Debug, Clone, Copy)]
pub struct Eye {
    /// The camera.
    pub camera: Camera,
    /// Where the view is on the screen.
    pub rect: Rect,
}

impl Eye {
    /// Where `at` is on the screen; [`None`] behind the camera.
    #[must_use]
    pub fn screen(&self, at: DVec3) -> Option<Pos2> {
        screen_of(&self.camera, self.rect, at)
    }

    /// The ray through the screen position `pos`; [`None`] for one that is nowhere.
    fn ray(&self, pos: Pos2) -> Option<Ray> {
        let (w, h) = (f64::from(self.rect.width()), f64::from(self.rect.height()));
        let ray = self.camera.ray(ndc(self.rect, pos), w / h);
        ray.dir.is_normalized().then_some(ray)
    }

    /// The metres a point of the screen covers at `at`; [`None`] behind the camera.
    #[must_use]
    pub fn metres_per_point(&self, at: DVec3) -> Option<f64> {
        let depth = (at - self.camera.eye).dot(self.camera.direction());
        let per_point =
            2.0 * depth * (self.camera.fov_y / 2.0).tan() / f64::from(self.rect.height());
        (per_point.is_finite() && per_point > 0.0).then_some(per_point)
    }
}

/// The gizmo at an object.
#[derive(Debug, Clone, PartialEq)]
pub struct Gizmo {
    /// The point it is about: the zero of the model.
    pub anchor: DVec3,
    /// The unit vectors of its axes, as [`Axis`] names them.
    pub axes: [DVec3; 3],
    /// What can be dragged.
    pub handles: Vec<Handle>,
}

impl Gizmo {
    /// The unit vector of `axis`.
    #[must_use]
    pub fn axis(&self, axis: Axis) -> DVec3 {
        let [x, y, z] = self.axes;
        match axis {
            Axis::X => x,
            Axis::Y => y,
            Axis::Z => z,
        }
    }

    /// Whether it is drawn: its middle is in the view.
    #[must_use]
    pub fn is_seen(&self, eye: &Eye) -> bool {
        eye.screen(self.anchor)
            .is_some_and(|pos| eye.rect.contains(pos))
    }

    /// The metres that make [`SIZE_PT`] at the anchor.
    fn radius(&self, eye: &Eye) -> Option<f64> {
        Some(eye.metres_per_point(self.anchor)? * f64::from(SIZE_PT))
    }

    /// How far `axis` is from the line of sight, as the cosine: 1 along it.
    fn along_the_sight(&self, eye: &Eye, axis: DVec3) -> f64 {
        (self.anchor - eye.camera.eye)
            .normalize_or_zero()
            .dot(axis)
            .abs()
    }

    /// The line of `handle` on the screen, from its start to its tip; [`None`] for one that is not offered from here.
    /// A ring is closed: its first point is its last.
    #[must_use]
    pub fn line(&self, eye: &Eye, handle: Handle) -> Option<Vec<Pos2>> {
        let radius = self.radius(eye)?;
        match handle {
            Handle::Move(axis) => {
                let axis = self.axis(axis);
                if self.along_the_sight(eye, axis) > NARROW.cos() {
                    return None;
                }
                [START, 1.0]
                    .iter()
                    .map(|share| eye.screen(self.anchor + axis * (radius * share)))
                    .collect()
            }
            Handle::Turn(axis) => {
                let ring = self.ring(eye, axis)?;
                ring.into_iter().map(|at| eye.screen(at)).collect()
            }
            Handle::Scale => {
                let zero = eye.screen(self.anchor)?;
                #[expect(clippy::cast_possible_truncation, reason = "a constant share")]
                let start = START as f32;
                Some(vec![
                    zero + SCALE_WAY * (SIZE_PT * start),
                    zero + SCALE_WAY * SIZE_PT,
                ])
            }
        }
    }

    /// The ring around `axis` in the world, closed: its first point is its last.
    #[must_use]
    pub fn ring(&self, eye: &Eye, axis: Axis) -> Option<Vec<DVec3>> {
        let radius = self.radius(eye)?;
        let (u, v) = across(self.axis(axis));
        let point = |part: u32| {
            let turn = f64::from(part % RING_PARTS) / f64::from(RING_PARTS);
            let (sin, cos) = (turn * std::f64::consts::TAU).sin_cos();
            self.anchor + (u * cos + v * sin) * radius
        };
        Some((0..=RING_PARTS).map(point).collect())
    }

    /// The end of the arrow or of the scale handle; [`None`] for a ring, and for one that is not offered from here.
    #[must_use]
    pub fn tip(&self, eye: &Eye, handle: Handle) -> Option<Pos2> {
        match handle {
            Handle::Turn(_) => None,
            Handle::Move(_) | Handle::Scale => self.line(eye, handle)?.last().copied(),
        }
    }

    /// The middle of the disc with the letter of `handle`; [`None`] for one without a letter, and for one that is not
    /// offered from here. An arrow has it beyond its tip, a ring where it is furthest from the lines of the other rings.
    #[must_use]
    pub fn letter(&self, eye: &Eye, handle: Handle) -> Option<Pos2> {
        let line = self.line(eye, handle)?;
        match handle {
            Handle::Move(_) => {
                let [from, to] = *line.as_slice() else {
                    return None;
                };
                return Some(to + (to - from).normalized() * (TAG_PT + TAG_GAP_PT));
            }
            Handle::Turn(_) => {}
            Handle::Scale => return None,
        }
        let others = self.handles.iter().filter(|other| **other != handle);
        let others: Vec<_> = others.filter_map(|&other| self.line(eye, other)).collect();
        // the middle too, for a ring that is alone
        let zero = eye.screen(self.anchor)?;
        let clear = |at: Pos2| {
            let lines = others.iter().filter_map(|other| off_the_line(at, other));
            lines.fold((at - zero).length(), f32::min)
        };
        // every fourth point is near enough to the best one
        line.into_iter()
            .step_by(4)
            .max_by(|a, b| clear(*a).total_cmp(&clear(*b)))
    }

    /// The handle under the screen position `pos`: the one whose letter is there, else the nearest line within
    /// [`GRAB_PT`].
    #[must_use]
    pub fn pick(&self, eye: &Eye, pos: Pos2) -> Option<Handle> {
        if !self.is_seen(eye) || !eye.rect.contains(pos) {
            return None;
        }
        self.handles
            .iter()
            .filter_map(|&handle| {
                let line = off_the_line(pos, &self.line(eye, handle)?);
                let line = line.filter(|near| *near <= GRAB_PT);
                // on the disc this is less than nothing: a letter is drawn over the lines
                let letter = self
                    .letter(eye, handle)
                    .map(|at| (pos - at).length() - TAG_PT);
                let letter = letter.filter(|near| *near <= 0.0);
                Some((handle, letter.or(line)?))
            })
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(handle, _)| handle)
    }
}

/// How far `pos` is from `line`; [`None`] for one of less than two points.
fn off_the_line(pos: Pos2, line: &[Pos2]) -> Option<f32> {
    line.windows(2)
        .filter_map(|ends| match ends {
            [a, b] => Some(distance(pos, *a, *b)),
            _ => None,
        })
        .min_by(f32::total_cmp)
}

/// How far `pos` is from the line from `a` to `b`.
fn distance(pos: Pos2, a: Pos2, b: Pos2) -> f32 {
    let along = b - a;
    let length = along.length_sq();
    let share = if length > 0.0 {
        ((pos - a).dot(along) / length).clamp(0.0, 1.0)
    } else {
        0.0
    };
    (pos - (a + along * share)).length()
}

/// Two unit vectors across `axis`, such that the turn from the first to the second is counter-clockwise about it: for
/// east they are north and up, for north up and east, for up north and west.
fn across(axis: DVec3) -> (DVec3, DVec3) {
    // the axis of the world that is furthest from it
    let other = if axis.y.abs() < 0.8 && axis.y.abs() <= axis.x.abs().max(axis.z.abs()) {
        DVec3::Y
    } else {
        DVec3::Z
    };
    let v = axis.cross(other).normalize_or_zero();
    (v.cross(axis), v)
}

/// What the pointer holds, and how a drag of it is read.
#[derive(Debug, Clone, Copy)]
enum Way {
    /// Along `axis` through `anchor`; the press was `from` metres along it.
    Along {
        anchor: DVec3,
        axis: DVec3,
        from: f64,
    },
    /// Around `axis`, in the plane of the ring; the press was at the angle `from`, in radians.
    Around {
        anchor: DVec3,
        axis: DVec3,
        from: f64,
    },
    /// Around `axis`, whose ring is seen from its edge: along `tangent` on the screen from the point `from`.
    Edge {
        axis: DVec3,
        tangent: Vec2,
        from: Pos2,
    },
    /// Away from `anchor`; the press was `from` points off.
    Away { anchor: DVec3, from: f64 },
    /// In the plane through `from` with this `normal`: the level one, or one tilted towards the eye (see
    /// [`Grip::body`]).
    Body { from: DVec3, normal: DVec3 },
}

/// A handle, or the body of the object, that is being dragged.
#[derive(Debug, Clone, Copy)]
pub struct Grip {
    way: Way,
    last: Option<Pull>,
}

impl Grip {
    /// Takes hold of `handle` of `gizmo` at the screen position `pos`.
    #[must_use]
    pub fn on(eye: &Eye, gizmo: &Gizmo, handle: Handle, pos: Pos2) -> Option<Self> {
        let anchor = gizmo.anchor;
        let way = match handle {
            Handle::Move(axis) => {
                let axis = gizmo.axis(axis);
                Way::Along {
                    anchor,
                    axis,
                    from: along(&eye.ray(pos)?, anchor, axis)?,
                }
            }
            Handle::Turn(axis) => {
                let axis = gizmo.axis(axis);
                if gizmo.along_the_sight(eye, axis) < NARROW.sin() {
                    Way::Edge {
                        axis,
                        tangent: tangent(eye, gizmo, axis)?,
                        from: pos,
                    }
                } else {
                    Way::Around {
                        anchor,
                        axis,
                        from: angle(&eye.ray(pos)?, anchor, axis)?,
                    }
                }
            }
            Handle::Scale => Way::Away {
                anchor,
                from: arm(eye, anchor, pos)?,
            },
        };
        Some(Self { way, last: None })
    }

    /// Takes hold of the object itself at the screen position `pos`, which is the point `at` of it.
    ///
    /// The drag goes in the level plane through that point. Near the height of the eye a point of the screen would be
    /// many metres there, so a plane that the ray meets under [`NARROW`] is tilted about the level line across the
    /// view, just so far that the ray meets it at that angle; what counts of the way in it is its level part.
    #[must_use]
    pub fn body(eye: &Eye, pos: Pos2, at: DVec3) -> Option<Self> {
        let ray = eye.ray(pos)?;
        let up = ray.dir.z.clamp(-1.0, 1.0).asin();
        let normal = if up.abs() < NARROW {
            // how steeply the plane rises away from the eye: at the 10 degrees it is level from both sides
            let rises = if up > 0.0 { up - NARROW } else { up + NARROW };
            let ahead = ray.dir.with_z(0.0).normalize_or_zero();
            DVec3::Z * rises.cos() - ahead * rises.sin()
        } else {
            DVec3::Z
        };
        Some(Self {
            way: Way::Body {
                from: in_the_plane(&ray, at, normal)?,
                normal,
            },
            last: None,
        })
    }

    /// What the drag to the screen position `pos` asks for. Where that is nothing (over the horizon, behind the
    /// camera), what it asked for last; [`None`] when there was nothing yet.
    pub fn pull(&mut self, eye: &Eye, pos: Pos2) -> Option<Pull> {
        if let Some(pull) = self.asked(eye, pos) {
            self.last = Some(pull);
        }
        self.last
    }

    fn asked(&self, eye: &Eye, pos: Pos2) -> Option<Pull> {
        match self.way {
            Way::Along { anchor, axis, from } => {
                let metres = finite(along(&eye.ray(pos)?, anchor, axis)? - from)?;
                Some(if axis.z.abs() > 0.5 {
                    Pull::Lift(metres * axis.z)
                } else {
                    Pull::Level(DVec2::new(axis.x, axis.y) * metres)
                })
            }
            Way::Around { anchor, axis, from } => {
                let deg = finite((angle(&eye.ray(pos)?, anchor, axis)? - from).to_degrees())?;
                // the short way round
                let deg = (deg + 180.0).rem_euclid(360.0) - 180.0;
                Some(Pull::Around { axis, deg })
            }
            Way::Edge {
                axis,
                tangent,
                from,
            } => {
                let deg = finite(f64::from((pos - from).dot(tangent) / SIZE_PT).to_degrees())?;
                Some(Pull::Around { axis, deg })
            }
            Way::Away { anchor, from } => Some(Pull::Times(finite(arm(eye, anchor, pos)? / from)?)),
            Way::Body { from, normal } => {
                let at = in_the_plane(&eye.ray(pos)?, from, normal)?;
                Some(Pull::Level(DVec2::new(at.x - from.x, at.y - from.y)))
            }
        }
    }
}

fn finite(v: f64) -> Option<f64> {
    v.is_finite().then_some(v)
}

/// The point of the line along the unit vector `axis` through `anchor` that is nearest to `ray`, in metres from the
/// anchor; [`None`] when it is behind the eye or the two run side by side.
fn along(ray: &Ray, anchor: DVec3, axis: DVec3) -> Option<f64> {
    let to = anchor - ray.origin;
    let slant = axis.dot(ray.dir);
    let apart = 1.0 - slant * slant;
    if apart < 1e-9 {
        return None;
    }
    let metres = finite((slant * ray.dir.dot(to) - axis.dot(to)) / apart)?;
    let before_the_eye = ray.dir.dot(to) + metres * slant;
    (before_the_eye > 0.0).then_some(metres)
}

/// Where `ray` meets the plane through `at` with the normal `axis`.
fn in_the_plane(ray: &Ray, at: DVec3, axis: DVec3) -> Option<DVec3> {
    let way = (at - ray.origin).dot(axis) / ray.dir.dot(axis);
    let hit = ray.origin + ray.dir * way;
    (way > 0.0 && hit.is_finite()).then_some(hit)
}

/// The angle around `axis` where `ray` meets the plane of its ring, in radians.
fn angle(ray: &Ray, anchor: DVec3, axis: DVec3) -> Option<f64> {
    let (u, v) = across(axis);
    let arm = in_the_plane(ray, anchor, axis)? - anchor;
    finite(arm.dot(v).atan2(arm.dot(u)))
}

/// Which way the near side of the ring around `axis` goes on the screen when it turns counter-clockwise.
fn tangent(eye: &Eye, gizmo: &Gizmo, axis: DVec3) -> Option<Vec2> {
    let radius = gizmo.radius(eye)?;
    let to_the_eye = eye.camera.eye - gizmo.anchor;
    let near = (to_the_eye - axis * axis.dot(to_the_eye)).normalize_or_zero();
    let on = gizmo.anchor + near * radius;
    let way = eye.screen(on + axis.cross(near) * (radius * 0.1))? - eye.screen(on)?;
    (way.length() > 0.0).then(|| way.normalized())
}

/// How far `pos` is from `anchor` on the screen, in points, never less than [`SCALE_ARM_PT`].
fn arm(eye: &Eye, anchor: DVec3, pos: Pos2) -> Option<f64> {
    let distance = finite(f64::from((pos - eye.screen(anchor)?).length()))?;
    Some(distance.max(SCALE_ARM_PT))
}

/// How a model is turned, in degrees, as its entry has it: the roll first, then the pitch, then the yaw (see
/// [`naves_export::transform`]).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
#[expect(
    clippy::struct_field_names,
    reason = "named as the fields of a placed model, which are in degrees"
)]
pub struct Turn {
    /// Clockwise from north.
    pub yaw_deg: f64,
    /// Nose up.
    pub pitch_deg: f64,
    /// Right side down.
    pub roll_deg: f64,
}

/// Where the axes of a model turned by `turn` point: its right, forward and up.
#[must_use]
pub fn axes_of(turn: Turn) -> [DVec3; 3] {
    // the transform of the world file, so that there is one rule
    let object = PlacedObject {
        id: None,
        model: String::new(),
        x: 0.0,
        y: 0.0,
        yaw: turn.yaw_deg.to_radians(),
        scale: 1.0,
    };
    let free = Orientation::Free {
        pitch_rad: turn.pitch_deg.to_radians(),
        roll_rad: turn.roll_deg.to_radians(),
    };
    let [right, up, forward, _] = object_matrix(&object_transform(&object, 0.0, free, None))
        .map(|[x, y, z, _]| DVec3::new(f64::from(x), f64::from(y), f64::from(z)));
    [right, forward, up]
}

/// The axes a model with this yaw is moved along: to its right and forward, both level, and up.
#[must_use]
pub fn level_axes(yaw_deg: f64) -> [DVec3; 3] {
    let (sin, cos) = yaw_deg.to_radians().sin_cos();
    [
        DVec3::new(cos, -sin, 0.0),
        DVec3::new(sin, cos, 0.0),
        DVec3::Z,
    ]
}

impl Turn {
    /// The turn of a model whose axes point to `right`, `forward` and `up`, to the hundredth of a degree: the other way
    /// round of [`axes_of`].
    #[must_use]
    pub fn of_axes([right, forward, up]: [DVec3; 3]) -> Self {
        let level = forward.x.hypot(forward.y);
        let pitch = forward.z.atan2(level);
        // straight up or down the yaw and the roll go around one axis: all of it is yaw
        let yaw = if level < 1e-6 {
            (-right.y).atan2(right.x)
        } else {
            forward.x.atan2(forward.y)
        };
        // the roll is measured from where that yaw and pitch put the right side: near the vertical, where the yaw is
        // worth little, it makes up for what is wrong with it
        let (sin, cos) = yaw.sin_cos();
        let (pitch_sin, pitch_cos) = pitch.sin_cos();
        let unrolled_right = DVec3::new(cos, -sin, 0.0);
        let unrolled_up = DVec3::new(-pitch_sin * sin, -pitch_sin * cos, pitch_cos);
        let roll = up.dot(unrolled_right).atan2(up.dot(unrolled_up));
        Self {
            // wrapping a negative one may leave the hundredths, and rounding one may reach 360
            yaw_deg: wrap_yaw(hundredths(wrap_yaw(yaw.to_degrees()))),
            pitch_deg: hundredths(pitch.to_degrees()),
            roll_deg: hundredths(roll.to_degrees()),
        }
    }

    /// This turn and then one by `deg` degrees counter-clockwise about the unit vector `axis` of the world.
    #[must_use]
    pub fn around(self, axis: DVec3, deg: f64) -> Self {
        let (sin, cos) = deg.to_radians().sin_cos();
        let turned = |v: DVec3| v * cos + axis.cross(v) * sin + axis * (axis.dot(v) * (1.0 - cos));
        Self::of_axes(axes_of(self).map(turned))
    }

    /// What a drag of a ring by `deg` degrees makes of this turn: about the vertical it changes the yaw as the map does,
    /// about another axis it is a turn by whole steps of [`SNAP_DEG`]. Back where it began it is this turn again.
    #[must_use]
    pub fn dragged(self, axis: DVec3, deg: f64) -> Self {
        if deg.abs() <= f64::EPSILON {
            return self;
        }
        if axis.z > 1.0 - 1e-9 {
            return Self {
                yaw_deg: turned_yaw(self.yaw_deg, deg),
                ..self
            };
        }
        let snapped = (deg / SNAP_DEG).round() * SNAP_DEG;
        if snapped.abs() < SNAP_DEG / 2.0 {
            return self;
        }
        self.around(axis, snapped)
    }
}

/// `v` to the hundredth, and never a negative zero.
#[must_use]
pub fn hundredths(v: f64) -> f64 {
    (v * 100.0).round() / 100.0 + 0.0
}
