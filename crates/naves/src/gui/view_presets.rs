// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The corner of the map top right: a compass rose of five views in the 3D view and, under it, the switch between
//! models and plain boxes; one button for the whole map on the map. The rectangle behind the buttons keeps the letters
//! readable over bright relief, and it sits in the corner of the map rather than in a toolbar, so that it reads as part
//! of the map.

use eframe::egui::{self, Align2, CornerRadius, FontId, Sense, WidgetInfo};
use naves_render::ViewPreset;

use super::NavesApp;
use super::shortcuts::Action;
use super::theme::active as accent;

/// The side of a button, in pixels.
const BUTTON: f32 = 28.0;
/// How far the corner stays from the edges of the map, in pixels.
const EDGE: f32 = 8.0;
/// The radius of the rectangle behind the buttons, in pixels.
const RADIUS: u8 = 4;
/// That radius on the two lower corners only: the switch covers the veil there and keeps its shape.
const LOWER: CornerRadius = CornerRadius {
    nw: 0,
    ne: 0,
    sw: RADIUS,
    se: RADIUS,
};
/// How opaque that rectangle is: the letters stay readable over bright relief, the map shows through.
const VEIL: f32 = 0.92;
/// The width of the outline of a hovered, focused or last used button, in pixels.
const OUTLINE: f32 = 2.0;
/// The height of a letter, in points.
const FONT: f32 = 15.0;
/// The space between the rose and the switch under it, in pixels.
const GAP: f32 = 4.0;
/// The side of the mark in front of the word of the switch, in pixels.
const MARK: f32 = 14.0;
/// How far the word of the switch stands from its mark, in pixels.
const WORD_GAP: f32 = 6.0;
/// The height of the bar along the lower edge of the switch while the models are on, in pixels.
const BAR: f32 = 3.0;

/// What a button of the corner shows: a letter, or a mark drawn with lines. The installed fonts have neither `◎`
/// (U+25CE) nor `⤢` (U+2922), and a missing glyph is a panic, so those two are drawn.
#[derive(Clone, Copy)]
enum Mark {
    /// A letter: the side the camera stands on.
    Letter(&'static str),
    /// A circle with a dot in it: straight down from above.
    Above,
    /// The four corners of a frame opening outwards: the whole map.
    Corners,
    /// A house from the front, its walls, its gable and its door: the models are on.
    House,
    /// A plain cube, its outline and the edges of its top and its side: the models are off.
    Cube,
}

/// The five buttons of the rose: their column and row in the 3 by 3 grid (0 is left and top), the mark, what the
/// tooltip and a screen reader say, and the preset.
const ROSE: [(u8, u8, Mark, &str, ViewPreset); 5] = [
    (
        1,
        0,
        Mark::Letter("N"),
        "View from the north",
        ViewPreset::North,
    ),
    (
        0,
        1,
        Mark::Letter("W"),
        "View from the west",
        ViewPreset::West,
    ),
    (1, 1, Mark::Above, "View from above", ViewPreset::Above),
    (
        2,
        1,
        Mark::Letter("E"),
        "View from the east",
        ViewPreset::East,
    ),
    (
        1,
        2,
        Mark::Letter("S"),
        "View from the south",
        ViewPreset::South,
    ),
];

/// What the whole-map button says in words, as its tooltip and to a screen reader.
const WHOLE_MAP: &str = "Show the whole map";

/// What the switch under the rose says, as its tooltip and to a screen reader.
const MODELS: &str = "Models";
/// What the switch does, in words.
const MODELS_HINT: &str = "Show buildings and props as models instead of boxes";

/// The id salt of the areas of the corner, so that every button keeps its place, its focus and its tooltip.
const CORNER: &str = "view-presets";

/// What a click in the corner asked for.
enum Press {
    /// Put the active view on this preset.
    Preset(ViewPreset),
    /// Show the whole map.
    WholeMap,
    /// Switch between the models of the buildings and props and plain boxes.
    Models,
}

/// Draws the corner over the map: the compass rose and the switch under it when the active view takes presets, the
/// whole-map button when it does not.
pub(super) fn overlay(app: &mut NavesApp, ui: &mut egui::Ui, map: egui::Rect) {
    let presets = app.views.active().has_presets();
    if presets {
        forget_moved(app);
    } else {
        // a view without presets has no button that could keep an outline
        app.preset_shown = None;
    }
    let grid = if presets {
        egui::Vec2::splat(BUTTON * 3.0)
    } else {
        egui::Vec2::splat(BUTTON)
    };
    let at = egui::pos2(map.right() - EDGE - grid.x, map.top() + EDGE);
    // The rectangle is painted, not a widget of its own: a click in one of the four empty corners round the rose
    // belongs to the map under it. In the 3D view it reaches down over the switch.
    let veil = if presets {
        egui::Vec2::new(grid.x, grid.y + GAP + BUTTON)
    } else {
        grid
    };
    ui.painter().rect_filled(
        egui::Rect::from_min_size(at, veil),
        RADIUS,
        ui.visuals().panel_fill.gamma_multiply(VEIL),
    );
    let pressed = if presets {
        let of_the_rose = rose(app, ui, at);
        let switched = switch(app, ui, at + egui::vec2(0.0, grid.y + GAP));
        of_the_rose.or(switched.then_some(Press::Models))
    } else {
        whole_map(app, ui, at)
    };
    match pressed {
        Some(Press::Preset(preset)) => {
            app.view_preset(preset);
            // the button keeps its outline until the view moves away from where the preset put it
            app.preset_shown = Some((preset, app.views.active().focus()));
        }
        Some(Press::WholeMap) => app.show_whole_map(),
        Some(Press::Models) => {
            app.toggle_models();
            // the boxes or the models show in the frame after this one, without a move of the mouse
            ui.ctx().request_repaint();
        }
        None => {}
    }
}

/// Drops the outline of the preset used last once the view no longer shows the place it showed then: the camera
/// moved, or the map was panned or zoomed.
fn forget_moved(app: &mut NavesApp) {
    let shown = app.views.active().focus();
    if let Some((_, then)) = app.preset_shown
        && shown != then
    {
        app.preset_shown = None;
    }
}

/// The five buttons of the rose, `at` being the top left corner of its grid. `Some` with the preset of the button
/// that was clicked.
fn rose(app: &NavesApp, ui: &egui::Ui, at: egui::Pos2) -> Option<Press> {
    let mut pressed = None;
    for (column, row, mark, words, preset) in ROSE {
        let cell = at + egui::vec2(f32::from(column) * BUTTON, f32::from(row) * BUTTON);
        let chosen = app.preset_shown.is_some_and(|(used, _)| used == preset);
        if button(ui, cell, mark, words, chosen)
            .on_hover_text(words)
            .clicked()
        {
            pressed = Some(Press::Preset(preset));
        }
    }
    pressed
}

/// The one button of the map: the whole map, in the same corner. `Some` once it is clicked.
fn whole_map(app: &NavesApp, ui: &egui::Ui, at: egui::Pos2) -> Option<Press> {
    let hint = match app.bindings.key_text(Action::FrameMap, app.panel.active) {
        Some(key) => format!("{WHOLE_MAP} ({key})"),
        None => WHOLE_MAP.to_string(),
    };
    button(ui, at, Mark::Corners, WHOLE_MAP, false)
        .on_hover_text(hint)
        .clicked()
        .then_some(Press::WholeMap)
}

/// The switch under the rose: whether the buildings and props are drawn as their models or as plain boxes, `at` being
/// its top left corner. `true` once it is clicked. Its state shows by the mark and by a bar along its lower edge, so
/// that it does not shout over the map.
fn switch(app: &NavesApp, ui: &egui::Ui, at: egui::Pos2) -> bool {
    let on = !app.prefs.map.plain_boxes;
    egui::Area::new(egui::Id::unique((CORNER, MODELS)))
        .order(egui::Order::Foreground)
        .fixed_pos(at)
        .show(ui.ctx(), |ui| {
            ui.spacing_mut().item_spacing = egui::Vec2::ZERO;
            let (cell, response) =
                ui.allocate_exact_size(egui::vec2(BUTTON * 3.0, BUTTON), Sense::click());
            response.widget_info(|| WidgetInfo::selected(egui::Role::Button, true, on, MODELS));
            let painter = ui.painter();
            let colour = ui.visuals().text_color();
            painter.rect_filled(cell, LOWER, ui.visuals().faint_bg_color);
            // the mark and the word stand together in the middle of the button
            let word =
                painter.layout_no_wrap(MODELS.to_owned(), FontId::proportional(FONT), colour);
            let width = MARK + WORD_GAP + word.size().x;
            let left = cell.center().x - width / 2.0;
            let mark = egui::Rect::from_center_size(
                egui::pos2(left + MARK / 2.0, cell.center().y),
                egui::Vec2::splat(MARK),
            );
            paint(
                painter,
                mark,
                if on { Mark::House } else { Mark::Cube },
                colour,
            );
            painter.galley(
                egui::pos2(
                    left + MARK + WORD_GAP,
                    cell.center().y - word.size().y / 2.0,
                ),
                word,
                colour,
            );
            if on {
                // the bar follows the corners of the switch: the whole cell in the accent, cut to the strip of the bar, as
                // a radius larger than that strip would round the bar away
                let strip = egui::Rect::from_min_max(
                    egui::pos2(cell.left(), cell.bottom() - BAR),
                    cell.right_bottom(),
                );
                painter
                    .with_clip_rect(strip)
                    .rect_filled(cell, LOWER, accent(ui.visuals()));
            }
            if response.hovered() || response.has_focus() {
                painter.rect_stroke(
                    cell,
                    LOWER,
                    egui::Stroke::new(OUTLINE, accent(ui.visuals())),
                    egui::StrokeKind::Inside,
                );
            }
            response.on_hover_text(MODELS_HINT).clicked()
        })
        .inner
}

/// A button of the corner, in a place of its own over the map: `mark` in the middle, `words` for a screen reader,
/// and the outline of the accent while it is hovered, focused or `chosen`. The caller adds the tooltip.
fn button(ui: &egui::Ui, at: egui::Pos2, mark: Mark, words: &str, chosen: bool) -> egui::Response {
    egui::Area::new(egui::Id::unique((CORNER, words)))
        .order(egui::Order::Foreground)
        .fixed_pos(at)
        .show(ui.ctx(), |ui| {
            ui.spacing_mut().item_spacing = egui::Vec2::ZERO;
            let (cell, response) =
                ui.allocate_exact_size(egui::Vec2::splat(BUTTON), Sense::click());
            response.widget_info(|| WidgetInfo::selected(egui::Role::Button, true, chosen, words));
            let painter = ui.painter();
            painter.rect_filled(cell, 0.0, ui.visuals().faint_bg_color);
            paint(painter, cell, mark, ui.visuals().text_color());
            if chosen || response.hovered() || response.has_focus() {
                painter.rect_stroke(
                    cell,
                    0.0,
                    egui::Stroke::new(OUTLINE, accent(ui.visuals())),
                    egui::StrokeKind::Inside,
                );
            }
            response
        })
        .inner
}

/// Puts `mark` in the middle of `cell`.
fn paint(painter: &egui::Painter, cell: egui::Rect, mark: Mark, colour: egui::Color32) {
    let line = egui::Stroke::new(1.5, colour);
    match mark {
        Mark::Letter(letter) => {
            painter.text(
                cell.center(),
                Align2::CENTER_CENTER,
                letter,
                FontId::proportional(FONT),
                colour,
            );
        }
        Mark::Above => {
            painter.circle_stroke(cell.center(), 6.0, line);
            painter.circle_filled(cell.center(), 2.0, colour);
        }
        Mark::Corners => {
            let legs = cell.shrink(7.0);
            for (corner, out) in [
                (legs.left_top(), egui::vec2(1.0, 1.0)),
                (legs.right_top(), egui::vec2(-1.0, 1.0)),
                (legs.left_bottom(), egui::vec2(1.0, -1.0)),
                (legs.right_bottom(), egui::vec2(-1.0, -1.0)),
            ] {
                painter.line_segment([corner, corner + egui::vec2(5.0 * out.x, 0.0)], line);
                painter.line_segment([corner, corner + egui::vec2(0.0, 5.0 * out.y)], line);
            }
        }
        Mark::House => {
            let body = cell.shrink(1.0);
            let eaves = body.top() + body.height() * 0.42;
            let apex = egui::pos2(body.center().x, body.top());
            // the walls and the floor
            for (at, to) in [
                (egui::pos2(body.left(), eaves), body.left_bottom()),
                (egui::pos2(body.right(), eaves), body.right_bottom()),
                (body.left_bottom(), body.right_bottom()),
            ] {
                painter.line_segment([at, to], line);
            }
            // the gable
            painter.line_segment([egui::pos2(body.left(), eaves), apex], line);
            painter.line_segment([apex, egui::pos2(body.right(), eaves)], line);
            // the door
            painter.line_segment(
                [
                    egui::pos2(body.center().x, body.bottom()),
                    egui::pos2(body.center().x, body.bottom() - body.height() * 0.45),
                ],
                line,
            );
        }
        Mark::Cube => {
            let depth = egui::vec2(3.5, -3.5);
            let front = egui::Rect::from_min_max(
                cell.left_top() + egui::vec2(0.5, 3.5),
                cell.right_bottom() - egui::vec2(3.5, 0.5),
            );
            let back = front.translate(depth);
            painter.rect_stroke(front, 0.0, line, egui::StrokeKind::Inside);
            // the edges of its top and of its side
            for (at, to) in [
                (front.left_top(), back.left_top()),
                (back.left_top(), back.right_top()),
                (front.right_top(), back.right_top()),
                (front.right_bottom(), back.right_bottom()),
                (back.right_top(), back.right_bottom()),
            ] {
                painter.line_segment([at, to], line);
            }
        }
    }
}
