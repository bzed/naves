// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Level 7: the models placed on the ground.

use eframe::egui;

use super::{Level, LevelDef, ToolDef};
use crate::gui::NavesApp;
use crate::gui::edit::place;
use crate::gui::palette::PaletteItem;
use crate::gui::selection::Selection;
use crate::gui::shortcuts::ToolId;
use crate::gui::viewport::WorldPoint;

/// The level.
pub const DEF: LevelDef = LevelDef {
    level: Level::Objects,
    panel,
    status: "Select: click a model to read it.",
    layers: &[],
    pick: Some(pick),
    tools: TOOLS,
    items,
};

/// The status line of Place while no model is picked; with one picked, [`NavesApp::place_status`] names it and its
/// turn.
pub const PLACE_STATUS: &str = "Place: pick a model in the list, then click on the map.";

/// The tools of the level: Place, and the two that change what it put down.
pub const TOOLS: &[ToolDef] = &[
    ToolDef {
        tool: ToolId::ADD,
        word: "Place",
        status: PLACE_STATUS,
        on_event: Some(place::place_event),
    },
    ToolDef {
        tool: ToolId::ROTATE,
        word: "Rotate",
        status: "Rotate: drag around the object.",
        on_event: Some(place::rotate_event),
    },
    ToolDef {
        tool: ToolId::SCALE,
        word: "Scale",
        status: "Scale: drag away from the object to grow it, towards it to shrink.",
        on_event: Some(place::scale_event),
    },
];

/// Place on its own, for a level that is not Objects while a model is picked in the list: the rail gains Place and
/// the level keeps its own keys (on Roads T stays Join).
pub const PLACE_TOOLS: &[ToolDef] = &[ToolDef {
    tool: ToolId::ADD,
    word: "Place",
    status: PLACE_STATUS,
    on_event: Some(place::place_event),
}];

/// The items of the level: every model of the game's catalogue.
#[must_use]
pub fn items(app: &NavesApp) -> Vec<PaletteItem> {
    app.models()
}

fn panel(app: &mut NavesApp, ui: &mut egui::Ui) {
    ui.add_space(8.0);
    let placed = app
        .edit
        .session()
        .map_or(0, |session| session.source.objects.models.len());
    match placed {
        0 => ui.label("No models placed yet. Pick one in the list, then click on the map."),
        1 => ui.label("One model placed."),
        many => ui.label(format!("{many} models placed.")),
    };
}

fn pick(app: &NavesApp, at: WorldPoint) -> Option<Selection> {
    place::pick(app, at)
}
