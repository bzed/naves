// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Level 1: the shape of the ground.

use eframe::egui;
use naves_core::render::{MapLayer, WALK_LIMIT_DEG};

use naves_core::heightmap::MapGeo;

use super::{Level, LevelDef, no_items, number_row, ready_data, waiting};
use crate::gui::layers::LayerDef;
use crate::gui::section::{files_text, section};
use crate::gui::selection::Selection;
use crate::gui::viewport::WorldPoint;
use crate::gui::{NavesApp, dem_files_ui};

/// The level.
pub const DEF: LevelDef = LevelDef {
    level: Level::Terrain,
    panel,
    status: "Select: click to read the height and slope here.",
    pick: Some(pick),
    tools: crate::gui::edit::brush::BRUSH_TOOLS,
    items: no_items,
    layers: &[
        LayerDef {
            layer: MapLayer::TerrainChanges,
            name: "Terrain changes",
            tooltip: changes_tooltip,
            key: changes_key,
        },
        LayerDef {
            layer: MapLayer::TooSteepToWalk,
            name: "Too steep to walk",
            tooltip: steep_tooltip,
            key: steep_key,
        },
    ],
};

fn changes_tooltip() -> String {
    "What the roads and your terrain edits did to the ground: cut (earth) and fill (blue), stronger the more. Hidden while the roads are being placed."
        .to_string()
}

/// Cut and fill as drawn on the map.
fn changes_key(ui: &mut egui::Ui) {
    for (colour, label) in [
        (egui::Color32::from_rgb(0x8c, 0x6a, 0x45), "Cut"),
        (egui::Color32::from_rgb(0x3f, 0x6f, 0x9e), "Fill"),
    ] {
        ui.horizontal(|ui| {
            let (rect, _) = ui.allocate_exact_size(egui::vec2(18.0, 12.0), egui::Sense::hover());
            ui.painter().rect_filled(rect, 0.0, colour);
            ui.label(label);
        });
    }
}

fn steep_tooltip() -> String {
    format!("Ground steeper than {WALK_LIMIT_DEG:.0}°. Players cannot walk up it.")
}

/// The hatching as drawn on the map: diagonal lines in ink.
fn steep_key(ui: &mut egui::Ui) {
    ui.horizontal(|ui| {
        let (rect, _) = ui.allocate_exact_size(egui::vec2(18.0, 12.0), egui::Sense::hover());
        let painter = ui.painter().with_clip_rect(rect);
        let stroke = egui::Stroke::new(1.5, egui::Color32::BLACK);
        let mut x = rect.left() - rect.height();
        while x < rect.right() {
            painter.line_segment(
                [
                    egui::pos2(x, rect.bottom()),
                    egui::pos2(x + rect.height(), rect.top()),
                ],
                stroke,
            );
            x += 5.0;
        }
        ui.label(format!("Steeper than {WALK_LIMIT_DEG:.0}°"));
    });
}

fn panel(app: &mut NavesApp, ui: &mut egui::Ui) {
    section(ui, "terrain-heights", "Heights", None, true, |ui| {
        let data = waiting(app, ui);
        let p = &app.form.project;
        egui::Grid::new("terrain-numbers")
            .num_columns(2)
            .spacing([10.0, 6.0])
            .show(ui, |ui| {
                number_row(ui, "Map size", &format!("{:.0} m", p.map_size_m()));
                number_row(
                    ui,
                    "Vertex spacing",
                    &format!("{:.2} m", p.terrain_cell_m()),
                );
                if let Some(data) = &data {
                    let (low, high) = data.heightmap.min_max();
                    number_row(ui, "Lowest point", &format!("{low:.0} m"));
                    number_row(ui, "Highest point", &format!("{high:.0} m"));
                }
            });
    });
    let p = &app.form.project;
    let count = files_text(p.sources.dem.len());
    section(
        ui,
        "terrain-elevation",
        "Elevation files",
        Some(&count),
        true,
        |ui| {
            dem_files_ui(ui, p);
        },
    );
}

/// Position, latitude and longitude, height and slope at a point.
fn pick(app: &NavesApp, at: WorldPoint) -> Option<Selection> {
    let data = ready_data(app)?;
    let map = app.form.project.map_size_m();
    if !(0.0..=map).contains(&at.x) || !(0.0..=map).contains(&at.y) {
        return None;
    }
    let sample = data.heightmap.sample(at.x, at.y);
    let mut rows = vec![(
        "Position".to_string(),
        format!("{:.0} m east, {:.0} m north", at.x, at.y),
    )];
    if let Ok(geo) = MapGeo::new(&app.form.project)
        && let Ok((lat, lon)) = geo.to_geo(at.x, at.y)
    {
        rows.push(("Latitude".to_string(), format!("{lat:.5}°")));
        rows.push(("Longitude".to_string(), format!("{lon:.5}°")));
    }
    rows.push(("Height".to_string(), format!("{:.1} m", sample.height)));
    rows.push(("Slope".to_string(), format!("{:.1}°", sample.slope_deg())));
    Some(Selection {
        level: Level::Terrain,
        title: "Terrain".to_string(),
        rows,
        origin: None,
        at,
        span_m: None,
        target: None,
    })
}
