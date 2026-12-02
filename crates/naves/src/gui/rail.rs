// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The tool rail between the left panel and the map. Each tool is drawn as its key, a letter with its word below,
//! so that the rail teaches the keyboard and needs no icon set.

use eframe::egui::{self, Align2, FontId, Sense, WidgetInfo};

use naves_core::edits::ShapeKind;

use super::NavesApp;
use super::edit::earthwork::EARTHWORK_TOOLS;
use super::shortcuts::{Action, ToolId};
use super::theme::active as accent;

/// Width of the rail.
pub const RAIL_WIDTH: f32 = 56.0;
const BUTTON_HEIGHT: f32 = 50.0;

/// The colours of a tool's letter and word: the text on the accent when active, the ink of the chrome
/// (readable on the panel in both themes) otherwise.
pub(super) fn tool_ink(active: bool, visuals: &egui::Visuals) -> (egui::Color32, egui::Color32) {
    if active {
        let ink = super::theme::on_active(visuals);
        (ink, ink)
    } else {
        (visuals.text_color(), visuals.text_color())
    }
}

/// The tools of the rail, one per row.
pub fn rail_ui(app: &mut NavesApp, ui: &mut egui::Ui) {
    let level = app.panel.active;
    let tools = app.rail_tools();
    for (tool, word) in tools {
        // Select has no key of its own: Esc goes back to it
        let action = if tool == ToolId::SELECT {
            Action::Cancel
        } else {
            Action::Tool(tool)
        };
        let key = app.bindings.key_text(action, level).unwrap_or_default();
        // the ramp is a shape drawn with Line: its button is active while the picked shape is the ramp
        let active = if tool == ToolId::RAMP {
            app.tool == ToolId::LINE
                && app
                    .picked_shape()
                    .is_some_and(|s| s.kind == ShapeKind::Ramp)
        } else {
            app.tool == tool
        };
        let (rect, response) = ui.allocate_exact_size(
            egui::vec2(ui.available_width(), BUTTON_HEIGHT),
            Sense::click(),
        );
        let label = format!("{key} {word}");
        response
            .widget_info(|| WidgetInfo::selected(egui::Role::Button, true, active, label.clone()));
        let painter = ui.painter();
        if active {
            painter.rect_filled(rect, 0.0, accent(ui.visuals()));
        }
        let (letter_colour, word_colour) = tool_ink(active, ui.visuals());
        painter.text(
            rect.center_top() + egui::vec2(0.0, 6.0),
            Align2::CENTER_TOP,
            &key,
            // a letter is big; a key with a modifier or a name ("Shift+C", "Esc") has to fit the rail
            FontId::proportional(if key.chars().count() <= 1 { 22.0 } else { 13.0 }),
            letter_colour,
        );
        painter.text(
            rect.center_bottom() - egui::vec2(0.0, 5.0),
            Align2::CENTER_BOTTOM,
            word,
            FontId::proportional(11.0),
            word_colour,
        );
        if response.has_focus() {
            painter.rect_stroke(
                rect.shrink(1.0),
                0.0,
                egui::Stroke::new(
                    2.0,
                    if active {
                        crate::gui::theme::on_active(ui.visuals())
                    } else {
                        accent(ui.visuals())
                    },
                ),
                egui::StrokeKind::Inside,
            );
        }
        if response.clicked() {
            if tool == ToolId::RAMP {
                app.run_action(Action::Tool(tool));
            } else {
                app.tool = tool;
            }
        }
    }
}

impl NavesApp {
    /// The tools to draw: Select when the level can pick, then the level's own. Letters that do not apply are not drawn.
    pub(super) fn rail_tools(&self) -> Vec<(ToolId, &'static str)> {
        let Some(def) = self.levels.iter().find(|d| d.level == self.panel.active) else {
            return Vec::new();
        };
        let mut tools = Vec::new();
        if def.pick.is_some() {
            tools.push((ToolId::SELECT, "Select"));
        }
        tools.extend(def.tools.iter().map(|t| (t.tool, t.word)));
        // the tool a picked earthwork shape is drawn with
        if let Some(shape) = self.picked_shape() {
            let tool = if shape.kind.is_area() {
                ToolId::AREA
            } else {
                ToolId::LINE
            };
            if !tools.iter().any(|(id, _)| *id == tool)
                && let Some(t) = EARTHWORK_TOOLS.iter().find(|t| t.tool == tool)
            {
                tools.push((t.tool, t.word));
            }
        }
        // a selected shape can have a point moved, on every level
        if self.selected_shape().is_some() && !tools.iter().any(|(id, _)| *id == ToolId::MOVE) {
            tools.push((ToolId::MOVE, "Move"));
        }
        // and so can a selected model, or a piece the build made
        let movable = self.selected_model().is_some() || self.selected_built().is_some();
        if movable && !tools.iter().any(|(id, _)| *id == ToolId::MOVE) {
            tools.push((ToolId::MOVE, "Move"));
        }
        // Place, while a model is picked on a level that has no Place of its own
        for tool in self.place_tools() {
            if !tools.iter().any(|(id, _)| *id == tool.tool) {
                tools.push((tool.tool, tool.word));
            }
        }
        // the tools of the picked item's level, when it is another one
        if let Some(other) = self
            .item_level
            .and_then(|l| self.levels.iter().find(|d| d.level == l))
        {
            for t in other.tools {
                if !tools.iter().any(|(id, _)| *id == t.tool) {
                    tools.push((t.tool, t.word));
                }
            }
        }
        tools
    }

    /// Whether the rail is drawn: the level has a tool other than Select.
    pub(super) fn has_rail(&self) -> bool {
        self.levels
            .iter()
            .filter(|d| d.level == self.panel.active || Some(d.level) == self.item_level)
            .any(|d| !d.tools.is_empty())
            || self.picked_shape().is_some()
    }
}
