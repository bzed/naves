// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Earthwork shapes on the map: their outline and soft edge, picking them, changing one, deleting one and moving
//! one of their points.

use naves_core::edits::{By, NewShape, Shape, ShapeKind};

use super::EditSession;
use super::earthwork::SHAPES;
use super::hit::Target;
use super::overlay::{OverlayShape, end_ticks};
use super::properties::ShapeChange;
use crate::gui::NavesApp;
use crate::gui::levels::Level;
use crate::gui::selection::Selection;
use crate::gui::shortcuts::ToolId;
use crate::gui::viewport::{ViewEvent, WorldPoint};

/// The name of a kind in the item list.
#[must_use]
pub fn kind_name(kind: ShapeKind) -> &'static str {
    SHAPES
        .iter()
        .find(|s| s.kind == kind)
        .map_or("Shape", |s| s.name)
}

/// The points of a shape in map metres: its ring or its centre line. A point that cannot be projected is left out.
#[must_use]
pub fn points(session: &EditSession, shape: &Shape) -> Vec<WorldPoint> {
    let geo = if shape.kind.is_area() {
        &shape.ring
    } else {
        &shape.line
    };
    geo.iter()
        .filter_map(|&(lat, lon)| {
            let (x, y) = session.source.frame.to_map(lat, lon).ok()?;
            Some(WorldPoint { x, y })
        })
        .collect()
}

/// Twice the signed area of a ring: positive when it runs counter-clockwise.
fn signed_area(points: &[WorldPoint]) -> f64 {
    points
        .iter()
        .zip(points.iter().cycle().skip(1))
        .map(|(a, b)| a.x * b.y - b.x * a.y)
        .sum()
}

/// `points` moved sideways by `distance` (to the left of the direction of travel when positive), with mitred
/// corners that never stretch past twice the distance.
pub(in crate::gui) fn offset(
    points: &[WorldPoint],
    closed: bool,
    distance: f64,
) -> Vec<WorldPoint> {
    let mut clean: Vec<WorldPoint> = Vec::with_capacity(points.len());
    for &p in points {
        if clean
            .last()
            .is_none_or(|l| (l.x - p.x).hypot(l.y - p.y) > 1e-9)
        {
            clean.push(p);
        }
    }
    if closed
        && clean.len() > 1
        && let (Some(f), Some(l)) = (clean.first(), clean.last())
        && (f.x - l.x).hypot(f.y - l.y) <= 1e-9
    {
        clean.pop();
    }
    let n = clean.len();
    let normal = |a: WorldPoint, b: WorldPoint| {
        let (dx, dy) = (b.x - a.x, b.y - a.y);
        let len = dx.hypot(dy).max(1e-12);
        (-dy / len, dx / len)
    };
    (0..n)
        .filter_map(|i| {
            let here = *clean.get(i)?;
            let before = if i > 0 {
                clean.get(i - 1).copied()
            } else if closed {
                clean.get(n - 1).copied()
            } else {
                None
            };
            let after = if i + 1 < n {
                clean.get(i + 1).copied()
            } else if closed {
                clean.first().copied()
            } else {
                None
            };
            let (nx, ny) = match (before, after) {
                (Some(b), Some(a)) => {
                    let (n1, n2) = (normal(b, here), normal(here, a));
                    let (sx, sy) = (n1.0 + n2.0, n1.1 + n2.1);
                    let len = sx.hypot(sy);
                    if len < 1e-9 {
                        n1
                    } else {
                        let (ux, uy) = (sx / len, sy / len);
                        let miter = (ux * n1.0 + uy * n1.1).max(0.5);
                        (ux / miter, uy / miter)
                    }
                }
                (Some(b), None) => normal(b, here),
                (None, Some(a)) => normal(here, a),
                (None, None) => return None,
            };
            Some(WorldPoint {
                x: here.x + nx * distance,
                y: here.y + ny * distance,
            })
        })
        .collect()
}

/// A point of a shape that is being moved: its index and where it is now.
pub type Moving = Option<(u64, usize, WorldPoint)>;

/// The overlay of every shape: the outline, the dotted soft edge, and for the selected one the points. `scale` is
/// `project.scale.horizontal`: sizes in the file are real metres.
#[must_use]
pub fn overlay(
    session: &EditSession,
    selected: Option<u64>,
    scale: f64,
    moving: Moving,
) -> Vec<OverlayShape> {
    let (mut shapes, mut ticks, mut handles) = (Vec::new(), Vec::new(), Vec::new());
    for shape in &session.source.terrain.shapes {
        let mut pts = points(session, shape);
        if let Some((id, index, to)) = moving
            && id == shape.id
            && let Some(p) = pts.get_mut(index)
        {
            *p = to;
        }
        let dashed = shape.stage == naves_core::edits::Stage::Finish;
        let is_selected = selected == Some(shape.id);
        let blend = shape.blend_m * scale;
        if shape.kind.is_area() {
            if pts.len() < 3 {
                continue;
            }
            let outwards = if signed_area(&pts) > 0.0 {
                -blend
            } else {
                blend
            };
            shapes.push(OverlayShape::Ring {
                points: pts.clone(),
                closed: true,
                dashed,
                selected: is_selected,
            });
            if blend > 0.0 {
                shapes.push(OverlayShape::Band {
                    points: offset(&pts, true, outwards),
                    closed: true,
                });
            }
        } else {
            if pts.len() < 2 {
                continue;
            }
            let half = shape.width_m.unwrap_or(0.0) * scale / 2.0;
            for side in [1.0, -1.0] {
                shapes.push(OverlayShape::Ring {
                    points: offset(&pts, false, side * half),
                    closed: false,
                    dashed,
                    selected: is_selected,
                });
                if blend > 0.0 {
                    shapes.push(OverlayShape::Band {
                        points: offset(&pts, false, side * (half + blend)),
                        closed: false,
                    });
                }
            }
            if shape.by == By::User {
                ticks.extend(end_ticks(&pts));
            }
        }
        if is_selected {
            handles.extend(pts.iter().copied().map(OverlayShape::Handle));
        }
    }
    shapes.append(&mut ticks);
    shapes.append(&mut handles);
    shapes
}

fn distance(at: WorldPoint, a: WorldPoint, b: WorldPoint) -> f64 {
    let (dx, dy) = (b.x - a.x, b.y - a.y);
    let length2 = dx * dx + dy * dy;
    let along = if length2 > 0.0 {
        (((at.x - a.x) * dx + (at.y - a.y) * dy) / length2).clamp(0.0, 1.0)
    } else {
        0.0
    };
    (at.x - a.x - along * dx).hypot(at.y - a.y - along * dy)
}

/// The distance from `at` to the nearest segment of `points`.
fn distance_to(at: WorldPoint, points: &[WorldPoint], closed: bool) -> f64 {
    let mut best = points
        .first()
        .map_or(f64::INFINITY, |p| (p.x - at.x).hypot(p.y - at.y));
    for pair in points.windows(2) {
        if let [a, b] = pair {
            best = best.min(distance(at, *a, *b));
        }
    }
    if closed && let (Some(&first), Some(&last)) = (points.first(), points.last()) {
        best = best.min(distance(at, last, first));
    }
    best
}

/// Whether `at` is inside the ring (even-odd).
pub(in crate::gui) fn inside(at: WorldPoint, ring: &[WorldPoint]) -> bool {
    let mut odd = false;
    for (a, b) in ring.iter().zip(ring.iter().cycle().skip(1)) {
        if (a.y > at.y) != (b.y > at.y) && at.x < (b.x - a.x) * (at.y - a.y) / (b.y - a.y) + a.x {
            odd = !odd;
        }
    }
    odd
}

/// The shape a click at `at` picks: the highest id that matches. With `core` a click inside an area or on the
/// width of a line counts; without it only a click within `tol_m` of the outline does.
#[must_use]
pub fn hit(
    session: &EditSession,
    at: WorldPoint,
    tol_m: f64,
    scale: f64,
    core: bool,
) -> Option<u64> {
    let mut found = None;
    for shape in &session.source.terrain.shapes {
        let pts = points(session, shape);
        let matches = if shape.kind.is_area() {
            pts.len() >= 3 && ((core && inside(at, &pts)) || distance_to(at, &pts, true) <= tol_m)
        } else {
            let half = shape.width_m.unwrap_or(0.0) * scale / 2.0;
            let d = distance_to(at, &pts, false);
            pts.len() >= 2
                && if core {
                    d <= half.max(tol_m)
                } else {
                    (d - half).abs() <= tol_m
                }
        };
        if matches {
            found = Some(shape.id);
        }
    }
    found
}

/// What a click on shape `id` selects.
#[must_use]
pub fn selection(session: &EditSession, id: u64) -> Option<Selection> {
    let shape = session.source.terrain.shapes.iter().find(|s| s.id == id)?;
    let pts = points(session, shape);
    let count = f64::from(u32::try_from(pts.len()).unwrap_or(u32::MAX)).max(1.0);
    let at = WorldPoint {
        x: pts.iter().map(|p| p.x).sum::<f64>() / count,
        y: pts.iter().map(|p| p.y).sum::<f64>() / count,
    };
    Some(Selection {
        level: Level::Terrain,
        title: kind_name(shape.kind).to_string(),
        rows: Vec::new(),
        origin: None,
        at,
        span_m: None,
        target: Some(Target::Shape(id)),
    })
}

/// The shape as a [`NewShape`], to replace it with a changed copy.
fn to_new(shape: &Shape) -> NewShape {
    NewShape {
        kind: shape.kind,
        ring: shape.ring.clone(),
        line: shape.line.clone(),
        width_m: shape.width_m,
        target: shape.target,
        from: shape.from,
        to: shape.to,
        height_m: shape.height_m,
        blend_m: shape.blend_m,
        stage: shape.stage,
        attached: shape.attached,
        by: shape.by,
    }
}

/// The shape with `change` made, or `None` when the change does not apply to its kind.
fn changed(shape: &Shape, change: &ShapeChange) -> Option<NewShape> {
    let mut new = to_new(shape);
    match *change {
        ShapeChange::Target(h) => new.target = shape.target.is_some().then_some(h),
        ShapeChange::From(h) => new.from = shape.from.is_some().then_some(h),
        ShapeChange::To(h) => new.to = shape.to.is_some().then_some(h),
        ShapeChange::HeightM(v) => new.height_m = shape.height_m.is_some().then_some(v),
        ShapeChange::WidthM(v) => new.width_m = shape.width_m.is_some().then_some(v),
        ShapeChange::BlendM(v) => new.blend_m = v,
        ShapeChange::Stage(stage) => new.stage = stage,
        ShapeChange::Delete => return None,
    }
    // a field the kind does not have stays absent, so the change is refused
    let applies = match change {
        ShapeChange::Target(_) => new.target.is_some(),
        ShapeChange::From(_) => new.from.is_some(),
        ShapeChange::To(_) => new.to.is_some(),
        ShapeChange::HeightM(_) => new.height_m.is_some(),
        ShapeChange::WidthM(_) => new.width_m.is_some(),
        _ => true,
    };
    applies.then_some(new)
}

impl NavesApp {
    /// The shape selected, when one is.
    pub(in crate::gui) fn selected_shape(&self) -> Option<u64> {
        match self.selection.as_ref()?.target.as_ref()? {
            Target::Shape(id) => Some(*id),
            _ => None,
        }
    }

    /// The DEM ground in real metres where each height of `shape` is measured, as the build does; empty until the
    /// elevation data is loaded.
    pub(in crate::gui) fn shape_ground(&self, shape: &Shape) -> super::properties::ShapeGround {
        use naves_core::edits::{HeightSlot, height_reference};
        let (Some(session), crate::gui::worker::HeightmapState::Ready(data)) =
            (self.edit.session(), &self.heightmap)
        else {
            return super::properties::ShapeGround::default();
        };
        let pts: Vec<(f64, f64)> = points(session, shape).iter().map(|p| (p.x, p.y)).collect();
        let scale = self.form.project.scale.height;
        let at = |slot| {
            let (x, y) = height_reference(shape.kind, slot, &pts)?;
            let ground = f64::from(data.dem.sample(x, y).height) / scale;
            ground.is_finite().then_some(ground)
        };
        super::properties::ShapeGround {
            target: at(HeightSlot::Target),
            from: at(HeightSlot::From),
            to: at(HeightSlot::To),
        }
    }

    /// The shapes of the overlay, with the one being moved.
    pub(in crate::gui) fn shape_outlines(&self) -> Vec<OverlayShape> {
        let Some(session) = self.edit.session() else {
            return Vec::new();
        };
        let moving = self.pending.shape_drag().map(|d| (d.id, d.index, d.at));
        overlay(
            session,
            self.selected_shape(),
            self.form.project.scale.horizontal,
            moving,
        )
    }

    /// The shape a click at `at` picks on the active level, ahead of what the level's own pick finds: on the
    /// Terrain level the inside of an area or the width of a line.
    pub(in crate::gui) fn shape_at(&self, at: WorldPoint, core: bool) -> Option<Selection> {
        let session = self.edit.session()?;
        let id = hit(
            session,
            at,
            self.hit_tolerance_m(),
            self.form.project.scale.horizontal,
            core,
        )?;
        selection(session, id)
    }

    /// Changes one property of shape `id`: one edit, one undo step. A change that changes nothing is not an edit.
    pub(in crate::gui) fn change_shape(
        &mut self,
        id: u64,
        change: &ShapeChange,
    ) -> Result<(), String> {
        let Some(session) = self.edit.session() else {
            return Err("The edit cannot be made: the map is not ready".to_string());
        };
        let Some(shape) = session.source.terrain.shapes.iter().find(|s| s.id == id) else {
            return Err("The edit cannot be made: the shape is not there any more".to_string());
        };
        if *change == ShapeChange::Delete {
            return self.delete_shape(id);
        }
        let Some(new) = changed(shape, change) else {
            return Ok(());
        };
        if Shape::from_new(id, new.clone()) == *shape {
            return Ok(());
        }
        self.edit_terrain(|edits, _| edits.replace_shape(id, new))
    }

    /// Deletes shape `id` as one undo step.
    pub(in crate::gui) fn delete_shape(&mut self, id: u64) -> Result<(), String> {
        let result = self.edit_terrain(|edits, _| edits.delete(id));
        if result.is_ok() {
            self.selection = None;
        }
        result
    }

    /// Moves one point of shape `id` to `to`: one edit.
    fn move_shape_point(&mut self, id: u64, index: usize, to: WorldPoint) {
        let Some(session) = self.edit.session() else {
            return;
        };
        let Some(shape) = session.source.terrain.shapes.iter().find(|s| s.id == id) else {
            return;
        };
        let geo = match session.source.frame.to_geo(to.x, to.y) {
            Ok(geo) => geo,
            Err(e) => {
                self.set_edit_problem(format!("The edit cannot be made: {e}"));
                return;
            }
        };
        if points(session, shape)
            .get(index)
            .is_some_and(|p| (p.x - to.x).hypot(p.y - to.y) < 0.01)
        {
            return; // not moved
        }
        let mut new = to_new(shape);
        let list = if shape.kind.is_area() {
            &mut new.ring
        } else {
            &mut new.line
        };
        let Some(slot) = list.get_mut(index) else {
            return;
        };
        *slot = geo;
        self.edit_terrain(|edits, _| edits.replace_shape(id, new))
            .ok(); // an error is a problem already
    }
}

/// A point of the selected shape being moved.
#[derive(Debug, Clone, Copy)]
pub struct ShapeDrag {
    /// The shape.
    pub id: u64,
    /// The index of the point.
    pub index: usize,
    /// Where the pointer is.
    pub at: WorldPoint,
}

/// Move on a selected shape: press on one of its points, drag, release. `true` when the event was for the shape,
/// so that the level's own Move does not also see it.
pub fn move_event(app: &mut NavesApp, event: &ViewEvent) -> bool {
    if app.tool != ToolId::MOVE {
        return false;
    }
    match *event {
        ViewEvent::Press { at, .. } => {
            let Some(id) = app.selected_shape() else {
                return false;
            };
            let tol = app.hit_tolerance_m();
            let Some(session) = app.edit.session() else {
                return false;
            };
            let Some(shape) = session.source.terrain.shapes.iter().find(|s| s.id == id) else {
                return false;
            };
            let nearest = points(session, shape)
                .iter()
                .enumerate()
                .map(|(i, p)| (i, (p.x - at.x).hypot(p.y - at.y)))
                .filter(|&(_, d)| d <= tol)
                .min_by(|a, b| a.1.total_cmp(&b.1));
            match nearest {
                Some((index, _)) => {
                    app.pending
                        .set_shape_drag(Some(ShapeDrag { id, index, at }));
                    true
                }
                None => false,
            }
        }
        ViewEvent::Drag { at, .. } => app.pending.shape_drag_to(at),
        ViewEvent::Release { at, .. } => match app.pending.take_shape_drag() {
            Some(drag) => {
                app.move_shape_point(drag.id, drag.index, at);
                true
            }
            None => false,
        },
        _ => false,
    }
}
