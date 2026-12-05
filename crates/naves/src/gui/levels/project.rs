// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Level 0: the project's own settings.

use eframe::egui;

use super::{Level, LevelDef, no_items};
use crate::gui::NavesApp;

/// The level.
pub const DEF: LevelDef = LevelDef {
    level: Level::Project,
    panel,
    status: "Project settings are on the left. Every level is generated on its own; press a digit to go to a level.",
    layers: &[],
    pick: None,
    tools: &[],
    items: no_items,
};

fn panel(app: &mut NavesApp, ui: &mut egui::Ui) {
    app.settings_ui(ui);
}
