// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The items a level can add: one model for all levels, so that one widget serves them all.
//!
//! The list has two scopes: what fits the active level, or everything. An item says which levels it fits; the
//! thumbnails share one scale (2 px per metre), so a 12 m road is visibly wider than a 5 m track. Only the outline of
//! a model that is too large for the row is shrunk, see [`footprint_fit`].

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use eframe::egui::{self, Color32};
use naves_export::model_catalog::Category;

use super::NavesApp;
use super::edit;
use super::levels::Level;
use super::models::{self, ModelMeta};
use super::palette_list::{self, ListRow};
use super::shortcuts::ToolId;
use super::theme::{self, tokens};

/// What the selector lists: the same type the settings file stores.
pub use naves_core::prefs::SelectorScope as Scope;

/// How many items "Last used" holds per level.
const LAST_USED: usize = 5;

/// The scale of every thumbnail: pixels per metre.
pub const THUMB_PX_PER_M: f32 = 2.0;
/// The width of the thumbnail column in pixels; what is longer is clipped.
pub const THUMB_COLUMN_PX: f32 = 64.0;
/// The height of a row, which the thickest thumbnail fills.
const ROW_PX: f32 = 24.0;
/// The height of a row that has a second line (the file name): the rows without one stay `ROW_PX`.
const DETAIL_ROW_PX: f32 = 36.0;
/// The side of the level chip.
const CHIP_PX: f32 = 14.0;
/// The least width kept for the size at the right edge.
const SIZE_COLUMN_PX: f32 = 44.0;
/// The space left and right of a mod's name in its chip.
const MOD_CHIP_PAD_PX: f32 = 4.0;

/// What an item looks like in the list.
#[derive(Debug, Clone, PartialEq)]
pub enum Thumbnail {
    /// A colour: a surface.
    Swatch([u8; 3]),
    /// The line itself, at its width on the shared scale: a road class.
    Line {
        /// The width in metres.
        width_m: f64,
        /// The colour.
        rgb: [u8; 3],
    },
    /// A road piece, junction or bridge deck from above, in metres and centred, at the shared scale: each polygon
    /// filled with the colour and outlined 1 px quiet. A polygon runs along one edge and back along the other, so
    /// that a bend can be filled as a strip.
    Plan {
        /// The polygons (one for a piece or a deck, one per arm for a junction).
        outlines: Vec<Vec<(f32, f32)>>,
        /// The fill.
        rgb: [u8; 3],
    },
    /// The plan view of a piece or a deck, in metres and centred: its outline at the shared scale.
    Footprint {
        /// The corners in metres, centred on the middle of the item.
        outline: Vec<(f32, f32)>,
    },
    /// A picture from the catalogue.
    #[expect(dead_code, reason = "the items of milestone 2 construct these")]
    Image(egui::TextureId),
}

/// What an item is. The list says so in words.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ItemKind {
    /// Goes through the generators and can regenerate.
    Preset,
    /// A placed object that generators never touch.
    Model,
    /// A ground surface.
    Surface,
    /// A class of line: a road, a fence.
    LineClass,
    /// A group of things.
    #[expect(dead_code, reason = "the items of milestone 2 construct these")]
    Group,
}

impl ItemKind {
    fn word(self) -> &'static str {
        match self {
            ItemKind::Preset => "Preset",
            ItemKind::Model => "Single model",
            ItemKind::Surface => "Surface",
            ItemKind::LineClass => "Line class",
            ItemKind::Group => "Group",
        }
    }
}

/// Where an item comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ItemSource {
    /// The game's own.
    Game,
    /// A mod's.
    Mod,
    /// One of the plants that come with the program.
    Library,
    /// Made in this project.
    Project,
}

impl ItemSource {
    fn word(self) -> &'static str {
        match self {
            ItemSource::Game => "From the game",
            ItemSource::Mod => "From a mod",
            ItemSource::Library => "From Náves plants",
            ItemSource::Project => "From this project",
        }
    }
}

/// One item of the list.
#[derive(Debug, Clone, PartialEq)]
pub struct PaletteItem {
    /// Stable id.
    pub id: String,
    /// The name in the list.
    pub name: String,
    /// The group, in the level's own terms: style and use, biome, road class.
    pub group: String,
    /// The picture beside the name.
    pub thumbnail: Thumbnail,
    /// What it is.
    pub kind: ItemKind,
    /// The tool picking it switches to.
    pub default_tool: ToolId,
    /// Where it comes from.
    pub source: ItemSource,
    /// The levels it fits; never empty. The first is the level its tools belong to.
    pub fits: Vec<Level>,
    /// Its width or length in metres, shown at the right edge.
    pub size_m: Option<f64>,
    /// The quiet second line under the name: the file name of a model.
    pub detail: Option<String>,
    /// What kind of thing it is, for the filters of the list: `"Straight"`, `"Curve"`, `"End"`, `"T junction"`,
    /// `"X junction"`, `"Bridge"`.
    pub tags: Vec<&'static str>,
    /// What the model browser knows about a model; `None` for other items.
    pub meta: Option<Arc<ModelMeta>>,
}

/// How many items a group needs to start folded.
const FOLD_ABOVE: usize = 12;

/// The state of the list: the search text, the last used items of each level and the kind chips.
#[derive(Debug, Default)]
pub struct Palette {
    /// What is typed in the search field.
    pub search: String,
    /// The ids picked last, newest first.
    pub last_used: BTreeMap<Level, Vec<String>>,
    /// Ctrl+F was pressed: the search field takes the keyboard when it is drawn.
    pub focus_search: bool,
    /// The kinds chosen in each group (by group name); a group with none chosen shows all. Not saved.
    pub filters: BTreeMap<String, BTreeSet<&'static str>>,
    /// The item the keys have highlighted (its id), while the list has the keyboard.
    pub highlight: Option<String>,
    /// Where to scroll the list to, in pixels from its top: set by the index, used at the next frame.
    pub scroll_to: Option<f32>,
    /// The category chip chosen; `None` for all. Kept for the session.
    pub chip: Option<Category>,
}

impl Palette {
    /// Adds the kind `tag` to the kinds chosen in `group`, or takes it out again; no kind chosen lists all.
    fn toggle_kind(&mut self, group: &str, tag: &'static str) {
        let chosen = self.filters.entry(group.to_string()).or_default();
        if !chosen.remove(tag) {
            chosen.insert(tag);
        }
        if chosen.is_empty() {
            self.filters.remove(group);
        }
    }
}

/// A text as the search compares it: lower case, `\` and `/` alike.
fn normalised(text: &str) -> String {
    text.to_lowercase().replace('\\', "/")
}

/// How well `item` matches `query`: the query is split on white space and every word must be contained in one of
/// the fields (case ignored, `\` and `/` alike, the model path of a catalogue item counts, `.p3d` is optional). The rank is the weakest field any word needed: 0 the name or the
/// file name, 1 the group, 2 the kind tags. `None` when a word matches nothing. A blank query matches all at rank 0.
#[must_use]
pub fn search_rank(item: &PaletteItem, query: &str) -> Option<u8> {
    let name = normalised(&item.name);
    let detail = item.detail.as_deref().map(normalised);
    // a model's path is in its id; `.p3d` is optional in what is typed
    let path = item.id.strip_prefix("model.").map(normalised);
    let group = normalised(&item.group);
    let tags: Vec<String> = item.tags.iter().map(|t| normalised(t)).collect();
    let mut rank = 0;
    for word in normalised(query).split_whitespace() {
        let bare = word.strip_suffix(".p3d").unwrap_or(word);
        let in_file = |text: &String| text.contains(word) || text.contains(bare);
        let word_rank = if name.contains(word)
            || detail.as_ref().is_some_and(in_file)
            || path.as_ref().is_some_and(in_file)
            || item
                .meta
                .as_ref()
                .is_some_and(|m| m.classes.iter().any(|c| normalised(c).contains(word)))
        {
            0
        } else if group.contains(word) {
            1
        } else if tags.iter().any(|t| t.contains(word)) {
            2
        } else {
            return None;
        };
        rank = rank.max(word_rank);
    }
    Some(rank)
}

/// The items that match `search` (see [`search_rank`]), best matches first; equal ranks keep the order given, and a
/// group stays together, ranked by its best item. All items for a blank search.
#[must_use]
pub fn filter<'a>(
    items: impl IntoIterator<Item = &'a PaletteItem>,
    search: &str,
) -> Vec<&'a PaletteItem> {
    let ranked: Vec<(&PaletteItem, u8)> = items
        .into_iter()
        .filter_map(|i| search_rank(i, search).map(|r| (i, r)))
        .collect();
    // the list cuts the result into groups of consecutive items, so a group is ranked as a whole
    let mut best: BTreeMap<&str, u8> = BTreeMap::new();
    for (i, r) in &ranked {
        let e = best.entry(i.group.as_str()).or_insert(*r);
        *e = (*e).min(*r);
    }
    let mut ranked = ranked;
    ranked.sort_by_key(|(i, _)| best.get(i.group.as_str()).copied().unwrap_or(0));
    ranked.into_iter().map(|(i, _)| i).collect()
}

/// The items of `scope` seen from `level`. `Level` keeps what fits the level, in the given order. `Everything` keeps
/// all: what fits the level first (its classes of line before its models), then by the first level an item fits (in stack order), the group and the name.
#[must_use]
pub fn in_scope(items: &[PaletteItem], level: Level, scope: Scope) -> Vec<&PaletteItem> {
    let fits = |i: &PaletteItem| i.fits.contains(&level);
    match scope {
        Scope::Level => items.iter().filter(|i| fits(i)).collect(),
        Scope::Everything => {
            let mut all: Vec<&PaletteItem> = items.iter().collect();
            all.sort_by(|a, b| {
                // the classes of line stay above the models of their level
                let key = |i: &PaletteItem| {
                    (
                        !fits(i),
                        i.group == edit::earthwork::GROUP,
                        i.kind != ItemKind::LineClass,
                        i.fits.iter().min().copied(),
                    )
                };
                // classes of line keep the order their level gave them (widest first); the rest is by group, name
                let by_name = if a.kind == ItemKind::LineClass && b.kind == ItemKind::LineClass {
                    std::cmp::Ordering::Equal
                } else {
                    a.group.cmp(&b.group).then_with(|| a.name.cmp(&b.name))
                };
                key(a).cmp(&key(b)).then(by_name)
            });
            all
        }
    }
}

/// What the list sorts by in the level's scope: the classes of line first, then the group.
pub(super) fn list_order(item: &PaletteItem) -> (bool, bool, &str) {
    let class = item.kind == ItemKind::LineClass;
    let earthwork = item.group == edit::earthwork::GROUP;
    (
        !class,
        earthwork,
        if class { "" } else { item.group.as_str() },
    )
}

/// The size a thumbnail is drawn at, in pixels, on the one shared scale: at most the column wide and the row high.
#[must_use]
pub(super) fn thumbnail_size(thumbnail: &Thumbnail) -> egui::Vec2 {
    match thumbnail {
        Thumbnail::Swatch(_) => egui::vec2(16.0, 16.0),
        Thumbnail::Line { width_m, .. } => {
            #[expect(clippy::cast_possible_truncation, reason = "a few pixels")]
            let thickness = (*width_m as f32 * THUMB_PX_PER_M).clamp(1.0, ROW_PX);
            egui::vec2(THUMB_COLUMN_PX, thickness)
        }
        Thumbnail::Plan { outlines, .. } => {
            let (mut min, mut max) = ((f32::MAX, f32::MAX), (f32::MIN, f32::MIN));
            for &(x, y) in outlines.iter().flatten() {
                min = (min.0.min(x), min.1.min(y));
                max = (max.0.max(x), max.1.max(y));
            }
            if outlines.iter().all(Vec::is_empty) {
                return egui::Vec2::ZERO;
            }
            egui::vec2(
                ((max.0 - min.0) * THUMB_PX_PER_M).clamp(1.0, THUMB_COLUMN_PX),
                ((max.1 - min.1) * THUMB_PX_PER_M).clamp(1.0, DETAIL_ROW_PX),
            )
        }
        Thumbnail::Footprint { outline } => {
            let (mut min, mut max) = ((f32::MAX, f32::MAX), (f32::MIN, f32::MIN));
            for &(x, y) in outline {
                min = (min.0.min(x), min.1.min(y));
                max = (max.0.max(x), max.1.max(y));
            }
            if outline.is_empty() {
                return egui::Vec2::ZERO;
            }
            egui::vec2(
                ((max.0 - min.0) * THUMB_PX_PER_M).clamp(1.0, THUMB_COLUMN_PX),
                ((max.1 - min.1) * THUMB_PX_PER_M).clamp(1.0, ROW_PX),
            )
        }
        Thumbnail::Image(_) => egui::vec2(ROW_PX, ROW_PX),
    }
}

/// The search field and the scope switch under it.
fn search_and_scope(app: &mut NavesApp, ui: &mut egui::Ui, level: Level) {
    let search = ui.add(
        egui::TextEdit::singleline(&mut app.palette.search)
            .hint_text("Search items")
            .desired_width(f32::INFINITY),
    );
    if std::mem::take(&mut app.palette.focus_search) {
        search.request_focus();
        // the field keeps its old cursor: text typed in the list goes to the end
        if let Some(mut state) = egui::TextEdit::load_state(ui.ctx(), search.id) {
            let end = egui::text::CCursor::new(app.palette.search.chars().count());
            state
                .cursor
                .set_char_range(Some(egui::text::CCursorRange::one(end)));
            state.store(ui.ctx(), search.id);
        }
    }
    ui.add_space(4.0);
    let scope = app.selector_scope(level);
    if let Some(chosen) = scope_switch(ui, level, scope) {
        app.set_selector_scope(level, chosen);
    }
    ui.add_space(6.0);
}

/// The list in the left panel: search, the scope switch, the category chips, last used, then the groups.
pub fn palette_ui(app: &mut NavesApp, ui: &mut egui::Ui) {
    #[cfg(test)]
    {
        app.palette_rows_laid_out = 0;
        app.outlined_row = None;
    }
    let level = app.panel.active;
    search_and_scope(app, ui, level);
    let chips = app.chips(level);
    if !chips.is_empty() {
        category_chips(ui, &chips, &mut app.palette.chip);
    }
    if app.lists_models(level) {
        app.model_state_line(ui);
    }
    let found = app.found(level);
    let searching = !app.palette.search.trim().is_empty();
    if found.items.is_empty() {
        // while the models are read, the line above says why there is nothing
        if searching || !app.lists_models(level) || !app.browser.is_loading() {
            ui.label("Nothing matches.");
        }
        return;
    }
    let chip_width = ui.available_width() - CHIPS_INDENT_PX;
    let rows = app.rows(ui, level, &found, chip_width, &chip_lines);
    let mut out = ListOutput::default();
    naves_ui::list_item::list_item_scope(ui, "palette", |ui| {
        draw_rows(
            app,
            ui,
            &Frame {
                level,
                rows: &rows,
                kinds: &found.kinds,
                totals: &found.totals,
                searching,
            },
            &mut out,
        );
    });
    if let Some((group, total)) = out.toggled {
        app.toggle_group(level, &group, total);
    }
    if let Some((group, tag)) = out.chipped {
        app.palette.toggle_kind(&group, tag);
    }
    if let Some(id) = out.picked
        && let Some(item) = app.item_by_id(&id)
    {
        app.pick_item(&item);
    }
}

/// The chips of the categories: All and one per category, one chosen at a time. A click changes `choice`.
fn category_chips(ui: &mut egui::Ui, categories: &[Category], choice: &mut Option<Category>) {
    let chosen = choice.clone().filter(|c| categories.contains(c));
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = egui::vec2(4.0, 4.0);
        if chip(ui, chosen.is_none(), "All").clicked() {
            *choice = None;
        }
        for category in categories {
            let full = models::category_name(category);
            let (text, hover) = if matches!(category, Category::Mod(_)) {
                (
                    format!("Mod: {}", models::short_mod_name(&full)),
                    Some(format!("Mod: {full}")),
                )
            } else {
                (full, None)
            };
            let mut response = chip(ui, chosen.as_ref() == Some(category), &text);
            if let Some(hover) = hover {
                response = response.on_hover_text(hover);
            }
            if response.clicked() {
                *choice = Some(category.clone());
            }
        }
    });
    ui.add_space(4.0);
}

/// The earthwork shapes of the active level, for their own section: the rows of the item list, without search or
/// groups (there are nine).
pub fn earthwork_ui(app: &mut NavesApp, ui: &mut egui::Ui) {
    let level = app.panel.active;
    let all = app.items();
    let picked_id = app.item.clone();
    let mut picked = None;
    naves_ui::list_item::list_item_scope(ui, "earthwork-shapes", |ui| {
        for item in all
            .iter()
            .filter(|i| i.group == edit::earthwork::GROUP && i.fits.contains(&level))
        {
            let selected = picked_id.as_deref() == Some(item.id.as_str());
            let response = ui
                .push_id(("earthwork", item.id.as_str()), |ui| {
                    list_row(ui, item, level, selected, 0.0)
                })
                .inner;
            if response.clicked() {
                picked = Some(item);
            }
        }
    });
    if let Some(item) = picked {
        app.pick_item(item);
    }
}

/// What the list's rows are drawn from.
struct Frame<'a> {
    level: Level,
    rows: &'a models::Rows,
    kinds: &'a BTreeMap<String, Vec<&'static str>>,
    totals: &'a BTreeMap<String, usize>,
    searching: bool,
}

/// What the rows report.
#[derive(Default)]
struct ListOutput {
    picked: Option<String>,
    toggled: Option<(String, usize)>,
    chipped: Option<(String, &'static str)>,
}

/// The indent of the chips under a header, in pixels.
const CHIPS_INDENT_PX: f32 = 16.0;

/// How many lines the chips of `tags` wrap to in `width` pixels.
fn chip_lines(ui: &egui::Ui, tags: &[&'static str], width: f32) -> usize {
    let spacing = ui.spacing();
    let font = egui::TextStyle::Button.resolve(ui.style());
    let (mut lines, mut used) = (1, 0.0_f32);
    for tag in tags {
        let text = ui
            .painter()
            .layout_no_wrap((*tag).to_string(), font.clone(), Color32::WHITE);
        let chip = text.size().x + 2.0 * spacing.button_padding.x + 2.0;
        if used > 0.0 && used + spacing.item_spacing.x + chip > width {
            lines += 1;
            used = chip;
        } else {
            used += chip
                + if used > 0.0 {
                    spacing.item_spacing.x
                } else {
                    0.0
                };
        }
    }
    lines
}

/// Lays out the rows in view, and the index over them; the rest of the list only takes its height.
fn draw_rows(app: &mut NavesApp, ui: &mut egui::Ui, frame: &Frame<'_>, out: &mut ListOutput) {
    let offsets = &frame.rows.offsets;
    let total = offsets.last().copied().unwrap_or(0.0);
    let (list_rect, _) = ui.allocate_exact_size(
        egui::vec2(ui.available_width(), total),
        egui::Sense::hover(),
    );
    let list_id = palette_list::list_id();
    ui.interact(list_rect, list_id, egui::Sense::focusable_noninteractive());
    ui.memory_mut(|m| {
        m.set_focus_lock_filter(
            list_id,
            egui::EventFilter {
                vertical_arrows: true,
                ..Default::default()
            },
        );
    });
    let focused = palette_list::list_focused(ui.ctx());
    if !focused {
        palette_list::set_focus_by_mouse(ui.ctx(), false);
    }
    let row_rect = |n: usize| {
        let top = offsets.get(n).copied().unwrap_or(0.0);
        let bottom = offsets.get(n + 1).copied().unwrap_or(total);
        egui::Rect::from_min_max(
            egui::pos2(list_rect.left(), list_rect.top() + top),
            egui::pos2(list_rect.right(), list_rect.top() + bottom),
        )
    };
    if let Some(offset) = app.palette.scroll_to.take() {
        ui.scroll_to_rect(
            egui::Rect::from_min_size(
                egui::pos2(list_rect.left(), list_rect.top() + offset),
                egui::vec2(list_rect.width(), 24.0),
            ),
            Some(egui::Align::Min),
        );
    }
    if focused {
        keys(app, ui, frame, &row_rect, out);
    }
    let reserve = if frame.rows.entries.is_empty() {
        0.0
    } else {
        palette_list::STRIP_PX
    };
    let clip = ui.clip_rect();
    let top = (clip.top() - list_rect.top()).max(0.0);
    let height = clip.bottom() - list_rect.top() - top;
    let picked_id = app.item.clone();
    for n in palette_list::visible_range(offsets, top, height) {
        let (Some(row), rect) = (frame.rows.list.get(n), row_rect(n)) else {
            continue;
        };
        #[cfg(test)]
        {
            app.palette_rows_laid_out += 1;
        }
        draw_row(
            app,
            ui,
            frame,
            n,
            row,
            rect,
            reserve,
            picked_id.as_deref(),
            focused,
            out,
        );
    }
    let view = list_rect.intersect(clip);
    if focused && view.height() > 0.0 {
        palette_list::focus_bar(ui, view);
    }
    if !frame.rows.entries.is_empty() && view.height() > 0.0 {
        let bar = scroll_clearance(ui);
        let strip = egui::Rect::from_min_max(
            egui::pos2(list_rect.right() - bar - palette_list::STRIP_PX, view.top()),
            egui::pos2(list_rect.right() - bar, view.bottom()),
        );
        if let Some(offset) = palette_list::show_index(ui, &frame.rows.entries, strip, top) {
            app.palette.scroll_to = Some(offset);
        }
    }
}

/// Up and Down walk the items, Enter picks the highlighted one, typed text goes to the search field.
fn keys(
    app: &mut NavesApp,
    ui: &mut egui::Ui,
    frame: &Frame<'_>,
    row_rect: &dyn Fn(usize) -> egui::Rect,
    out: &mut ListOutput,
) {
    // after a click on a row the letters stay the map's; Up, Down and Enter are the list's all the same
    let typed: String = if palette_list::list_has_focus(ui.ctx()) {
        ui.input_mut(|i| {
            let mut text = String::new();
            i.events.retain(|e| match e {
                egui::Event::Text(t) => {
                    text.push_str(t);
                    false
                }
                _ => true,
            });
            text
        })
        .chars()
        .filter(|c| !c.is_control())
        .collect()
    } else {
        String::new()
    };
    if !typed.is_empty() {
        app.palette.search.push_str(&typed);
        app.palette.focus_search = true;
        return;
    }
    let step = ui.input_mut(|i| {
        if i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowDown) {
            1
        } else if i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowUp) {
            -1
        } else {
            0
        }
    });
    if step != 0
        && let Some(n) =
            palette_list::step_highlight(&frame.rows.list, app.palette.highlight.as_deref(), step)
        && let Some(ListRow::Item(item)) = frame.rows.list.get(n)
    {
        app.palette.highlight = Some(item.id.clone());
        ui.scroll_to_rect(row_rect(n), None);
    }
    if app.palette.highlight.is_some()
        && ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Enter))
    {
        out.picked.clone_from(&app.palette.highlight);
    }
}

/// One row of the list, in `rect`.
#[expect(clippy::too_many_arguments, reason = "what one row of the list needs")]
fn draw_row(
    app: &mut NavesApp,
    ui: &mut egui::Ui,
    frame: &Frame<'_>,
    index: usize,
    row: &ListRow,
    rect: egui::Rect,
    reserve: f32,
    picked_id: Option<&str>,
    focused: bool,
    out: &mut ListOutput,
) {
    // a group can head the list twice (the same name in two levels): the ordinal of the header keeps the ids apart
    let headers = frame.rows.headers.partition_point(|&h| h < index);
    let salt = match row {
        ListRow::Title(t) => ("title", (*t).to_string(), 0),
        ListRow::Header { group, .. } => ("header", group.clone(), headers),
        ListRow::Chips { group, .. } => ("chips", group.clone(), headers),
        ListRow::Recent(item) => ("recent", item.id.clone(), 0),
        ListRow::Item(item) => ("item", item.id.clone(), 0),
        ListRow::Gap => return,
    };
    let builder = egui::UiBuilder::new().id_salt(salt).max_rect(rect);
    ui.scope_builder(builder, |ui| match row {
        ListRow::Title(text) => plain_header(ui, text),
        ListRow::Header {
            group,
            count,
            folded,
        } => {
            if group_header(ui, group, *count, *folded, !frame.searching) {
                out.toggled = Some((group.clone(), frame.totals.get(group).copied().unwrap_or(0)));
            }
        }
        ListRow::Chips { group, .. } => {
            let tags = frame.kinds.get(group).map_or(&[][..], Vec::as_slice);
            if let Some(tag) = kind_chips(ui, tags, app.palette.filters.get(group)) {
                out.chipped = Some((group.clone(), tag));
            }
        }
        ListRow::Recent(item) | ListRow::Item(item) => {
            let selected = picked_id == Some(item.id.as_str());
            let response = list_row(ui, item, frame.level, selected, reserve);
            #[cfg(test)]
            if response.hovered() {
                app.hovered_row = Some(item.id.clone());
            }
            if response.clicked() {
                out.picked = Some(item.id.clone());
                // the click gives the keyboard to the list, starting at this item: Up and Down go on from here
                ui.memory_mut(|m| m.request_focus(palette_list::list_id()));
                palette_list::set_focus_by_mouse(ui.ctx(), true);
                if matches!(row, ListRow::Item(_)) {
                    app.palette.highlight = Some(item.id.clone());
                }
            }
            if focused
                && matches!(row, ListRow::Item(_))
                && app.palette.highlight.as_deref() == Some(item.id.as_str())
            {
                palette_list::outline(ui, response.rect);
                #[cfg(test)]
                {
                    app.outlined_row = Some(item.id.clone());
                }
            }
        }
        ListRow::Gap => {}
    });
}

/// The items cut into groups: consecutive items of one group share a header; the order is the scope's.
pub(super) fn by_group(found: &[Arc<PaletteItem>]) -> Vec<(&str, Vec<&Arc<PaletteItem>>)> {
    let mut groups: Vec<(&str, Vec<&Arc<PaletteItem>>)> = Vec::new();
    for item in found {
        match groups.last_mut() {
            Some((group, items)) if *group == item.group.as_str() => items.push(item),
            _ => groups.push((item.group.as_str(), vec![item])),
        }
    }
    groups
}

/// A header without a fold: *Last used*.
fn plain_header(ui: &mut egui::Ui, text: &str) {
    naves_ui::list_item::ListItem::new()
        .show_flat(ui, naves_ui::list_item::LabelContent::header(text));
}

/// One row of the list.
fn list_row(
    ui: &mut egui::Ui,
    item: &PaletteItem,
    level: Level,
    selected: bool,
    reserve: f32,
) -> egui::Response {
    let chip = (!item.fits.contains(&level))
        .then(|| item.fits.first().copied())
        .flatten();
    let row = naves_ui::list_item::ListItem::new()
        .selected(selected)
        .with_top_padding(if item.detail.is_some() {
            DETAIL_ROW_PX - ROW_PX
        } else {
            0.0
        })
        .show_flat(
            ui,
            naves_ui::list_item::CustomContent::new(|ui, context| {
                item_row(ui, context.rect, item, chip, reserve);
            }),
        );
    // named by the item; the hover text is then its description
    row.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, selected, &item.name));
    row.on_hover_text(hover_of(item))
}

/// What the hover text of a row says: what the item is and where it comes from, and more about a model.
fn hover_of(item: &PaletteItem) -> String {
    let kind = format!("{}. {}", item.kind.word(), item.source.word());
    match &item.meta {
        Some(meta) => format!("{kind}\n{}", models::hover_text(meta)),
        None => kind,
    }
}

/// The kinds the items of a group have, in the order they first appear.
pub(super) fn kinds_of<'a>(items: impl IntoIterator<Item = &'a PaletteItem>) -> Vec<&'static str> {
    let mut kinds: Vec<&'static str> = Vec::new();
    for tag in items.into_iter().flat_map(|i| i.tags.iter().copied()) {
        if !kinds.contains(&tag) {
            kinds.push(tag);
        }
    }
    kinds
}

/// The header of a group: a chevron (right when folded, down when open), the name and the count in parentheses.
/// Returns whether it was clicked and may fold (it may not while a search is showing what it found).
fn group_header(
    ui: &mut egui::Ui,
    group: &str,
    count: usize,
    folded: bool,
    may_fold: bool,
) -> bool {
    let response = naves_ui::list_item::ListItem::new()
        .interactive(may_fold)
        .show_flat(
            ui,
            naves_ui::list_item::CustomContent::new(|ui, context| {
                let rect = context.rect;
                // the chevron: a triangle in the quiet ink, so that it reads in both themes
                let c = egui::pos2(rect.left() + 6.0, rect.center().y);
                let points = if folded {
                    vec![
                        c + egui::vec2(-2.5, -4.0),
                        c + egui::vec2(3.0, 0.0),
                        c + egui::vec2(-2.5, 4.0),
                    ]
                } else {
                    vec![
                        c + egui::vec2(-4.0, -2.5),
                        c + egui::vec2(4.0, -2.5),
                        c + egui::vec2(0.0, 3.0),
                    ]
                };
                ui.painter().add(egui::Shape::convex_polygon(
                    points,
                    tokens::INK_QUIET,
                    egui::Stroke::NONE,
                ));
                let text =
                    egui::Rect::from_min_max(egui::pos2(rect.left() + 16.0, rect.top()), rect.max);
                ui.scope_builder(
                    egui::UiBuilder::new()
                        .max_rect(text)
                        .layout(egui::Layout::left_to_right(egui::Align::Center)),
                    |ui| {
                        ui.spacing_mut().item_spacing.x = 4.0;
                        ui.add(
                            egui::Label::new(egui::RichText::new(group).small().strong())
                                .truncate()
                                .selectable(false),
                        );
                        ui.add(
                            egui::Label::new(
                                egui::RichText::new(format!("({count})"))
                                    .small()
                                    .color(tokens::INK_QUIET),
                            )
                            .selectable(false),
                        );
                    },
                );
            }),
        );
    may_fold && response.clicked()
}

/// A chip that is on or off.
fn chip(ui: &mut egui::Ui, on: bool, text: &str) -> egui::Response {
    let raised = if ui.visuals().dark_mode {
        tokens::RAISED
    } else {
        ui.visuals().faint_bg_color
    };
    let response = ui.add(egui::Button::selectable(on, text).fill(if on {
        raised
    } else {
        Color32::TRANSPARENT
    }));
    if on {
        // underlined too, so that the choice does not rest on the fill alone
        let line = egui::Rect::from_min_max(
            egui::pos2(response.rect.left(), response.rect.bottom() - 2.0),
            response.rect.right_bottom(),
        );
        ui.painter()
            .rect_filled(line, 0.0, theme::active(ui.visuals()));
    }
    response
}

/// The chips of the kinds a group has, in a wrapped row. Returns the chip that was clicked.
fn kind_chips(
    ui: &mut egui::Ui,
    kinds: &[&'static str],
    chosen: Option<&BTreeSet<&'static str>>,
) -> Option<&'static str> {
    let mut clicked = None;
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = egui::vec2(4.0, 4.0);
        ui.add_space(16.0);
        for &kind in kinds {
            if chip(ui, chosen.is_some_and(|c| c.contains(kind)), kind).clicked() {
                clicked = Some(kind);
            }
        }
    });
    ui.add_space(2.0);
    clicked
}

/// The two-segment switch under the search: the level's name and "Everything". Returns the new choice.
fn scope_switch(ui: &mut egui::Ui, level: Level, current: Scope) -> Option<Scope> {
    let mut chosen = None;
    let raised = if ui.visuals().dark_mode {
        tokens::RAISED
    } else {
        ui.visuals().faint_bg_color
    };
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 2.0;
        for (scope, text) in [
            (Scope::Level, level.name()),
            (Scope::Everything, "Everything"),
        ] {
            let on = current == scope;
            let response = ui.add(
                egui::Button::selectable(on, text)
                    .fill(if on { raised } else { Color32::TRANSPARENT })
                    .stroke(egui::Stroke::NONE),
            );
            if on {
                // the chosen segment is also underlined, so that it does not rest on the fill alone
                let line = egui::Rect::from_min_max(
                    egui::pos2(response.rect.left(), response.rect.bottom() - 2.0),
                    response.rect.right_bottom(),
                );
                ui.painter()
                    .rect_filled(line, 0.0, theme::active(ui.visuals()));
            }
            if response.clicked() && !on {
                chosen = Some(scope);
            }
        }
    });
    chosen
}

/// The width the scroll bar takes at the right edge, which the rows keep clear of.
fn scroll_clearance(ui: &egui::Ui) -> f32 {
    let scroll = &ui.spacing().scroll;
    scroll
        .allocated_width()
        .max(scroll.bar_width + scroll.bar_outer_margin)
}

/// One row: the thumbnail column, the name, and at the right the level chip and the size.
fn item_row(
    ui: &mut egui::Ui,
    rect: egui::Rect,
    item: &PaletteItem,
    chip: Option<Level>,
    reserve: f32,
) {
    // a row with a second line is taller: the list item keeps the extra above the content, the row uses all of it
    let rect = if item.detail.is_some() {
        egui::Rect::from_min_max(
            egui::pos2(rect.left(), rect.bottom() - DETAIL_ROW_PX),
            rect.max,
        )
    } else {
        rect
    };
    // keep clear of the scroll bar: it floats over the right edge of the rows and allocates no width of its own
    let bar = scroll_clearance(ui) + reserve;
    let rect = egui::Rect::from_min_max(rect.min, egui::pos2(rect.right() - bar, rect.bottom()));
    let column = RightColumn::of(ui, item, chip);
    let thumb = egui::Rect::from_min_size(rect.min, egui::vec2(THUMB_COLUMN_PX, rect.height()));
    paint_thumbnail(ui, thumb, &item.thumbnail);
    let right = egui::Rect::from_min_max(
        egui::pos2((rect.right() - column.width).max(thumb.right()), rect.top()),
        rect.max,
    );
    let name = egui::Rect::from_min_max(
        egui::pos2(thumb.right() + 6.0, rect.top()),
        egui::pos2((right.left() - 4.0).max(thumb.right() + 6.0), rect.bottom()),
    );
    // the name, and below it what the item is called in the files (the kind of item is in the tooltip)
    ui.scope_builder(
        egui::UiBuilder::new()
            .max_rect(name)
            .layout(egui::Layout::top_down(egui::Align::Min)),
        |ui| {
            let height = name.height();
            let line_h = if item.detail.is_some() {
                height / 2.0
            } else {
                height
            };
            let line = |ui: &mut egui::Ui, text: egui::RichText| {
                ui.allocate_ui_with_layout(
                    egui::vec2(name.width(), line_h),
                    egui::Layout::left_to_right(egui::Align::Center),
                    |ui| ui.add(egui::Label::new(text).truncate().selectable(false)),
                )
                .inner
            };
            // the row itself is named by the item: a second node with the name would be read twice
            let drawn = line(ui, egui::RichText::new(item.name.as_str()));
            ui.ctx().accesskit_node_builder(drawn.id, |node| {
                node.clear_value();
                node.set_author_id(format!("row-name:{}", item.name));
            });
            if let Some(detail) = &item.detail {
                line(
                    ui,
                    egui::RichText::new(detail.as_str())
                        .small()
                        .color(tokens::INK_QUIET),
                );
            }
        },
    );
    column.show(ui, right);
}

/// What stands at the right of a row: the size, the chip of the level and, for a mod's model, the mod's chip below.
struct RightColumn<'a> {
    size: Option<String>,
    level: Option<Level>,
    /// The mod's name, shortened and whole.
    mod_chip: Option<(String, &'a str)>,
    /// The width the column takes.
    width: f32,
}

impl<'a> RightColumn<'a> {
    fn of(ui: &egui::Ui, item: &'a PaletteItem, level: Option<Level>) -> Self {
        let size = item
            .meta
            .as_ref()
            .and_then(|m| m.size.clone())
            .or_else(|| item.size_m.map(|size| format!("{size:.0} m")));
        let text_width = |text: &str, style: egui::TextStyle| {
            let font = style.resolve(ui.style());
            ui.painter()
                .layout_no_wrap(text.to_string(), font, Color32::WHITE)
                .size()
                .x
        };
        let size_w = size
            .as_deref()
            .map_or(0.0, |size| text_width(size, egui::TextStyle::Body) + 2.0);
        let level_w = if level.is_some() { CHIP_PX + 4.0 } else { 0.0 };
        let mod_chip = item
            .meta
            .as_ref()
            .and_then(|m| m.mod_name.as_deref())
            .map(|name| (models::short_mod_name(name), name));
        let mod_w = mod_chip.as_ref().map_or(0.0, |(short, _)| {
            text_width(short, egui::TextStyle::Small) + 2.0 * MOD_CHIP_PAD_PX
        });
        Self {
            size,
            level,
            mod_chip,
            width: (size_w.max(SIZE_COLUMN_PX) + level_w).max(mod_w),
        }
    }

    fn show(self, ui: &mut egui::Ui, right: egui::Rect) {
        // a model of a mod: the size on the first line, the mod below it
        let (size_rect, mod_rect) = if self.mod_chip.is_some() {
            let middle = right.center().y;
            (
                egui::Rect::from_min_max(right.min, egui::pos2(right.right(), middle)),
                egui::Rect::from_min_max(egui::pos2(right.left(), middle), right.max),
            )
        } else {
            (right, egui::Rect::NOTHING)
        };
        ui.scope_builder(
            egui::UiBuilder::new()
                .max_rect(size_rect)
                .layout(egui::Layout::right_to_left(egui::Align::Center)),
            |ui| {
                if let Some(size) = self.size {
                    ui.add(
                        egui::Label::new(egui::RichText::new(size).color(tokens::INK_QUIET))
                            .selectable(false),
                    );
                }
                if let Some(level) = self.level {
                    level_chip(ui, level);
                }
            },
        );
        if let Some((short, full)) = self.mod_chip {
            ui.scope_builder(
                egui::UiBuilder::new()
                    .max_rect(mod_rect)
                    .layout(egui::Layout::right_to_left(egui::Align::Center)),
                |ui| {
                    egui::Frame::new()
                        .stroke(egui::Stroke::new(1.0, tokens::INK_QUIET))
                        .corner_radius(2.0)
                        .inner_margin(egui::Margin::symmetric(3, 0))
                        .show(ui, |ui| {
                            ui.add(
                                egui::Label::new(egui::RichText::new(short).small())
                                    .selectable(false)
                                    .sense(egui::Sense::hover()),
                            )
                            .on_hover_text(format!("Mod: {full}"));
                        });
                },
            );
        }
    }
}

/// The chip of a level: its digit on its band colour; the level's name is its tooltip and its accessible label.
fn level_chip(ui: &mut egui::Ui, level: Level) {
    let (rect, response) =
        ui.allocate_exact_size(egui::vec2(CHIP_PX, CHIP_PX), egui::Sense::hover());
    ui.painter().rect_filled(rect, 2.0, level.colour());
    ui.painter().text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        level.digit().to_string(),
        egui::FontId::proportional(10.0),
        level.band_text(),
    );
    let label = format!("{} {}", level.digit(), level.name());
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, label.clone()));
    response.on_hover_text(level.name());
}

/// Fills a polygon that runs along one edge and back along the other, as quads between the point `i` and the point
/// `n - 1 - i`: right for a rectangle, a bend and a rounded end, which a plain fill would get wrong when it bends.
fn paint_strip(painter: &egui::Painter, points: &[egui::Pos2], fill: Color32) {
    let n = points.len();
    let mut mesh = egui::Mesh::default();
    for &p in points {
        mesh.colored_vertex(p, fill);
    }
    for i in 0..n / 2 {
        let Ok(a) = u32::try_from(i) else { return };
        let Ok(b) = u32::try_from(n - 1 - i) else {
            return;
        };
        // the quad of this pair and the next one, if there is one
        if n - 1 - i > i + 1 {
            mesh.add_triangle(a, a + 1, b);
            mesh.add_triangle(a + 1, b - 1, b);
        }
    }
    painter.add(egui::Shape::mesh(mesh));
}

/// How much a footprint is shrunk to be seen whole: 1 when it fits the column and the row at the shared scale,
/// else what brings it inside. A house is wider than the column, and only its corners would miss it.
pub(super) fn footprint_fit(outline: &[(f32, f32)]) -> f32 {
    let (x, y) = outline.iter().fold((0.0_f32, 0.0_f32), |(x, y), p| {
        (x.max(p.0.abs()), y.max(p.1.abs()))
    });
    let wide = THUMB_COLUMN_PX / 2.0 / (x * THUMB_PX_PER_M);
    let high = (ROW_PX - 2.0) / 2.0 / (y * THUMB_PX_PER_M);
    // an extent of zero gives infinity, which `min` passes over
    wide.min(high).min(1.0)
}

/// Whether an outline (points in metres from its centre) reaches past the column or the `row_px` high row.
pub(super) fn cut_off(points: impl IntoIterator<Item = (f32, f32)>, row_px: f32) -> bool {
    points.into_iter().any(|(x, y)| {
        x.abs() * THUMB_PX_PER_M > THUMB_COLUMN_PX / 2.0 || y.abs() * THUMB_PX_PER_M > row_px / 2.0
    })
}

/// Draws a thumbnail in the column `rect`, vertically centred: a colour, a line, an outline or a picture. A line or
/// a plan that is longer than the column is clipped and fades out; a footprint is shrunk to fit.
fn paint_thumbnail(ui: &egui::Ui, rect: egui::Rect, thumbnail: &Thumbnail) {
    let painter = ui.painter().with_clip_rect(rect);
    let size = thumbnail_size(thumbnail);
    let ink = ui.visuals().text_color();
    let at_left = |size: egui::Vec2| {
        egui::Rect::from_min_size(
            egui::pos2(rect.left(), rect.center().y - size.y / 2.0),
            size,
        )
    };
    let mut clipped = false;
    match thumbnail {
        Thumbnail::Swatch([r, g, b]) => {
            painter.rect_filled(at_left(size), 2.0, Color32::from_rgb(*r, *g, *b));
        }
        Thumbnail::Line { rgb: [r, g, b], .. } => {
            painter.rect_filled(at_left(size), 0.0, Color32::from_rgb(*r, *g, *b));
            clipped = true; // a line has no end in the column
        }
        Thumbnail::Plan { outlines, rgb } => {
            let mid = at_left(size).center();
            let fill = Color32::from_rgb(rgb[0], rgb[1], rgb[2]);
            for outline in outlines {
                let points: Vec<egui::Pos2> = outline
                    .iter()
                    .map(|&(x, y)| mid + egui::vec2(x, y) * THUMB_PX_PER_M)
                    .collect();
                paint_strip(&painter, &points, fill);
                painter.add(egui::Shape::closed_line(
                    points,
                    egui::Stroke::new(1.0, tokens::INK_QUIET),
                ));
            }
            clipped = cut_off(outlines.iter().flatten().copied(), DETAIL_ROW_PX);
        }
        Thumbnail::Footprint { outline } => {
            let mid = at_left(size).center();
            let px = THUMB_PX_PER_M * footprint_fit(outline);
            let points: Vec<egui::Pos2> = outline
                .iter()
                .map(|&(x, y)| mid + egui::vec2(x, y) * px)
                .collect();
            painter.add(egui::Shape::closed_line(
                points,
                egui::Stroke::new(1.5, ink),
            ));
        }
        Thumbnail::Image(id) => {
            // painted like the design system paints its watermark: a mesh with the texture
            let mut mesh = egui::Mesh::with_texture(*id);
            let uv = egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0));
            mesh.add_rect_with_uv(at_left(size), uv, Color32::WHITE);
            painter.add(egui::Shape::mesh(mesh));
        }
    }
    if clipped {
        // the last 12 px fade into the panel
        let ground = ui.visuals().panel_fill;
        for step in 0..4u8 {
            let x = rect.right() - 12.0 + f32::from(step) * 3.0;
            let strip = egui::Rect::from_min_max(
                egui::pos2(x, rect.top()),
                egui::pos2(x + 3.0, rect.bottom()),
            );
            painter.rect_filled(strip, 0.0, ground.gamma_multiply(f32::from(step + 1) * 0.2));
        }
    }
}

impl NavesApp {
    /// What the selector lists in `level`.
    pub(super) fn selector_scope(&self, level: Level) -> Scope {
        self.prefs
            .map
            .selector_scope
            .get(level.id())
            .copied()
            .unwrap_or_default()
    }

    /// Remembers the scope of `level` in the settings.
    pub(super) fn set_selector_scope(&mut self, level: Level, scope: Scope) {
        let scopes = &mut self.prefs.map.selector_scope;
        if scope == Scope::Level {
            scopes.remove(level.id());
        } else {
            scopes.insert(level.id().to_string(), scope);
        }
        self.save_prefs();
    }

    /// Whether the user wants `group` folded in `level`: what they chose, or else folded when it holds more than
    /// [`FOLD_ABOVE`] items (`total` counts them all, whatever a search or a chip hides).
    pub(super) fn group_folded(&self, level: Level, group: &str, total: usize) -> bool {
        let key = level.digit().to_string();
        let has =
            |m: &BTreeMap<String, BTreeSet<String>>| m.get(&key).is_some_and(|s| s.contains(group));
        let map = &self.prefs.map;
        if has(&map.folded) {
            return true;
        }
        total > FOLD_ABOVE && !has(&map.unfolded)
    }

    /// Flips a group and saves it. Only what differs from the default is stored: a small group the user folded, a
    /// big one they opened.
    fn toggle_group(&mut self, level: Level, group: &str, total: usize) {
        let fold = !self.group_folded(level, group, total);
        let key = level.digit().to_string();
        let map = &mut self.prefs.map;
        for m in [&mut map.folded, &mut map.unfolded] {
            if let Some(set) = m.get_mut(&key) {
                set.remove(group);
                if set.is_empty() {
                    m.remove(&key);
                }
            }
        }
        let default_folded = total > FOLD_ABOVE;
        if fold != default_folded {
            let m = if fold {
                &mut map.folded
            } else {
                &mut map.unfolded
            };
            m.entry(key).or_default().insert(group.to_string());
        }
        self.save_prefs();
    }

    /// Drops the folded groups of `level` that no item has any more, once the road pieces are read (until then,
    /// or when they cannot be read, their groups are missing, which is no reason to forget them).
    pub(super) fn prune_folded(&mut self, level: Level, small: &[PaletteItem]) {
        if self.catalog_job.is_some() || self.catalog.is_none() || !self.browser.is_ready() {
            return;
        }
        let groups = self.all_groups(small);
        if self
            .prefs
            .map
            .prune_folded(&level.digit().to_string(), &groups)
        {
            self.save_prefs();
        }
    }

    /// The items of every built level and the catalogue models, built at most once per frame (the cache is cleared
    /// at the start of `show`). The one place items are built: later levels add theirs here.
    pub(super) fn items(&mut self) -> Arc<Vec<PaletteItem>> {
        if let Some(cached) = &self.items_cache {
            return Arc::clone(cached);
        }
        #[cfg(test)]
        {
            self.items_built += 1;
        }
        let built = Arc::new(self.all_items());
        self.items_cache = Some(Arc::clone(&built));
        built
    }

    /// The items of every built level, each id once. (Catalogue models are in the Roads level's own items too.)
    fn all_items(&self) -> Vec<PaletteItem> {
        let mut seen = BTreeSet::new();
        let mut all = Vec::new();
        for def in &self.levels {
            for item in (def.items)(self) {
                if seen.insert(item.id.clone()) {
                    all.push(item);
                }
            }
        }
        let built: Vec<Level> = self.levels.iter().map(|d| d.level).collect();
        for item in edit::earthwork::items(&built) {
            if seen.insert(item.id.clone()) {
                all.push(item);
            }
        }
        for item in self.models() {
            if seen.insert(item.id.clone()) {
                all.push(item);
            }
        }
        #[cfg(test)]
        for item in &self.extra_items {
            if seen.insert(item.id.clone()) {
                all.push(item.clone());
            }
        }
        all
    }

    /// Picking an item: remember it as last used and switch to its tool. An item of another level keeps the active
    /// level; its tools join the rail until Esc.
    pub(super) fn pick_item(&mut self, item: &PaletteItem) {
        let used = self.palette.last_used.entry(self.panel.active).or_default();
        used.retain(|id| id != &item.id);
        used.insert(0, item.id.clone());
        used.truncate(LAST_USED);
        if self.item.as_deref() != Some(item.id.as_str()) {
            // another item: what was being drawn for the last one is dropped (a row that keeps the keyboard focus
            // is picked again by Space, which must not undo the shape being finished)
            self.notice = None;
            self.drawing.points.clear();
        }
        self.item = Some(item.id.clone());
        if let Some(shape) = edit::earthwork::shape_of(&item.id) {
            self.remember_shape(shape.kind);
        }
        // a ground class is what the brushes paint, not something to place
        self.ground_item_picked(&item.id);
        self.item_level = if item.fits.contains(&self.panel.active) {
            None
        } else {
            item.fits.first().copied()
        };
        self.tool = item.default_tool;
        if item.kind == ItemKind::Model {
            // a bridge model picked while a span is selected replaces it at once (spec 5.6); a generated object
            // keeps its properties, where the picked model is what replaces it
            let picked = self.picked_model().map(str::to_owned);
            let replaced = picked.is_some_and(|model| self.replace_selected_span(&model));
            if !replaced && self.selected_span().is_none() && self.selected_built().is_none() {
                self.selection = None; // the card of the model takes the properties
            }
        }
    }
}
