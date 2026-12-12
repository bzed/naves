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
that replays the edits on a `SurfaceGrid` (which carries edge widths and an edited bit since the soft-edges plan). The
build reads the file into `generate::Source` and applies it after lots and paths, before road beds; the GUI and MCP
apply it on their ground (no lots/paths/roads). Edited classes get palette priority. GUI tools on the Ground level and
five MCP tools.

**Tech Stack:** Rust 1.99; `naves-core` (`edits/`, `surface.rs`), `naves-export` (`generate.rs`, `layers.rs`,
`build.rs`), `naves` (egui GUI, MCP server). No new crates.

**Spec:** `docs/superpowers/specs/2026-12-12-ground-editor-design.md`

**Depends on:** `docs/superpowers/plans/2026-12-12-ground-soft-edges.md` Tasks 1–4 before this plan starts; its
Task 5 (the mask writer) before this plan's Task 4, which changes the same functions.

## Global Constraints

- AGENTS.md and the soft-edges plan's Global Constraints apply (commands, caps, lint and test rules, docs and
  changelog in the same commit, `make check` per commit).
- Fuzzing only via `make fuzz` (never a bare `cargo fuzz run` into `fuzz/corpus/`, the seed test asserts its contents).
- Positions in files are WGS84 `(lat, lon)`; `radius_m` is **real metres** (map radius = `radius_m * scale.horizontal`);
  `edge_m` is **map metres**, range **0.0..=32.0**, or `"auto"`.
- Limits as `edits/terrain.rs`: `MAX_STROKES = 10_000`, `MAX_STROKE_POINTS = 5_000`, `RADIUS_M = 0.5..=500.0`; areas at
  most `MAX_SHAPES = 10_000`, ring 3..=`MAX_SHAPE_POINTS` (2 000) distinct points.
- Order: edits apply in ascending `id` (shared counter `next_id`); later wins.
- Build order: decided ground → lots → paths → **ground edits** → road beds.
- Palette priority: a class with `edited > 0 && edited >= ceil(16.0 / px_m²)` pixels in a tile.
- Every UI task begins by invoking the `/frontend-design:frontend-design` skill; GUI chrome dark and colourblind-safe;
  default keys on the left half of the keyboard.

## Review Focus

- An edit entirely off the map after a centre move stays in the file, is reported, and comes back when the map moves
  back → `off_map_edit_is_kept_and_reported` (Task 2).
- A stroke with one point, or a radius below half a cell, still covers the nearest cell →
  `one_point_stroke_covers_cells`, `tiny_stroke_covers_one_cell` (Task 2).
- The eraser after a change of the source data restores the *new* automatic class →
  `eraser_restores_current_automatic_class` (Task 2).
- A one-cell tarmac edit in a tile with four big classes does not evict one → `small_edit_does_not_take_a_slot` (Task 4).
- An agent's change of `edits/ground.toml` while the GUI is open is noticed like the other edit files →
  `outside_change_to_ground_file_is_noticed` (Task 5).

---

### Task 1: The store `edits/ground.toml`

**Files:**
- Create: `crates/naves-core/src/edits/ground.rs`; `pub mod ground;` and re-exports in `crates/naves-core/src/edits.rs`
- Modify: `crates/naves-core/src/surface.rs` (`SurfaceClass::from_id`); `crates/naves-core/src/edits/terrain.rs`
  (`check_range`, `check_points` → `pub(super)`)
- Create: `fuzz/fuzz_targets/ground_edits_parse.rs` (as `terrain_edits_parse.rs`), `[[bin]]` in `fuzz/Cargo.toml`, seed
  `fuzz/corpus/ground_edits_parse/valid` (a small valid file)
- Test: `crates/naves-core/tests/ground_edits.rs`; `ground_edits_parse_seeds` in `crates/naves-core/tests/fuzz_seeds.rs`

**Interfaces:**
- Consumes: `SurfaceClass::id()` (`surface.rs:110`, the file names), `check_position` and `invalid` (`edits/ways.rs`,
  `pub(super)`), `By`, `EditsError`.
- Produces:
  - `SurfaceClass::from_id(&str) -> Option<SurfaceClass>` (inverse of `id`).
  - `pub enum ClassSet { Class(SurfaceClass), Auto }` — TOML: a class id or `"auto"` (custom serde via string).
  - `pub enum EdgeSet { Metres(f64), Auto }` — TOML: a number or `"auto"` (untagged).
  - `pub struct GroundStroke { pub id: u64, pub points: Vec<(f64, f64)>, pub radius_m: f64, pub class: Option<ClassSet>, pub edge_m: Option<EdgeSet>, pub by: By }`
  - `pub struct GroundArea { pub id: u64, pub ring: Vec<(f64, f64)>, pub class: Option<ClassSet>, pub edge_m: Option<EdgeSet>, pub by: By }`
  - `pub struct NewGroundStroke`, `pub struct NewGroundArea` (same fields without `id`).
  - `pub struct GroundEdits { pub format: u32 /* 1 */, pub next_id: u64, pub strokes: Vec<GroundStroke> /* [[stroke]] */, pub areas: Vec<GroundArea> /* [[area]] */ }`
    (`deny_unknown_fields`, `default`), with `parse(&str) -> Result<GroundEdits, EditsError>`, `validate()`,
    `load(project_dir) -> Result<GroundEdits, EditsError>` (missing file → default), `save(project_dir)` (atomic,
    sorted by id), `add_stroke(NewGroundStroke) -> Result<u64, EditsError>`, `add_area(NewGroundArea) -> Result<u64, EditsError>`,
    `replace_area(id: u64, NewGroundArea) -> Result<(), EditsError>`, `delete(id: u64) -> Result<(), EditsError>`,
    `in_order(&self) -> Vec<GroundEdit<'_>>` with `pub enum GroundEdit<'a> { Stroke(&'a GroundStroke), Area(&'a GroundArea) }`
    merged by id. `pub const GROUND_FILE: &str = "ground.toml";`

- [ ] **Step 1: Failing tests:** `round_trip`; `edit_needs_class_or_edge`; `unknown_class_is_error`; `limits`
  (10 001 strokes, 5 001 points, radius 0.4 and 501, edge 32.5, NaN lat → errors naming the stroke/area id);
  `area_needs_three_distinct_points`; `one_point_stroke_is_valid`; `ids_unique_and_below_next_id`;
  `in_order_merges_by_id`; `missing_file_is_empty`; `class_ids_round_trip` (every `SurfaceClass::ALL`).
- [ ] **Step 2: Implement.** Fuzz target and seed test as for `terrain_edits_parse`; `make fuzz` finds nothing.
- [ ] **Step 3: Commit** `feat: edits/ground.toml, the store of ground cover edits`.

### Task 2: Applying ground edits

**Files:**
- Create: `crates/naves-core/src/edits/ground_apply.rs` (re-export `apply_ground_edits`, `GroundReport`)
- Test: `crates/naves-core/tests/ground_edits.rs`

**Interfaces:**
- Consumes: Task 1; soft-edges Task 2 (`stroke_spans`, `polygon_spans`, `RowSpan`, `cell_index`, `class_of`,
  `set_class`, `set_edge`, `mark_edited`, `clear_edited`, `edge_units`); `MapGeo::to_map(lat, lon)`
  (`heightmap.rs:152`); `Scale::horizontal`.
- Produces: `pub fn apply_ground_edits(grid: &mut SurfaceGrid, edits: &GroundEdits, frame: &MapGeo, scale: &Scale, default_edge_m: f64) -> GroundReport`;
  `pub struct GroundReport { pub applied: usize, pub off_map: Vec<u64>, pub unprojected: Vec<u64> }`.

Behaviour: if any edit has `ClassSet::Auto`, clone the grid's classes first as `base` (only then). For each edit in
`in_order()`: project all points (a failure → `unprojected`, skip); a one-point stroke is its point twice; stroke cells
= `stroke_spans(points, 2.0 * radius_m * scale.horizontal)`, area cells = `polygon_spans(ring, &[])`; no cell →
`off_map`. Per cell: `Class(c)` → `set_class` + `mark_edited`; `Auto` → `base` class + `clear_edited`;
`EdgeSet::Metres(m)` → `set_edge(edge_units(m))`; `EdgeSet::Auto` → `set_edge(edge_units(default_edge_m))`.

- [ ] **Step 1: Failing tests:** `later_edit_wins`; `class_only_keeps_edge`; `edge_only_keeps_class`;
  `eraser_restores_current_automatic_class` (two grids with different automatic classes, same edits);
  `tiny_stroke_covers_one_cell`; `one_point_stroke_covers_cells`; `radius_follows_horizontal_scale` (scale 0.5 halves
  the covered width); `survives_centre_move` (two projects 200 m apart: the same lat/lon covered within one cell);
  `off_map_edit_is_kept_and_reported`.
- [ ] **Step 2: Implement.**
- [ ] **Step 3: Commit** `feat: ground edits are applied to the ground grid`.

### Task 3: Build, GUI and MCP ground use the edits

**Files:**
- Modify: `crates/naves-export/src/generate.rs` (`Source` `:271` gets `pub ground: GroundEdits`, loaded in
  `read_source_with` with `BuildError::Edits { path: "edits/ground.toml", .. }` like `terrain`; applied between
  `paint_paths_with` and `paint_roads` `:2392-2422`; `Generated` keeps the `GroundReport`)
- Modify: `crates/naves-export/src/build.rs` (`report.json` `edits` counts `ground_applied`, `ground_off_map`,
  `ground_unprojected` next to `terrain_outside` `:983-992`; warnings)
- Modify: `crates/naves-core/src/surface.rs:944-990` (`project_surfaces*` load and apply `edits/ground.toml`; new
  `SurfaceError::Edits(EditsError)`)
- Modify: `crates/naves/src/mcp/host.rs` (new `ground_stamp(dir) -> Option<String>`, the text of `edits/ground.toml`;
  `cached.surfaces` is rebuilt when the copy stamp **or** the ground stamp changed; the roads cache keeps using only
  `copy_stamp`)
- Docs: `docs/manual/src/project-file.md` (`edits/ground.toml`: format, units, order, eraser),
  `docs/manual/src/troubleshooting.md` (the two warnings), `CHANGELOG.md`
- Test: `crates/naves-export/tests/edits.rs` (has `setup()`, `project()`, `FakeEnv`), `crates/naves-core/tests/surface.rs`,
  `crates/naves/tests/mcp.rs`

**Interfaces:**
- Consumes: Task 2.
- Produces: `Source::ground`; warnings `"{n} ground edit(s) in edits/ground.toml lie off the map; they are kept in the
  file and apply again when the map covers them"` and `"{n} ground edit(s) in edits/ground.toml cannot be placed: a
  position cannot be projected"`; report keys above.

- [ ] **Step 1: Failing tests:** `build_applies_ground_edits` (tarmac area in grass → tarmac in `Generated.surfaces`);
  `road_bed_wins_over_ground_edit` (grass area across a road → bed cells soil, edge 0);
  `ground_edit_wins_over_lot_and_path`; `report_counts_ground_edits`; `project_surfaces_apply_ground_edits`;
  `mcp_surfaces_follow_ground_file` (change the file between two reads → new grid; roads cache not rebuilt).
- [ ] **Step 2: Implement**, docs, changelog ("Ground cover edits in `edits/ground.toml`").
- [ ] **Step 3: Commit** `feat: the build and the views use edits/ground.toml`.

### Task 4: Edited classes get a palette slot

**Files:**
- Modify: `crates/naves-export/src/layers.rs` (`tile_palette` `:506`, `tile_counts` `:693`, `tile_slots` `:710`,
  `LayerSet`), `crates/naves-export/src/build.rs:1411` (warning)
- Test: `crates/naves-export/tests/layers.rs`

**Interfaces:**
- Produces: `pub fn tile_palette(counts: &BTreeMap<SurfaceClass, u32>, edited: &BTreeMap<SurfaceClass, u32>, min_edited: u32) -> (Palette, BTreeMap<SurfaceClass, SurfaceClass>)`
  — priority classes (`edited > 0 && edited >= min_edited`) first, by edited count desc, then total desc, then `ALL`
  order; then the rest as today. `tile_counts` also counts pixels whose cell `is_edited`. `min_edited` =
  `ceil(16.0 / px_m²)`. `LayerSet::edit_merged: Vec<((u32, u32), Vec<SurfaceClass>)>` (tiles where a class with edited
  pixels was merged). Warning: `"ground edits in tile {tx},{ty} use more ground classes than a tile can draw: {ids}
  are drawn as the nearest class"`; report key `ground_edit_merged` (count of tiles).

- [ ] **Step 1: Failing tests:** `edited_class_takes_a_slot`; `small_edit_does_not_take_a_slot` (one edited cell →
  same palette as without edits, `edit_merged` names it); `five_edited_classes_report`;
  `no_edits_same_palette_as_before`. Existing callers pass an empty map and 0.
- [ ] **Step 2: Implement.**
- [ ] **Step 3: Commit** `feat: edited ground classes get a slot in their tile`.

### Task 5: GUI — ground edits in the session, the brushes

Start by invoking `/frontend-design:frontend-design` for the Ground level's tool settings and selector.

**Files:**
- Modify: `crates/naves/src/gui/edit/mod.rs` (`Snapshot`, `Seen`, `Written`, `adopt`, load/save gain `ground`;
  `Snapshot.ground` comes from `source.ground`)
- Create: `crates/naves/src/gui/edit/ground.rs` (event handlers, status text, radius keys, ring)
- Modify: `crates/naves/src/gui/edit/brush.rs:105,140,188,220`, `crates/naves/src/gui/shortcuts.rs:893`,
  `crates/naves/src/gui/edit/tools.rs:113`: every `is_brush(self.tool)` that serves the terrain brush also requires
  the active level to be `Level::Terrain`
- Modify: `crates/naves/src/gui/levels/ground.rs` (`DEF.tools = GROUND_TOOLS`, `DEF.items`, panel line
  "Edited: N areas, M strokes")
- Modify: `crates/naves-core/src/prefs.rs` (`map.ground_brush: GroundBrushPrefs { radius_m: f64 /* 4.0 */, class: String /* "grass"; "auto" erases */, set_class: bool /* true */, set_edge: bool /* false */, edge_auto: bool /* false */, edge_m: f64 /* 0.0 */ }`)
- Modify: `crates/naves/src/gui/agent_chat.rs` (`Files` `:63` and the adopt path `:617` handle `ground.toml`)
- Test: `crates/naves/src/gui/tests/ground_edit.rs` (new; `mod ground_edit;` in `gui/tests/mod.rs`; style of
  `tests/brush.rs`)

**Interfaces:**
- Consumes: Tasks 1–3.
- Produces: `pub const GROUND_TOOLS: &[ToolDef]`:
  - `ToolId::BRUSH` (key `B`), word "Paint": strokes with the selected class (if `set_class`) and edge (if `set_edge`);
  - `ToolId::SOFTEN` (key `R`, the existing `tool.ground.soften` row, `shortcuts.rs:494`), word "Edge": the same
    brush with `set_class = false`, `set_edge = true` for that stroke (its tests in `tests/shortcuts.rs:91,281` and
    `prefs_window.rs:442` stay valid);
  - `ToolId::AREA` (key `V`), word "Area" (Task 6).
  Shift while dragging: `class = "auto"` and `edge_m = "auto"`. `,` `.` change `ground_brush.radius_m`. Selector items:
  every `SurfaceClass::ALL` (swatch `rgb()`, `name()`) and "Automatic"; picking sets `ground_brush.class`. While
  dragging, the stroke is drawn as an overlay (swept line, as `brush_drag_shapes`); on release the stroke is saved (one
  undo step) and `HeightmapJob::start_surfaces` recomputes the map's ground.

- [ ] **Step 1: Failing tests:** `drag_adds_one_stroke_and_one_undo_step`; `shift_drag_erases`;
  `edge_tool_sets_only_edge`; `radius_keys_change_ground_radius_only`; `terrain_brush_status_not_on_ground_level`;
  `outside_change_to_ground_file_is_noticed`; `agent_ground_change_is_adopted`; `panel_counts_edits`.
- [ ] **Step 2: Implement.** Manual (`gui.md`: Ground level tools; `shortcuts.md`: B, R, V on the Ground level;
  `settings.md`: ground brush); changelog.
- [ ] **Step 3: Commit** `feat: paint the ground cover and the edge hardness on the Ground level`.

### Task 6: GUI — areas, properties, outline

**Files:**
- Modify: `crates/naves/src/gui/edit/ground.rs`, `crates/naves/src/gui/edit/hit.rs` (`Target::GroundArea(u64)`),
  `crates/naves/src/gui/edit/properties.rs`, `crates/naves/src/gui/levels/ground.rs` (`pick`)
- Test: `crates/naves/src/gui/tests/ground_edit.rs`

**Interfaces:**
- Consumes: Task 5. The Area tool reuses the existing ring/rectangle/circle input of the Area tool (clicks, drag,
  Alt+drag) and stores a `GroundArea` with the current class and edge settings.
- Produces: `Target::GroundArea(u64)`. On the Ground level a click first hit-tests ground areas (point in ring, the
  topmost = highest id); a hit selects the area, otherwise the existing class pick runs. Properties: class (selector
  list), edge (off / hard…soft slider 0–32 m / Automatic), Delete; each change one undo step. Outline: while the
  Ground level is active, every area's ring and every stroke's capsule outline are drawn as `OverlayShape`s (quiet
  style; the selected area highlighted).

- [ ] **Step 1: Failing tests:** `area_tool_adds_area`; `click_selects_area_and_shows_properties`;
  `property_change_is_one_undo_step`; `delete_removes_area`; `edits_outlined_on_ground_level_only`;
  `click_outside_areas_reads_class`.
- [ ] **Step 2: Implement**; manual (`gui.md`).
- [ ] **Step 3: Commit** `feat: ground areas on the Ground level`.

### Task 7: MCP tools

**Files:**
- Create: `crates/naves/src/mcp/ground.rs` (JSON of strokes and areas; map points in metres via `Source.frame`, as
  `mcp/terrain.rs`)
- Modify: `crates/naves/src/mcp/mod.rs` (tools next to `terrain_list` `:736`), `crates/naves/src/mcp/host.rs`
  (`edit_ground`, standalone and editor variants as `edit_terrain` `:259`, `:778`; reload of the ground stamp after a
  write, as `:727-740`), `crates/naves/src/mcp/editor.rs` (`GroundOp`, `EditorRequest::EditGround` as `TerrainOp` `:34`,
  `EditTerrain` `:215`), `crates/naves/src/gui/agent.rs:112` (handle `EditGround`), `crates/naves/src/mcp/guide.md`
- Docs: `docs/manual/src/mcp.md`, `docs/manual/src/agent.md`, `CHANGELOG.md`
- Test: `crates/naves/tests/mcp.rs` (tool-name list `:205`, and one test per tool)

**Interfaces:** `ground_list` (rectangle in map metres → `{areas, strokes, more}`), `ground_stroke_add` (`points`
[x, y] map metres, `radius_m` real metres, `class` id / `"auto"` / absent, `edge_m` number / `"auto"` / absent),
`ground_area_add` (`points`, `class`, `edge_m`), `ground_area_change` (by id; fields left out stay), `ground_delete`
(by id). Writes `by = "ai"`; invalid input is refused with the validation error's text; the file is written at once.

- [ ] **Step 1: Failing tests:** one per tool (standalone host), `ground_stroke_add_through_editor` (editor variant),
  `stroke_without_class_or_edge_is_refused`, the tool-name list.
- [ ] **Step 2: Implement**; docs; changelog.
- [ ] **Step 3: Commit** `feat: MCP tools for ground edits`.

### Task 8: Finish (controller)

- [ ] **Step 1:** `make check` → PASS.
- [ ] **Step 2 (asks first):** game check of a tarmac patch and a hard-edged meadow area on Berchtesgaden with
  `tools/ingame-check`; findings into `docs/research/2026-12-11-ground-results.md`.
