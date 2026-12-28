// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The buildings the build did not place, under the models it placed: what each one is, where OpenStreetMap has it and
//! why it does not stand, with a button that asks for it back.
//!
//! A map of a town has thousands of these, so the list draws only the rows in view: the rows have known heights and the
//! list allocates its whole height once, as the item list does. A click on the text of a row puts the view on the place
//! of the building; a click on the row of a group folds the group.

use std::collections::BTreeSet;

use eframe::egui::{self, Sense, WidgetInfo};
use naves_core::buildings::{BuildingId, DropReason};
use naves_core::edits::By;
use naves_export::building_stage::{BuildingStage, NotPlaced};

use crate::gui::NavesApp;
use crate::gui::palette_list;
use crate::gui::section;
use crate::gui::theme::{self, tokens};
use crate::gui::viewport::WorldPoint;

/// The title of the section.
pub const TITLE: &str = "Buildings not placed";

/// What the section says while a wish is not in the generation that is shown: a wish is read by the build, and a
/// change in `edits/objects.toml` does not start one.
pub const WAITING: &str =
    "Wanted buildings are placed when the roads are generated again (Ctrl+R).";

/// What the button of a building that no model fits says, instead of asking for it in vain.
pub const NO_MODEL_HELPS_NOT: &str =
    "No model of this kind fits the game, so asking for it would not help.";

/// The button that asks for a building back.
const BRING_BACK: &str = "Bring back";
/// The button that takes the wish out of `edits/objects.toml` again.
const UNDO: &str = "Undo";
/// How a row of a building that is asked for again begins.
const WANTED: &str = "Wanted";
/// The reasons the list groups the buildings by, in the order it shows them: the reason, the words of its group, and
/// the words of a row of it that is wanted back and was placed nowhere all the same.
const GROUPS: [(DropReason, &str, &str); 5] = [
    (DropReason::NoRoom, "No room", "still no room"),
    (DropReason::NoHeight, "Ground too steep", "still too steep"),
    (
        DropReason::NoModel,
        "No model of this kind",
        "still no model",
    ),
    (
        DropReason::Density,
        "Left out by the density",
        "still left out",
    ),
    (
        DropReason::NotYet,
        "In villages and towns, not built yet",
        "not built yet",
    ),
];

/// The height of the row of a group, and of a building: a name with a quiet line under it.
const HEAD_PX: f32 = 24.0;
const ROW_PX: f32 = 38.0;
/// The height the list takes at most; it scrolls within the panel above that.
const LIST_PX: f32 = 300.0;
/// The space between the text of a row and its button, and the width the button may take.
const GAP_PX: f32 = 8.0;
/// Where the words of a row start: the title of a section starts there too, so that a row is under its group and not
/// beside it.
const INDENT_PX: f32 = 16.0;
const BUTTON_PX: f32 = 92.0;

/// What a click on a row of a building does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Action {
    /// Puts the view on the place of the building.
    GoTo(BuildingId),
    /// Asks for the building back, which the build reads when the roads are generated again.
    BringBack(BuildingId),
    /// Takes the wish for the building out of `edits/objects.toml` again.
    Undo(BuildingId),
}

/// One row of the list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Row {
    /// A group of buildings of one reason, by its place in [`GROUPS`]: how many it holds.
    Group { group: usize, count: usize },
    /// One building that does not stand, by its place in [`BuildingStage::not_placed`].
    Building(usize),
}

impl Row {
    /// The height of the row in pixels.
    const fn height(self) -> f32 {
        match self {
            Row::Group { .. } => HEAD_PX,
            Row::Building(_) => ROW_PX,
        }
    }
}

/// The section: the buildings the build did not place, grouped by why they do not stand, each group foldable and with
/// how many it holds. It is closed at the start, and a build that has no buildings has it not at all.
pub fn section(app: &mut NavesApp, ui: &mut egui::Ui, stage: &BuildingStage) {
    let count = stage.not_placed.len().to_string();
    let mut action = None;
    // what the section draws is read only while it is open: closed, it costs its title and this count
    section::section(ui, "objects-not-placed", TITLE, Some(&count), false, |ui| {
        let wished = wished(app);
        if waiting(stage, &wished) {
            ui.label(
                egui::RichText::new(WAITING)
                    .small()
                    .color(tokens::INK_QUIET),
            );
            ui.add_space(4.0);
        }
        action = list(ui, stage, &wished);
    });
    if let Some(action) = action {
        act(app, stage, action);
    }
}

/// Does what a click on a row asked for: one edit of `edits/objects.toml`, so one undo step, or the view on the place
/// of the building.
fn act(app: &mut NavesApp, stage: &BuildingStage, action: Action) {
    match action {
        Action::GoTo(id) => {
            if let Some(one) = stage.not_placed.iter().find(|one| one.id == id) {
                app.go_to_place(WorldPoint {
                    x: one.at.0,
                    y: one.at.1,
                });
            }
        }
        Action::BringBack(id) => {
            let object = id.object();
            // a failure is a problem and in the log already
            app.edit_objects(|objects, _| objects.set_wanted(object, By::User).map(|_| ()))
                .ok();
        }
        Action::Undo(id) => {
            let object = id.object();
            // a failure is a problem and in the log already
            app.edit_objects(|objects, _| {
                if let Some(wish) = objects.wanted.iter().find(|wish| wish.object == object) {
                    let entry = wish.id;
                    objects.delete(entry)?;
                }
                Ok(())
            })
            .ok();
        }
    }
}

/// The rows of the list: each group that has buildings, with its buildings while it is open.
fn rows(stage: &BuildingStage, open: [bool; 5]) -> Vec<Row> {
    let mut rows = Vec::new();
    for (group, (reason, _, _)) in GROUPS.iter().enumerate() {
        let count = stage
            .not_placed
            .iter()
            .filter(|one| one.reason == *reason)
            .count();
        if count == 0 {
            continue;
        }
        rows.push(Row::Group { group, count });
        if open.get(group).copied().unwrap_or(false) {
            rows.extend(
                stage
                    .not_placed
                    .iter()
                    .enumerate()
                    .filter(|(_, one)| one.reason == *reason)
                    .map(|(i, _)| Row::Building(i)),
            );
        }
    }
    rows
}

/// The top of each row and, last, the height of them all.
fn offsets(rows: &[Row]) -> Vec<f32> {
    let mut at = 0.0;
    let mut out = Vec::with_capacity(rows.len() + 1);
    for row in rows {
        out.push(at);
        at += row.height();
    }
    out.push(at);
    out
}

/// The list itself, folded as the person folded it: only the rows in view are laid out. Returns what a click asked for.
fn list(ui: &mut egui::Ui, stage: &BuildingStage, wished: &BTreeSet<BuildingId>) -> Option<Action> {
    let counter = laid_out();
    ui.data_mut(|d| d.insert_temp(counter, 0_usize));
    let open = [
        is_open(ui, 0),
        is_open(ui, 1),
        is_open(ui, 2),
        is_open(ui, 3),
        is_open(ui, 4),
    ];
    let rows = rows(stage, open);
    if rows.is_empty() {
        ui.label(
            egui::RichText::new("Every building of OpenStreetMap stands.")
                .small()
                .color(tokens::INK_QUIET),
        );
        return None;
    }
    let offsets = offsets(&rows);
    let total = offsets.last().copied().unwrap_or(0.0);
    let (action, count) = egui::ScrollArea::vertical()
        .max_height(LIST_PX)
        .auto_shrink([false, true])
        .show(ui, |ui| {
            let (area, _) =
                ui.allocate_exact_size(egui::vec2(ui.available_width(), total), Sense::hover());
            let clip = ui.clip_rect();
            let top = (clip.top() - area.top()).max(0.0);
            let height = (clip.bottom() - area.top() - top).max(0.0);
            let mut laid = 0_usize;
            let mut action = None;
            for n in palette_list::visible_range(&offsets, top, height) {
                let (Some(row), Some(&from), Some(&to)) =
                    (rows.get(n), offsets.get(n), offsets.get(n + 1))
                else {
                    continue;
                };
                let rect = egui::Rect::from_min_max(
                    egui::pos2(area.left(), area.top() + from),
                    egui::pos2(area.right(), area.top() + to),
                );
                laid += 1;
                let found = match *row {
                    Row::Group { group, count } => {
                        group_row(ui, rect, group, count, open.get(group) == Some(&true));
                        None
                    }
                    Row::Building(i) => stage
                        .not_placed
                        .get(i)
                        .and_then(|one| building_row(ui, rect, one, wished.contains(&one.id))),
                };
                if action.is_none() {
                    action = found;
                }
            }
            (action, laid)
        })
        .inner;
    ui.data_mut(|d| d.insert_temp(counter, count));
    action
}

/// The id the list keeps how many rows it laid out under, for a test to read what a frame drew.
pub(crate) fn laid_out() -> egui::Id {
    egui::Id::unique(("objects-not-placed", "rows laid out"))
}

/// Whether the group at `group` is open. The buildings of villages and towns are closed at the start, since a map has
/// thousands of them; the other groups have a handful and are open.
fn is_open(ui: &egui::Ui, group: usize) -> bool {
    let start = GROUPS
        .get(group)
        .is_some_and(|(reason, _, _)| !matches!(reason, DropReason::NotYet));
    let id = fold_id(group);
    ui.ctx().data(|d| d.get_temp::<bool>(id)).unwrap_or(start)
}

/// The id the fold state of a group is kept under, for the session.
fn fold_id(group: usize) -> egui::Id {
    egui::Id::unique(("not-placed-group", group))
}

/// The row of a group: an arrow, its words in strong ink and how many buildings it holds in the quiet ink. A click
/// folds it or opens it again.
fn group_row(ui: &mut egui::Ui, rect: egui::Rect, group: usize, count: usize, open: bool) {
    let response = ui
        .interact(rect, fold_id(group).with("row"), Sense::click())
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    let (_, title, _) = GROUPS
        .get(group)
        .copied()
        .unwrap_or((DropReason::NoRoom, "", ""));
    response
        .widget_info(|| WidgetInfo::labeled(egui::Role::Button, true, format!("{title}, {count}")));
    if response.clicked() {
        ui.ctx().data_mut(|d| d.insert_temp(fold_id(group), !open));
    }
    let visuals = ui.visuals();
    let (strong, quiet) = (visuals.strong_text_color(), visuals.weak_text_color());
    let painter = ui.painter();
    // the chevron: right when folded, down when open, as the sections of the panel draw it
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
    let font = egui::TextStyle::Body.resolve(ui.style());
    let count_galley = painter.layout_no_wrap(count.to_string(), font.clone(), quiet);
    let title_width = (rect.width() - INDENT_PX - count_galley.size().x - GAP_PX).max(0.0);
    let title_galley = painter.layout(title.to_owned(), font, strong, title_width);
    painter.galley(
        egui::pos2(
            rect.left() + INDENT_PX,
            rect.center().y - title_galley.size().y / 2.0,
        ),
        title_galley,
        strong,
    );
    painter.galley(
        egui::pos2(
            rect.right() - count_galley.size().x,
            rect.center().y - count_galley.size().y / 2.0,
        ),
        count_galley,
        quiet,
    );
    if response.has_focus() {
        painter.rect_stroke(
            rect,
            2.0,
            egui::Stroke::new(1.0, theme::active(visuals)),
            egui::StrokeKind::Inside,
        );
    }
}

/// One building that does not stand: its name (or what it is, when it has none) with a quiet line under it, and at the
/// right the button that asks for it back. A click on the text puts the view on its place.
///
/// Every widget's label is its accessible name, so that each row of a list of thousands can be told apart: the text is
/// `name, way 123` and the button `Bring back way 123`.
fn building_row(
    ui: &mut egui::Ui,
    rect: egui::Rect,
    one: &NotPlaced,
    wished: bool,
) -> Option<Action> {
    let place = place_of(one.id);
    let title = one.name.clone().unwrap_or_else(|| one.kind.clone());
    let still = GROUPS
        .iter()
        .find(|(reason, _, _)| *reason == one.reason)
        .map_or("", |(_, _, still)| *still);
    let state = wished.then(|| {
        if one.wanted {
            format!("{WANTED}, {still}")
        } else {
            WANTED.to_string()
        }
    });
    let mut quiet: Vec<String> = Vec::new();
    quiet.extend(state);
    if one.name.is_some() {
        quiet.push(one.kind.clone());
    }
    quiet.push(place.clone());
    let quiet = quiet.join(", ");

    // the button keeps its room at the right edge, so that a long name is cut and not the button
    let button = (rect.width() * 0.5).clamp(0.0, BUTTON_PX);
    let text = egui::Rect::from_min_max(
        egui::pos2(rect.left() + INDENT_PX, rect.top()),
        egui::pos2(rect.right() - button - GAP_PX, rect.bottom()),
    );
    let mut text_ui = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(text)
            .layout(egui::Layout::top_down(egui::Align::Min)),
    );
    text_ui.spacing_mut().item_spacing.y = 1.0;
    let ink = text_ui.visuals().strong_text_color();
    text_ui.add(
        egui::Label::new(egui::RichText::new(title.clone()).color(ink))
            .truncate()
            .selectable(false),
    );
    text_ui.add(
        egui::Label::new(
            egui::RichText::new(quiet.clone())
                .small()
                .color(tokens::INK_QUIET),
        )
        .truncate()
        .selectable(false),
    );
    let response = ui
        .interact(
            text,
            ui.scope_id().with(("not-placed-row", &one.id)),
            Sense::click(),
        )
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(format!(
            "{title}, {quiet}. A click shows its place on the map."
        ));
    response
        .widget_info(|| WidgetInfo::labeled(egui::Role::Button, true, format!("{title}, {place}")));
    let gone = response.clicked().then_some(Action::GoTo(one.id));

    // a wish does not help a building that no model fits: the button says so and does nothing
    let helps = wished || one.reason != DropReason::NoModel;
    let word = if wished { UNDO } else { BRING_BACK };
    let button_rect = egui::Rect::from_min_size(
        egui::pos2(rect.right() - button, rect.center().y - 11.0),
        egui::vec2(button, 22.0),
    );
    // the button is laid out from the right, so that its edge lines up with the counts of the groups
    let pressed = ui
        .scope_builder(
            egui::UiBuilder::new()
                .max_rect(button_rect)
                .layout(egui::Layout::right_to_left(egui::Align::Center)),
            |ui| ui.add_enabled(helps, egui::Button::new(word)),
        )
        .inner;
    pressed
        .widget_info(|| WidgetInfo::labeled(egui::Role::Button, helps, format!("{word} {place}")));
    let pressed = pressed.on_disabled_hover_text(NO_MODEL_HELPS_NOT).clicked();
    if pressed && helps {
        return Some(if wished {
            Action::Undo(one.id)
        } else {
            Action::BringBack(one.id)
        });
    }
    gone
}

/// What OpenStreetMap calls the element of a building, as a person writes it: `way 123`, `relation 7`.
fn place_of(id: BuildingId) -> String {
    match id {
        BuildingId::Way(n) => format!("way {n}"),
        BuildingId::Relation(n) => format!("relation {n}"),
    }
}

/// The buildings of `edits/objects.toml` that are wanted back.
fn wished(app: &NavesApp) -> BTreeSet<BuildingId> {
    app.edit.session().map_or_else(BTreeSet::new, |session| {
        session
            .source
            .objects
            .wanted
            .iter()
            .filter_map(|wish| BuildingId::of(&wish.object))
            .collect()
    })
}

/// Whether the file holds a wish that the generation shown did not read: the generation keeps every wish it read
/// ([`BuildingStage::wanted`]), whatever became of the building, so a wish that is not in there came after it.
fn waiting(stage: &BuildingStage, wished: &BTreeSet<BuildingId>) -> bool {
    wished
        .iter()
        .any(|id| stage.wanted.binary_search(id).is_err())
}

/// A building that does not stand, for a test of the list: a house of OpenStreetMap that `way` names, with the reason
/// it is not there.
#[cfg(test)]
pub(crate) fn not_placed_of(way: i64, reason: DropReason, name: Option<&str>) -> NotPlaced {
    NotPlaced {
        id: BuildingId::Way(way),
        name: name.map(str::to_string),
        kind: "house".to_string(),
        at: (100.0, 100.0),
        reason,
        wanted: false,
    }
}

/// The same building as what `kind` says rather than as a house, for a picture of the list.
#[cfg(test)]
pub(crate) fn meant_to_be(mut one: NotPlaced, kind: &str) -> NotPlaced {
    one.kind = kind.to_string();
    one
}

/// What a build that placed no building came to, with the buildings `not_placed` of it: the generation a test of the
/// section gives the editor.
#[cfg(test)]
pub(crate) fn stage_of(not_placed: Vec<NotPlaced>) -> BuildingStage {
    BuildingStage {
        buildings: Vec::new(),
        groups: Vec::new(),
        group_counts: std::collections::BTreeMap::new(),
        read: not_placed.len(),
        skipped: naves_core::buildings::SkippedSites::default(),
        chosen: 0,
        dropped: Vec::new(),
        // the wishes of the generation are the ones it tried, sorted as the build keeps them
        wanted: {
            let mut wanted: Vec<BuildingId> = not_placed
                .iter()
                .filter(|one| one.wanted)
                .map(|one| one.id)
                .collect();
            wanted.sort_unstable();
            wanted.dedup();
            wanted
        },
        not_placed,
        unknown: Vec::new(),
        missing: Vec::new(),
        faults: Vec::new(),
        changes: naves_core::buildings::network::RoadChanges::default(),
        earth: naves_core::buildings::EarthReport::default(),
        warnings: Vec::new(),
    }
}

/// The parts of this module that do not need a window.
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_rows_in_view_are_laid_out() {
        let stage = stage_of(
            (0..5000)
                .map(|way| not_placed_of(way, DropReason::NotYet, None))
                .collect(),
        );
        let folded = rows(&stage, [true, true, true, true, false]);
        // the group of the villages and towns is closed: the rows are its own one and nothing of its buildings
        assert_eq!(
            folded,
            vec![Row::Group {
                group: 4,
                count: 5000
            }]
        );
        let open = rows(&stage, [true, true, true, true, true]);
        assert_eq!(open.len(), 5001);
        let offsets = offsets(&open);
        let shown = palette_list::visible_range(&offsets, 0.0, LIST_PX);
        // 300 pixels are eight rows of 38 and the edge of the next one: ten rows at the outside
        assert!(shown.len() <= 10, "{shown:?}");
    }
}
