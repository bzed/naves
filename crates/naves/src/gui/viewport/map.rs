// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The top-down map as a [`Viewport`].

use eframe::egui::{self, Color32};
use naves_core::imagery::TileImagery;
use std::collections::BTreeMap;

use naves_core::render::{LayerData, MapLayer, RenderRequest, render_layer, render_topdown};

use super::{Pointed, ViewEvent, ViewFocus, ViewFrame, Viewport, VisibleLayer, WorldPoint};
use crate::gui::edit::brush;
use crate::gui::edit::overlay::{Dash, LineStyle, OverlayShape};
use crate::gui::map_view::MapView;
use crate::gui::theme;

/// Widest picture the map renders; larger windows scale it up.
const MAX_RENDER_WIDTH: f32 = 1024.0;

/// How long the tick towards the heading of a placed model is, in screen pixels.
const HEADING_TICK_PX: f32 = 9.0;

fn to_px(v: f32) -> u32 {
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "clamped to 1..=8192 first"
    )]
    let px = v.round().clamp(1.0, 8192.0) as u32;
    px
}

/// The map seen from above: pan, zoom and the base map as a texture.
#[derive(Default)]
pub struct MapViewport {
    view: Option<MapView>,
    size: (f64, f64),
    pending: Option<ViewFocus>,
    texture: Option<(RenderRequest, u64, egui::TextureHandle)>,
    /// One picture per layer, so that fading or hiding one renders nothing.
    layer_textures: BTreeMap<MapLayer, (RenderRequest, u64, egui::TextureHandle)>,
    /// How many times a picture was rendered.
    pub renders: u64,
}

impl MapViewport {
    fn point(at: (f64, f64)) -> WorldPoint {
        WorldPoint { x: at.0, y: at.1 }
    }
}

impl Viewport for MapViewport {
    fn name(&self) -> &'static str {
        "Map"
    }

    fn show(
        &mut self,
        ui: &mut egui::Ui,
        rect: egui::Rect,
        frame: &ViewFrame<'_>,
    ) -> Vec<ViewEvent> {
        let (w, h) = (f64::from(rect.width()), f64::from(rect.height()));
        if w < 1.0 || h < 1.0 {
            return Vec::new();
        }
        self.size = (w, h);
        let map_size = frame.project.map_size_m();
        let mut view = self
            .view
            .take()
            .unwrap_or_else(|| match self.pending.take() {
                Some(focus) => MapView::from_focus(focus, w, h),
                None => MapView::fit(map_size, w, h),
            });
        let response = ui.allocate_rect(rect, egui::Sense::click_and_drag());
        // the middle and the right button pan; a left drag belongs to the tools
        let modifiers = ui.input(|i| i.modifiers);
        let panning = [egui::PointerButton::Middle, egui::PointerButton::Secondary]
            .into_iter()
            .any(|button| {
                response.dragged_by(button)
                    && super::drag_role(button, modifiers, super::ViewKind::Map)
                        == super::DragRole::Pan
            });
        if panning {
            let d = response.drag_delta();
            view.pan_px(f64::from(d.x), f64::from(d.y));
        }
        if let Some(pos) = response.hover_pos() {
            let scroll = ui.input(|i| i.smooth_scroll_delta.y);
            // Alt and the wheel is the brush radius
            if scroll != 0.0 && !ui.input(|i| i.modifiers.alt) {
                let factor = super::zoom_factor(f64::from(scroll), frame.invert_zoom);
                view.zoom_at(
                    f64::from(pos.x - rect.left()),
                    f64::from(pos.y - rect.top()),
                    w,
                    h,
                    factor,
                );
            }
        }
        let at = |pos: egui::Pos2| {
            Self::point(view.screen_to_map(
                f64::from(pos.x - rect.left()),
                f64::from(pos.y - rect.top()),
                w,
                h,
            ))
        };
        let events = tool_events(ui, &response, panning, at);
        self.draw(ui, rect, frame, &view);
        self.view = Some(view);
        events
    }

    fn focus(&self) -> Option<ViewFocus> {
        match self.view {
            Some(view) => Some(ViewFocus {
                center: Self::point(view.center),
                span_m: view.span_m(self.size.0, self.size.1),
            }),
            None => self.pending,
        }
    }

    fn set_focus(&mut self, focus: ViewFocus) {
        if self.view.is_some() {
            self.view = Some(MapView::from_focus(focus, self.size.0, self.size.1));
        } else {
            self.pending = Some(focus);
        }
    }

    fn project(&self, at: WorldPoint, rect: egui::Rect) -> Option<egui::Pos2> {
        let view = self.view?;
        let (w, h) = (f64::from(rect.width()), f64::from(rect.height()));
        let (sx, sy) = view.map_to_screen(at.x, at.y, w, h);
        #[expect(clippy::cast_possible_truncation, reason = "screen pixels fit an f32")]
        let pos = egui::pos2(rect.left() + sx as f32, rect.top() + sy as f32);
        rect.contains(pos).then_some(pos)
    }

    fn reset(&mut self) {
        self.view = None;
        self.pending = None;
        self.texture = None;
        self.layer_textures.clear();
    }

    fn invalidate(&mut self) {
        self.texture = None;
        self.layer_textures.clear();
    }

    #[cfg(test)]
    fn renders(&self) -> u64 {
        self.renders
    }

    #[cfg(test)]
    fn holds_picture(&self) -> bool {
        self.texture.is_some()
    }
}

impl MapViewport {
    fn draw(&mut self, ui: &mut egui::Ui, rect: egui::Rect, frame: &ViewFrame<'_>, view: &MapView) {
        let (x0, y0, x1, y1) = view.bounds(f64::from(rect.width()), f64::from(rect.height()));
        let request = RenderRequest {
            x0,
            y0,
            x1,
            y1,
            px: to_px(rect.width().min(MAX_RENDER_WIDTH)),
            overlay: frame.base,
        };
        let stale = self
            .texture
            .as_ref()
            .is_none_or(|(r, g, _)| *r != request || *g != frame.generation);
        if stale
            && let Ok(image) = render_topdown(
                &frame.data.heightmap,
                &request,
                Some(&frame.data.surfaces),
                frame
                    .data
                    .imagery
                    .as_ref()
                    .map(|loaded| TileImagery {
                        composite: &loaded.composite,
                        project: frame.project,
                    })
                    .as_ref(),
            )
        {
            let size = [image.width() as usize, image.height() as usize];
            let color = egui::ColorImage::from_rgba_unmultiplied(size, image.as_raw());
            let handle = ui
                .ctx()
                .load_texture("map", color, egui::TextureOptions::LINEAR);
            self.texture = Some((request, frame.generation, handle));
            self.renders += 1;
        }
        let uv = egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0));
        if let Some((_, _, texture)) = &self.texture {
            ui.painter()
                .with_clip_rect(rect)
                .image(texture.id(), rect, uv, Color32::WHITE);
        }
        for visible in frame.layers {
            self.draw_layer(ui, rect, frame, &request, *visible);
        }
        paint_overlay(ui, rect, frame.overlay, &FlatScreen { view, rect });
    }

    /// One layer over the base map. Its picture is made once per rectangle and generation; the opacity is
    /// only a tint when it is painted.
    fn draw_layer(
        &mut self,
        ui: &mut egui::Ui,
        rect: egui::Rect,
        frame: &ViewFrame<'_>,
        request: &RenderRequest,
        visible: VisibleLayer,
    ) {
        let stale = self
            .layer_textures
            .get(&visible.layer)
            .is_none_or(|(r, g, _)| r != request || *g != frame.generation);
        if stale && let Ok(image) = render_layer(visible.layer, &layer_data(frame), request) {
            let size = [image.width() as usize, image.height() as usize];
            let color = egui::ColorImage::from_rgba_unmultiplied(size, image.as_raw());
            let handle = ui.ctx().load_texture(
                format!("layer-{}", visible.layer.id()),
                color,
                egui::TextureOptions::LINEAR,
            );
            self.layer_textures
                .insert(visible.layer, (*request, frame.generation, handle));
            self.renders += 1;
        }
        if let Some((_, _, texture)) = self.layer_textures.get(&visible.layer) {
            let uv = egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0));
            ui.painter().with_clip_rect(rect).image(
                texture.id(),
                rect,
                uv,
                Color32::WHITE.gamma_multiply(visible.opacity),
            );
        }
    }
}

/// What the tools see of the pointer over the map; `at` turns a screen position into a map point.
fn tool_events(
    ui: &egui::Ui,
    response: &egui::Response,
    panning: bool,
    at: impl Fn(egui::Pos2) -> WorldPoint,
) -> Vec<ViewEvent> {
    let modifiers = ui.input(|i| i.modifiers);
    let mut events = Vec::new();
    if let Some(pos) = response.hover_pos() {
        let at = at(pos);
        events.push(ViewEvent::Hover {
            at,
            on: Pointed::flat(at),
        });
    }
    if let Some(pos) = response.interact_pointer_pos() {
        // only the left button drags for the tools; egui reports a drag after the pointer has moved
        // some way, so the press is where the button went down
        let primary = egui::PointerButton::Primary;
        if !panning && response.drag_started_by(primary) {
            let down = ui.input(|i| i.pointer.press_origin()).unwrap_or(pos);
            let at = at(down);
            events.push(ViewEvent::Press {
                at,
                modifiers,
                on: Pointed::flat(at),
            });
        }
        let at = at(pos);
        let on = || Pointed::flat(at);
        if !panning && response.dragged_by(primary) {
            events.push(ViewEvent::Drag {
                at,
                modifiers,
                on: on(),
            });
        }
        if !panning && response.drag_stopped_by(primary) {
            events.push(ViewEvent::Release {
                at,
                modifiers,
                on: on(),
            });
        }
        if response.clicked() {
            events.push(ViewEvent::Click {
                at,
                modifiers,
                on: on(),
            });
        }
        if response.secondary_clicked() {
            events.push(ViewEvent::SecondaryClick {
                at,
                modifiers,
                on: on(),
            });
        }
        if response.double_clicked() {
            events.push(ViewEvent::DoubleClick {
                at,
                modifiers,
                on: on(),
            });
        }
    } else if !response.hovered() {
        events.push(ViewEvent::Left);
    }
    events
}

/// What the layers are drawn from: with roads, the terrain as they shaped it and as it was.
pub(super) fn layer_data<'a>(frame: &'a ViewFrame<'_>) -> LayerData<'a> {
    match frame.roads {
        Some(roads) => LayerData {
            heightmap: &roads.heightmap,
            base: Some(&roads.dem),
            features: &roads.features,
            pieces: &roads.pieces,
            objects: &roads.footprints,
        },
        None => LayerData::new(&frame.data.heightmap),
    }
}

/// Where the shapes of the editing overlay go on the screen. The top-down map and the 3D view each answer in their
/// own way, so that one painter serves both.
pub(super) trait OverlayScreen {
    /// Where a map point is on the screen, or `None` when it cannot be seen (behind a camera).
    fn point(&self, at: WorldPoint) -> Option<egui::Pos2>;
    /// A path of map points as runs of screen points; a view that can lose sight of the path in the middle (a
    /// camera) returns several runs, and one that lays it over a relief follows the ground in between the points.
    fn runs(&self, points: &[WorldPoint]) -> Vec<Vec<egui::Pos2>>;
}

/// The top-down map: every point is there, and straight stays straight.
struct FlatScreen<'a> {
    view: &'a MapView,
    rect: egui::Rect,
}

impl OverlayScreen for FlatScreen<'_> {
    fn point(&self, p: WorldPoint) -> Option<egui::Pos2> {
        let (w, h) = (f64::from(self.rect.width()), f64::from(self.rect.height()));
        let (sx, sy) = self.view.map_to_screen(p.x, p.y, w, h);
        #[expect(clippy::cast_possible_truncation, reason = "screen pixels fit an f32")]
        let pos = egui::pos2(self.rect.left() + sx as f32, self.rect.top() + sy as f32);
        Some(pos)
    }

    fn runs(&self, points: &[WorldPoint]) -> Vec<Vec<egui::Pos2>> {
        vec![points.iter().filter_map(|p| self.point(*p)).collect()]
    }
}

/// Paints an outline (a closed or open run of screen points) with its dash pattern; every outline of the overlay
/// goes through here.
fn paint_outline(
    painter: &egui::Painter,
    points: Vec<egui::Pos2>,
    stroke: egui::Stroke,
    dash: Dash,
) {
    match dash {
        Dash::Solid => {
            painter.add(egui::Shape::line(points, stroke));
        }
        Dash::Dashed => {
            painter.extend(egui::Shape::dashed_line(&points, stroke, 6.0, 4.0));
        }
        Dash::Dotted => {
            painter.extend(egui::Shape::dashed_line(&points, stroke, 1.5, 4.0));
        }
    }
}

/// Paints a path of map points, in as many runs as the view makes of it.
fn paint_path(
    painter: &egui::Painter,
    screen: &dyn OverlayScreen,
    points: &[WorldPoint],
    stroke: egui::Stroke,
    dash: Dash,
) {
    for run in screen.runs(points) {
        if run.len() >= 2 {
            paint_outline(painter, run, stroke, dash);
        }
    }
}

/// `points` with the first one at the end again, when `closed`.
fn closed_path(points: &[WorldPoint], closed: bool) -> Vec<WorldPoint> {
    let mut path = points.to_vec();
    path.extend(points.first().copied().filter(|_| closed));
    path
}

/// Paints the outline of an earthwork shape: its ring or edge, or its dotted soft edge.
fn paint_shape_outline(
    painter: &egui::Painter,
    shape: &OverlayShape,
    accent: egui::Color32,
    screen: &dyn OverlayScreen,
) {
    let (points, closed, dash, stroke) = match shape {
        OverlayShape::Ring {
            points,
            closed,
            dashed,
            selected,
        } => {
            let stroke = if *selected {
                egui::Stroke::new(2.0, accent)
            } else {
                egui::Stroke::new(1.5, theme::tokens::INK_QUIET)
            };
            let dash = if *dashed { Dash::Dashed } else { Dash::Solid };
            (points, *closed, dash, stroke)
        }
        OverlayShape::Band { points, closed } => (
            points,
            *closed,
            Dash::Dotted,
            egui::Stroke::new(1.0, theme::tokens::INK_QUIET),
        ),
        _ => return,
    };
    paint_path(painter, screen, &closed_path(points, closed), stroke, dash);
}

/// The small square of what has no outline, at `at`.
fn paint_square(painter: &egui::Painter, centre: egui::Pos2, stroke: egui::Stroke) {
    let square = egui::Rect::from_center_size(centre, egui::vec2(9.0, 9.0));
    painter.rect_stroke(square, 0.0, stroke, egui::StrokeKind::Inside);
}

/// Paints what the build made: the outline of a bridge span, or where a generated object was until it was deleted.
/// A deleted one is dashed and quiet, the selected one dashed in the accent, the others plain ink; what has no
/// outline is a small square.
fn paint_built_outline(
    painter: &egui::Painter,
    shape: &OverlayShape,
    accent: egui::Color32,
    screen: &dyn OverlayScreen,
) {
    let OverlayShape::Outline {
        points,
        at,
        selected,
        removed,
    } = shape
    else {
        return;
    };
    let (stroke, dash) = match (removed, selected) {
        (true, _) => (
            egui::Stroke::new(1.5, theme::tokens::INK_QUIET),
            Dash::Dashed,
        ),
        (false, true) => (egui::Stroke::new(2.0, accent), Dash::Dashed),
        (false, false) => (egui::Stroke::new(1.5, theme::tokens::INK), Dash::Solid),
    };
    if points.len() >= 3 {
        paint_path(painter, screen, &closed_path(points, true), stroke, dash);
    } else if let Some(centre) = screen.point(*at) {
        paint_square(painter, centre, stroke);
    }
}

/// Paints the footprint of a placed model — or of the one Place would put down — with a short tick from its centre
/// towards where it faces. A model the catalogue has no size for is a small square at its origin.
fn paint_footprint(
    painter: &egui::Painter,
    shape: &OverlayShape,
    accent: egui::Color32,
    screen: &dyn OverlayScreen,
) {
    let OverlayShape::Footprint {
        points,
        at,
        yaw_rad,
        ghost,
        selected,
    } = shape
    else {
        return;
    };
    let (stroke, dash) = if *ghost {
        (egui::Stroke::new(1.5, theme::tokens::INK), Dash::Dotted)
    } else if *selected {
        (egui::Stroke::new(2.0, accent), Dash::Solid)
    } else {
        (egui::Stroke::new(1.5, theme::tokens::INK), Dash::Solid)
    };
    if points.len() >= 3 {
        paint_path(painter, screen, &closed_path(points, true), stroke, dash);
    } else if let Some(centre) = screen.point(*at) {
        paint_square(painter, centre, stroke);
    }
    // the tick runs towards the heading (clockwise from north) as the screen sees one metre of it
    let ahead = WorldPoint {
        x: at.x + yaw_rad.sin(),
        y: at.y + yaw_rad.cos(),
    };
    if let (Some(from), Some(to)) = (screen.point(*at), screen.point(ahead))
        && let Some(dir) = unit(to - from)
    {
        painter.line_segment([from, from + dir * HEADING_TICK_PX], stroke);
    }
}

/// `v` scaled to length 1, or `None` when it has no length.
fn unit(v: egui::Vec2) -> Option<egui::Vec2> {
    (v.length() > f32::EPSILON && v.is_finite()).then(|| v.normalized())
}

/// The dark green of a tree on the map, at four fifths. It is darker than the hillshade and than the grey of the
/// roads' casing, so that a mark reads by its lightness and not by its hue.
pub(in crate::gui) const TREE_INK: Color32 = Color32::from_rgb(0x1f, 0x4d, 0x33);

/// Paints the marks of the trees: one small square each, all in one mesh so that a forest costs one shape.
fn paint_trees(
    painter: &egui::Painter,
    screen: &dyn OverlayScreen,
    points: &[WorldPoint],
    radius_px: f32,
    opacity: f32,
) {
    let colour = TREE_INK.gamma_multiply(0.8 * opacity.clamp(0.0, 1.0));
    let mut mesh = egui::Mesh::default();
    for at in points {
        let Some(centre) = screen.point(*at) else {
            continue;
        };
        mesh.add_colored_rect(
            egui::Rect::from_center_size(centre, egui::Vec2::splat(2.0 * radius_px)),
            colour,
        );
    }
    if !mesh.is_empty() {
        painter.add(egui::Shape::mesh(mesh));
    }
}

/// Paints the editing overlay: lines first, then ticks and handles. Source ways are thin and quiet, edited ones
/// carry the accent, the selected one is heavier, the line being drawn is dashed ink.
pub(super) fn paint_overlay(
    ui: &egui::Ui,
    rect: egui::Rect,
    shapes: &[OverlayShape],
    screen: &dyn OverlayScreen,
) {
    if shapes.is_empty() {
        return;
    }
    let painter = ui.painter().with_clip_rect(rect);
    let accent = theme::active(ui.visuals());
    for shape in shapes {
        match shape {
            OverlayShape::Line { points, style } => {
                let (stroke, dash) = match style {
                    LineStyle::Source => (
                        egui::Stroke::new(2.0, theme::tokens::INK_QUIET),
                        Dash::Solid,
                    ),
                    LineStyle::Edited => (egui::Stroke::new(2.0, accent), Dash::Solid),
                    LineStyle::Selected => (egui::Stroke::new(3.0, accent), Dash::Solid),
                    LineStyle::Swept => (
                        egui::Stroke::new(1.5, theme::tokens::INK_QUIET),
                        Dash::Solid,
                    ),
                    LineStyle::Drawing => {
                        (egui::Stroke::new(2.0, theme::tokens::INK), Dash::Dashed)
                    }
                    LineStyle::Highlight => (egui::Stroke::new(2.0, accent), Dash::Dashed),
                };
                paint_path(&painter, screen, points, stroke, dash);
            }
            OverlayShape::Tick { at, heading } => {
                // across the line, as the screen sees one metre of it
                let ahead = WorldPoint {
                    x: at.x + heading.cos(),
                    y: at.y + heading.sin(),
                };
                if let (Some(from), Some(to)) = (screen.point(*at), screen.point(ahead))
                    && let Some(dir) = unit(to - from)
                {
                    let across = egui::vec2(-dir.y, dir.x) * 3.0;
                    painter.line_segment(
                        [from - across, from + across],
                        egui::Stroke::new(2.0, accent),
                    );
                }
            }
            OverlayShape::Circle {
                at,
                radius_m,
                dash,
                quiet,
            } => {
                let colour = if *quiet {
                    theme::tokens::INK_QUIET
                } else {
                    theme::tokens::INK
                };
                let ring = brush::ring_points(*at, *radius_m);
                paint_path(
                    &painter,
                    screen,
                    &ring,
                    egui::Stroke::new(1.5, colour),
                    *dash,
                );
            }
            OverlayShape::Ring { .. } | OverlayShape::Band { .. } => {
                paint_shape_outline(&painter, shape, accent, screen);
            }
            OverlayShape::Footprint { .. } => paint_footprint(&painter, shape, accent, screen),
            OverlayShape::Outline { .. } => paint_built_outline(&painter, shape, accent, screen),
            OverlayShape::Trees {
                points,
                radius_px,
                opacity,
            } => paint_trees(&painter, screen, points, *radius_px, *opacity),
            OverlayShape::Handle(at) => {
                if let Some(centre) = screen.point(*at) {
                    let square = egui::Rect::from_center_size(centre, egui::vec2(7.0, 7.0));
                    painter.rect_filled(square, 0.0, theme::tokens::GROUND);
                    painter.rect_stroke(
                        square,
                        0.0,
                        egui::Stroke::new(1.5, accent),
                        egui::StrokeKind::Inside,
                    );
                }
            }
        }
    }
}

#[cfg(test)]
mod overlay_tests {
    use super::*;

    /// A screen that shows every point where it is, one run per path.
    struct Plain;

    impl OverlayScreen for Plain {
        #[expect(clippy::cast_possible_truncation, reason = "small test coordinates")]
        fn point(&self, at: WorldPoint) -> Option<egui::Pos2> {
            Some(egui::pos2(at.x as f32, at.y as f32))
        }

        fn runs(&self, points: &[WorldPoint]) -> Vec<Vec<egui::Pos2>> {
            vec![points.iter().filter_map(|p| self.point(*p)).collect()]
        }
    }

    /// A screen that cannot see anything (everything is behind the camera).
    struct Blind;

    impl OverlayScreen for Blind {
        fn point(&self, _: WorldPoint) -> Option<egui::Pos2> {
            None
        }

        fn runs(&self, _: &[WorldPoint]) -> Vec<Vec<egui::Pos2>> {
            Vec::new()
        }
    }

    fn at(x: f64, y: f64) -> WorldPoint {
        WorldPoint { x, y }
    }

    fn square() -> Vec<WorldPoint> {
        vec![
            at(10.0, 10.0),
            at(60.0, 10.0),
            at(60.0, 40.0),
            at(10.0, 40.0),
        ]
    }

    /// How many shapes `shapes` paint through `screen`.
    fn painted(shapes: &[OverlayShape], screen: &dyn OverlayScreen) -> usize {
        let ctx = egui::Context::default();
        let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(200.0, 200.0));
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            paint_overlay(ui, rect, shapes, screen);
        });
        let mut empty = egui::Context::default().run_ui(egui::RawInput::default(), |_| {});
        // the font atlas of the first frame is nobody's business here
        output.textures_delta.clear();
        empty.textures_delta.clear();
        let background = empty.shapes.len();
        output.shapes.len().saturating_sub(background)
    }

    fn every_footprint_and_outline() -> Vec<OverlayShape> {
        let mut shapes = Vec::new();
        for (ghost, selected) in [(false, false), (true, false), (false, true)] {
            for points in [square(), Vec::new()] {
                shapes.push(OverlayShape::Footprint {
                    points,
                    at: at(35.0, 25.0),
                    yaw_rad: 0.5,
                    ghost,
                    selected,
                });
            }
        }
        for (selected, removed) in [(false, false), (true, false), (false, true)] {
            for points in [square(), Vec::new()] {
                shapes.push(OverlayShape::Outline {
                    points,
                    at: at(35.0, 25.0),
                    selected,
                    removed,
                });
            }
        }
        shapes
    }

    #[test]
    fn footprints_and_outlines_are_painted_in_every_state() {
        let shapes = every_footprint_and_outline();
        for shape in &shapes {
            let one = std::slice::from_ref(shape);
            assert!(painted(one, &Plain) > 0, "{shape:?} paints nothing");
        }
    }

    #[test]
    fn a_closed_ring_comes_back_to_where_it_began() {
        let open = closed_path(&square(), false);
        let closed = closed_path(&square(), true);
        assert_eq!(open.len(), 4);
        assert_eq!(closed.len(), 5);
        assert_eq!(closed.first(), closed.last());
        assert_eq!(closed_path(&[], true).len(), 0);
    }

    #[test]
    fn rings_and_bands_are_painted_open_and_closed() {
        let mut shapes = Vec::new();
        for closed in [false, true] {
            for (dashed, selected) in [(false, false), (true, false), (false, true)] {
                shapes.push(OverlayShape::Ring {
                    points: square(),
                    closed,
                    dashed,
                    selected,
                });
            }
            shapes.push(OverlayShape::Band {
                points: square(),
                closed,
            });
        }
        for shape in &shapes {
            assert!(
                painted(std::slice::from_ref(shape), &Plain) > 0,
                "{shape:?}"
            );
        }
    }

    #[test]
    fn the_marks_of_trees_are_one_shape() {
        let trees = OverlayShape::Trees {
            points: square(),
            radius_px: 2.0,
            opacity: 1.0,
        };
        assert_eq!(painted(std::slice::from_ref(&trees), &Plain), 1);
        assert_eq!(painted(std::slice::from_ref(&trees), &Blind), 0);
    }

    #[test]
    fn a_screen_that_sees_nothing_leaves_the_footprints_unpainted() {
        for shape in &every_footprint_and_outline() {
            assert_eq!(painted(std::slice::from_ref(shape), &Blind), 0, "{shape:?}");
        }
    }
}
