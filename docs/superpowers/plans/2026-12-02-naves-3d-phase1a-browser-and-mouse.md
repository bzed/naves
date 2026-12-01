<!--
SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>

SPDX-License-Identifier: AGPL-3.0-or-later
-->

# Model browser shape and Workbench mouse (3D design phase 1a) Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** The 2D map pans with the right and the middle button through one shared drag rule that the 3D view will
use too, and the item selector on the left becomes a browser whose road pieces can be told apart: plan shapes,
readable names with the file name as a second line, folding groups with counts, kind filters, a virtualised list
with a group index, keyboard highlight and the search rules of the design.

**Architecture:** A new `viewport::drag_role` decides per view kind what a drag does; the map view uses it. The
palette gains a second text line per item (`detail`), kind tags, and a `Thumbnail::Plan` drawn from the catalog's
ports. The list is flattened into fixed-height rows and drawn through `egui::ScrollArea::show_viewport`, so only the
visible rows are laid out; a narrow index strip on the right edge scrolls to groups. Nothing here needs the
dayzmake-core additions; class names, in-game names, categories, the preview and thumbnails come in phases 1b and 4.

**Tech Stack:** Rust 1.99, egui/eframe 0.37 (glow, unchanged), `egui_kittest` for the GUI tests.

**Spec:** `docs/superpowers/specs/2026-12-01-3d-view-design.md` (sections 5.1 and 5.2, phase 1a in section 7).

## Global Constraints

- All of `AGENTS.md`: test first, `make check` per commit, coverage ≥ 85 %, `#[expect(..., reason)]` not `#[allow]`,
  no panics on untrusted data, `docs/manual/src/gui.md` and `shortcuts.md` and `CHANGELOG.md` updated in the commit
  that changes what they describe; UI work follows the `frontend-design` skill (invoke it before Task 3).
- Read `/home/bzed/.claude/skills/linux-basics/SKILL.md` and follow it; every subagent brief repeats this line.
  Heavy jobs: `CARGO_BUILD_JOBS=12 nice -n 19 ionice -c 3 systemd-run --user --scope --quiet -p CPUQuota=1200% -p MemoryMax=16G make check`.
- Worktree `/var/tmp/naves-3d/wt`, branch `gui-3d-view` (the design is committed there). `gui-editing-4` changes
  `palette.rs` and `levels/roads.rs` slightly; if it is merged to `main` before this plan ends, merge `main` in and
  resolve; do not wait for it.
- Chrome: `theme::tokens` only, dark default, colourblind-safe (lightness differs, never hue alone); map items keep
  the DayZ look. Copy: sentence case, plain verbs.
- Keys: no new default key outside the left half of the keyboard (UI spec 4); Up/Down in the list are a second way,
  the wheel and clicks the first.
- Road family plan colours (the map's road look, not chrome): Asf1 `3a3d40`, Asf2 `4a4e52`, Asf3 `5c6166`, City
  `7d8288`, Grav `b9b09a`, Mud `8c6a45`, each with a 1 px `ink-quiet` outline so that the dark ones read on the panel.

## Review Focus

1. **A right drag that ends a line.** While drawing a line, a right drag must pan and must not finish the line; only
   a right click (released inside the drag threshold) finishes it. Task 1 test `a_right_drag_does_not_finish_a_line`.
2. **A catalog piece with a zero or tiny heading change** gives an infinite or absurd radius ("Curve R 1e9"). Below
   0.25° it is named and drawn as a straight. Task 2 test `a_nearly_straight_arc_is_a_straight`.
3. **Search with only spaces or with special characters** (`R 25`, `°`, `\`) must not hide everything or panic.
   Task 5 tests `blank_search_shows_all` and `search_matches_file_names_with_backslashes`.
4. **A list of thousands of models** (the general catalog later): scrolling must not lay out every row each frame.
   Task 4 test `only_visible_rows_are_laid_out`.
5. **Folded state of a group that no longer exists** (catalog changed) must not grow the settings file without bound
   or break the list. Task 3 test `folded_groups_that_are_gone_are_dropped`.

---

### Task 1: one drag rule for every view; the right button pans the map

**Files:**
- Modify: `crates/naves/src/gui/viewport/mod.rs` (replace `pans` by `drag_role`), `crates/naves/src/gui/viewport/map.rs:74-82`
- Modify: `docs/manual/src/gui.md` (around l. 110 and 121), `docs/manual/src/shortcuts.md`, `CHANGELOG.md`
- Test: `crates/naves/src/gui/tests/viewport.rs`

**Interfaces:**
- Produces: `pub enum ViewKind { Map, ThreeD }`, `pub enum DragRole { Tool, Pan, Look, Orbit }`,
  `pub fn drag_role(button: egui::PointerButton, modifiers: egui::Modifiers, view: ViewKind) -> DragRole` in
  `viewport/mod.rs`. Table (design 5.2): Map: Primary → `Tool`, Middle → `Pan`, Secondary → `Pan`, Primary+Alt →
  `Tool`. ThreeD: Primary → `Tool`, Primary+Alt → `Orbit`, Middle → `Pan`, Secondary → `Look`. Extra buttons → `Tool`
  is never returned for them: they get `Pan`.

- [ ] **Step 1: Write the failing tests** in `tests/viewport.rs`: replace `only_the_middle_button_pans` by
  `the_drag_rule_is_the_workbench_table` (asserts every row of the table above); add `a_right_drag_pans_the_map`
  (with the existing `drag` helper and `PointerButton::Secondary` from `from` to `from + (60, 0)`: the focus centre
  moves west by `60 * mpp` within 0.01 m, and no `Press`/`Drag`/`Release` event is reported); add
  `a_right_click_without_moving_is_a_secondary_click` (press and release at one point → one
  `ViewEvent::SecondaryClick`); add `a_right_drag_does_not_finish_a_line` (Roads level, Draw tool, two clicks, then a
  right drag → the line is still in progress with two points; then a right click → it is finished). Keep
  `only_the_left_button_drags_for_the_tools`.
- [ ] **Step 2:** `cargo test -p naves --lib gui::tests::viewport` → the new tests FAIL.
- [ ] **Step 3:** implement `drag_role`; in `map.rs` pan when `drag_role(button, modifiers, ViewKind::Map) ==
  DragRole::Pan` for Middle or Secondary. egui reports `secondary_clicked` only for a press and release inside its drag
  threshold, so a right click keeps finishing a line.
- [ ] **Step 4:** run → PASS; then `make check`.
- [ ] **Step 5:** manual (`gui.md`, `shortcuts.md`): "The right or the middle mouse button with a drag moves the map; a
  right click without moving still finishes a line." CHANGELOG under Unreleased: "The map moves with a right drag too,
  as in Workbench."
- [ ] **Step 6: Commit** `feat: the right mouse button pans the map; one drag rule for every view`.

### Task 2: readable names and plan shapes for road pieces, junctions and bridges

**Files:**
- Create: `crates/naves/src/gui/levels/road_items.rs` (names and outlines; `roads.rs` is long already)
- Modify: `crates/naves/src/gui/levels/roads.rs` (`catalog_items`, `model_item`), `crates/naves/src/gui/palette.rs`
  (`Thumbnail::Plan`, `PaletteItem::detail`, `PaletteItem::tags`, painting), `crates/naves/src/gui/levels/mod.rs`
- Test: `crates/naves/src/gui/tests/roads.rs`, unit tests in `road_items.rs` for the geometry helpers

**Interfaces:**
- Consumes: `naves_core::catalog::{RoadPiece, PieceKind, Junction, BridgeModel, Family, Port}`,
  `RoadPiece::{chord, heading_change}`, `family_name` (already in `roads.rs`).
- Produces:
  - `PaletteItem` gains `pub detail: Option<String>` (the quiet second line; here the file name without `.p3d`) and
    `pub tags: Vec<&'static str>` (here `"Straight"`, `"Curve"`, `"End"`, `"T junction"`, `"X junction"`, `"Bridge"`).
    Every existing constructor sets `detail: None, tags: vec![]` except the catalog items.
  - `Thumbnail::Plan { outline: Vec<(f32, f32)>, rgb: [u8; 3] }`: a closed polygon in metres, centred, drawn at
    `THUMB_PX_PER_M` like `Footprint`, filled with `rgb`, outlined 1 px `ink-quiet`.
  - In `road_items.rs`: `pub fn piece_name(piece: &RoadPiece) -> String`, `pub fn junction_name(j: &Junction) ->
    String`, `pub fn bridge_name(b: &BridgeModel) -> String`, `pub fn piece_outline(piece: &RoadPiece) ->
    Vec<(f32, f32)>`, `pub fn junction_outline(j: &Junction) -> Vec<Vec<(f32, f32)>>` (one polygon per arm, drawn
    together), `pub fn family_rgb(f: Family) -> [u8; 3]` (Global Constraints colours).
  - Names: straight `"Straight {len} m"` (len = chord, 2 decimals, trailing zeros cut: `12.5`, `6.25`, `25`); arc
    `"Curve R {r}, {a}°"` with `r = chord / (2 sin(|Δ| / 2))` rounded to whole metres and `a = |Δ|` in degrees
    rounded to 0.5 (printed `15`, `7.5`); an arc with `|Δ| < 0.25°` is named and drawn as a straight; end cap `"End"`;
    junction `"T junction, {through} into {side}"` / `"X junction, {through} across {side}"` with the family names
    lower-cased plus width (`"asphalt road 9 m"`); bridge `"Bridge {length} m, {width} m wide"`.
  - The arc outline samples the centre line every 2° (at least 4 samples) between the ports and offsets it by
    ±width/2; the straight and end outlines are rectangles (the end cap's far end rounded by 6 samples).

- [ ] **Step 1: Write the failing tests**: in `road_items.rs` `curve_radius_follows_from_chord_and_angle` (a synthetic
  arc with Δ = 15° and chord 2·25·sin(7.5°) → `"Curve R 25, 15°"`), `straight_lengths_drop_trailing_zeros`
  (`6.25`, `12.5`, `25`), `a_nearly_straight_arc_is_a_straight` (Δ = 0.1° → starts with `"Straight"`, outline has 4
  points), `arc_outlines_bend` (the outline's middle samples lie off the chord line by more than 0.1 m). In
  `tests/roads.rs` extend `catalog_models_are_listed_once_the_catalog_is_read`: on the synthetic catalog every piece
  item's name starts with `Straight`, `Curve R` or `End`, its `detail` is its file name, its thumbnail is
  `Thumbnail::Plan`; `the_file_name_is_on_the_second_line` (the row's accessible label contains both lines).
- [ ] **Step 2:** run → FAIL.
- [ ] **Step 3:** implement; `item_row` draws `name` and below it `detail` in `tokens::INK_QUIET` at the small size;
  `ROW_PX` becomes 36 for items with a `detail`, 24 otherwise. The kind word moves to the tooltip (it is there
  already) to make room.
- [ ] **Step 4:** run → PASS; `make check`. **Step 5:** manual `gui.md` (the Roads level's list) and CHANGELOG
  ("Road pieces in the list show their shape and say what they are: straight, curve with radius and angle, end,
  junction, bridge.").
- [ ] **Step 6: Commit** `feat: road pieces in the item list show their shape and a readable name`.

### Task 3: folding groups with counts, and kind filters

**Files:**
- Modify: `crates/naves/src/gui/palette.rs`, `crates/naves-core/src/prefs.rs` (persisted folding)
- Test: `crates/naves/src/gui/tests/palette.rs`, `crates/naves-core/tests/prefs.rs` (or the existing prefs test file)

**Interfaces:**
- Produces: `Prefs` (the selector part) gains `folded: BTreeMap<String /* level digit */, BTreeSet<String /* group
  */>>` (serde default empty; unknown groups are dropped when the list is built: `Palette::prune_folded(level,
  groups: &BTreeSet<String>)`); `Palette::filters: BTreeMap<String /* group */, BTreeSet<&'static str>>` (session
  only). Default **[plan's call]**: a group with more than 12 items starts folded, others open, until the user
  toggles it.

- [ ] **Step 1: Write the failing tests**: `a_group_header_shows_its_count_and_folds` (click the header "Pieces,
  asphalt road" → its items disappear, the header shows the count in parentheses; click again → back);
  `folding_is_kept_per_level_in_the_settings` (fold, reopen the app with the same prefs path → still folded; another
  level unaffected); `big_groups_start_folded`; `kind_chips_filter_a_group` (the chip "Curve" in the asphalt group →
  only curves listed there; other groups unchanged; the chips list only kinds the group has);
  `folded_groups_that_are_gone_are_dropped` (prefs with a folded group that no item has → after one frame the prefs
  no longer hold it).
- [ ] **Step 2:** run → FAIL. **Step 3:** implement; header: a chevron, the group name, `({n})` in `ink-quiet`;
  chips: `egui::Button::selectable` in a wrapped row under an open header, only when the group has two or more tags.
- [ ] **Step 4:** PASS; `make check`; manual `gui.md`; CHANGELOG ("Groups in the item list fold and show how many
  items they hold; a group of road pieces can be narrowed to straights, curves or ends.").
- [ ] **Step 5: Commit** `feat: item groups fold, count their items and filter by kind`.

### Task 4: a virtualised list with a group index and keyboard highlight

**Files:**
- Create: `crates/naves/src/gui/palette_list.rs` (the flat row model and the index strip)
- Modify: `crates/naves/src/gui/palette.rs` (`palette_ui` draws through it), `crates/naves/src/gui/mod.rs`
  (module, a `#[cfg(test)] palette_rows_laid_out: usize` counter like `items_built`)
- Test: `crates/naves/src/gui/tests/palette.rs`

**Interfaces:**
- Produces: `enum ListRow<'a> { Header { group: &'a str, count: usize, folded: bool }, Chips { group: &'a str },
  Item(&'a PaletteItem), Gap }` with `fn height(&self) -> f32` (header 22, chips 26, item 36 or 24, gap 8);
  `fn rows<'a>(found: &[&'a PaletteItem], palette: &Palette, level: Level) -> Vec<ListRow<'a>>`;
  `fn visible_range(rows: &[ListRow<'_>], top: f32, height: f32) -> std::ops::Range<usize>` (binary search over the
  running offsets); `Palette::highlight: Option<String>` (item id), `Palette::scroll_to: Option<f32>`.
- The index strip: 14 px wide at the right edge of the list, inside the scroll bar's clearance (see
  `the_size_column_clears_the_scroll_bar`); one entry per group header in the visible scope, its first letter (or
  digit); a click or a drag over it sets `scroll_to` to that header's offset. Hidden when there are fewer than 3
  groups.
- Keys while the list has focus (Tab reaches it): Up/Down move `highlight` through item rows and scroll it into view;
  Enter picks it; any typed text goes to the search field and focuses it.

- [ ] **Step 1: Write the failing tests**: `only_visible_rows_are_laid_out` (2000 synthetic catalog items through a
  test hook that adds items; after a frame `palette_rows_laid_out < 80`); `visible_range_is_exact` (unit test on
  `visible_range` with mixed heights: the top and bottom partial rows are included, nothing else);
  `the_index_jumps_to_a_group` (click the strip's entry of the last group → that header is on screen);
  `up_and_down_move_the_highlight` (focus the list, Down twice → the second item is highlighted and drawn with the
  `active` outline; Enter → it is picked and the tool switches as `pick_item` does); `typing_in_the_list_searches`
  (list focused, type "cur" → the search field holds "cur" and has focus).
- [ ] **Step 2:** run → FAIL.
- [ ] **Step 3:** implement with `egui::ScrollArea::vertical().show_viewport`, allocating the total height once and
  laying out only `visible_range`; keep the current `list_item` look for rows.
- [ ] **Step 4:** PASS; `make check`; manual `gui.md` (index strip, keys); CHANGELOG ("The item list scrolls quickly
  through long lists; an index on its right edge jumps to a group, and Up and Down move through the items.").
- [ ] **Step 5: Commit** `feat: the item list draws only what is visible and has a group index`.

### Task 5: the search rules

**Files:** Modify `crates/naves/src/gui/palette.rs` (`filter`); Test `crates/naves/src/gui/tests/palette.rs`

**Interfaces:**
- Produces: `pub fn search_rank(item: &PaletteItem, query: &str) -> Option<u8>`: the query split on whitespace,
  lower-cased; every word must be contained in one of the fields (case ignored, `\` and `/` treated alike); the rank
  is the best field any word matched with all words matched: 0 `name` or `detail` (file name), 1 `group`, 2 `tags`
  (phase 1b inserts class names, in-game names and descriptions between these, design 5.1); `None` when a word
  matches nothing. `filter` sorts by rank, then keeps the scope's order (stable). A blank query matches all with
  rank 0.

- [ ] **Step 1: Write the failing tests**: `words_match_in_any_order` ("15 curve" finds "Curve R 25, 15°");
  `all_words_must_match`; `name_matches_rank_above_group_matches`; `blank_search_shows_all` (`"   "`);
  `search_matches_file_names_with_backslashes` (`"asf2_6 konec"` and `"asf2\6konec"` style inputs do not panic and
  find the end cap by its file name).
- [ ] **Step 2:** FAIL. **Step 3:** implement. **Step 4:** PASS; `make check`; manual `gui.md` (how search works);
  CHANGELOG ("Search in the item list matches words in any order, also in file names.").
- [ ] **Step 5: Commit** `feat: item search matches every word in any order and ranks names first`.
