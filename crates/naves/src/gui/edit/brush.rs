// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The terrain brushes: Raise and Lower, Smooth and Flatten. One drag is one stroke and one undo step, saved to
//! `edits/terrain.toml`; the brush's radius and strength are in the settings and change with the bracket keys.
//! They belong to the Terrain level: B on the Ground level is the ground brush (`edit::ground`).

use std::borrow::Cow;

use naves_core::edits::terrain::{
    MAX_STROKE_POINTS, RADIUS_M, STRENGTH_FRACTION, STRENGTH_RAISE_M,
};
use naves_core::edits::{BrushTool, By, NewStroke, Stroke};

use crate::gui::NavesApp;
use crate::gui::edit::overlay::{Dash, OverlayShape};
use crate::gui::levels::{Level, ToolDef};
use crate::gui::shortcuts::{Action, ToolId};
use crate::gui::viewport::{StrokePreview, ViewEvent, WorldPoint};

/// What `,` and Ctrl+`,` multiply by; `.` and Ctrl+`.` divide.
pub(in crate::gui) const SMALLER: f64 = 0.8;
/// What `.` and Ctrl+`.` multiply by.
pub(in crate::gui) const LARGER: f64 = 1.25;
/// A stroke has a point at least this often, as a share of the radius.
pub(in crate::gui) const SPACING: f64 = 0.25;
/// The points of the ring.
const RING_POINTS: u8 = 64;

/// The brushes of the Terrain level's rail.
pub const BRUSH_TOOLS: &[ToolDef] = &[
    ToolDef {
        tool: ToolId::BRUSH,
        word: "Brush",
        status: "Raise: drag to raise the ground, Shift lowers.",
        on_event: Some(brush_event),
    },
    ToolDef {
        tool: ToolId::SMOOTH,
        word: "Smooth",
        status: "Smooth: drag to even out the ground.",
        on_event: Some(brush_event),
    },
    ToolDef {
        tool: ToolId::FLATTEN,
        word: "Flatten",
        status: "Flatten: drag to level the ground to the height where you start.",
        on_event: Some(brush_event),
    },
    // Shift+R picks the ramp shape (see `earthwork`); the rail shows it with the brushes
    ToolDef {
        tool: ToolId::RAMP,
        word: "Ramp",
        status: "Ramp: click the points and press Space to finish.",
        on_event: None,
    },
];

/// Whether `tool` is one of the terrain brushes, on the level that has them: B is a brush on the Ground level too,
/// where it paints the ground cover instead of raising it.
#[must_use]
pub fn is_brush(level: Level, tool: ToolId) -> bool {
    level == Level::Terrain && [ToolId::BRUSH, ToolId::SMOOTH, ToolId::FLATTEN].contains(&tool)
}

/// A drag in progress: the path so far, in map metres.
#[derive(Debug, Clone, PartialEq)]
pub struct BrushDrag {
    /// The points of the stroke.
    pub points: Vec<WorldPoint>,
    /// Shift was held when the button went down.
    pub lower: bool,
}

/// The brush's work: Smooth, Flatten, or Raise / Lower.
fn tool_of(tool: ToolId, lower: bool) -> BrushTool {
    if tool == ToolId::SMOOTH {
        BrushTool::Smooth
    } else if tool == ToolId::FLATTEN {
        BrushTool::Flatten
    } else if lower {
        BrushTool::Lower
    } else {
        BrushTool::Raise
    }
}

/// The text of a length or a height: whole when it is, else with the decimals that it has.
pub(super) fn metres(value: f64) -> String {
    if (value - value.round()).abs() < 1e-9 {
        format!("{value:.0}")
    } else if value >= 1.0 {
        format!("{value:.1}")
    } else {
        format!("{value:.2}")
    }
}

impl NavesApp {
    /// The brush radius in map metres: the radius is in real metres.
    fn brush_map_radius(&self) -> f64 {
        self.prefs.map.brush.radius_m * self.form.project.scale.horizontal
    }

    /// What the status line says while a brush is the tool; `None` for any other tool.
    pub(in crate::gui) fn brush_status(&self) -> Option<Cow<'static, str>> {
        if !is_brush(self.panel.active, self.tool) {
            return None;
        }
        let b = &self.prefs.map.brush;
        let (word, what, strength) = match tool_of(self.tool, self.held.shift) {
            BrushTool::Raise => (
                "Raise",
                "drag to raise the ground, Shift lowers.",
                format!("{} m", format_height(b.raise_m)),
            ),
            BrushTool::Lower => (
                "Lower",
                "drag to lower the ground, release Shift to raise.",
                format!("{} m", format_height(b.raise_m)),
            ),
            BrushTool::Smooth => (
                "Smooth",
                "drag to even out the ground.",
                format!("strength {:.0} %", b.strength * 100.0),
            ),
            BrushTool::Flatten => (
                "Flatten",
                "drag to level the ground to the height where you start.",
                format!("strength {:.0} %", b.strength * 100.0),
            ),
        };
        Some(Cow::Owned(format!(
            "{word}: {what} Radius {} m, {strength} (, . and Ctrl+, .)",
            metres(b.radius_m)
        )))
    }

    /// The brush ring at the pointer, when a brush is the tool: the radius, and the full-strength radius inside it.
    /// The outer ring is dashed while lowering.
    pub(in crate::gui) fn brush_ring(&self) -> Vec<OverlayShape> {
        let Some(at) = self
            .hover
            .filter(|_| is_brush(self.panel.active, self.tool))
        else {
            return Vec::new();
        };
        let radius = self.brush_map_radius();
        let lowering = self
            .brush_drag
            .as_ref()
            .map_or(self.held.shift, |d| d.lower)
            && self.tool == ToolId::BRUSH;
        vec![
            OverlayShape::Circle {
                at,
                radius_m: radius,
                dash: if lowering { Dash::Dashed } else { Dash::Solid },
                quiet: false,
            },
            OverlayShape::Circle {
                at,
                radius_m: radius / 2.0,
                dash: Dash::Dotted,
                quiet: true,
            },
        ]
    }

    /// The stroke being dragged as it will be saved, for the 3D view to show its result while it goes on.
    pub(in crate::gui) fn stroke_preview(&self) -> Option<StrokePreview> {
        let drag = self.brush_drag.as_ref()?;
        let new = new_stroke(self, &drag.points, drag.lower).ok()?;
        Some(StrokePreview {
            stroke: Stroke::from_new(0, new),
        })
    }

    /// The stroke being dragged, as its swept path.
    pub(in crate::gui) fn brush_drag_shapes(&self) -> Vec<OverlayShape> {
        match &self.brush_drag {
            Some(drag) if drag.points.len() >= 2 => vec![OverlayShape::Line {
                points: drag.points.clone(),
                style: crate::gui::edit::overlay::LineStyle::Swept,
            }],
            _ => Vec::new(),
        }
    }

    /// `,` `.` and the wheel with Alt: the radius; Ctrl with them: the strength. Does nothing unless a brush is the
    /// tool. The result is kept in the settings.
    pub(in crate::gui) fn brush_change(&mut self, action: Action) {
        if !is_brush(self.panel.active, self.tool) {
            // on the Ground level `,` and `.` are the ground brush's size; it has no strength
            self.ground_radius_change(action);
            return;
        }
        let b = &mut self.prefs.map.brush;
        match action {
            Action::BrushSmaller => {
                b.radius_m = (b.radius_m * SMALLER).clamp(*RADIUS_M.start(), *RADIUS_M.end());
            }
            Action::BrushLarger => {
                b.radius_m = (b.radius_m * LARGER).clamp(*RADIUS_M.start(), *RADIUS_M.end());
            }
            Action::BrushWeaker | Action::BrushStronger => {
                let factor = if action == Action::BrushWeaker {
                    SMALLER
                } else {
                    LARGER
                };
                let (value, range) = if self.tool == ToolId::BRUSH {
                    (&mut b.raise_m, STRENGTH_RAISE_M)
                } else {
                    (&mut b.strength, STRENGTH_FRACTION)
                };
                *value = (*value * factor).clamp(*range.start(), *range.end());
            }
            _ => return,
        }
        self.save_prefs();
    }

    /// Alt with the wheel changes the radius, Ctrl with the wheel the strength, while a brush is the tool and the
    /// pointer is over the map. The ground brush has no strength, so Ctrl with the wheel changes nothing there.
    pub(in crate::gui) fn brush_wheel(&mut self, ui: &eframe::egui::Ui) {
        let brush = is_brush(self.panel.active, self.tool)
            || super::ground::is_ground_brush(self.panel.active, self.tool);
        if !brush || self.hover.is_none() {
            return;
        }
        // the wheel's own events: the smoothed scroll is spread over later frames and Ctrl turns it into a zoom
        let (modifiers, scroll) = ui.input(|i| {
            let turned = i
                .events
                .iter()
                .filter_map(|e| match e {
                    eframe::egui::Event::MouseWheel { delta, .. } => Some(delta.y),
                    _ => None,
                })
                .sum::<f32>();
            (i.modifiers, turned)
        });
        if scroll == 0.0 || !(modifiers.alt || modifiers.ctrl || modifiers.command) {
            return;
        }
        let up = scroll > 0.0;
        let action = match (modifiers.alt, up) {
            (true, true) => Action::BrushLarger,
            (true, false) => Action::BrushSmaller,
            (false, true) => Action::BrushStronger,
            (false, false) => Action::BrushWeaker,
        };
        self.brush_change(action);
    }
}

/// The text of a strength in metres: one decimal, two below one.
fn format_height(value: f64) -> String {
    if value >= 1.0 {
        format!("{value:.1}")
    } else {
        format!("{value:.2}")
    }
}

/// Press starts a stroke, Drag extends it, Release saves it; a click is a stroke of one point.
pub fn brush_event(app: &mut NavesApp, event: &ViewEvent) {
    match *event {
        ViewEvent::Press { at, modifiers, .. } => {
            app.brush_drag = Some(BrushDrag {
                points: vec![at],
                lower: modifiers.shift,
            });
        }
        ViewEvent::Drag { at, .. } => {
            let spacing = (app.brush_map_radius() * SPACING).max(f64::EPSILON);
            if let Some(drag) = &mut app.brush_drag {
                extend(&mut drag.points, at, spacing);
            }
        }
        ViewEvent::Release { at, .. } => {
            let spacing = (app.brush_map_radius() * SPACING).max(f64::EPSILON);
            if let Some(mut drag) = app.brush_drag.take() {
                extend(&mut drag.points, at, spacing);
                add_stroke(app, &drag.points, drag.lower);
            }
        }
        ViewEvent::Click { at, modifiers, .. } => add_stroke(app, &[at], modifiers.shift),
        _ => {}
    }
}

/// Adds the points from the last one to `to`, none further than `spacing` apart.
pub(super) fn extend(points: &mut Vec<WorldPoint>, to: WorldPoint, spacing: f64) {
    let Some(&from) = points.last() else {
        points.push(to);
        return;
    };
    let distance = (to.x - from.x).hypot(to.y - from.y);
    if !distance.is_finite() || distance <= f64::EPSILON {
        return;
    }
    // at least one step, and never past the most a stroke may have
    let room = u32::try_from(
        MAX_STROKE_POINTS
            .saturating_sub(1)
            .saturating_sub(points.len()),
    )
    .unwrap_or(0);
    let wanted = (distance / spacing).ceil().min(f64::from(room));
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "a whole, positive step count, clamped to what a stroke may hold"
    )]
    let steps = wanted as u32;
    for i in 1..=steps {
        let t = f64::from(i) / f64::from(steps);
        points.push(WorldPoint {
            x: from.x + (to.x - from.x) * t,
            y: from.y + (to.y - from.y) * t,
        });
    }
}

/// The stroke along `points` with the brush of the settings.
fn new_stroke(app: &NavesApp, points: &[WorldPoint], lower: bool) -> Result<NewStroke, String> {
    let session = app
        .edit
        .session()
        .ok_or_else(|| "the map is not ready".to_string())?;
    let mut geo = Vec::with_capacity(points.len());
    for p in points {
        match session.source.frame.to_geo(p.x, p.y) {
            Ok(position) => geo.push(position),
            Err(e) => return Err(format!("The edit cannot be made: {e}")),
        }
    }
    let tool = tool_of(app.tool, lower);
    let b = app.prefs.map.brush;
    Ok(NewStroke {
        tool,
        points: geo,
        radius_m: b.radius_m,
        strength: match tool {
            BrushTool::Raise | BrushTool::Lower => b.raise_m,
            BrushTool::Smooth | BrushTool::Flatten => b.strength,
        },
        stage: app.stage,
        by: By::User,
    })
}

/// Saves a stroke along `points` with the brush of the settings; an edit that fails is reported by `edit_terrain`.
fn add_stroke(app: &mut NavesApp, points: &[WorldPoint], lower: bool) {
    if app.edit.session().is_none() {
        return;
    }
    let new = match new_stroke(app, points, lower) {
        Ok(new) => new,
        Err(text) => {
            app.set_edit_problem(text);
            return;
        }
    };
    // the failure is already in the log and the problem list
    if app
        .edit_terrain(|edits, _| edits.add_stroke(new).map(|_| ()))
        .is_ok()
    {
        app.notice = None;
    }
}

/// The points of a ring of `radius` around `at`, closed.
#[must_use]
pub fn ring_points(at: WorldPoint, radius: f64) -> Vec<WorldPoint> {
    let mut points: Vec<WorldPoint> = (0..RING_POINTS)
        .map(|i| {
            let a = std::f64::consts::TAU * f64::from(i) / f64::from(RING_POINTS);
            WorldPoint {
                x: at.x + radius * a.cos(),
                y: at.y + radius * a.sin(),
            }
        })
        .collect();
    points.extend(points.first().copied());
    points
}
