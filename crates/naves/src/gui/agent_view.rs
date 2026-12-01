// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The inside of the chat panel: what the agent said and did, and the field you answer in.
//!
//! The conversation, the pinned question and the Stop button come with the next tasks; the field is here
//! because the panel's key puts the cursor in it (spec 5.6, Keys).

use eframe::egui::{self, TextEdit};

use super::NavesApp;

/// What the field says while nothing is typed.
pub const PLACEHOLDER: &str = "Ask about the map, or say what to change";
/// The lines the field has when it is empty, and the most it grows to as you type.
const ROWS: usize = 3;
const ROWS_MAX: usize = 8;

/// The width the panel's text is held to: about 70 characters of the body font, so that a wide panel gets
/// margins instead of long lines, and never more than the panel itself has.
#[must_use]
pub fn text_width(ui: &egui::Ui) -> f32 {
    /// How many characters a line has at most.
    const CHARS: f32 = 70.0;
    let font = egui::TextStyle::Body.resolve(ui.style());
    (CHARS * ui.ctx().fonts_mut(|f| f.glyph_width(&font, 'n'))).min(ui.available_width())
}

/// Draws the inside of the panel below the header.
pub fn body(app: &mut NavesApp, ui: &mut egui::Ui) {
    let width = text_width(ui);
    ui.set_max_width(width);
    field(app, ui);
}

/// The field you write into: three lines, growing to eight.
fn field(app: &mut NavesApp, ui: &mut egui::Ui) {
    let rows = app.chat_ui.draft.lines().count().clamp(ROWS, ROWS_MAX);
    let response = ui.add(
        TextEdit::multiline(&mut app.chat_ui.draft)
            .hint_text(PLACEHOLDER)
            .desired_rows(rows)
            .desired_width(f32::INFINITY),
    );
    if app.chat_ui.focus_field {
        response.request_focus();
        app.chat_ui.focus_field = false;
    }
}
