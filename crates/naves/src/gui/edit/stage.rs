// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The Ground | Finish switch of the status line: when the next stroke or shape applies.

use eframe::egui::{self, Align2, FontId, Sense, WidgetInfo};
use naves_core::edits::Stage;

use crate::gui::NavesApp;
use crate::gui::theme::{active, on_active};

const HEIGHT: f32 = 20.0;
const PADDING: f32 = 12.0;

/// The two segments, left to right.
const SEGMENTS: [(Stage, &str, &str); 2] = [
    (
        Stage::Ground,
        "Ground",
        "Ground: corrects the ground the roads are fitted on; roads do not change it.",
    ),
    (
        Stage::Finish,
        "Finish",
        "Finish: shapes the finished terrain after the roads.",
    ),
];

/// Draws the switch at the right end of a right-to-left layout and sets `app.stage` when a segment is clicked.
pub fn stage_switch(app: &mut NavesApp, ui: &mut egui::Ui) {
    // right to left: the last segment goes first
    for (stage, word, tip) in SEGMENTS.into_iter().rev() {
        let font = FontId::proportional(13.0);
        let width = ui
            .painter()
            .layout_no_wrap(word.to_string(), font.clone(), egui::Color32::WHITE)
            .size()
            .x
            + 2.0 * PADDING;
        let (rect, response) = ui.allocate_exact_size(egui::vec2(width, HEIGHT), Sense::click());
        let selected = app.stage == stage;
        response.widget_info(|| {
            WidgetInfo::selected(egui::Role::RadioButton, true, selected, word.to_string())
        });
        let painter = ui.painter();
        let (fill, ink) = if selected {
            (active(ui.visuals()), on_active(ui.visuals()))
        } else {
            (egui::Color32::TRANSPARENT, ui.visuals().text_color())
        };
        painter.rect_filled(rect, 0.0, fill);
        painter.rect_stroke(
            rect,
            0.0,
            ui.visuals().widgets.noninteractive.bg_stroke,
            egui::StrokeKind::Inside,
        );
        painter.text(rect.center(), Align2::CENTER_CENTER, word, font, ink);
        if response.has_focus() {
            painter.rect_stroke(
                rect.shrink(2.0),
                0.0,
                egui::Stroke::new(2.0, if selected { ink } else { active(ui.visuals()) }),
                egui::StrokeKind::Inside,
            );
        }
        if response.clicked() {
            app.stage = stage;
        }
        response.on_hover_text(tip);
    }
}
