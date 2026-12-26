// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The Ground level's tools: Paint (`B`) paints a ground class and an edge width, Edge (`R`) only the edge, Area
//! (`V`) fills a ring, a rectangle or a circle. One gesture is one stroke or area and one undo step, saved to
//! `edits/ground.toml`; the class comes from the selector and the radius from the settings, where `,` and `.`
//! change it. While the level is active the edits are outlined on the map, and a click on one of them selects it.

use std::borrow::Cow;

use naves_core::edits::terrain::{MAX_STROKE_POINTS, RADIUS_M};
use naves_core::edits::{By, ClassSet, EdgeSet, GroundArea, NewGroundArea, NewGroundStroke};
use naves_core::prefs::GroundBrushPrefs;
use naves_core::surface::SurfaceClass;

use super::EditSession;
use super::earthwork::Drag;
use super::hit::Target;
use super::overlay::{Dash, LineStyle, OverlayShape};
use super::properties::GroundAreaChange;
use super::shapes::{inside, offset};
use crate::gui::NavesApp;
use crate::gui::edit::brush::{LARGER, SMALLER, SPACING};
use crate::gui::edit::brush::{extend, metres};
use crate::gui::levels::{Level, ToolDef};
use crate::gui::selection::Selection;
use crate::gui::shortcuts::{Action, ToolId};
use crate::gui::viewport::{ViewEvent, WorldPoint};

/// The class the settings and the selector name for the eraser: the class and the edge the ground had.
pub const AUTO_CLASS: &str = "auto";
/// The prefix of the id of a class item.
pub(in crate::gui) const CLASS_PREFIX: &str = "ground.class.";

/// The brushes of the Ground level's rail: the two brushes, that one drag is one stroke, and the Area tool, that a
/// click, a drag or an Alt+drag makes an area.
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
        status: "Area: click the corners and press Space to finish; drag for a rectangle, Alt+drag for a circle.",
        on_event: Some(area_event),
    },
];

/// Whether `tool` is one of the ground brushes, on the level that has them.
#[must_use]
pub fn is_ground_brush(level: Level, tool: ToolId) -> bool {
    level == Level::Ground && [ToolId::BRUSH, ToolId::SOFTEN].contains(&tool)
}

/// Whether `tool` paints ground areas on the level that has them.
#[must_use]
pub fn is_ground_area(level: Level, tool: ToolId) -> bool {
    level == Level::Ground && tool == ToolId::AREA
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
        ViewEvent::Press { at, modifiers, .. } => {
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
        ViewEvent::Click { at, modifiers, .. } => add_stroke(app, &[at], modifiers.shift),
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

/// Saves a stroke along `points` with the brush of the settings: one undo step; `edit_result` has the map's ground
/// decided again. An edit that fails is reported by `edit_ground`.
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
    }
}

/// Area: clicks make the corners, Space, Enter, a right click or a double click finish; a drag makes a rectangle,
/// Alt+drag a circle. Shift at the first click or at the end of a drag erases: the class and the edge go back to
/// what the map decided.
pub fn area_event(app: &mut NavesApp, event: &ViewEvent) {
    match *event {
        ViewEvent::Press { at, modifiers, .. } => {
            app.shape_drag = Some(Drag::new(at, modifiers.alt));
        }
        ViewEvent::Drag { at, modifiers, .. } => {
            if let Some(drag) = &mut app.shape_drag {
                drag.reach(at, modifiers.alt);
            }
        }
        ViewEvent::Release { at, modifiers, .. } => {
            if let Some(mut drag) = app.shape_drag.take() {
                drag.reach(at, modifiers.alt);
                let ring = drag.outline();
                if !ring.is_empty() {
                    app.drawing.points.clear();
                    add_area(app, &ring, modifiers.shift);
                }
            }
        }
        ViewEvent::Click { at, modifiers, .. } => {
            if app.drawing.points.is_empty() {
                app.drawing.erase = modifiers.shift;
            }
            let near = app.drawing.points.last().is_some_and(|&(last, _)| {
                (last.x - at.x).hypot(last.y - at.y) <= app.hit_tolerance_m()
            });
            if !near {
                app.drawing.points.push((at, None));
            }
        }
        ViewEvent::SecondaryClick { .. } | ViewEvent::DoubleClick { .. } => finish_area(app),
        _ => {}
    }
}

/// Ends the ring being clicked; with fewer than three points nothing is saved and the status line says so.
pub fn finish_area(app: &mut NavesApp) {
    if app.drawing.points.is_empty() {
        // nothing is being drawn: a right click or Space on its own is no mistake
        return;
    }
    if app.drawing.points.len() < 3 {
        app.notice = Some("Click at least three points.");
        return;
    }
    let ring: Vec<WorldPoint> = app.drawing.points.iter().map(|p| p.0).collect();
    if add_area(app, &ring, app.drawing.erase) {
        app.drawing.points.clear();
    }
}

/// The area over `ring` with the class and the edge of the settings; an error naming what is missing when the
/// settings paint neither.
fn new_area(app: &NavesApp, ring: &[WorldPoint], erase: bool) -> Result<NewGroundArea, String> {
    let session = app
        .edit
        .session()
        .ok_or_else(|| "The edit cannot be made: the map is not ready".to_string())?;
    let mut geo = Vec::with_capacity(ring.len());
    for p in ring {
        match session.source.frame.to_geo(p.x, p.y) {
            Ok(position) => geo.push(position),
            Err(e) => return Err(format!("The edit cannot be made: {e}")),
        }
    }
    let prefs = &app.prefs.map.ground_brush;
    let (class, edge) = if erase {
        (Some(ClassSet::Auto), Some(EdgeSet::Auto))
    } else {
        (
            prefs.set_class.then(|| class_of(prefs)),
            prefs.set_edge.then(|| edge_of(prefs)),
        )
    };
    if class.is_none() && edge.is_none() {
        return Err(
            "The edit cannot be made: neither a class nor the edge is on in the settings"
                .to_string(),
        );
    }
    Ok(NewGroundArea {
        ring: geo,
        class,
        edge_m: edge,
        by: By::User,
    })
}

/// Saves an area over `ring` with the class and the edge of the settings: one undo step; `edit_result` has the map's
/// ground decided again. `true` when it was saved.
fn add_area(app: &mut NavesApp, ring: &[WorldPoint], erase: bool) -> bool {
    if app.edit.session().is_none() {
        return false;
    }
    let new = match new_area(app, ring, erase) {
        Ok(new) => new,
        Err(text) => {
            app.set_edit_problem(text);
            return false;
        }
    };
    // the failure is already in the log and the problem list
    let saved = app
        .edit_ground(|edits, _| edits.add_area(new).map(|_| ()))
        .is_ok();
    if saved {
        app.notice = None;
    }
    saved
}

/// The positions of an edit in map metres, without the ones that cannot be projected.
#[must_use]
pub fn map_points(session: &EditSession, positions: &[(f64, f64)]) -> Vec<WorldPoint> {
    positions
        .iter()
        .filter_map(|&(lat, lon)| {
            let (x, y) = session.source.frame.to_map(lat, lon).ok()?;
            Some(WorldPoint { x, y })
        })
        .collect()
}

/// The points of a ground area's ring in map metres.
#[must_use]
pub fn ring_points(session: &EditSession, area: &GroundArea) -> Vec<WorldPoint> {
    map_points(session, &area.ring)
}

/// The ground area under `at`: of the rings that hold it, the highest id wins, as the last one painted does.
#[must_use]
pub fn area_at(session: &EditSession, at: WorldPoint) -> Option<u64> {
    session
        .source
        .ground
        .areas
        .iter()
        .filter(|area| {
            let points = ring_points(session, area);
            points.len() >= 3 && inside(at, &points)
        })
        .map(|area| area.id)
        .max()
}

/// What a click on ground area `id` selects.
#[must_use]
pub fn area_selection(session: &EditSession, id: u64) -> Option<Selection> {
    let area = session.source.ground.areas.iter().find(|a| a.id == id)?;
    let points = ring_points(session, area);
    let count = f64::from(u32::try_from(points.len()).unwrap_or(u32::MAX)).max(1.0);
    Some(Selection {
        level: Level::Ground,
        title: "Ground area".to_string(),
        rows: Vec::new(),
        origin: None,
        at: WorldPoint {
            x: points.iter().map(|p| p.x).sum::<f64>() / count,
            y: points.iter().map(|p| p.y).sum::<f64>() / count,
        },
        span_m: None,
        target: Some(Target::GroundArea(id)),
    })
}

/// The area as a [`NewGroundArea`], to replace it with a changed copy.
fn to_new(area: &GroundArea) -> NewGroundArea {
    NewGroundArea {
        ring: area.ring.clone(),
        class: area.class,
        edge_m: area.edge_m,
        by: area.by,
    }
}

impl NavesApp {
    /// The ground area selected, when one is.
    pub(in crate::gui) fn selected_ground_area(&self) -> Option<u64> {
        match self.selection.as_ref()?.target.as_ref()? {
            Target::GroundArea(id) => Some(*id),
            _ => None,
        }
    }

    /// The ground area a click at `at` picks, for the level's own pick: the topmost ring that holds it.
    pub(in crate::gui) fn ground_area_at(&self, at: WorldPoint) -> Option<Selection> {
        let session = self.edit.session()?;
        let id = area_at(session, at)?;
        area_selection(session, id)
    }

    /// Changes one property of ground area `id`: one edit, one undo step. A change that changes nothing is not an
    /// edit.
    pub(in crate::gui) fn change_ground_area(
        &mut self,
        id: u64,
        change: &GroundAreaChange,
    ) -> Result<(), String> {
        let Some(session) = self.edit.session() else {
            return Err("The edit cannot be made: the map is not ready".to_string());
        };
        let Some(area) = session.source.ground.areas.iter().find(|a| a.id == id) else {
            return Err("The edit cannot be made: the area is not there any more".to_string());
        };
        if *change == GroundAreaChange::Delete {
            return self.delete_ground_area(id);
        }
        let mut new = to_new(area);
        match *change {
            GroundAreaChange::Class(class) => new.class = class,
            GroundAreaChange::Edge(edge) => new.edge_m = edge,
            GroundAreaChange::Delete => {}
        }
        if GroundArea::from_new(id, new.clone()) == *area {
            return Ok(());
        }
        self.edit_ground(|edits, _| edits.replace_area(id, new))
    }

    /// Deletes ground area `id` as one undo step.
    pub(in crate::gui) fn delete_ground_area(&mut self, id: u64) -> Result<(), String> {
        let result = self.edit_ground(|edits, _| edits.delete(id));
        if result.is_ok() {
            self.selection = None;
        }
        result
    }

    /// The outline of every ground edit while the Ground level is active: each area's ring, quiet, the selected one
    /// in the accent, and each stroke as the capsule the brush swept.
    pub(in crate::gui) fn ground_outline_shapes(&self) -> Vec<OverlayShape> {
        if self.panel.active != Level::Ground {
            return Vec::new();
        }
        let Some(session) = self.edit.session() else {
            return Vec::new();
        };
        let ground = &session.source.ground;
        if ground.areas.is_empty() && ground.strokes.is_empty() {
            return Vec::new();
        }
        let selected = self.selected_ground_area();
        let scale = self.form.project.scale.horizontal;
        let mut shapes = Vec::new();
        for area in &ground.areas {
            let points = ring_points(session, area);
            if points.len() < 3 {
                continue;
            }
            shapes.push(OverlayShape::Ring {
                points,
                closed: true,
                dashed: false,
                selected: selected == Some(area.id),
            });
        }
        for stroke in &ground.strokes {
            let points = map_points(session, &stroke.points);
            if points.is_empty() {
                continue;
            }
            let radius = stroke.radius_m * scale;
            if points.len() >= 2 {
                for side in [1.0, -1.0] {
                    shapes.push(OverlayShape::Ring {
                        points: offset(&points, false, side * radius),
                        closed: false,
                        dashed: false,
                        selected: false,
                    });
                }
            }
            // the round ends of the capsule
            for &at in [points.first(), points.last()].into_iter().flatten() {
                shapes.push(OverlayShape::Circle {
                    at,
                    radius_m: radius,
                    dash: Dash::Solid,
                    quiet: true,
                });
            }
        }
        shapes
    }
}
