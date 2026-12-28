// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Level 7: the models placed on the ground.

use eframe::egui::{self, Color32};
use naves_core::render::MapLayer;

use super::{Level, LevelDef, ToolDef};
use crate::gui::NavesApp;
use crate::gui::edit::{built, not_placed, place};
use crate::gui::layers::LayerDef;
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
    layers: &[
        LayerDef {
            layer: MapLayer::Objects,
            name: "Objects",
            tooltip: objects_tooltip,
            key: objects_key,
        },
        LayerDef {
            layer: MapLayer::Trees,
            name: "Trees",
            tooltip: trees_tooltip,
            key: trees_key,
        },
    ],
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

/// The items of the level: the road pieces. The other models of the game are the browser's, not items of a level
/// (see `gui::models`).
#[must_use]
pub fn items(app: &NavesApp) -> Vec<PaletteItem> {
    app.models()
}

fn panel(app: &mut NavesApp, ui: &mut egui::Ui) {
    let placed = app
        .edit
        .session()
        .map_or(0, |session| session.source.objects.models.len());
    let generated = app.generated_roads();
    let built = generated.is_some();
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
    // what the build did not place, under what it did: only a build that has buildings has it
    if let Some(stage) = generated
        .as_ref()
        .and_then(|generated| generated.buildings.as_ref())
    {
        not_placed::section(app, ui, stage);
    }
}

fn objects_tooltip() -> String {
    "What the generation placed: every road piece, junction and bridge as its outline, and the deck of every bridge; \
     in the 3D view each is a box. Hunting stands and the other forest objects are among them once they are switched \
     on. Hidden while the roads are being placed."
        .to_string()
}

fn trees_tooltip() -> String {
    format!(
        "The trees, bushes and hedge plants the vegetation stage placed, one mark each, while the view shows less than \
         {} m in a pixel; in the 3D view each is a box. Click one to select it; G moves it and X takes it away. Rocks are \
         shown the same way.",
        crate::gui::trees::MARK_BELOW_M_PER_PX
    )
}

fn trees_key(ui: &mut egui::Ui) {
    ui.horizontal(|ui| {
        let (rect, _) = ui.allocate_exact_size(egui::vec2(18.0, 12.0), egui::Sense::hover());
        // three marks, as the map draws them, over the white of the map's ground
        let painter = ui.painter();
        painter.rect_filled(rect, 0.0, Color32::WHITE);
        for (dx, dy) in [(4.0, 4.0), (12.0, 5.0), (8.0, 9.0)] {
            painter.rect_filled(
                egui::Rect::from_center_size(rect.min + egui::vec2(dx, dy), egui::Vec2::splat(4.0)),
                0.0,
                crate::gui::viewport::map::TREE_INK.gamma_multiply(0.8),
            );
        }
        ui.label("Tree, in a close view");
    });
}

/// The ink and the fill of the layer, as the map draws them (`naves_core::render`).
const INK: Color32 = Color32::from_rgb(0x1d, 0x29, 0x24);

fn objects_key(ui: &mut egui::Ui) {
    ui.horizontal(|ui| {
        let (rect, _) = ui.allocate_exact_size(egui::vec2(18.0, 12.0), egui::Sense::hover());
        let painter = ui.painter();
        // the light fill over the white of the map's ground, then the outline
        painter.rect_filled(rect, 0.0, Color32::WHITE);
        painter.rect_filled(rect, 0.0, INK.gamma_multiply(0.25));
        painter.rect_stroke(
            rect,
            0.0,
            egui::Stroke::new(1.5, INK),
            egui::StrokeKind::Inside,
        );
        ui.label("Object, at its outline");
    });
}

/// A placed model comes first, then the objects the last build made, then a tree of it.
fn pick(app: &NavesApp, at: WorldPoint) -> Option<Selection> {
    place::pick(app, at)
        .or_else(|| built::pick(app, at))
        .or_else(|| built::pick_tree(app, at))
}
