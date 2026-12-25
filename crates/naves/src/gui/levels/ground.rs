// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Level 2: what covers the ground.

use eframe::egui::{self, Color32};
use naves_core::surface::SurfaceClass;

use super::{Level, LevelDef, number_row, ready_data, waiting};
use crate::gui::edit::ground::{AUTO_CLASS, CLASS_PREFIX, GROUND_TOOLS};
use crate::gui::palette::{ItemKind, ItemSource, PaletteItem, Thumbnail};
use crate::gui::section::{files_text, section};
use crate::gui::selection::Selection;
use crate::gui::shortcuts::ToolId;
use crate::gui::stack::ground_shares;
use crate::gui::theme::{problem, tokens};
use crate::gui::viewport::WorldPoint;
use crate::gui::{NavesApp, ground_files_ui};

/// The level.
pub const DEF: LevelDef = LevelDef {
    level: Level::Ground,
    panel,
    status: "Select: click to read the ground here.",
    layers: &[],
    pick: Some(pick),
    tools: GROUND_TOOLS,
    items,
};

/// The group of the items in the list.
const GROUP: &str = "Ground classes";

fn panel(app: &mut NavesApp, ui: &mut egui::Ui) {
    let edits = app.edit.session().map(|session| {
        (
            session.source.ground.areas.len(),
            session.source.ground.strokes.len(),
        )
    });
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
        if let Some((areas, strokes)) = edits {
            ui.add_space(6.0);
            ui.label(edits_text(areas, strokes));
        }
    });
    let p = &app.form.project;
    let count =
        files_text(p.sources.land_cover.len() + p.sources.tree_cover.len() + p.sources.osm.len());
    section(ui, "ground-sources", "Sources", Some(&count), true, |ui| {
        ground_files_ui(ui, p);
    });
}

/// What the panel says about the painted edits: how many areas and how many strokes there are.
fn edits_text(areas: usize, strokes: usize) -> String {
    let area = if areas == 1 { "area" } else { "areas" };
    let stroke = if strokes == 1 { "stroke" } else { "strokes" };
    format!("Edited: {areas} {area}, {strokes} {stroke}")
}

/// One row of the selector: a class, in the colour the map gives it.
fn class_item(id: &str, name: &str, rgb: [u8; 3]) -> PaletteItem {
    PaletteItem {
        id: format!("{CLASS_PREFIX}{id}"),
        name: name.to_string(),
        group: GROUP.to_string(),
        thumbnail: Thumbnail::Swatch(rgb),
        kind: ItemKind::Surface,
        default_tool: ToolId::BRUSH,
        source: ItemSource::Project,
        fits: vec![Level::Ground],
        size_m: None,
        detail: None,
        tags: vec![],
        meta: None,
    }
}

/// The items of the selector: every ground class, and *Automatic*, which puts back the class the map decided.
/// Picking one sets the class the brushes paint. The classes wear their own colours, as the map and the legend do;
/// the eraser wears the quiet ink of the chrome, so that it reads as "no paint" beside them.
#[must_use]
pub fn items(_: &NavesApp) -> Vec<PaletteItem> {
    let [r, g, b, _] = tokens::INK_QUIET.to_array();
    let eraser = class_item(AUTO_CLASS, "Automatic", [r, g, b]);
    std::iter::once(eraser)
        .chain(
            SurfaceClass::ALL
                .iter()
                .map(|class| class_item(class.id(), class.name(), class.rgb())),
        )
        .collect()
}

/// Position and ground class at a point, or the painted area the point lies in: an area comes first, the topmost
/// (the highest id) when several hold the point.
fn pick(app: &NavesApp, at: WorldPoint) -> Option<Selection> {
    let data = ready_data(app)?;
    let map = app.form.project.map_size_m();
    if !(0.0..=map).contains(&at.x) || !(0.0..=map).contains(&at.y) {
        return None;
    }
    if let Some(area) = app.ground_area_at(at) {
        return Some(area);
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
