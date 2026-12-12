<!--
SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>

SPDX-License-Identifier: AGPL-3.0-or-later
-->

# Ground editor Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or
> superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** the map maker can paint the ground class and the edge hardness of cells with a brush and with areas on the
Ground level; the edits live in `edits/ground.toml` in lat/lon and survive rebuilds and area changes.

**Architecture:** a new edit store `naves_core::edits::ground` (modelled on `edits/terrain.rs`) and an apply function
that replays the edits on a `SurfaceGrid` (which already carries edge widths and an edited flag, from the soft-edges
plan). The build applies them after lots and paths and before road beds; the GUI and MCP apply them on their ground
(no lots/paths/roads). Edited classes get palette priority in `naves-export`. GUI tools on the Ground level and five
MCP tools.

**Tech Stack:** Rust 1.99; `naves-core` (`edits/`, `surface.rs`), `naves-export` (`generate.rs`, `layers.rs`),
`naves` (egui GUI, rmcp MCP server). No new crates.

**Spec:** `docs/superpowers/specs/2026-12-12-ground-editor-design.md`

**Depends on:** `docs/superpowers/plans/2026-12-12-ground-soft-edges.md` Tasks 1 and 2 (merged into this branch first).

## Global Constraints

- AGENTS.md applies in full (see the soft-edges plan's Global Constraints; same commands, caps and rules).
- Positions in files are WGS84 `(lat, lon)`; `radius_m` is **real metres** (map radius = `radius_m * scale.horizontal`);
  `edge_m` is **map metres**, range **0.0..=32.0**, or `"auto"`.
- Limits copied from `edits/terrain.rs`: `MAX_STROKES = 10_000`, `MAX_STROKE_POINTS = 5_000`, `RADIUS_M = 0.5..=500.0`;
  areas: at most `MAX_SHAPES = 10_000`, ring 3..=`MAX_SHAPE_POINTS` (2 000) distinct points.
- Order: edits apply in ascending `id` (shared counter `next_id`); later wins.
- Build order: decided ground → lots → paths → **ground edits** → road beds.
- Palette priority threshold: **16 m² of map area** of edited cells of a class in a tile.
- Every UI task begins by invoking the `/frontend-design:frontend-design` skill (AGENTS.md); GUI chrome dark and
  colourblind-safe; default keys on the left half of the keyboard.
- Each commit passes `make check`; behaviour changes update `docs/manual/` and `CHANGELOG.md` in the same commit.

## Review Focus

- An edit whose ring or stroke lies entirely off the map after a centre move must stay in the file and be reported,
  and come back when the map moves back → test `off_map_edit_is_kept_and_reported` (Task 2).
- A stroke with a radius smaller than half a cell must still cover the nearest cell → test
  `tiny_stroke_covers_one_cell` (Task 2).
- The eraser (`class = "auto"`) after a change of the OSM data restores the *new* automatic class → test
  `eraser_restores_current_automatic_class` (Task 2).
- A one-cell tarmac edit in a tile with four big classes must not evict them → test
  `small_edit_does_not_take_a_slot` (Task 4).
- `edits/ground.toml` changed by an agent while the GUI is open must be noticed like the other edit files → test
  `outside_change_to_ground_file_is_noticed` (Task 5).

---

### Task 1: The store `edits/ground.toml`

**Files:**
- Create: `crates/naves-core/src/edits/ground.rs`; re-export in `crates/naves-core/src/edits.rs`
- Modify: `crates/naves-core/src/surface.rs` (`SurfaceClass::key`, `SurfaceClass::from_key`)
- Create: `fuzz/fuzz_targets/ground_edits_parse.rs`, entry in `fuzz/Cargo.toml`, seed `fuzz/corpus/ground_edits_parse/valid`
- Test: `crates/naves-core/tests/ground_edits.rs`, `ground_edits_parse_seeds` in `crates/naves-core/tests/fuzz_seeds.rs`

**Interfaces:**
- Produces:
  - `SurfaceClass::key(self) -> &'static str` (snake_case: `grass`, `rock`, `forest_conifer`, `soil`, `tarmac`,
    `meadow`, `scrub`, `farmland`, `orchard`, `forest_deciduous`, `settlement`, `water_bed`, `snow`, `sand`) and
    `SurfaceClass::from_key(&str) -> Option<SurfaceClass>`.
  - `pub enum ClassSet { Class(SurfaceClass), Auto }` — TOML: a class key or `"auto"`.
  - `pub enum EdgeSet { Metres(f64), Auto }` — TOML: a number or `"auto"` (custom serde; untagged).
  - `pub struct GroundStroke { pub id: u64, pub points: Vec<(f64, f64)>, pub radius_m: f64, pub class: Option<ClassSet>, pub edge_m: Option<EdgeSet>, pub by: By }`
  - `pub struct GroundArea { pub id: u64, pub ring: Vec<(f64, f64)>, pub class: Option<ClassSet>, pub edge_m: Option<EdgeSet>, pub by: By }`
  - `pub struct NewGroundStroke`, `pub struct NewGroundArea` (same without `id`).
  - `pub struct GroundEdits { pub format: u32 /* 1 */, pub next_id: u64, pub strokes: Vec<GroundStroke> /* [[stroke]] */, pub areas: Vec<GroundArea> /* [[area]] */ }`
    with `parse(&str) -> Result<GroundEdits, EditsError>`, `validate`, `load(project_dir)` (missing file → default),
    `save(project_dir)` (atomic, ids ascending), `add_stroke(NewGroundStroke) -> Result<u64, EditsError>`,
    `add_area(NewGroundArea) -> Result<u64, EditsError>`, `replace_area(id, NewGroundArea) -> Result<(), EditsError>`,
    `delete(id) -> Result<(), EditsError>`, `pub fn in_order(&self) -> Vec<GroundEdit<'_>>` (strokes and areas merged
    by id) with `pub enum GroundEdit<'a> { Stroke(&'a GroundStroke), Area(&'a GroundArea) }`.

- [ ] **Step 1: Write the failing tests:** `round_trip` (parse ∘ save text equal); `edit_needs_class_or_edge`
  (neither → error); `unknown_class_is_error`; `limits` (10 001 strokes, 5 001 points, radius 0.4 and 501, edge 32.5,
  NaN lat → errors, each message names the stroke/area id); `area_needs_three_distinct_points`;
  `ids_unique_and_below_next_id`; `in_order_merges_by_id`; `missing_file_is_empty`; `class_keys_round_trip` (every
  `SurfaceClass::ALL` through `key`/`from_key`).
- [ ] **Step 2: Run** `cargo test -p naves-core --test ground_edits` → FAIL.
- [ ] **Step 3: Implement**, reusing `check_position`, `invalid`, the range/points helpers of `edits/terrain.rs`
  (make them `pub(super)` if needed). Fuzz target mirrors `terrain_edits_parse.rs`.
- [ ] **Step 4: Run** the tests and `cargo +nightly fuzz run ground_edits_parse -- -max_total_time=10` → PASS / no
  crash.
- [ ] **Step 5: Commit** `feat: edits/ground.toml, the store of ground cover edits`.

### Task 2: Applying ground edits

**Files:**
- Create: `crates/naves-core/src/edits/ground_apply.rs` (re-export `apply_ground_edits`, `GroundReport`)
- Test: `crates/naves-core/tests/ground_edits.rs`

**Interfaces:**
- Consumes: Task 1; soft-edges Task 2 (`stroke_cells`, `polygon_cells`, `set_class`, `set_edge`, `mark_edited`,
  `edge_units`); `MapGeo::to_map(lat, lon)`; `Scale::horizontal`.
- Produces:
  `pub fn apply_ground_edits(grid: &mut SurfaceGrid, edits: &GroundEdits, frame: &MapGeo, scale: &Scale, default_edge_m: f64) -> GroundReport`
  and `pub struct GroundReport { pub off_map: Vec<u64>, pub unprojected: Vec<u64> }`.

Behaviour: clone the grid as `base` first. For each edit in `in_order()`: project the points (a point that fails →
the edit goes to `unprojected` and is skipped); stroke cells = `stroke_cells(points, 2 * radius_m * scale.horizontal)`,
area cells = `polygon_cells(ring, &[])`; no cell → `off_map` (only if every projected point is outside
`0..=map_size`; else nothing happens silently). Per cell: `ClassSet::Class(c)` → `set_class` + `mark_edited`;
`ClassSet::Auto` → `base` class, edited flag cleared; `EdgeSet::Metres(m)` → `set_edge(edge_units(m))`;
`EdgeSet::Auto` → `edge_units(default_edge_m)`. Note: the edited flag needs a `clear_edited(index)` — add it to
`SurfaceGrid` here.

- [ ] **Step 1: Write the failing tests:** `later_edit_wins`; `class_only_keeps_edge` / `edge_only_keeps_class`;
  `eraser_restores_current_automatic_class` (two grids with different automatic classes, same edits: erased cells
  equal each grid's own base); `tiny_stroke_covers_one_cell`; `radius_follows_horizontal_scale` (scale 0.5 halves the
  covered width); `survives_centre_move` (same edits, two projects whose centres differ by 200 m: the covered cells
  are the same lat/lon within one cell); `off_map_edit_is_kept_and_reported`.
- [ ] **Step 2: Run** → FAIL. **Step 3: Implement.** **Step 4: Run** → PASS.
- [ ] **Step 5: Commit** `feat: ground edits are applied to the ground grid`.

### Task 3: Build, GUI and MCP ground use the edits

**Files:**
- Modify: `crates/naves-export/src/generate.rs:2392-2422` (between `paint_paths_with` and `paint_roads`)
- Modify: `crates/naves-core/src/surface.rs:944-990` (`project_surfaces`, `project_surfaces_or_without_osm`)
- Modify: `crates/naves/src/mcp/host.rs:410` and `:654` (cache stamp)
- Test: `crates/naves-export/tests/generate*.rs` (the build-level test file), `crates/naves-core/tests/surface*.rs`,
  `crates/naves/src/mcp` tests (where the cache is tested)

**Interfaces:**
- Consumes: Task 2.
- Produces: `project_surfaces*` load `GroundEdits::load(project_dir)` and apply them (an unreadable file → the error
  comes back as a new `SurfaceError::Edits(EditsError)` variant); the build warns
  `"{n} ground edit(s) in edits/ground.toml lie off the map; they are kept in the file"` and the same for unprojected;
  `copy_stamp` becomes a stamp of the OSM manifest **and** the text of `edits/ground.toml`.

- [ ] **Step 1: Write the failing tests:** `build_applies_ground_edits` (a tarmac area in grass → the generated
  surfaces have tarmac there); `road_bed_wins_over_ground_edit` (a grass area across a road → road bed cells stay
  soil, edge 0); `ground_edit_wins_over_lot_and_path`; `project_surfaces_apply_ground_edits`;
  `mcp_cache_sees_ground_file_change` (change the file between two map reads → new grid).
- [ ] **Step 2: Run** → FAIL. **Step 3: Implement.** **Step 4: Run** → PASS.
- [ ] **Step 5:** manual: `edits/ground.toml` in the project file reference (format, units, order, eraser);
  CHANGELOG "Ground cover edits in `edits/ground.toml`". **Commit** `feat: the build and the views use edits/ground.toml`.

### Task 4: Edited classes get a palette slot

**Files:**
- Modify: `crates/naves-export/src/layers.rs:506` (`tile_palette`), `:693` (`tile_counts`), `:710` (`tile_slots`),
  `LayerSet`, and the warning in `crates/naves-export/src/build.rs:1411`
- Test: `crates/naves-export/tests/layers.rs`

**Interfaces:**
- Produces: `pub fn tile_palette(counts: &BTreeMap<SurfaceClass, u32>, edited: &BTreeMap<SurfaceClass, u32>, min_edited: u32) -> (Palette, BTreeMap<SurfaceClass, SurfaceClass>)`
  — classes with `edited >= min_edited` first (edited count desc, then total desc, then `ALL` order), then the rest as
  today. `min_edited = ceil(16.0 / px_m²)` computed in `build_layers`. `LayerSet::edit_merged: Vec<((u32, u32), Vec<SurfaceClass>)>`:
  tiles where a class with edited pixels was merged. Build warning `ground_edit_merged`:
  `"ground edits in tile {tx},{ty} use more ground classes than a tile can draw: {classes} are drawn as the nearest class"`.

- [ ] **Step 1: Write the failing tests:** `edited_class_takes_a_slot` (five classes, the smallest edited with ≥ 16 m²
  → in the palette); `small_edit_does_not_take_a_slot` (one edited cell → palette as without edits, `edit_merged`
  names it); `five_edited_classes_report`; `no_edits_same_palette_as_before` (existing palettes unchanged).
- [ ] **Step 2: Run** → FAIL. **Step 3: Implement**; update existing callers of `tile_palette` (pass empty map, 0).
- [ ] **Step 4: Run** → PASS. **Step 5: Commit** `feat: edited ground classes get a slot in their tile`.

### Task 5: GUI — ground edits in the session, the brush

Start by invoking `/frontend-design:frontend-design` for the Ground level's tool settings and selector.

**Files:**
- Modify: `crates/naves/src/gui/edit/mod.rs` (`Snapshot`, `Seen`, `Written`, `adopt`, load/save: add `ground`)
- Create: `crates/naves/src/gui/edit/ground.rs` (ground brush + area tool handlers)
- Modify: `crates/naves/src/gui/levels/ground.rs` (`DEF.tools`, `DEF.items`, panel line "Edited: N areas, M strokes")
- Modify: `crates/naves-core/src/prefs.rs` (`GroundBrushPrefs { radius_m: f64 /* 4.0 */, class: Option<String> /* key or "auto" */, set_class: bool /* true */, set_edge: bool /* false */, edge_m: f64 /* 0.0 */ }` under `map`)
- Modify: `crates/naves/src/gui/worker.rs` (previews apply ground edits: the `HeightmapJob`s that call `project_surfaces_or_without_osm` already do after Task 3; the live stroke preview re-applies on a clone of the cached grid)
- Modify: `crates/naves/src/gui/agent_chat.rs:617` (agent changes to `ground.toml` adopted like `terrain.toml`)
- Test: `crates/naves/src/gui/tests/ground_edit.rs` (new, in the style of `tests/brush.rs`)

**Interfaces:**
- Consumes: Tasks 1–3.
- Produces: `pub const GROUND_TOOLS: &[ToolDef]` with `ToolId::BRUSH` ("Paint") and `ToolId::AREA` ("Area"), each with
  its own `on_event`; the keys `B` and `V` already reach the active level's tool (scope `Everywhere`). Selector items:
  every `SurfaceClass::ALL` (swatch `rgb()`, `name()`) plus "Automatic".

- [ ] **Step 1: Write the failing tests:** `drag_adds_one_stroke_and_one_undo_step` (on the Ground level, B, drag →
  `edits/ground.toml` has one stroke with the chosen class and `radius_m` from prefs; Ctrl+Z removes it);
  `shift_drag_erases` (stroke with `class = "auto"` and, if edge is on, `edge_m = "auto"`);
  `edge_only_brush` (class off, edge on → stroke without class); `radius_keys_change_ground_radius` (`,` `.` change
  `GroundBrushPrefs::radius_m`, not the terrain brush's); `outside_change_to_ground_file_is_noticed`;
  `agent_ground_change_is_adopted`; `panel_counts_edits`.
- [ ] **Step 2: Run** `cargo test -p naves gui::tests::ground_edit` → FAIL. **Step 3: Implement.** **Step 4: Run** → PASS.
- [ ] **Step 5:** manual (the GUI chapter: Ground level tools, Shift erases, edge switch); CHANGELOG. **Commit**
  `feat: paint the ground cover and the edge hardness on the Ground level`.

### Task 6: GUI — areas, properties, outline

**Files:**
- Modify: `crates/naves/src/gui/edit/ground.rs`, `crates/naves/src/gui/edit/properties.rs`, the Ground level's map
  overlay (`crates/naves/src/gui/edit/overlay.rs` or the level's layer code)
- Test: `crates/naves/src/gui/tests/ground_edit.rs`

**Interfaces:** Consumes Task 5. Area drawing reuses the existing Area tool's ring/rectangle/circle input (clicks,
drag, Alt+drag) and stores a `GroundArea` with the selector's class and the edge setting.

- [ ] **Step 1: Write the failing tests:** `area_tool_adds_area`; `click_selects_area_and_shows_properties`
  (class and edge editable, Delete removes; one undo step each); `edited_cells_are_outlined` (overlay shapes present on
  the Ground level only); `strokes_are_not_selectable`.
- [ ] **Step 2–4:** FAIL → implement → PASS.
- [ ] **Step 5:** manual; **Commit** `feat: ground areas on the Ground level`.

### Task 7: MCP tools

**Files:**
- Create: `crates/naves/src/mcp/ground.rs` (JSON of strokes and areas, map points in metres, as `mcp/terrain.rs`)
- Modify: `crates/naves/src/mcp/mod.rs` (tools next to `terrain_list` ~`:736`), `crates/naves/src/mcp/guide.md`
- Test: the MCP test file that covers `terrain_stroke_add` (same harness)

**Interfaces:** tools `ground_list` (rectangle in map metres → `{areas, strokes, more}`), `ground_stroke_add`
(`points` [x,y] map metres, `radius_m` real metres, `class` key/"auto"/absent, `edge_m` number/"auto"/absent),
`ground_area_add` (`points`, `class`, `edge_m`), `ground_area_change` (by id, fields left out stay), `ground_delete`
(by id). All write `by = "ai"`, refuse invalid input with the parse error's text, write the file at once.

- [ ] **Step 1: Write the failing tests:** one per tool, plus `stroke_without_class_or_edge_is_refused`.
- [ ] **Step 2–4:** FAIL → implement → PASS.
- [ ] **Step 5:** `guide.md` and the manual's agent page; CHANGELOG. **Commit** `feat: MCP tools for ground edits`.

### Task 8: Finish

- [ ] **Step 1:** `make check` → PASS.
- [ ] **Step 2 (controller, asks first):** game check: a tarmac patch and a hard-edged meadow area on Berchtesgaden,
  photographed with `tools/ingame-check`; findings into `docs/research/2026-12-11-ground-results.md`.
