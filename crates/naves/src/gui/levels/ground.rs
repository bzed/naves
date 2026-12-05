// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Level 2: what covers the ground.

use eframe::egui::{self, Color32};
use naves_core::surface::SurfaceClass;

use super::{Level, LevelDef, no_items, number_row, ready_data, waiting};
use crate::gui::section::{files_text, section};
use crate::gui::selection::Selection;
use crate::gui::stack::ground_shares;
use crate::gui::theme::problem;
use crate::gui::viewport::WorldPoint;
use crate::gui::{NavesApp, ground_files_ui};

/// The level.
pub const DEF: LevelDef = LevelDef {
    level: Level::Ground,
    panel,
    status: "Select: click to read the ground here.",
    layers: &[],
    pick: Some(pick),
    tools: &[],
    items: no_items,
};

fn panel(app: &mut NavesApp, ui: &mut egui::Ui) {
    section(ui, "ground-cover", "Ground cover", None, true, |ui| {
        if let Some(data) = waiting(app, ui) {
            if data.copy_problem.is_some() {
                // the banner over the map says why and holds the button; here only what the numbers lack
                ui.colored_label(
                problem(ui.visuals()),
                "▲ Without OpenStreetMap: these shares leave out water, rock and built-up land. \
                 Import OSM data to add them.",
            );
                ui.add_space(6.0);
            }
            let shares = ground_shares(&data.surfaces, app.form.project.map_size_m());
            egui::Grid::new("ground-shares")
                .num_columns(3)
                .spacing([10.0, 6.0])
                .show(ui, |ui| {
                    for (class, share) in SurfaceClass::ALL.iter().zip(shares) {
                        let [r, g, b] = class.rgb();
                        let (rect, _) =
                            ui.allocate_exact_size(egui::vec2(12.0, 12.0), egui::Sense::hover());
                        ui.painter()
                            .rect_filled(rect, 2.0, Color32::from_rgb(r, g, b));
                        number_row(ui, class.name(), &format!("{:.1} %", share * 100.0));
                    }
                });
        }
    });
    let p = &app.form.project;
    let count = files_text(p.sources.land_cover.len() + p.sources.osm.len());
    section(ui, "ground-sources", "Sources", Some(&count), true, |ui| {
        ground_files_ui(ui, p);
    });
}

/// Position and ground class at a point.
fn pick(app: &NavesApp, at: WorldPoint) -> Option<Selection> {
    let data = ready_data(app)?;
    let map = app.form.project.map_size_m();
    if !(0.0..=map).contains(&at.x) || !(0.0..=map).contains(&at.y) {
        return None;
    }
    Some(Selection {
        level: Level::Ground,
        title: "Ground".to_string(),
        rows: vec![
            (
                "Position".to_string(),
                format!("{:.0} m east, {:.0} m north", at.x, at.y),
            ),
            (
                "Ground".to_string(),
                data.surfaces.at(at.x, at.y).name().to_string(),
            ),
        ],
        origin: None,
        at,
        span_m: None,
        target: None,
    })
}
