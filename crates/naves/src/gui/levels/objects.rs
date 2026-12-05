// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Level 7: the models placed on the ground.

use eframe::egui;

use super::{Level, LevelDef, ToolDef};
use crate::gui::NavesApp;
use crate::gui::edit::{built, place};
use crate::gui::palette::PaletteItem;
use crate::gui::section::section;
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
    let placed = app
        .edit
        .session()
        .map_or(0, |session| session.source.objects.models.len());
    let built = app.generated_roads().is_some();
    let count = placed.to_string();
    section(
        ui,
        "objects-placed",
        "Placed models",
        Some(&count),
        true,
        |ui| {
            match placed {
                0 => ui.label("No models placed yet. Pick one in the list, then click on the map."),
                1 => ui.label("One model placed."),
                many => ui.label(format!("{many} models placed.")),
            };
            // without a build there is nothing of it to edit: only the placed models are here
            if !built {
                ui.add_space(8.0);
                ui.label("Build the roads to edit what the build made.");
            }
        },
    );
}

/// A placed model comes first, then the objects the last build made.
fn pick(app: &NavesApp, at: WorldPoint) -> Option<Selection> {
    place::pick(app, at).or_else(|| built::pick(app, at))
}
