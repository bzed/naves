// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The top-down map as a [`Viewport`].

use eframe::egui::{self, Color32};
use naves_core::imagery::TileImagery;
use std::collections::BTreeMap;

use naves_core::render::{LayerData, MapLayer, RenderRequest, render_layer, render_topdown};

use super::{ViewEvent, ViewFocus, ViewFrame, Viewport, VisibleLayer, WorldPoint};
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
        let mut events = Vec::new();
        if let Some(pos) = response.hover_pos() {
            events.push(ViewEvent::Hover(at(pos)));
        }
        if let Some(pos) = response.interact_pointer_pos() {
            // only the left button drags for the tools; egui reports a drag after the pointer has moved
            // some way, so the press is where the button went down
            let primary = egui::PointerButton::Primary;
            if !panning && response.drag_started_by(primary) {
                let down = ui.input(|i| i.pointer.press_origin()).unwrap_or(pos);
                events.push(ViewEvent::Press {
                    at: at(down),
                    modifiers,
                });
            }
            if !panning && response.dragged_by(primary) {
                events.push(ViewEvent::Drag {
                    at: at(pos),
                    modifiers,
                });
            }
            if !panning && response.drag_stopped_by(primary) {
                events.push(ViewEvent::Release {
                    at: at(pos),
                    modifiers,
                });
            }
            if response.clicked() {
                events.push(ViewEvent::Click {
                    at: at(pos),
                    modifiers,
                });
            }
            if response.secondary_clicked() {
                events.push(ViewEvent::SecondaryClick {
                    at: at(pos),
                    modifiers,
                });
            }
            if response.double_clicked() {
                events.push(ViewEvent::DoubleClick {
                    at: at(pos),
                    modifiers,
                });
            }
        } else if !response.hovered() {
            events.push(ViewEvent::Left);
        }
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
        paint_overlay(ui, rect, frame.overlay, view);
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

/// What the layers are drawn from: with roads, the terrain as they shaped it and as it was.
pub(super) fn layer_data<'a>(frame: &'a ViewFrame<'_>) -> LayerData<'a> {
    match frame.roads {
        Some(roads) => LayerData {
            heightmap: &roads.heightmap,
            base: Some(&roads.dem),
            features: &roads.features,
            pieces: &roads.pieces,
        },
        None => LayerData::new(&frame.data.heightmap),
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

/// Paints the outline of an earthwork shape: its ring or edge, or its dotted soft edge.
fn paint_shape_outline(
    painter: &egui::Painter,
    shape: &OverlayShape,
    accent: egui::Color32,
    screen: impl Fn(WorldPoint) -> egui::Pos2,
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
    let mut points: Vec<egui::Pos2> = points.iter().map(|p| screen(*p)).collect();
    points.extend(points.first().copied().filter(|_| closed));
    paint_outline(painter, points, stroke, dash);
}

/// Paints what the build made: the outline of a bridge span, or where a generated object was until it was deleted.
/// A deleted one is dashed and quiet, the selected one dashed in the accent, the others plain ink; what has no
/// outline is a small square.
fn paint_built_outline(
    painter: &egui::Painter,
    shape: &OverlayShape,
    accent: egui::Color32,
    screen: &impl Fn(WorldPoint) -> egui::Pos2,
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
        let mut outline: Vec<egui::Pos2> = points.iter().map(|p| screen(*p)).collect();
        outline.extend(outline.first().copied());
        paint_outline(painter, outline, stroke, dash);
    } else {
        let square = egui::Rect::from_center_size(screen(*at), egui::vec2(9.0, 9.0));
        painter.rect_stroke(square, 0.0, stroke, egui::StrokeKind::Inside);
    }
}

/// Paints the footprint of a placed model — or of the one Place would put down — with a short tick from its centre
/// towards where it faces. A model the catalogue has no size for is a small square at its origin.
fn paint_footprint(
    painter: &egui::Painter,
    shape: &OverlayShape,
    accent: egui::Color32,
    screen: &impl Fn(WorldPoint) -> egui::Pos2,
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
    let centre = screen(*at);
    if points.len() >= 3 {
        let mut outline: Vec<egui::Pos2> = points.iter().map(|p| screen(*p)).collect();
        outline.extend(outline.first().copied());
        paint_outline(painter, outline, stroke, dash);
    } else {
        let square = egui::Rect::from_center_size(centre, egui::vec2(9.0, 9.0));
        painter.rect_stroke(square, 0.0, stroke, egui::StrokeKind::Inside);
    }
    #[expect(clippy::cast_possible_truncation, reason = "an angle fits an f32")]
    let (sin, cos) = (yaw_rad.sin() as f32, yaw_rad.cos() as f32);
    let towards = egui::vec2(sin, -cos) * HEADING_TICK_PX;
    painter.line_segment([centre, centre + towards], stroke);
}

/// Paints the editing overlay: lines first, then ticks and handles. Source ways are thin and quiet, edited ones
/// carry the accent, the selected one is heavier, the line being drawn is dashed ink.
fn paint_overlay(ui: &egui::Ui, rect: egui::Rect, shapes: &[OverlayShape], view: &MapView) {
    if shapes.is_empty() {
        return;
    }
    let painter = ui.painter().with_clip_rect(rect);
    let accent = theme::active(ui.visuals());
    let (w, h) = (f64::from(rect.width()), f64::from(rect.height()));
    let screen = |p: WorldPoint| {
        let (sx, sy) = view.map_to_screen(p.x, p.y, w, h);
        #[expect(clippy::cast_possible_truncation, reason = "screen pixels fit an f32")]
        let pos = egui::pos2(rect.left() + sx as f32, rect.top() + sy as f32);
        pos
    };
    for shape in shapes {
        match shape {
            OverlayShape::Line { points, style } => {
                let points: Vec<egui::Pos2> = points.iter().map(|p| screen(*p)).collect();
                match style {
                    LineStyle::Source => {
                        painter.add(egui::Shape::line(
                            points,
                            egui::Stroke::new(2.0, theme::tokens::INK_QUIET),
                        ));
                    }
                    LineStyle::Edited => {
                        painter.add(egui::Shape::line(points, egui::Stroke::new(2.0, accent)));
                    }
                    LineStyle::Selected => {
                        painter.add(egui::Shape::line(points, egui::Stroke::new(3.0, accent)));
                    }
                    LineStyle::Swept => {
                        painter.add(egui::Shape::line(
                            points,
                            egui::Stroke::new(1.5, theme::tokens::INK_QUIET),
                        ));
                    }
                    LineStyle::Drawing => {
                        painter.extend(egui::Shape::dashed_line(
                            &points,
                            egui::Stroke::new(2.0, theme::tokens::INK),
                            6.0,
                            4.0,
                        ));
                    }
                    LineStyle::Highlight => {
                        painter.extend(egui::Shape::dashed_line(
                            &points,
                            egui::Stroke::new(2.0, accent),
                            8.0,
                            5.0,
                        ));
                    }
                }
            }
            OverlayShape::Tick { at, heading } => {
                #[expect(clippy::cast_possible_truncation, reason = "an angle fits an f32")]
                let (sin, cos) = (heading.sin() as f32, heading.cos() as f32);
                // across the line, in screen space where north is up
                let across = egui::vec2(sin, cos) * 3.0;
                let pos = screen(*at);
                painter.line_segment([pos - across, pos + across], egui::Stroke::new(2.0, accent));
            }
            OverlayShape::Circle {
                at,
                radius_m,
                dash,
                quiet,
            } => {
                let ring: Vec<egui::Pos2> = brush::ring_points(*at, *radius_m)
                    .into_iter()
                    .map(screen)
                    .collect();
                let colour = if *quiet {
                    theme::tokens::INK_QUIET
                } else {
                    theme::tokens::INK
                };
                paint_outline(&painter, ring, egui::Stroke::new(1.5, colour), *dash);
            }
            OverlayShape::Ring { .. } | OverlayShape::Band { .. } => {
                paint_shape_outline(&painter, shape, accent, screen);
            }
            OverlayShape::Footprint { .. } => paint_footprint(&painter, shape, accent, &screen),
            OverlayShape::Outline { .. } => paint_built_outline(&painter, shape, accent, &screen),
            OverlayShape::Handle(at) => {
                let square = egui::Rect::from_center_size(screen(*at), egui::vec2(7.0, 7.0));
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
