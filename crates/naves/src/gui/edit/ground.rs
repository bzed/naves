// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The Ground level's brushes: Paint (`B`) paints a ground class and an edge width, Edge (`R`) only the edge. One
//! drag is one stroke and one undo step, saved to `edits/ground.toml`; the class comes from the selector and the
//! radius from the settings, where `,` and `.` change it.

use std::borrow::Cow;

use naves_core::edits::terrain::{MAX_STROKE_POINTS, RADIUS_M};
use naves_core::edits::{By, ClassSet, EdgeSet, NewGroundStroke};
use naves_core::prefs::GroundBrushPrefs;
use naves_core::surface::SurfaceClass;

use crate::gui::NavesApp;
use crate::gui::edit::brush::{extend, metres};
use crate::gui::edit::overlay::{Dash, LineStyle, OverlayShape};
use crate::gui::levels::{Level, ToolDef};
use crate::gui::shortcuts::{Action, ToolId};
use crate::gui::viewport::{ViewEvent, WorldPoint};

/// What `,` and Ctrl+`,` multiply by; `.` and Ctrl+`.` divide.
const SMALLER: f64 = 0.8;
/// What `.` and Ctrl+`.` multiply by.
const LARGER: f64 = 1.25;
/// A stroke has a point at least this often, as a share of the radius.
const SPACING: f64 = 0.25;
/// The class the settings and the selector name for the eraser: the class and the edge the ground had.
pub const AUTO_CLASS: &str = "auto";
/// The prefix of the id of a class item.
const CLASS_PREFIX: &str = "ground.class.";

/// The brushes of the Ground level's rail. The Area tool paints areas one day; until it does, it keeps the key on the
/// rail where the level shows it, and V still picks an earthwork area.
pub const GROUND_TOOLS: &[ToolDef] = &[
    ToolDef {
        tool: ToolId::BRUSH,
        word: "Paint",
        status: "Paint: drag to paint the class the selector shows, Shift erases.",
        on_event: Some(ground_event),
    },
    ToolDef {
        tool: ToolId::SOFTEN,
        word: "Edge",
        status: "Edge: drag to set how soft the edge between two classes is, Shift erases.",
        on_event: Some(ground_event),
    },
    ToolDef {
        tool: ToolId::AREA,
        word: "Area",
        status: "Area: click the corners and press Space to finish.",
        on_event: None,
    },
];

/// Whether `tool` is one of the ground brushes, on the level that has them.
#[must_use]
pub fn is_ground_brush(level: Level, tool: ToolId) -> bool {
    level == Level::Ground && [ToolId::BRUSH, ToolId::SOFTEN].contains(&tool)
}

/// A drag in progress: the path so far, in map metres, and whether Shift erases with it.
#[derive(Debug, Clone, PartialEq)]
pub struct GroundDrag {
    /// The points of the stroke.
    pub points: Vec<WorldPoint>,
    /// Shift was held when the button went down: the class and the edge go back to what they were.
    pub erase: bool,
}

/// The class a stroke paints, from the settings: a class, or the eraser for `auto`.
fn class_of(prefs: &GroundBrushPrefs) -> ClassSet {
    SurfaceClass::from_id(&prefs.class).map_or(ClassSet::Auto, ClassSet::Class)
}

/// The edge a stroke sets, from the settings: the project's width, or the width in the settings.
fn edge_of(prefs: &GroundBrushPrefs) -> EdgeSet {
    if prefs.edge_auto {
        EdgeSet::Auto
    } else {
        EdgeSet::Metres(prefs.edge_m)
    }
}

/// What the class in the settings is called in a sentence: its name in lower case, or that the map decides.
fn class_word(prefs: &GroundBrushPrefs) -> String {
    SurfaceClass::from_id(&prefs.class).map_or_else(
        || "the class the map decided".to_string(),
        |class| class.name().to_lowercase(),
    )
}

/// What the edge in the settings is called in a sentence.
fn edge_word(prefs: &GroundBrushPrefs) -> String {
    if prefs.edge_auto {
        "the project's width".to_string()
    } else if prefs.edge_m.abs() < 1e-9 {
        "a hard edge".to_string()
    } else {
        format!("a {} m edge", metres(prefs.edge_m))
    }
}

/// What the tool paints: the class, the edge, both, or nothing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Paint {
    Class,
    Edge,
    Both,
    Nothing,
}

/// What a stroke of `tool` paints, from the settings. The Edge tool paints the edge, whatever the settings say.
fn paint_of(tool: ToolId, prefs: &GroundBrushPrefs) -> Paint {
    match (
        tool == ToolId::BRUSH && prefs.set_class,
        tool == ToolId::SOFTEN || prefs.set_edge,
    ) {
        (true, true) => Paint::Both,
        (true, false) => Paint::Class,
        (false, true) => Paint::Edge,
        (false, false) => Paint::Nothing,
    }
}

impl NavesApp {
    /// The ground brush radius in map metres: the radius is in real metres.
    fn ground_map_radius(&self) -> f64 {
        self.prefs.map.ground_brush.radius_m * self.form.project.scale.horizontal
    }

    /// What the status line says while a ground brush is the tool; `None` for any other tool.
    pub(in crate::gui) fn ground_status(&self) -> Option<Cow<'static, str>> {
        if !is_ground_brush(self.panel.active, self.tool) {
            return None;
        }
        let prefs = &self.prefs.map.ground_brush;
        if self.held.shift {
            return Some(Cow::Owned(format!(
                "Erase: drag to put back the class and the edge the ground had. Radius {} m (, .)",
                metres(prefs.radius_m)
            )));
        }
        let what = match paint_of(self.tool, prefs) {
            Paint::Nothing => {
                return Some(Cow::Borrowed(
                    "Paint: neither a class nor the edge is on in the settings, so there is nothing to paint.",
                ));
            }
            Paint::Class => format!("drag to paint {}, Shift erases.", class_word(prefs)),
            Paint::Edge => format!(
                "drag to set the edge to {}, Shift erases.",
                edge_word(prefs)
            ),
            Paint::Both => format!(
                "drag to paint {} with {}, Shift erases.",
                class_word(prefs),
                edge_word(prefs)
            ),
        };
        let word = if self.tool == ToolId::SOFTEN {
            "Edge"
        } else {
            "Paint"
        };
        Some(Cow::Owned(format!(
            "{word}: {what} Radius {} m (, . and Alt+wheel)",
            metres(prefs.radius_m)
        )))
    }

    /// The ground brush ring at the pointer, when a ground brush is the tool. It is dashed while Shift erases.
    pub(in crate::gui) fn ground_ring(&self) -> Vec<OverlayShape> {
        let Some(at) = self
            .hover
            .filter(|_| is_ground_brush(self.panel.active, self.tool))
        else {
            return Vec::new();
        };
        let erase = self
            .ground_drag
            .as_ref()
            .map_or(self.held.shift, |drag| drag.erase);
        vec![OverlayShape::Circle {
            at,
            radius_m: self.ground_map_radius(),
            dash: if erase { Dash::Dashed } else { Dash::Solid },
            quiet: false,
        }]
    }

    /// The stroke being dragged, as its swept path.
    pub(in crate::gui) fn ground_drag_shapes(&self) -> Vec<OverlayShape> {
        match &self.ground_drag {
            Some(drag) if drag.points.len() >= 2 => vec![OverlayShape::Line {
                points: drag.points.clone(),
                style: LineStyle::Swept,
            }],
            _ => Vec::new(),
        }
    }

    /// `,` `.` and the wheel with Alt change the ground brush's radius; it has no strength. Does nothing unless a
    /// ground brush is the tool. The result is kept in the settings.
    pub(in crate::gui) fn ground_radius_change(&mut self, action: Action) {
        if !is_ground_brush(self.panel.active, self.tool) {
            return;
        }
        let prefs = &mut self.prefs.map.ground_brush;
        let factor = match action {
            Action::BrushSmaller => SMALLER,
            Action::BrushLarger => LARGER,
            _ => return,
        };
        prefs.radius_m = (prefs.radius_m * factor).clamp(*RADIUS_M.start(), *RADIUS_M.end());
        self.save_prefs();
    }

    /// Picking an item of the selector: a class item sets the class the brushes paint.
    pub(in crate::gui) fn ground_item_picked(&mut self, item: &str) {
        let Some(class) = item.strip_prefix(CLASS_PREFIX) else {
            return;
        };
        if self.prefs.map.ground_brush.class == class {
            return;
        }
        self.prefs.map.ground_brush.class = class.to_string();
        self.save_prefs();
    }
}

/// Press starts a stroke, Drag extends it, Release saves it; a click is a stroke of one point.
pub fn ground_event(app: &mut NavesApp, event: &ViewEvent) {
    match *event {
        ViewEvent::Press { at, modifiers } => {
            app.ground_drag = Some(GroundDrag {
                points: vec![at],
                erase: modifiers.shift,
            });
        }
        ViewEvent::Drag { at, .. } => {
            let spacing = (app.ground_map_radius() * SPACING).max(f64::EPSILON);
            if let Some(drag) = &mut app.ground_drag {
                extend(&mut drag.points, at, spacing);
            }
        }
        ViewEvent::Release { at, .. } => {
            let spacing = (app.ground_map_radius() * SPACING).max(f64::EPSILON);
            if let Some(mut drag) = app.ground_drag.take() {
                extend(&mut drag.points, at, spacing);
                add_stroke(app, &drag.points, drag.erase);
            }
        }
        ViewEvent::Click { at, modifiers } => add_stroke(app, &[at], modifiers.shift),
        _ => {}
    }
}

/// The stroke along `points` with the brush of the settings; an error naming what is missing when the settings paint
/// neither the class nor the edge.
fn new_stroke(
    app: &NavesApp,
    points: &[WorldPoint],
    erase: bool,
) -> Result<NewGroundStroke, String> {
    let session = app
        .edit
        .session()
        .ok_or_else(|| "The edit cannot be made: the map is not ready".to_string())?;
    let mut geo = Vec::with_capacity(points.len().min(MAX_STROKE_POINTS));
    for p in points {
        match session.source.frame.to_geo(p.x, p.y) {
            Ok(position) => geo.push(position),
            Err(e) => return Err(format!("The edit cannot be made: {e}")),
        }
    }
    let prefs = &app.prefs.map.ground_brush;
    let (class, edge) = if erase {
        (Some(ClassSet::Auto), Some(EdgeSet::Auto))
    } else {
        match paint_of(app.tool, prefs) {
            Paint::Nothing => {
                return Err(
                    "The edit cannot be made: neither a class nor the edge is on in the settings"
                        .to_string(),
                );
            }
            Paint::Class => (Some(class_of(prefs)), None),
            Paint::Edge => (None, Some(edge_of(prefs))),
            Paint::Both => (Some(class_of(prefs)), Some(edge_of(prefs))),
        }
    };
    Ok(NewGroundStroke {
        points: geo,
        radius_m: prefs.radius_m,
        class,
        edge_m: edge,
        by: By::User,
    })
}

/// Saves a stroke along `points` with the brush of the settings: one undo step, then the map's ground is decided
/// again. An edit that fails is reported by `edit_ground`.
fn add_stroke(app: &mut NavesApp, points: &[WorldPoint], erase: bool) {
    if app.edit.session().is_none() {
        return;
    }
    let new = match new_stroke(app, points, erase) {
        Ok(new) => new,
        Err(text) => {
            app.set_edit_problem(text);
            return;
        }
    };
    // the failure is already in the log and the problem list
    if app
        .edit_ground(|edits, _| edits.add_stroke(new).map(|_| ()))
        .is_ok()
    {
        app.notice = None;
        app.reload_ground();
    }
}
