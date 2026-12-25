// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! How the gizmo looks in the 3D view: lines with a dark edge, a letter for each axis, and the handle under the pointer
//! in a ring of light. The size is that of the screen, so it is drawn over the picture, not in it.
//!
//! The pointer is here too: what it holds, from the press to the release. The editor makes the edit of it.

use eframe::egui::{self, Color32, PointerButton, Pos2, Shape, Stroke, Vec2, vec2};
use naves_render::{DVec3, Hit, ObjectKey};

use super::{DragRole, Pointed, ViewEvent, ViewKind, drag_role};
use crate::gui::edit::gizmo::{Axis, Eye, Gizmo, Grip, Handle, TAG_PT};
use crate::gui::theme::gizmo as colours;

/// The width of a line and of its dark edge on each side, in points.
const LINE_PT: f32 = 3.0;
const EDGE_PT: f32 = 1.5;
/// The same for the handle under the pointer, and the ring of light between the two.
const MARKED_LINE_PT: f32 = 5.0;
const MARK_PT: f32 = 1.5;
/// The width of the half of a ring that is behind the object.
const BACK_PT: f32 = 1.5;
/// How strongly the handles are drawn that are not held, during a drag.
const REST: f32 = 0.3;
/// The length and half the width of the head of an arrow.
const HEAD_PT: (f32, f32) = (13.0, 5.5);
/// Half the height of a letter.
const LETTER_PT: f32 = 3.8;
/// Half the side of the square of the scale handle.
const SQUARE_PT: f32 = 6.0;

/// What the pointer does with the gizmo.
#[derive(Default)]
pub struct GizmoPointer {
    /// What a drag in progress holds.
    held: Option<Held>,
    /// The handle under the pointer, while nothing is held.
    hovered: Option<Handle>,
}

struct Held {
    /// The handle; [`None`] for the object itself.
    handle: Option<Handle>,
    grip: Grip,
}

impl GizmoPointer {
    /// Whether the drag in progress is one of the gizmo: no other tool and no camera gets it.
    #[must_use]
    pub fn holds(&self) -> bool {
        self.held.is_some()
    }

    /// Whether the pointer is on a handle, so that a click there is for nothing else.
    #[must_use]
    pub fn is_on_a_handle(&self) -> bool {
        self.hovered.is_some()
    }

    /// Lets go without a word: the view shows something else now.
    pub fn reset(&mut self) {
        *self = Self::default();
    }

    /// The events of this frame: a press on a handle of `gizmo` or on the object `body` takes hold of it, whatever is
    /// behind it, and until the release the pointer pulls. `pointed` says what is under a screen position.
    pub fn events(
        &mut self,
        ui: &egui::Ui,
        response: &egui::Response,
        eye: &Eye,
        (gizmo, body): (Option<&Gizmo>, Option<&ObjectKey>),
        pointed: impl FnOnce(Pos2) -> Option<Pointed>,
    ) -> Vec<ViewEvent> {
        let primary = PointerButton::Primary;
        let mut events = Vec::new();
        // egui begins and ends a drag with every button that goes down and up while one is held
        if self.held.is_none() && response.drag_started_by(primary) {
            let (down, modifiers) = ui.input(|i| (i.pointer.press_origin(), i.modifiers));
            let orbits = drag_role(primary, modifiers, ViewKind::ThreeD) == DragRole::Orbit;
            if let Some((gizmo, down)) = gizmo.zip(down) {
                self.held = match gizmo.pick(eye, down) {
                    Some(handle) => Grip::on(eye, gizmo, handle, down).map(|grip| Held {
                        handle: Some(handle),
                        grip,
                    }),
                    // Alt turns the camera round the object
                    None if !orbits => take_the_body(eye, body, down, pointed),
                    None => None,
                };
            }
            if self.held.is_some() {
                events.push(ViewEvent::Grab);
            }
        }
        if let Some(held) = &mut self.held {
            // so it is the button itself that says how long it is held, also when it went up over another view
            let (pos, down) = ui.input(|i| (i.pointer.interact_pos(), i.pointer.primary_down()));
            if let Some(pull) = pos.and_then(|pos| held.grip.pull(eye, pos)) {
                events.push(ViewEvent::Pull(pull));
            }
            if !down {
                events.push(ViewEvent::LetGo);
                self.held = None;
            }
            // what was drawn now is from before this pull
            ui.ctx().request_repaint();
        }
        let hover = response.hover_pos().filter(|_| self.held.is_none());
        self.hovered = gizmo
            .zip(hover)
            .and_then(|(gizmo, pos)| gizmo.pick(eye, pos));
        events
    }

    /// The gizmo as shapes; `dragging` says that the editor follows the drag (it may have been given up).
    #[must_use]
    pub fn shapes(&self, gizmo: &Gizmo, eye: &Eye, dragging: bool) -> Vec<Shape> {
        let held = self.held.as_ref().filter(|_| dragging);
        let held = held.and_then(|held| held.handle);
        shapes(gizmo, eye, held.or(self.hovered), held.is_some())
    }
}

/// Holds the object `body` when it is the nearest thing at `down`.
fn take_the_body(
    eye: &Eye,
    body: Option<&ObjectKey>,
    down: Pos2,
    pointed: impl FnOnce(Pos2) -> Option<Pointed>,
) -> Option<Held> {
    let body = body?;
    let on = pointed(down)?;
    let is_it = matches!(&on.hit, Hit::Object(key) if key == body);
    let at = DVec3::new(on.at.x, on.at.y, on.z.filter(|_| is_it)?);
    let grip = Grip::body(eye, down, at)?;
    Some(Held { handle: None, grip })
}

/// The gizmo as shapes, the marked handle last: the one under the pointer, or the one that is `held`.
#[must_use]
pub fn shapes(gizmo: &Gizmo, eye: &Eye, marked: Option<Handle>, held: bool) -> Vec<Shape> {
    let mut out = Vec::new();
    let Some(zero) = eye.screen(gizmo.anchor).filter(|_| gizmo.is_seen(eye)) else {
        return out;
    };
    let rest = gizmo.handles.iter().filter(|h| Some(**h) != marked);
    let mark = gizmo.handles.iter().filter(|h| Some(**h) == marked);
    for &handle in rest.chain(mark) {
        let look = Look {
            colour: colour_of(handle),
            marked: Some(handle) == marked,
            strength: if held && Some(handle) != marked {
                REST
            } else {
                1.0
            },
        };
        let Some(line) = gizmo.line(eye, handle) else {
            continue;
        };
        match handle {
            Handle::Move(_) => arrow(&mut out, &look, &line),
            Handle::Turn(axis) => ring(&mut out, &look, gizmo, eye, axis, &line),
            Handle::Scale => {
                look.line(&mut out, &line);
                if let Some(tip) = gizmo.tip(eye, handle) {
                    square(&mut out, &look, tip);
                }
            }
        }
        if let (Handle::Move(axis) | Handle::Turn(axis), Some(at)) =
            (handle, gizmo.letter(eye, handle))
        {
            tag(&mut out, &look, at, axis);
        }
    }
    let radius = LINE_PT + EDGE_PT;
    out.push(Shape::circle_filled(zero, radius, colours::EDGE));
    out.push(Shape::circle_filled(zero, LINE_PT, colours::NEUTRAL));
    out
}

fn colour_of(handle: Handle) -> Color32 {
    match handle {
        Handle::Move(Axis::X) | Handle::Turn(Axis::X) => colours::X,
        Handle::Move(Axis::Y) | Handle::Turn(Axis::Y) => colours::Y,
        Handle::Move(Axis::Z) | Handle::Turn(Axis::Z) => colours::Z,
        Handle::Scale => colours::NEUTRAL,
    }
}

/// How one handle is drawn.
struct Look {
    colour: Color32,
    marked: bool,
    strength: f32,
}

impl Look {
    fn width(&self) -> f32 {
        if self.marked { MARKED_LINE_PT } else { LINE_PT }
    }

    /// The colours from the outside to the inside and how far each reaches over the one in the middle.
    fn layers(&self) -> Vec<(Color32, f32)> {
        let mut layers = Vec::new();
        if self.marked {
            layers.push((colours::EDGE, MARK_PT + EDGE_PT));
            layers.push((colours::MARK, MARK_PT));
        } else {
            layers.push((colours::EDGE, EDGE_PT));
        }
        layers.push((self.colour, 0.0));
        layers
            .into_iter()
            .map(|(colour, over)| (colour.gamma_multiply(self.strength), over))
            .collect()
    }

    fn line(&self, out: &mut Vec<Shape>, points: &[Pos2]) {
        for (colour, over) in self.layers() {
            let stroke = Stroke::new(self.width() + 2.0 * over, colour);
            out.push(Shape::line(points.to_vec(), stroke));
        }
    }

    fn area(&self, out: &mut Vec<Shape>, points: &[Pos2]) {
        for (colour, over) in self.layers() {
            // the edge of an area is drawn on both sides of its outline
            let stroke = Stroke::new(2.0 * over, colour);
            out.push(Shape::convex_polygon(points.to_vec(), colour, stroke));
        }
    }
}

fn arrow(out: &mut Vec<Shape>, look: &Look, line: &[Pos2]) {
    let [from, to] = *line else {
        return;
    };
    let way = (to - from).normalized();
    if way == Vec2::ZERO {
        return;
    }
    let (length, half) = HEAD_PT;
    let base = to - way * length;
    look.line(out, &[from, base]);
    look.area(
        out,
        &[to, base + way.rot90() * half, base - way.rot90() * half],
    );
}

/// The ring, its half behind the object thin and first.
fn ring(out: &mut Vec<Shape>, look: &Look, gizmo: &Gizmo, eye: &Eye, axis: Axis, line: &[Pos2]) {
    let to_the_eye = (eye.camera.eye - gizmo.anchor).normalize_or_zero();
    let points = gizmo.ring(eye, axis).unwrap_or_default();
    // a ring that faces the eye has no half behind
    let is_back = |at: &DVec3| (*at - gizmo.anchor).normalize_or_zero().dot(to_the_eye) < -0.2;
    let mut runs: Vec<(bool, Vec<Pos2>)> = Vec::new();
    for (&pos, at) in line.iter().zip(&points) {
        let back = is_back(at);
        match runs.last_mut() {
            Some((same, run)) if *same == back => run.push(pos),
            last => {
                // the runs meet: each begins where the one before ended
                let joint = last.and_then(|(_, run)| run.last().copied());
                runs.push((back, joint.into_iter().chain([pos]).collect()));
            }
        }
    }
    for (_, run) in runs.iter().filter(|(back, _)| *back) {
        let edge = colours::EDGE.gamma_multiply(0.6 * look.strength);
        let colour = look.colour.gamma_multiply(0.6 * look.strength);
        out.push(Shape::line(
            run.clone(),
            Stroke::new(BACK_PT + 2.0 * EDGE_PT, edge),
        ));
        out.push(Shape::line(run.clone(), Stroke::new(BACK_PT, colour)));
    }
    for (_, run) in runs.iter().filter(|(back, _)| !*back) {
        look.line(out, run);
    }
}

fn square(out: &mut Vec<Shape>, look: &Look, at: Pos2) {
    let half = SQUARE_PT;
    look.area(
        out,
        &[
            at + vec2(-half, -half),
            at + vec2(half, -half),
            at + vec2(half, half),
            at + vec2(-half, half),
        ],
    );
}

/// The letter of `axis` on a dark disc.
fn tag(out: &mut Vec<Shape>, look: &Look, at: Pos2, axis: Axis) {
    let rim = if look.marked {
        Stroke::new(MARK_PT + 0.5, colours::MARK)
    } else {
        Stroke::NONE
    };
    let disc = colours::EDGE.gamma_multiply(look.strength);
    out.push(Shape::Circle(eframe::egui::epaint::CircleShape {
        center: at,
        radius: TAG_PT,
        fill: disc,
        stroke: rim,
    }));
    let (w, h) = (LETTER_PT * 0.85, LETTER_PT);
    let strokes: &[&[Vec2]] = match axis {
        Axis::X => &[&[vec2(-w, -h), vec2(w, h)], &[vec2(w, -h), vec2(-w, h)]],
        Axis::Y => &[
            &[vec2(-w, -h), vec2(0.0, 0.0), vec2(w, -h)],
            &[vec2(0.0, 0.0), vec2(0.0, h)],
        ],
        Axis::Z => &[&[vec2(-w, -h), vec2(w, -h), vec2(-w, h), vec2(w, h)]],
    };
    let ink = Stroke::new(1.8, colours::NEUTRAL.gamma_multiply(look.strength));
    for line in strokes {
        let line = line.iter().map(|&off| at + off).collect();
        out.push(Shape::line(line, ink));
    }
}
