// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Earthwork shapes in the item list, drawn with Area and Line on every level and saved to `edits/terrain.toml`.
//!
//! A picked shape wins over the level's own Line tool: on the Roads level a ditch is drawn as a ditch. The points
//! are collected in `app.drawing`, like the Draw tool of the Roads level does.

use naves_core::edits::{By, Height, NewShape, ShapeKind};

use crate::gui::NavesApp;
use crate::gui::levels::{Level, ToolDef};
use crate::gui::palette::{ItemKind, ItemSource, PaletteItem, Thumbnail};
use crate::gui::shortcuts::ToolId;
use crate::gui::viewport::{ViewEvent, WorldPoint};

/// The prefix of the id of a shape item.
const PREFIX: &str = "earthwork.";
/// The group of the items in the list.
pub const GROUP: &str = "Earthwork";
/// Points of the circle an Alt+drag makes.
const CIRCLE_POINTS: u8 = 32;
/// A drag shorter than this (metres) is no drag.
const MIN_DRAG_M: f64 = 1.0;
/// The side of the footprint of an area shape in the list, metres.
const FOOTPRINT_M: f32 = 20.0;
/// The width of the soft edge of a new shape, real metres.
const BLEND_M: f64 = 10.0;
/// What Area draws when no area shape was used yet.
pub const DEFAULT_AREA: ShapeKind = ShapeKind::Pad;
/// What Line draws when no line shape was used yet.
pub const DEFAULT_LINE: ShapeKind = ShapeKind::Ditch;

/// A shape of the list.
#[derive(Debug, Clone, Copy)]
pub struct ShapeItem {
    /// Which kind of shape.
    pub kind: ShapeKind,
    /// The name in the list.
    pub name: &'static str,
    /// The default width of a line kind, the side of the default footprint of an area kind, in metres.
    pub size_m: f64,
}

/// The shapes in the order of the list.
pub const SHAPES: &[ShapeItem] = &[
    ShapeItem {
        kind: ShapeKind::Pad,
        name: "Pad",
        size_m: 20.0,
    },
    ShapeItem {
        kind: ShapeKind::Cut,
        name: "Cut to a height",
        size_m: 20.0,
    },
    ShapeItem {
        kind: ShapeKind::Fill,
        name: "Fill to a height",
        size_m: 20.0,
    },
    ShapeItem {
        kind: ShapeKind::Mound,
        name: "Mound",
        size_m: 20.0,
    },
    ShapeItem {
        kind: ShapeKind::Pit,
        name: "Pit",
        size_m: 20.0,
    },
    ShapeItem {
        kind: ShapeKind::Ramp,
        name: "Ramp",
        size_m: 6.0,
    },
    ShapeItem {
        kind: ShapeKind::Ditch,
        name: "Ditch",
        size_m: 2.0,
    },
    ShapeItem {
        kind: ShapeKind::Embankment,
        name: "Embankment",
        size_m: 6.0,
    },
    ShapeItem {
        kind: ShapeKind::Terrace,
        name: "Terrace step",
        size_m: 8.0,
    },
];

/// Area and Line for the picked shape: consulted before the level's own tools.
pub const EARTHWORK_TOOLS: &[ToolDef] = &[
    ToolDef {
        tool: ToolId::AREA,
        word: "Area",
        status: "Area: click the corners and press Space to finish; drag for a rectangle, Alt+drag for a circle.",
        on_event: Some(area_event),
    },
    ToolDef {
        tool: ToolId::LINE,
        word: "Line",
        status: "Line: click the points and press Space to finish.",
        on_event: Some(line_event),
    },
];

/// The id of a shape item.
fn id(kind: ShapeKind) -> String {
    let slug = match kind {
        ShapeKind::Pad => "pad",
        ShapeKind::Cut => "cut",
        ShapeKind::Fill => "fill",
        ShapeKind::Mound => "mound",
        ShapeKind::Pit => "pit",
        ShapeKind::Ramp => "ramp",
        ShapeKind::Ditch => "ditch",
        ShapeKind::Embankment => "embankment",
        ShapeKind::Terrace => "terrace",
    };
    format!("{PREFIX}{slug}")
}

/// The shape an item id names.
#[must_use]
pub fn shape_of(item: &str) -> Option<&'static ShapeItem> {
    SHAPES.iter().find(|s| id(s.kind) == item)
}

/// The tool a kind is drawn with.
fn tool_of(kind: ShapeKind) -> ToolId {
    if kind.is_area() {
        ToolId::AREA
    } else {
        ToolId::LINE
    }
}

/// The items of the list; they fit every level in `levels` (Terrain first).
#[must_use]
pub fn items(levels: &[Level]) -> Vec<PaletteItem> {
    let mut fits: Vec<Level> = levels.to_vec();
    fits.sort_by_key(|l| (*l != Level::Terrain, *l));
    SHAPES
        .iter()
        .map(|s| PaletteItem {
            id: id(s.kind),
            name: s.name.to_string(),
            group: GROUP.to_string(),
            thumbnail: if s.kind.is_area() {
                let h = FOOTPRINT_M / 2.0;
                Thumbnail::Footprint {
                    outline: vec![(-h, -h), (h, -h), (h, h), (-h, h)],
                }
            } else {
                Thumbnail::Line {
                    width_m: s.size_m,
                    rgb: [0xb8, 0xbd, 0xc4],
                }
            },
            kind: ItemKind::Preset,
            default_tool: tool_of(s.kind),
            source: ItemSource::Project,
            fits: fits.clone(),
            size_m: Some(s.size_m),
            detail: None,
            tags: vec![],
            meta: None,
        })
        .collect()
}

/// An Area drag in progress.
#[derive(Debug, Clone, Copy)]
pub struct Drag {
    start: WorldPoint,
    now: WorldPoint,
    alt: bool,
}

impl Drag {
    /// The outline the drag makes, in map metres; empty while it is too short.
    #[must_use]
    pub fn outline(&self) -> Vec<WorldPoint> {
        outline(self.start, self.now, self.alt)
    }

    /// A drag that starts at `start`; `alt` makes a circle of it instead of a rectangle.
    #[must_use]
    pub fn new(start: WorldPoint, alt: bool) -> Drag {
        Drag {
            start,
            now: start,
            alt,
        }
    }

    /// The pointer reached `at`. Alt anywhere in the drag makes a circle of it.
    pub fn reach(&mut self, at: WorldPoint, alt: bool) {
        self.now = at;
        self.alt |= alt;
    }
}

fn outline(start: WorldPoint, to: WorldPoint, alt: bool) -> Vec<WorldPoint> {
    let (dx, dy) = (to.x - start.x, to.y - start.y);
    if dx.hypot(dy) < MIN_DRAG_M {
        return Vec::new();
    }
    if alt {
        let r = dx.hypot(dy);
        (0..CIRCLE_POINTS)
            .map(|i| {
                let a = std::f64::consts::TAU * f64::from(i) / f64::from(CIRCLE_POINTS);
                WorldPoint {
                    x: start.x + r * a.cos(),
                    y: start.y + r * a.sin(),
                }
            })
            .collect()
    } else {
        vec![
            start,
            WorldPoint {
                x: to.x,
                y: start.y,
            },
            to,
            WorldPoint {
                x: start.x,
                y: to.y,
            },
        ]
    }
}

impl NavesApp {
    /// The picked shape, when the tool in use draws it.
    pub(in crate::gui) fn active_shape(&self) -> Option<&'static ShapeItem> {
        let shape = self.picked_shape()?;
        (self.tool == tool_of(shape.kind)).then_some(shape)
    }

    /// The picked item, when it is a shape.
    pub(in crate::gui) fn picked_shape(&self) -> Option<&'static ShapeItem> {
        self.item.as_deref().and_then(shape_of)
    }

    /// Picks the shape of `kind` as if it was clicked in the list.
    pub(in crate::gui) fn pick_shape(&mut self, kind: ShapeKind) {
        let all = self.items();
        if let Some(item) = all.iter().find(|i| i.id == id(kind)) {
            self.pick_item(item);
        }
    }

    /// Shift+V: the shape used last, or a word that there is none.
    pub(in crate::gui) fn pick_last_shape(&mut self) {
        match self.last_shape {
            Some(kind) => self.pick_shape(kind),
            None => self.notice = Some("No shape used yet."),
        }
    }

    /// Remembers `kind` as the shape Shift+V brings back and as the last one of its geometry, which V and C pick.
    /// Not saved.
    pub(in crate::gui) fn remember_shape(&mut self, kind: ShapeKind) {
        self.last_shape = Some(kind);
        if kind.is_area() {
            self.last_area_shape = Some(kind);
        } else {
            self.last_line_shape = Some(kind);
        }
    }

    /// The shape the tool `tool` picks: Area and Line draw a shape of their geometry on a level that has no tool
    /// of that id of its own, the last one used or the default. `None` for every other tool, and for Area and
    /// Line where the level has its own.
    pub(in crate::gui) fn shape_for_tool(&self, tool: ToolId) -> Option<ShapeKind> {
        if self.level_handles(tool) {
            return None;
        }
        match tool {
            ToolId::AREA => Some(self.last_area_shape.unwrap_or(DEFAULT_AREA)),
            ToolId::LINE => Some(self.last_line_shape.unwrap_or(DEFAULT_LINE)),
            _ => None,
        }
    }

    /// Whether the active level's own `tool` does something with the clicks. The Ground level paints its own areas
    /// with Area, so V draws no earthwork shape there.
    fn level_handles(&self, tool: ToolId) -> bool {
        self.levels
            .iter()
            .find(|d| d.level == self.panel.active)
            .is_some_and(|d| {
                d.tools
                    .iter()
                    .any(|t| t.tool == tool && t.on_event.is_some())
            })
    }

    /// Whether the active level has `tool` of its own, apart from what a picked shape brings to the rail.
    pub(in crate::gui) fn level_has_tool(&self, tool: ToolId) -> bool {
        self.levels
            .iter()
            .find(|d| d.level == self.panel.active)
            .is_some_and(|d| d.tools.iter().any(|t| t.tool == tool))
    }
}

/// Area: clicks make the corners, Space, Enter, a right click or a double click finish; a drag makes a rectangle,
/// Alt+drag a circle.
pub fn area_event(app: &mut NavesApp, event: &ViewEvent) {
    match *event {
        ViewEvent::Press { at, modifiers, .. } => {
            app.shape_drag = Some(Drag {
                start: at,
                now: at,
                alt: modifiers.alt,
            });
        }
        ViewEvent::Drag { at, modifiers, .. } => {
            if let Some(drag) = &mut app.shape_drag {
                drag.now = at;
                drag.alt = modifiers.alt;
            }
        }
        ViewEvent::Release { at, modifiers, .. } => {
            if let Some(mut drag) = app.shape_drag.take() {
                drag.now = at;
                drag.alt = modifiers.alt || drag.alt;
                let ring = drag.outline();
                if !ring.is_empty() {
                    app.drawing.points.clear();
                    add_shape(app, &ring);
                }
            }
        }
        _ => line_event(app, event),
    }
}

/// Line: each click adds a point; Space, Enter, a right click or a double click ends the line.
pub fn line_event(app: &mut NavesApp, event: &ViewEvent) {
    match *event {
        ViewEvent::Click { at, .. } => {
            if let Some(&(last, _)) = app.drawing.points.last()
                && (last.x - at.x).hypot(last.y - at.y) <= app.hit_tolerance_m()
            {
                return; // the second click of a double click
            }
            app.drawing.points.push((at, None));
        }
        ViewEvent::SecondaryClick { .. } | ViewEvent::DoubleClick { .. } => finish(app),
        _ => {}
    }
}

/// Ends the shape being drawn; with too few points nothing is saved and the status line says so.
pub fn finish(app: &mut NavesApp) {
    let Some(shape) = app.active_shape() else {
        return;
    };
    let (least, text) = if shape.kind.is_area() {
        (3, "Click at least three points.")
    } else {
        (2, "Click at least two points.")
    };
    if app.drawing.points.len() < least {
        app.notice = Some(text);
        return;
    }
    let points: Vec<WorldPoint> = app.drawing.points.iter().map(|p| p.0).collect();
    if add_shape(app, &points) {
        app.drawing.points.clear();
    }
}

/// The new shape of the picked item with `points` as its ring or line; `true` when it was saved.
fn add_shape(app: &mut NavesApp, points: &[WorldPoint]) -> bool {
    let Some(shape) = app.picked_shape() else {
        return false;
    };
    let Some(session) = app.edit.session() else {
        return false;
    };
    let mut geo = Vec::with_capacity(points.len());
    for p in points {
        match session.source.frame.to_geo(p.x, p.y) {
            Ok(position) => geo.push(position),
            Err(e) => {
                app.set_edit_problem(format!("The edit cannot be made: {e}"));
                return false;
            }
        }
    }
    let new = new_shape(shape, geo, app.stage);
    let saved = app
        .edit_terrain(|edits, _| edits.add_shape(new).map(|_| ()))
        .is_ok();
    if saved {
        app.remember_shape(shape.kind);
        app.notice = None;
    }
    saved
}

/// A shape of `item` with its defaults and `geo` as the ring or the line.
fn new_shape(item: &ShapeItem, geo: Vec<(f64, f64)>, stage: naves_core::edits::Stage) -> NewShape {
    let kind = item.kind;
    let area = kind.is_area();
    let (target, from, to) = match kind {
        ShapeKind::Pad | ShapeKind::Cut | ShapeKind::Fill | ShapeKind::Terrace => {
            (Some(Height::Offset(0.0)), None, None)
        }
        ShapeKind::Ramp => (None, Some(Height::Offset(0.0)), Some(Height::Offset(3.0))),
        _ => (None, None, None),
    };
    let height_m = match kind {
        ShapeKind::Mound | ShapeKind::Pit | ShapeKind::Embankment => Some(2.0),
        ShapeKind::Ditch => Some(1.0),
        _ => None,
    };
    NewShape {
        kind,
        ring: if area { geo.clone() } else { Vec::new() },
        line: if area { Vec::new() } else { geo },
        width_m: (!area).then_some(item.size_m),
        target,
        from,
        to,
        height_m,
        blend_m: BLEND_M,
        stage,
        attached: None,
        by: By::User,
    }
}
