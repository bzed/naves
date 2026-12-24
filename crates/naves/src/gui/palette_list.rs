// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The rows of the item list as one flat model, and the group index at its right edge.
//!
//! The list can hold thousands of models. The rows have known heights, so the list allocates its full height once
//! and lays out only the rows in view (found by a binary search over the running offsets). The model also serves the
//! keys (Up and Down walk the item rows) and the index (one entry per group header).

use std::collections::{BTreeMap, BTreeSet};
use std::ops::Range;
use std::sync::Arc;

use eframe::egui;

use super::palette::{PaletteItem, by_group, kinds_of};
use super::theme::{self, tokens};

/// The id the list takes the keyboard with (Tab reaches it); the keys Up, Down and Enter and typed text act while
/// it has the focus.
pub const LIST_ID: &str = "palette.list";

/// The id of the list's focus widget.
#[must_use]
pub fn list_id() -> egui::Id {
    egui::Id::unique(LIST_ID)
}

/// The width of the index strip.
pub const STRIP_PX: f32 = 14.0;
/// The height of a group header and of the *Last used* title.
const HEADER_PX: f32 = 24.0;
/// The height of one line of kind chips, and what a row of chips adds on top.
const CHIP_LINE_PX: f32 = 24.0;
const CHIPS_EXTRA_PX: f32 = 2.0;
/// The height of an item row, and of one with a second line.
const ITEM_PX: f32 = 24.0;
const DETAIL_ITEM_PX: f32 = 36.0;
/// The space between two groups.
const GAP_PX: f32 = 8.0;
/// The most an entry of the index takes, and the least before neighbours with the same letter merge.
const ENTRY_MAX_PX: f32 = 18.0;
const ENTRY_MIN_PX: f32 = 11.0;
/// The groups the index needs to be shown.
const INDEX_MIN_GROUPS: usize = 3;

/// One row of the list.
#[derive(Debug, Clone, PartialEq)]
pub enum ListRow {
    /// The title *Last used*.
    Title(&'static str),
    /// The header of a group.
    Header {
        /// The group's name.
        group: String,
        /// How many items the group shows.
        count: usize,
        /// Whether its items are hidden.
        folded: bool,
    },
    /// The kind chips of a group, `lines` lines of them.
    Chips {
        /// The group's name.
        group: String,
        /// How many lines the chips wrap to.
        lines: usize,
    },
    /// A row of *Last used*: a shortcut that the keys do not walk.
    Recent(Arc<PaletteItem>),
    /// An item of a group.
    Item(Arc<PaletteItem>),
    /// The space between groups.
    Gap,
}

impl ListRow {
    /// The row's height in pixels.
    #[must_use]
    pub fn height(&self) -> f32 {
        match self {
            ListRow::Title(_) | ListRow::Header { .. } => HEADER_PX,
            #[expect(clippy::cast_precision_loss, reason = "a handful of lines")]
            ListRow::Chips { lines, .. } => *lines as f32 * CHIP_LINE_PX + CHIPS_EXTRA_PX,
            ListRow::Recent(item) | ListRow::Item(item) => {
                if item.detail.is_some() {
                    DETAIL_ITEM_PX
                } else {
                    ITEM_PX
                }
            }
            ListRow::Gap => GAP_PX,
        }
    }
}

/// What the rows are made of.
pub struct RowInput<'a> {
    /// The items found, in list order.
    pub found: &'a [Arc<PaletteItem>],
    /// The *Last used* items; none while a search is showing.
    pub recent: Vec<Arc<PaletteItem>>,
    /// The kinds chosen in each group.
    pub filters: &'a BTreeMap<String, BTreeSet<&'static str>>,
    /// The groups that are folded.
    pub folded: &'a BTreeSet<String>,
    /// How many lines a group's chips wrap to.
    pub chip_lines: &'a dyn Fn(&[&'static str]) -> usize,
}

/// The rows of the list, top to bottom: *Last used*, then each group with its header, its chips (when it has two
/// kinds or more) and its items. A folded group has its header only.
#[must_use]
pub fn rows(input: &RowInput<'_>) -> Vec<ListRow> {
    let mut rows = Vec::new();
    if !input.recent.is_empty() {
        rows.push(ListRow::Title("Last used"));
        rows.extend(input.recent.iter().cloned().map(ListRow::Recent));
        rows.push(ListRow::Gap);
    }
    for (n, (group, items)) in by_group(input.found).into_iter().enumerate() {
        if n > 0 {
            rows.push(ListRow::Gap);
        }
        let tags = kinds_of(items.iter().map(|i| &***i));
        let chosen = input.filters.get(group);
        let shown: Vec<&Arc<PaletteItem>> = items
            .into_iter()
            .filter(|i| chosen.is_none_or(|c| i.tags.iter().any(|t| c.contains(t))))
            .collect();
        let folded = input.folded.contains(group);
        rows.push(ListRow::Header {
            group: group.to_string(),
            count: shown.len(),
            folded,
        });
        if folded {
            continue;
        }
        if tags.len() >= 2 {
            rows.push(ListRow::Chips {
                group: group.to_string(),
                lines: (input.chip_lines)(&tags).max(1),
            });
        }
        rows.extend(shown.into_iter().cloned().map(ListRow::Item));
    }
    rows.push(ListRow::Gap);
    rows
}

/// The top of each row and, last, the height of them all.
#[must_use]
pub fn offsets(rows: &[ListRow]) -> Vec<f32> {
    let mut at = 0.0;
    let mut out = Vec::with_capacity(rows.len() + 1);
    for row in rows {
        out.push(at);
        at += row.height();
    }
    out.push(at);
    out
}

/// The rows that show in the `height` pixels from `top`: those that overlap them, the partly shown ones at the edges
/// included, nothing else. `offsets` are those of [`offsets`].
#[must_use]
pub fn visible_range(offsets: &[f32], top: f32, height: f32) -> Range<usize> {
    if height <= 0.0 {
        return 0..0;
    }
    let bottom = top + height;
    let rows = offsets.len().saturating_sub(1);
    // the first row that ends below the top, and the first that starts at or below the bottom
    let first = offsets
        .get(1..)
        .map_or(0, |ends| ends.partition_point(|&end| end <= top));
    let last = offsets
        .get(..rows)
        .map_or(0, |starts| starts.partition_point(|&start| start < bottom));
    first.min(last)..last
}

/// One stop of the index: a group's header.
#[derive(Debug, Clone, PartialEq)]
pub struct IndexEntry {
    /// The first letter (or digit) of the group.
    pub label: char,
    /// The group's name.
    pub group: String,
    /// Where its header starts, from the top of the list.
    pub offset: f32,
}

/// One entry per group header, in list order. None for fewer than three groups.
#[must_use]
pub fn index_entries(rows: &[ListRow], offsets: &[f32]) -> Vec<IndexEntry> {
    let entries: Vec<IndexEntry> = rows
        .iter()
        .zip(offsets)
        .filter_map(|(row, &offset)| match row {
            ListRow::Header { group, .. } => Some(IndexEntry {
                // the letter of the folder: the categories in front are the same for many groups
                label: group
                    .rsplit(": ")
                    .next()
                    .unwrap_or(group)
                    .chars()
                    .next()
                    .filter(|c| c.is_alphanumeric())
                    .map_or('#', |c| c.to_uppercase().next().unwrap_or(c)),
                group: group.clone(),
                offset,
            }),
            _ => None,
        })
        .collect();
    if entries.len() < INDEX_MIN_GROUPS {
        Vec::new()
    } else {
        entries
    }
}

/// The row of the item `step` places on from the highlighted one, among the item rows; the first when nothing is
/// highlighted. `None` when the list has no item rows.
#[must_use]
pub fn step_highlight(rows: &[ListRow], highlight: Option<&str>, step: i8) -> Option<usize> {
    let items: Vec<usize> = rows
        .iter()
        .enumerate()
        .filter(|(_, r)| matches!(r, ListRow::Item(_)))
        .map(|(n, _)| n)
        .collect();
    let at = highlight.and_then(|id| {
        items
            .iter()
            .position(|&n| matches!(rows.get(n), Some(ListRow::Item(i)) if i.id == id))
    });
    let target = match at {
        None => 0,
        Some(n) if step < 0 => n.saturating_sub(1),
        Some(n) => (n + 1).min(items.len().saturating_sub(1)),
    };
    items.get(target).copied()
}

/// Whether the list has the focus at all (reached with Tab or given by a click on a row): Up, Down and Enter act.
#[must_use]
pub fn list_focused(ctx: &egui::Context) -> bool {
    ctx.memory(|m| m.has_focus(list_id()))
}

fn by_mouse_id() -> egui::Id {
    egui::Id::unique("palette.list.focus-by-mouse")
}

/// Notes that the focus came from a click on a row (not from Tab): the keys of the map stay the map's then.
pub fn set_focus_by_mouse(ctx: &egui::Context, by_mouse: bool) {
    ctx.data_mut(|d| d.insert_temp(by_mouse_id(), by_mouse));
}

/// Whether the list has the keyboard for typing: it is focused, and not just by a click. The keys of the map leave
/// typed text to it.
#[must_use]
pub fn list_has_focus(ctx: &egui::Context) -> bool {
    list_focused(ctx) && !ctx.data(|d| d.get_temp::<bool>(by_mouse_id()).unwrap_or(false))
}

/// The index strip in `rect` (the part of the list in view, minus the scroll bar), drawn over the list. `top` is
/// where the view starts, from the top of the list: the group it is in shows as the active one. Returns the offset
/// to scroll to when an entry is clicked or the pointer drags over the strip.
pub fn show_index(
    ui: &mut egui::Ui,
    entries: &[IndexEntry],
    rect: egui::Rect,
    top: f32,
) -> Option<f32> {
    // crowded: one entry per letter, the first group of it
    #[expect(clippy::cast_precision_loss, reason = "a few dozen groups")]
    let crowded = entries.len() as f32 * ENTRY_MIN_PX > rect.height();
    let mut shown: Vec<&IndexEntry> = entries.iter().collect();
    if crowded {
        shown.dedup_by_key(|e| e.label);
    }
    if shown.is_empty() || rect.height() <= 0.0 {
        return None;
    }
    #[expect(clippy::cast_precision_loss, reason = "a few dozen groups")]
    let each = (rect.height() / shown.len() as f32).min(ENTRY_MAX_PX);
    let current = shown
        .iter()
        .rposition(|e| e.offset <= top + 1.0)
        .unwrap_or(0);
    let pointer = ui.input(|i| i.pointer.latest_pos());
    let mut jump = None;
    let mut pressed_at = None;
    let mut y = rect.top();
    let mut cells = Vec::with_capacity(shown.len());
    for (n, entry) in shown.iter().enumerate() {
        let cell =
            egui::Rect::from_min_size(egui::pos2(rect.left(), y), egui::vec2(rect.width(), each));
        y += each;
        cells.push(cell);
        let response = ui.interact(
            cell,
            ui.scope_id().with(("palette.index", n)),
            egui::Sense::click_and_drag(),
        );
        let label = format!("Jump to {}", entry.group);
        response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &label));
        let colour = if n == current {
            theme::active(ui.visuals())
        } else {
            tokens::INK_QUIET
        };
        ui.painter().text(
            cell.center(),
            egui::Align2::CENTER_CENTER,
            entry.label,
            egui::FontId::proportional(10.0),
            colour,
        );
        if response.is_pointer_button_down_on() || response.dragged() {
            pressed_at = Some(n);
        }
        if response.clicked() {
            jump = Some(entry.offset);
        }
    }
    if let (Some(_), Some(pos)) = (pressed_at, pointer) {
        // a drag follows the pointer over the other entries
        let n = cells
            .iter()
            .position(|c| pos.y < c.bottom())
            .unwrap_or(cells.len().saturating_sub(1));
        jump = shown.get(n).map(|e| e.offset);
    }
    jump
}

/// The outline of the highlighted row, in the accent.
pub fn outline(ui: &egui::Ui, rect: egui::Rect) {
    ui.painter().rect_stroke(
        rect.shrink(0.75),
        0.0,
        egui::Stroke::new(1.5, theme::active(ui.visuals())),
        egui::StrokeKind::Inside,
    );
}

/// The bar at the left edge of the part of the list in view that shows the list has the keyboard.
pub fn focus_bar(ui: &egui::Ui, view: egui::Rect) {
    let bar = egui::Rect::from_min_size(view.min, egui::vec2(2.0, view.height()));
    ui.painter()
        .rect_filled(bar, 0.0, theme::active(ui.visuals()));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn gaps(n: usize) -> Vec<ListRow> {
        vec![ListRow::Gap; n]
    }

    #[test]
    fn visible_range_is_exact() {
        use super::super::levels::Level;
        let a = PaletteItem {
            id: "a".into(),
            name: "a".into(),
            group: "g".into(),
            thumbnail: super::super::palette::Thumbnail::Swatch([0; 3]),
            kind: super::super::palette::ItemKind::Model,
            default_tool: super::super::shortcuts::ToolId::ADD,
            source: super::super::palette::ItemSource::Game,
            fits: vec![Level::Roads],
            size_m: None,
            detail: Some("x".into()),
            tags: Vec::new(),
            meta: None,
        };
        let a = Arc::new(a);
        // heights 24 (title), 36 (item with detail), 8, 8, 24: starts at 0, 24, 60, 68, 76; ends at 100
        let rows = [
            ListRow::Title("t"),
            ListRow::Item(a),
            ListRow::Gap,
            ListRow::Gap,
            ListRow::Title("u"),
        ];
        let at = offsets(&rows);
        assert_eq!(at, vec![0.0, 24.0, 60.0, 68.0, 76.0, 100.0]);
        // a view that starts inside the title and ends inside the item: both, partly
        assert_eq!(visible_range(&at, 10.0, 30.0), 0..2);
        // exactly the item: the rows that only touch its edges are not in view
        assert_eq!(visible_range(&at, 24.0, 36.0), 1..2);
        // from inside the item to inside the second gap
        assert_eq!(visible_range(&at, 59.0, 10.0), 1..4);
        // below everything, above everything, nothing high
        assert_eq!(visible_range(&at, 100.0, 50.0), 5..5);
        assert!(visible_range(&at, -50.0, 20.0).is_empty());
        assert!(visible_range(&at, 10.0, 0.0).is_empty());
        assert_eq!(visible_range(&offsets(&gaps(100)), 80.0, 16.0), 10..12);
    }

    #[test]
    fn the_index_needs_three_groups() {
        let header = |group: &str| ListRow::Header {
            group: group.to_string(),
            count: 1,
            folded: false,
        };
        let two = [header("Roads"), ListRow::Gap, header("Bridges")];
        assert!(matches!(index_entries(&two, &offsets(&two)).as_slice(), []));
        let three = [header("Roads"), header("bridges"), header("9 mm")];
        let entries = index_entries(&three, &offsets(&three));
        let labels: Vec<char> = entries.iter().map(|e| e.label).collect();
        assert_eq!(labels, vec!['R', 'B', '9']);
        assert!((entries[1].offset - 24.0).abs() < 1e-4);
    }
}
