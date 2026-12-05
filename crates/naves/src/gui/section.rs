// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The structure of the side panels: the head of the left panel and the sections under it.
//!
//! The stack on the right is a geologist's column of coloured strata; the panels borrow from it instead of adding
//! decoration. The left panel opens with the active level as a stratum (a bar in its colour, the digit and name,
//! what the level is about). Below it, sections: a title, a quiet count at the right, a hairline, the body. A click
//! on the title folds the section. No boxes, no cards, no shadows.

use std::path::Path;

use eframe::egui::{self, Sense, TextStyle, WidgetInfo};

use super::NavesApp;
use super::progress::LevelWork;
use super::theme::tokens;

/// The space above a section that follows something.
const ABOVE: f32 = 14.0;
/// The space between the hairline and the body.
const BELOW_RULE: f32 = 6.0;
/// The height of a section's title row.
const TITLE_ROW: f32 = 22.0;
/// Where the title starts: the chevron sits in front of it.
const TITLE_INDENT: f32 = 16.0;
/// The width of the level's bar in the head.
const BAR: f32 = 4.0;

/// A section of a side panel: a title that folds the body with a click, an optional count or summary at the right
/// (`aside`), a hairline and the body. Whether it is open lives in egui's memory under `id`, for the session;
/// `default_open` is how it starts. Returns whether it is open.
pub(super) fn section(
    ui: &mut egui::Ui,
    id: &str,
    title: &str,
    aside: Option<&str>,
    default_open: bool,
    body: impl FnOnce(&mut egui::Ui),
) -> bool {
    let state = egui::Id::unique(("panel-section", id));
    let mut open = ui
        .ctx()
        .data(|d| d.get_temp::<bool>(state))
        .unwrap_or(default_open);
    // the first section of a panel needs no space above it
    if ui.min_rect().height() > 0.5 {
        ui.add_space(ABOVE);
    }
    let width = ui.available_width();
    let (rect, response) = ui.allocate_exact_size(egui::vec2(width, TITLE_ROW), Sense::click());
    let response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
    response.widget_info(|| WidgetInfo::labeled(egui::Role::Button, true, title));
    if response.clicked() {
        open = !open;
        ui.ctx().data_mut(|d| d.insert_temp(state, open));
    }
    let visuals = ui.visuals();
    let strong = visuals.strong_text_color();
    let quiet = visuals.weak_text_color();
    let painter = ui.painter();
    // the chevron: right when folded, down when open, in the quiet ink as in the item list
    let c = egui::pos2(rect.left() + 5.0, rect.center().y);
    let points = if open {
        vec![
            c + egui::vec2(-4.0, -2.5),
            c + egui::vec2(4.0, -2.5),
            c + egui::vec2(0.0, 3.0),
        ]
    } else {
        vec![
            c + egui::vec2(-2.5, -4.0),
            c + egui::vec2(3.0, 0.0),
            c + egui::vec2(-2.5, 4.0),
        ]
    };
    painter.add(egui::Shape::convex_polygon(
        points,
        if response.hovered() { strong } else { quiet },
        egui::Stroke::NONE,
    ));
    let body_size = TextStyle::Body.resolve(ui.style()).size;
    let title_font = egui::FontId::proportional(body_size + 1.0);
    let aside_galley = aside.map(|text| {
        painter.layout_no_wrap(text.to_owned(), TextStyle::Body.resolve(ui.style()), quiet)
    });
    let aside_w = aside_galley.as_ref().map_or(0.0, |g| g.size().x + 8.0);
    let title_galley = painter.layout(
        title.to_owned(),
        title_font,
        strong,
        (rect.width() - TITLE_INDENT - aside_w).max(0.0),
    );
    let title_pos = egui::pos2(
        rect.left() + TITLE_INDENT,
        rect.center().y - title_galley.size().y / 2.0,
    );
    painter.galley(title_pos, title_galley, strong);
    if let Some(galley) = aside_galley {
        let pos = egui::pos2(
            rect.right() - galley.size().x,
            rect.center().y - galley.size().y / 2.0,
        );
        painter.galley(pos, galley, quiet);
    }
    if response.has_focus() {
        painter.rect_stroke(
            rect,
            2.0,
            egui::Stroke::new(1.0, super::theme::active(visuals)),
            egui::StrokeKind::Inside,
        );
    }
    let rule_y = rect.bottom() + 0.5;
    painter.hline(
        rect.x_range(),
        rule_y,
        egui::Stroke::new(1.0, tokens::BOX.gamma_multiply(0.5)),
    );
    ui.add_space(1.0);
    if open {
        ui.add_space(BELOW_RULE);
        ui.push_id(state, body);
    }
    open
}

/// The head of the left panel: the active level as a stratum, a bar in its colour beside the digit and name, and
/// under them what the level is about. It matches the active row of the stack, so that the two panels read as one.
pub(super) fn level_head(app: &NavesApp, ui: &mut egui::Ui) {
    let level = app.panel.active;
    let title = format!("{} {}", level.digit(), level.name());
    let width = ui.available_width();
    let text_x = BAR + 10.0;
    let wrap = (width - text_x).max(0.0);
    let visuals = ui.visuals();
    let (strong, quiet) = (visuals.strong_text_color(), visuals.weak_text_color());
    let painter = ui.painter();
    let title_galley = painter.layout(
        title.clone(),
        TextStyle::Heading.resolve(ui.style()),
        strong,
        wrap,
    );
    let note_galley = painter.layout(
        level.summary().to_owned(),
        TextStyle::Body.resolve(ui.style()),
        quiet,
        wrap,
    );
    let height = title_galley.size().y + 2.0 + note_galley.size().y;
    let (rect, response) = ui.allocate_exact_size(egui::vec2(width, height), Sense::hover());
    // the stack's row says "4 Roads and paths" already; the head is named apart from it
    response.widget_info(|| WidgetInfo::labeled(egui::Role::Label, true, format!("Level {title}")));
    let painter = ui.painter();
    painter.rect_filled(
        egui::Rect::from_min_size(rect.min, egui::vec2(BAR, height)),
        0.0,
        level.colour(),
    );
    let note_top = rect.top() + title_galley.size().y + 2.0;
    painter.galley(rect.min + egui::vec2(text_x, 0.0), title_galley, strong);
    painter.galley(
        egui::pos2(rect.left() + text_x, note_top),
        note_galley,
        quiet,
    );
    work_line(ui, &app.level_work(level), text_x);
}

/// Under the head: what the level is doing while it is generated (a spinner and the stage), or `▲` and why it could
/// not be generated. Nothing while it is idle.
fn work_line(ui: &mut egui::Ui, work: &LevelWork, indent: f32) {
    let (text, colour) = match work {
        LevelWork::Idle => return,
        LevelWork::Working(text) => (text.clone(), ui.visuals().weak_text_color()),
        LevelWork::Failed(reason) => (
            format!("▲ Not generated: {reason}"),
            super::theme::problem(ui.visuals()),
        ),
    };
    ui.add_space(4.0);
    ui.horizontal(|ui| {
        ui.add_space(indent);
        if matches!(work, LevelWork::Working(_)) {
            ui.add(egui::Spinner::new().size(12.0).color(colour));
        }
        ui.add(egui::Label::new(egui::RichText::new(text).color(colour)).wrap());
    });
}

/// One file of a list: its name on one line, cut with "…" when it is too long, the whole path in the tooltip.
pub(super) fn file_row(ui: &mut egui::Ui, path: &Path) {
    let full = path.display().to_string();
    let name = path
        .file_name()
        .map_or_else(|| full.clone(), |n| n.to_string_lossy().into_owned());
    ui.add(egui::Label::new(name).truncate())
        .on_hover_text(full);
}

/// A heading inside a section: the name in strong ink, the count beside it in the quiet ink.
pub(super) fn subhead(ui: &mut egui::Ui, name: &str, count: Option<usize>) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        ui.add(egui::Label::new(egui::RichText::new(name).strong()).selectable(false));
        if let Some(n) = count {
            let quiet = ui.visuals().weak_text_color();
            ui.add(
                egui::Label::new(egui::RichText::new(n.to_string()).color(quiet)).selectable(false),
            );
        }
    });
}

/// "1 file", "3 files" or "none", for the right end of a section's title.
pub(super) fn files_text(n: usize) -> String {
    match n {
        0 => "none".to_owned(),
        1 => "1 file".to_owned(),
        n => format!("{n} files"),
    }
}

/// The files of a list, one row each, or `empty` when there are none.
pub(super) fn files_ui(ui: &mut egui::Ui, files: &[std::path::PathBuf], empty: &str) {
    if files.is_empty() {
        ui.label(egui::RichText::new(empty).color(ui.visuals().weak_text_color()));
    }
    for file in files {
        file_row(ui, file);
    }
}

/// One source inside a section: its name and count, then its files.
pub(super) fn source_group(
    ui: &mut egui::Ui,
    name: &str,
    files: &[std::path::PathBuf],
    empty: &str,
) {
    subhead(ui, name, Some(files.len()));
    files_ui(ui, files, empty);
}
