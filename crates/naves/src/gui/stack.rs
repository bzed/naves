// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The right column: base maps and the stack of levels, drawn like a geologist's column, each in a section.
//!
//! The strata touch, with no gap and no rounding. A closed level is 24 px: a 28 px block in its colour holding the
//! digit, the name beside it on the panel. The active level is thicker and fills its whole row.

use eframe::egui::{self, Align2, Color32, FontId, Sense, WidgetInfo};
use std::collections::BTreeSet;

use naves_core::prefs::MapPrefs;
use naves_core::render::{MapLayer, Overlay};
use naves_core::surface::{SurfaceClass, SurfaceGrid};

use super::levels::Level;
use super::progress::LevelWork;
use super::section::section;
use super::theme::active as accent;
use super::theme::{checkbox, problem, tokens};
use super::{NavesApp, shortcuts};

/// The base maps, in the order they are listed.
pub const BASE_MAPS: [(Overlay, &str); 5] = [
    (Overlay::Hillshade, "Relief"),
    (Overlay::Slope, "Slope"),
    (Overlay::Height, "Height"),
    (Overlay::Surface, "Ground"),
    (Overlay::Imagery, "Imagery"),
];

const CLOSED_ROW: f32 = 24.0;
const ACTIVE_ROW: f32 = 32.0;
const BLOCK: f32 = 28.0;
const EDGE: f32 = 4.0;

/// What the stack shows: the base map and the level you are working on. Per session, never saved with the project.
#[derive(Debug, Clone, PartialEq)]
pub struct LayerPanel {
    /// The base map.
    pub base: Overlay,
    /// The level you are working on.
    pub active: Level,
    /// The layers that are switched on.
    pub on: BTreeSet<MapLayer>,
    /// The levels that are hidden (H).
    pub hidden: BTreeSet<Level>,
    /// The other levels are drawn in full, not faded (Shift+H).
    pub show_others_in_full: bool,
}

impl Default for LayerPanel {
    fn default() -> Self {
        Self {
            base: Overlay::Hillshade,
            active: Level::Project,
            on: BTreeSet::new(),
            hidden: BTreeSet::new(),
            show_others_in_full: false,
        }
    }
}

/// The id of a base map, as the settings file spells it.
#[must_use]
pub fn overlay_id(overlay: Overlay) -> &'static str {
    match overlay {
        Overlay::Hillshade => "hillshade",
        Overlay::Slope => "slope",
        Overlay::Height => "height",
        Overlay::Surface => "surface",
        Overlay::Imagery => "imagery",
    }
}

impl LayerPanel {
    /// What a project opens with: the base map and the layers of the settings; names that do not exist are ignored.
    #[must_use]
    pub fn from_prefs(prefs: &MapPrefs) -> LayerPanel {
        let mut panel = LayerPanel::default();
        if let Some((overlay, _)) = BASE_MAPS
            .iter()
            .find(|(o, _)| overlay_id(*o) == prefs.start_base)
        {
            panel.base = *overlay;
        }
        panel.on = MapLayer::ALL
            .iter()
            .filter(|l| prefs.start_layers.iter().any(|id| id == l.id()))
            .copied()
            .collect();
        panel
    }

    /// The colour of the band on top of the map.
    #[must_use]
    pub fn band_colour(&self) -> Color32 {
        self.active.colour()
    }
}

/// The share of the map each ground class covers, in the order of [`SurfaceClass::ALL`], sampled on a fixed grid.
#[must_use]
pub fn ground_shares(surfaces: &SurfaceGrid, map_size_m: f64) -> [f64; SurfaceClass::ALL.len()] {
    const SAMPLES: u32 = 256;
    let mut counts = [0u32; SurfaceClass::ALL.len()];
    for row in 0..SAMPLES {
        for col in 0..SAMPLES {
            let x = (f64::from(col) + 0.5) / f64::from(SAMPLES) * map_size_m;
            let y = (f64::from(row) + 0.5) / f64::from(SAMPLES) * map_size_m;
            let class = surfaces.at(x, y);
            if let Some(i) = SurfaceClass::ALL.iter().position(|c| *c == class)
                && let Some(n) = counts.get_mut(i)
            {
                *n += 1;
            }
        }
    }
    let total = f64::from(SAMPLES * SAMPLES);
    counts.map(|n| f64::from(n) / total)
}

/// The right column's two sections: the base maps with what belongs to the one in use and the problems switch, then
/// the stack.
pub fn stack_ui(app: &mut NavesApp, ui: &mut egui::Ui) {
    section(ui, "base-map", "Base map", None, true, |ui| {
        for (overlay, name) in BASE_MAPS {
            ui.radio_value(&mut app.panel.base, overlay, name);
            if overlay == app.panel.base {
                ui.indent(name, |ui| match overlay {
                    Overlay::Surface => legend_ui(ui),
                    Overlay::Imagery => {
                        ui.label("Ground without imagery is checkered.");
                    }
                    _ => {}
                });
            }
        }
        ui.add_space(6.0);
        checkbox(ui, &mut app.problems.markers, "Problems on the map")
            .on_hover_text("Mark the problems on the map; the Problems tab below lists them");
    });
    section(ui, "levels", "Levels", None, true, |ui| {
        ui.spacing_mut().item_spacing.y = 0.0;
        let levels: Vec<Level> = app.levels.iter().map(|d| d.level).rev().collect();
        for level in levels {
            let active = app.panel.active == level;
            let work = app.level_work(level);
            if row(ui, level, active, &work, &app.bindings) {
                app.activate(level);
            }
            let unfolded = ui
                .ctx()
                .animate_bool(egui::Id::unique(("unfold", level.digit())), active);
            layers_ui(app, ui, level, unfolded);
        }
    });
}

fn legend_ui(ui: &mut egui::Ui) {
    for class in SurfaceClass::ALL {
        let [r, g, b] = class.rgb();
        ui.horizontal(|ui| {
            let (rect, _) = ui.allocate_exact_size(egui::vec2(12.0, 12.0), Sense::hover());
            ui.painter()
                .rect_filled(rect, 2.0, Color32::from_rgb(r, g, b));
            ui.label(class.name());
        });
    }
}

/// One stratum. Returns whether it was clicked. While the level is generated a spinner stands in place of its digit
/// and the row ends with "generating"; when it failed, `▲` on the ground colour and "failed", the reason in the
/// tooltip.
fn row(
    ui: &mut egui::Ui,
    level: Level,
    active: bool,
    work: &LevelWork,
    bindings: &shortcuts::Bindings,
) -> bool {
    let height = if active { ACTIVE_ROW } else { CLOSED_ROW };
    let (rect, response) =
        ui.allocate_exact_size(egui::vec2(ui.available_width(), height), Sense::click());
    let label = format!("{} {}", level.digit(), level.name());
    let spoken = work.spoken();
    response.widget_info(|| {
        let mut info = WidgetInfo::selected(egui::Role::Button, true, active, label.clone());
        if !spoken.is_empty() {
            info.current_text_value = Some(spoken.clone());
        }
        info
    });
    let painter = ui.painter();
    // where the digit goes: the block of a closed row, the start of the active one
    let block = egui::Rect::from_min_size(rect.min, egui::vec2(BLOCK, height));
    let (name_at, name_colour, word_colour) = if active {
        painter.rect_filled(rect, 0.0, level.colour());
        (
            rect.left_center() + egui::vec2(BLOCK + 2.0, 0.0),
            level.band_text(),
            level.band_text(),
        )
    } else {
        painter.rect_filled(block, 0.0, level.colour());
        (
            rect.left_center() + egui::vec2(BLOCK + 8.0, 0.0),
            ui.style().visuals.text_color(),
            ui.visuals().weak_text_color(),
        )
    };
    let state_word = mark(ui, level, active, block, work, word_colour);
    let painter = ui.painter();
    let word_galley = state_word.map(|(word, colour)| {
        painter.layout_no_wrap(word.to_owned(), FontId::proportional(12.0), colour)
    });
    // the name is cut with "…" where the word at the end of the row would run into it
    let mut job = egui::text::LayoutJob::simple_singleline(
        level.name().to_owned(),
        FontId::proportional(14.0),
        name_colour,
    );
    job.wrap = egui::text::TextWrapping::truncate_at_width(name_width(
        rect.width(),
        name_at.x - rect.left(),
        word_galley.as_ref().map(|g| g.size().x),
    ));
    let name_galley = painter.layout_job(job);
    let name_top = name_at.y - name_galley.size().y / 2.0;
    painter.galley(egui::pos2(name_at.x, name_top), name_galley, name_colour);
    if let Some(galley) = word_galley {
        let at = egui::pos2(
            rect.right() - ROW_END - galley.size().x,
            rect.center().y - galley.size().y / 2.0,
        );
        painter.galley(at, galley, word_colour);
    }
    if response.has_focus() {
        painter.rect_stroke(
            rect.shrink(1.0),
            0.0,
            egui::Stroke::new(
                2.0,
                if active {
                    level.band_text()
                } else {
                    accent(ui.visuals())
                },
            ),
            egui::StrokeKind::Inside,
        );
    }
    response
        .on_hover_text(row_tooltip(level, work, bindings))
        .clicked()
}

/// The tooltip of a level's row: where it goes and the key.
#[must_use]
pub fn tooltip(level: Level, bindings: &shortcuts::Bindings) -> String {
    match bindings.key_text(shortcuts::Action::Level(level), level) {
        Some(key) => format!("Go to {} ({key})", level.name()),
        None => format!("Go to {}", level.name()),
    }
}

/// The layers of the open level: a checkbox each, the key under it while it is on. A 4 px edge in the level's colour
/// runs down the left, so that they read as part of the stratum above.
fn layers_ui(app: &mut NavesApp, ui: &mut egui::Ui, level: Level, unfolded: f32) {
    let Some(def) = app.levels.iter().find(|d| d.level == level) else {
        return;
    };
    if def.layers.is_empty() || unfolded <= 0.0 {
        return;
    }
    // The one motion of the window: the layers unfold under their level. They are laid out at full size in a
    // child, clipped to the part that has unfolded, and their height is remembered for the next frame.
    let height_id = egui::Id::unique(("unfolded-height", level.digit()));
    let known: f32 = ui.ctx().data(|d| d.get_temp(height_id)).unwrap_or(0.0);
    let top = ui.cursor().min;
    let width = ui.available_width();
    let shown = if unfolded >= 1.0 {
        f32::MAX
    } else {
        known * unfolded
    };
    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(egui::Rect::from_min_size(
        top,
        egui::vec2(width, f32::MAX / 4.0),
    )));
    child.set_clip_rect(
        egui::Rect::from_min_size(top, egui::vec2(width, shown)).intersect(ui.clip_rect()),
    );
    child.horizontal(|ui| {
        ui.add_space(EDGE + 8.0);
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 4.0;
            ui.add_space(4.0);
            for layer in def.layers {
                let mut on = app.panel.on.contains(&layer.layer);
                if checkbox(ui, &mut on, layer.name)
                    .on_hover_text((layer.tooltip)())
                    .changed()
                {
                    if on {
                        app.panel.on.insert(layer.layer);
                    } else {
                        app.panel.on.remove(&layer.layer);
                    }
                }
                if on {
                    ui.indent(layer.name, |ui| (layer.key)(ui));
                }
            }
            ui.add_space(4.0);
        });
    });
    let full = child.min_rect().height();
    ui.ctx().data_mut(|d| d.insert_temp(height_id, full));
    let height = if unfolded >= 1.0 {
        full
    } else {
        known * unfolded
    };
    ui.allocate_space(egui::vec2(width, height));
    let edge = egui::Rect::from_min_size(top, egui::vec2(EDGE, height));
    ui.painter().rect_filled(edge, 0.0, level.colour());
}

/// The space at the end of a row, after the word, in pixels.
const ROW_END: f32 = 8.0;

/// How wide the name of a row may be: from `name_x` (from the row's left) to the end of a row `row_width` wide, less
/// the space at its end and, with a word `word_width` wide there, the word and a gap as wide as that space.
fn name_width(row_width: f32, name_x: f32, word_width: Option<f32>) -> f32 {
    let word = word_width.map_or(0.0, |w| w + ROW_END);
    (row_width - name_x - ROW_END - word).max(0.0)
}

/// What stands in the block in place of the digit: the digit while the level is idle, a spinner while it is
/// generated, `▲` on the ground colour when it failed. Returns the word at the end of the row, and its colour.
fn mark(
    ui: &egui::Ui,
    level: Level,
    active: bool,
    block: egui::Rect,
    work: &LevelWork,
    quiet: Color32,
) -> Option<(&'static str, Color32)> {
    let painter = ui.painter();
    let font = FontId::proportional(14.0);
    match work {
        LevelWork::Idle => {
            painter.text(
                block.center(),
                Align2::CENTER_CENTER,
                level.digit().to_string(),
                font,
                level.band_text(),
            );
            None
        }
        LevelWork::Working(_) => {
            egui::Spinner::new()
                .size(14.0)
                .color(level.band_text())
                .paint_at(
                    ui,
                    egui::Rect::from_center_size(block.center(), egui::vec2(14.0, 14.0)),
                );
            Some(("generating", quiet))
        }
        LevelWork::Failed(_) => {
            // the problem colour reads on the ground, not on every band
            let inset = egui::Rect::from_center_size(block.center(), egui::vec2(20.0, 18.0));
            painter.rect_filled(inset, 2.0, tokens::GROUND);
            painter.text(
                inset.center(),
                Align2::CENTER_CENTER,
                "▲",
                font,
                problem(ui.visuals()),
            );
            let colour = if active {
                level.band_text()
            } else {
                problem(ui.visuals())
            };
            Some(("failed", colour))
        }
    }
}

/// The tooltip of a row: what the level is doing or why it failed, then where the row goes.
fn row_tooltip(level: Level, work: &LevelWork, bindings: &shortcuts::Bindings) -> String {
    let mut tip = match work {
        LevelWork::Idle => String::new(),
        LevelWork::Working(text) => format!("{}: {text}\n", level.name()),
        LevelWork::Failed(reason) => {
            format!("{} could not be generated: {reason}\n", level.name())
        }
    };
    tip.push_str(&tooltip(level, bindings));
    tip
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_name_leaves_room_for_the_word_at_the_end_of_the_row() {
        // a row from 0 to 200 px, the name from 36 px, a word 60 px wide: 8 px at the end, 8 px between
        assert!((name_width(200.0, 36.0, Some(60.0)) - 88.0).abs() < 1e-3);
        // without a word the name runs to the end of the row, less the margin
        assert!((name_width(200.0, 36.0, None) - 156.0).abs() < 1e-3);
        // never negative
        assert!(name_width(50.0, 36.0, Some(60.0)).abs() < 1e-3);
    }
}
