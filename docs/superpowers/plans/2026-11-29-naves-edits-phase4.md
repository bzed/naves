<!--
SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>

SPDX-License-Identifier: AGPL-3.0-or-later
-->

# Placed models and replacements (editing phase 4) Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or
> superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.
> Every agent reads `/home/bzed/.claude/skills/linux-basics/SKILL.md` and follows it (at most half the cores:
> `CARGO_BUILD_JOBS=12`, `nice -n 19 ionice -c 3`, `systemd-run --user --scope -p CPUQuota=1200% -p MemoryMax=16G
> -p MemorySwapMax=1G`; no root; no pagers or editors; its own `CARGO_TARGET_DIR` under `/var/tmp`). A UI task starts
> with `/frontend-design:frontend-design` (AGENTS.md) and follows the design notes below.

**Goal:** Place any catalog model by hand (road pieces, junctions, bridges, panels), move, delete and replace the
objects the build generates, and replace a whole built bridge by a (scaled) model, all stored in
`edits/objects.toml` in latitude and longitude, with the old `edits/overrides.toml` migrated; placed pieces and
replaced bridges get their earthwork fitted. Before that, close the open points of phase 3.

**Architecture:** A new `naves_core::edits::objects` module holds the file (parse with limits, save atomically,
operations, migration from `Overrides`). The build resolves it with the project's `MapGeo`: generated-object edits
go through the existing `apply_overrides` (now with a geographic fallback match), bridge replacements match the
built spans (`Generated::spans`, new), placed models are added with their heights, and their fit shapes are applied
as a last terrain pass after `finish`. The GUI's `Snapshot` gains the third file; a new Objects level carries Place,
Rotate and Scale; the MCP server gets the terrain tools phase 3 left out and the object tools of this phase.

**Tech Stack:** Rust 1.99, egui/eframe with the vendored `naves-ui`, `egui_kittest`, `rmcp` (the MCP server as
built), `naves_core::{edits, objects, catalog, conform}`, `naves_export::generate`, `proptest`, `cargo fuzz`,
`tools/ingame-check/` for the game check.

**Spec:** `docs/superpowers/specs/2026-11-27-editing-design.md` (5.1, 5.3, 5.4 "attached", "fit shapes", terrain
stack, 5.6, phase 4), the UI spec `docs/superpowers/specs/2026-11-06-naves-editor-ui.md` section 4 (Objects level
keys: T place, R rotate, Shift+R scale, Ctrl+G duplicate), and `docs/superpowers/specs/2026-11-28-agent-chat-design.md`
(each phase brings its MCP tools; `model_place`, `catalog_search` named there). Phase 3's open points come from its
final review (memory `gui-terrain-and-road-editing`, ledger `/var/tmp/naves-edit3/ledger.md`).

## Global Constraints

- AGPL-3.0-or-later SPDX header on every new file; `make check` passes after every task (fmt, clippy `-D warnings`,
  doc, reuse, deny, test, fuzz, coverage ≥ 85 %, mdbook).
- `edits/objects.toml` is untrusted input: every count, length, number and model path is checked before use; no
  panics, no unchecked indexing, no allocation from a length in the file; `#[expect(..., reason)]`, never `#[allow]`.
- Positions in edit files are `(lat, lon)` WGS84; yaw is degrees clockwise from north, normalised to `0..360`;
  offsets and terrain sizes are **real metres** (heights × `project.scale.height`, sizes × `project.scale.horizontal`).
  A placed model keeps its own game size and scale factor; only its position is projected (spec 5.1).
- An edit outside the map, or one whose object or bridge is gone, is **kept byte for byte** and reported
  (`edit_outside_map` information, `edit_broken` warning, `orphaned_edit` as today); the build never writes or
  deletes an edit file.
- Same input, same output: within a file entries apply in ascending `id` order; `BTreeMap`/`BTreeSet` only; no
  float `==`. The world file's object order is the existing `sorted` order, placed models after generated objects.
- Every GUI edit is `By::User`, every MCP edit `By::Ai`; one GUI gesture is one undo step across all three files.
- Chrome palette and copy rules as in phases 2 and 3 (`theme::tokens`; sentence case, plain verbs, colour never the
  only cue). Map items keep the DayZ look.
- Keys (UI spec 4): Objects level T place, R rotate, Shift+R scale; everywhere G move, X delete, Ctrl+G duplicate.
  No new default key outside the left half of the keyboard.
- Tests are deterministic: no sleeps (poll with `HANG_GUARD`), synthetic data or the existing fixtures, temp dirs,
  fixed proptest seeds with their regression files in the repo; no game data in the repo.
- `docs/manual/src/gui.md`, `project-file.md`, `shortcuts.md`, `cli.md`, `mcp.md` (whichever exists for the MCP
  tools) and `CHANGELOG.md` change in the commit that changes what they describe.

## Designer's calls in this plan (for the maintainer)

1. **The Objects level (7) is built in this phase** with the UI spec's keys, because placing, rotating and scaling
   need T, R and Shift+R, which the Roads level uses for Join and Cut. The catalog models fit Objects and Roads; on
   Roads a picked model puts Place on the rail (as a picked shape puts Area there) and the model turns with
   Alt+wheel or in the properties.
2. **A replacement bridge is scaled so its ports span the built bridge** (`scale = span length / model port
   distance`, uniform), placed at the span's centre on its heading, at the deck height the solve gave. Until the
   game check (Task 7) passes, scales are limited to `0.5..=2.0`; if the check fails, the scale is fixed at 1 and a
   shorter model is centred on the span, as short models are today.
3. **Fit shapes are made by the build, not stored**: a placed road piece (piece, junction, panel) gets a pad under its
   footprint at the ground of its origin, `blend_m` 3; a replaced bridge gets at each port a pad as wide as the deck
   and 6 m long at the deck surface there, `blend_m` 10. Both are `finish` and applied after the `finish` edits
   (spec 5.4 terrain stack). `earthwork = "none"` switches either off. Other models default to `none`.
4. **An edit of a generated object matches by its id first** (same model, within 25 m, as today), **then by the
   nearest generated object of the same model within 25 m**, so an edit survives a changed stretch id after an area
   change (spec 5.3 "geographic fallback").
5. **Migration happens in the GUI only**: the first save of `objects.toml` takes the converted entries of
   `overrides.toml` and renames it `overrides.toml.migrated`. The CLI build reads both and never writes; for the same
   object id `objects.toml` wins.
6. **User shapes are not attached by hand in this phase**: the "attached" link is used by the fit shapes; a way's,
   model's or bridge's own switch ("Shape the ground to fit") turns its fit on or off.

## Review Focus

1. **A hostile model path** in `objects.toml` (absolute, drive letter, `..`, backslashes, empty, over 256 bytes,
   control characters): parse refuses it with the entry's id in the message; nothing is ever opened by that path.
   Test in Task 3 (`model_paths_are_checked`).
2. **The bridge a replacement was made for is gone** (the OSM bridge was removed, or the area moved it more than 25 m):
   `edit_broken` names the entry, the original bridge is built, the file is unchanged byte for byte. Test in Task 5
   (`a_replacement_without_its_bridge_is_kept`).
3. **Both `overrides.toml` and `objects.toml`** (half-migrated, or an old file restored): the build applies both,
   `objects.toml` wins for the same object id, nothing is applied twice; the GUI migrates only what `objects.toml`
   lacks. Test in Task 4 (`objects_win_over_old_overrides`, `migration_takes_only_what_is_missing`).
4. **Deleting a placed model with a fit shape, then undo**, and a save that fails at the third file: all three files
   as before. Test in Task 8 (`undo_restores_three_files`, `a_failed_third_save_restores_the_others`).
5. **A placed model outside the map** after the area moved: kept, reported `edit_outside_map`, not in the world
   file, no fit shape. Test in Task 5 (`a_model_outside_the_map_is_kept_and_not_built`).

## Design notes (frontend-design pass)

**Subject:** the same editor; placing things must feel like the road tools: pick in the list, click on the map.
No new loud element; the stack stays the one.

**On the map:** a placed model is its footprint outline (the catalog footprint the list's thumbnail draws), 1.5 px
`ink`, with a short `ink` tick from its centre towards its heading; a generated object that was edited (moved,
replaced) carries the same end-tick mark as an edited way; a deleted generated object leaves a dashed `ink-quiet`
outline where it was, so "what did I take away" stays visible. Selected: `active` 2 px with one square 7 px handle at
the origin. The Place ghost is a dotted `ink` footprint at the pointer. A replaced bridge: its span outline `active`
dashed while selected, plain otherwise with the end ticks. No fills, no new colours.

**Status line:** "Place: click to place {name}. Alt+wheel turns it ({yaw}°)." / "Rotate: drag around the object."
/ "Scale: drag away from the object to grow it, towards it to shrink." With a built bridge selected: "Pick a bridge in the list to
replace this one."

**Properties of a placed model:** name, model path in `ink-quiet` small, Yaw (°), Scale, Height ("On the ground" /
"Above the ground by" with metres), "Shape the ground to fit" (road pieces on by default), "Delete". Of a generated
object: "Built by the road stretch {id}", Move/Delete hints, "Replace with the picked model" (enabled when a model is
picked), "Reset" when edited. Of a bridge span: kind and length ("Concrete panels, 42 m"), "Replaced by {model}" when it is, Scale, Height offset, "Shape the ground to fit", "Reset".

## File structure

| File | Responsibility |
|---|---|
| `crates/naves-core/src/edits/objects.rs` | `edits/objects.toml`: types, parse, limits, load, save, operations, migration |
| `crates/naves-core/src/edits/terrain.rs` | `Attached::{Model, Bridge}` |
| `crates/naves-core/src/objects.rs` | geographic fallback in `apply_overrides` |
| `crates/naves-core/src/catalog.rs` | `PieceCatalog::footprint`, `is_road_part` |
| `crates/naves-core/src/conform.rs`, `validate.rs` | lots over held ground (open point) |
| `crates/naves-export/src/generate.rs` | `Generated::spans`, applying `objects.toml`, fit shapes, heights |
| `crates/naves-export/src/build.rs` | `report.json` `objects` counts, progress line |
| `crates/naves/src/gui/edit/mod.rs` | `Snapshot::objects`, three-file store |
| `crates/naves/src/gui/levels/objects.rs` | the Objects level |
| `crates/naves/src/gui/edit/place.rs` | Place, Rotate, Scale, Duplicate, placed-model overlay and properties |
| `crates/naves/src/gui/edit/built.rs` | selecting and editing generated objects and bridge spans |
| `crates/naves/src/mcp/terrain.rs`, `mcp/objects.rs` | MCP tools |
| `fuzz/fuzz_targets/object_edits_parse.rs` | fuzz target and corpus seeds |

---

### Task 1: Phase 3 open points in the GUI (V and C, checkbox edges, surfaces in the preview, a flaky test)

**Files:**
- Modify: `crates/naves/src/gui/edit/earthwork.rs`, `crates/naves/src/gui/shortcuts.rs`, `crates/naves/src/gui/mod.rs`
  (`poll_preview`), `crates/naves/src/gui/worker.rs` (`TerrainPreviewJob`), `crates/naves/src/gui/theme.rs`, the
  checkbox call sites in `stack.rs` and `edit/properties.rs`, `CHANGELOG.md`, `docs/manual/src/shortcuts.md`
- Test: `crates/naves/src/gui/tests/{earthwork,theme,terrain,edit}.rs`

**Interfaces:**
- Produces: `theme::checkbox(ui: &mut egui::Ui, value: &mut bool, text: impl Into<egui::WidgetText>) -> egui::Response`
  — draws a checkbox with a 1 px `INK_QUIET` box edge in a scoped style; the global dark visuals lose the
  `inactive`/`hovered` `bg_stroke` added in phase 3.

- [ ] **Step 1: Write the failing tests**
  - `v_with_no_shape_picks_the_last_area_shape`: on Terrain, nothing picked, V → the picked item is `earthwork.pad`
    and the tool Area; after drawing a mound, Select, V → `earthwork.mound`. Same for C on Terrain, Ground and
    Project with `earthwork.ditch` as the default; on Roads C stays the road Line (no shape picked).
  - `buttons_have_no_edge_on_dark`: `apply_theme(Dark)` → `widgets.inactive.bg_stroke.width == 0.0`; and
    `stack_checkboxes_are_readable_on_dark` (phase 3) still passes through `theme::checkbox`.
  - `a_terrain_preview_paints_the_ground_again`: a pad raised 30 m on the synthetic project whose surfaces depend on
    height or slope (use the fixture's ground rules) → after polling, `MapData::surfaces` differs from before in the
    pad's cells.
  - `a_click_in_select_picks_the_source_way` passes 50 runs in a row under `cargo llvm-cov` (loop in the test command,
    not in the test). Find the race first with `superpowers:systematic-debugging`; the fix waits on state with
    `HANG_GUARD`, never with a sleep.
- [ ] **Step 2: Run** `cargo test -p naves --bin naves gui::tests::earthwork gui::tests::theme gui::tests::terrain`:
  the new tests FAIL.
- [ ] **Step 3: Implement.** `Action::Tool(AREA)`/`Tool(LINE)` with no shape picked, on a level without its own tool
  of that id, pick the last shape of that geometry (kept per geometry, not saved) or the default. The preview job
  returns `(heightmap, surfaces)` with `project_surfaces` on the new heights.
- [ ] **Step 4: Run**: PASS. **Step 5:** CHANGELOG, Fixed: "V and C pick an earthwork shape when none is picked.
  Buttons and fields have no edge in the dark theme; checkboxes keep theirs. The ground colours follow a terrain
  edit at once." `shortcuts.md`: V and C on levels without their own Line.
- [ ] **Step 6: Commit** `fix: V and C pick a shape, checkbox edges only, the preview repaints the ground`.

### Task 2: Phase 3 open point: a lot over hand-shaped ground is reported

**Files:**
- Modify: `crates/naves-core/src/conform.rs` (`record_held`), `crates/naves-core/src/validate.rs`, `CHANGELOG.md`
- Test: `crates/naves-core/tests/conform.rs`, `crates/naves-core/tests/validate.rs`

**Interfaces:**
- Produces: `RoadConflict { .., pub held: bool, pub lot: bool }` (`lot` true when the side that lost to held ground is
  an area patch). Message: "A lot meets ground you shaped by hand {d:.1} m away from its height here".

- [ ] **Step 1: Write the failing tests**
  - `a_lot_over_held_ground_is_a_conflict`: an area patch 2 m above a held block it covers → one conflict with
    `held && lot`, difference ≈ 2 m; the held vertices keep `base`.
  - `nothing_held_is_conform_areas` and the whole conform file stay green unchanged.
  - validate: the message above for `held && lot`; `held && !lot` keeps the phase 3 road message.
- [ ] **Step 2: Run** `cargo test -p naves-core --test conform --test validate`: FAIL.
- [ ] **Step 3: Implement.** `record_held` also counts candidates with `owner >= area_start` inside their patch;
  `lot` is set from the owner's range. Every other `RoadConflict` gets `lot: false`.
- [ ] **Step 4: Run**: PASS. **Step 5:** CHANGELOG, Fixed: "A car park or other lot over ground you shaped by hand is
  reported."
- [ ] **Step 6: Commit** `fix: a lot over hand-shaped ground is a road_conflict`.

### Task 3: `edits/objects.toml`: the file and its operations

**Files:**
- Create: `crates/naves-core/src/edits/objects.rs`, `fuzz/fuzz_targets/object_edits_parse.rs`,
  `fuzz/corpus/object_edits_parse/{valid,…}` (hand-made seeds only, 4–8 files)
- Modify: `crates/naves-core/src/edits.rs` (module, re-exports), `crates/naves-core/src/edits/terrain.rs`
  (`Attached`), `fuzz/Cargo.toml`, `crates/naves-core/tests/fuzz_seeds.rs`, `docs/manual/src/project-file.md`,
  `CHANGELOG.md`
- Test: `crates/naves-core/tests/object_edits.rs`, `crates/naves-core/tests/terrain_edits.rs`

**Interfaces:**
- Produces (all `pub`, serde, `deny_unknown_fields`, `Debug, Clone, PartialEq`):
  - `enum HeightMode { Ground, Offset(f64) }`, serde `"ground"` / `{ offset = 1.5 }`;
  - `enum Earthwork { Fit, None }` (`"fit"`, `"none"`);
  - `struct PlacedModel { id: u64, model: String, at: (f64, f64), yaw_deg: f64, scale: f64 (default 1), height:
    HeightMode (default Ground), earthwork: Option<Earthwork> (absent = the default of its kind), by: By }`;
  - `enum ObjectAction { Moved { at: (f64, f64), yaw_deg: f64 }, Deleted, Replaced { model: String } }`, serde
    `tag = "kind"`, snake case;
  - `struct ObjectEdit { id: u64, object: ObjectId, generated_model: String, generated_at: (f64, f64),
    generated_yaw_deg: f64, edit: ObjectAction, by: By }`;
  - `struct BridgeReplacement { id: u64, at: (f64, f64), ways: Vec<ElementId>, model: String, scale: Option<f64>,
    yaw_deg: Option<f64>, offset_m: f64 (default 0), earthwork: Earthwork (default Fit), by: By }`;
  - `struct ObjectEdits { format: u32 (1), next_id: u64 (1), models: Vec<PlacedModel>, objects: Vec<ObjectEdit>,
    bridges: Vec<BridgeReplacement> }`, TOML arrays `[[model]]`, `[[object]]`, `[[bridge]]`; `parse`, `validate`,
    `load(project_dir)`, `save(project_dir)` like `TerrainEdits`; `NewModel`, `NewObjectEdit`, `NewBridge` without id;
  - operations, each validating first and leaving the set unchanged on error: `add_model(NewModel) -> u64`,
    `replace_model(id, NewModel)`, `set_object_edit(NewObjectEdit) -> u64` (one entry per `object` id: an existing
    one is replaced and keeps its id), `set_bridge(NewBridge) -> u64` (one entry per span: an existing entry within
    1 m of `at` with an overlapping `ways` is replaced, keeps its id), `delete(id)`, `reset_object(&ObjectId) ->
    bool`;
  - `Attached::Model(u64)` and `Attached::Bridge(u64)` in `edits/terrain.rs` (serde `{ model = 3 }`,
    `{ bridge = 4 }`); `TerrainEdits::delete_attached_to(&Attached) -> usize` (the old `delete_attached(way)` calls it);
  - limits: `MAX_MODELS = 20_000`, `MAX_OBJECT_EDITS = 20_000`, `MAX_BRIDGES = 2_000`, `MAX_BRIDGE_WAYS = 16`; model
    path: 1..=256 bytes, ASCII printable, relative, `/` or `\` separators allowed but no empty component, no `..`, no
    drive letter (one checker for every model field, reused by `Overrides::validate`); `scale` 0.1..=10 for models,
    0.5..=2.0 for bridges; `yaw_deg` finite, stored normalised to `0..360` by the operations, parse accepts
    `-360..=720`; `offset` −100..=100; positions through `check_position`; ids unique across the three arrays and
    below `next_id`.

- [ ] **Step 1: Write the failing tests** (`object_edits.rs`)
  - `an_object_file_round_trips` (one entry of each kind, each `ObjectAction`, each `HeightMode`).
  - `a_missing_file_is_no_edits`.
  - `model_paths_are_checked`: `/abs.p3d`, `C:\x.p3d`, `a/../b.p3d`, `a//b.p3d`, `""`, 257 bytes, `"a\u{7}.p3d"` →
    `Invalid` naming the entry's id.
  - `limits_are_enforced`: scale 0.05, bridge scale 3, 17 ways, a NaN in `at`, `next_id` not above an id.
  - `one_edit_per_object`: `set_object_edit` twice for the same object → one entry, first id kept, second action.
  - `one_replacement_per_bridge`: `set_bridge` twice at points 0.5 m apart with a shared way → one entry.
  - `yaw_is_normalised`: `add_model` with `yaw_deg = -90` stores 270.
  - `ops_leave_the_set_unchanged_on_error`.
  - terrain: `attached_to_a_model_round_trips`, `deleting_a_model_deletes_its_shapes` (`delete_attached_to`).
  - fuzz seed test `object_edits_parse_seeds`.
- [ ] **Step 2: Run** `cargo test -p naves-core --test object_edits --test terrain_edits --test fuzz_seeds`: FAIL.
- [ ] **Step 3: Implement** as specified, modelled on `edits/terrain.rs`; the fuzz target parses the input as UTF-8.
- [ ] **Step 4: Run**: PASS; `cargo +nightly fuzz run object_edits_parse -- -max_total_time=10` finds nothing
  (its run corpus goes to a temp dir, never into `fuzz/corpus/`).
- [ ] **Step 5: Docs.** `project-file.md`: "edits/objects.toml" with one example of each array and the table of
  fields and limits. CHANGELOG, Added: "`edits/objects.toml`: placed models, edits of generated objects and bridge
  replacements, in latitude and longitude."
- [ ] **Step 6: Commit** `feat: edits/objects.toml, placed models and replacements`.

### Task 4: Generated-object edits from `objects.toml`, the geographic fallback, and the migration

**Files:**
- Modify: `crates/naves-core/src/edits/objects.rs` (conversion), `crates/naves-core/src/objects.rs`
  (`apply_overrides`), `crates/naves-export/src/generate.rs` (read both files), `docs/manual/src/project-file.md`
  (overrides section: replaced by objects.toml, migration), `CHANGELOG.md`
- Test: `crates/naves-core/tests/objects.rs` (the existing overrides tests), `crates/naves-core/tests/object_edits.rs`,
  `crates/naves-export/tests/edits.rs`

**Interfaces:**
- Consumes: Task 3.
- Produces:
  - `ObjectEdits::to_overrides(&self, frame: &MapGeo) -> (Overrides, Vec<(u64, (f64, f64))>)`: the `objects` entries
    in map metres (yaw degrees → radians), and the ids that cannot be projected with their `(lat, lon)`.
  - `ObjectEdits::from_overrides(old: &Overrides, frame: &MapGeo) -> Result<Vec<NewObjectEdit>, EditsError>`
    (`By::User`) and `ObjectEdits::migrate(&mut self, old: &Overrides, frame: &MapGeo) -> Result<usize, EditsError>`:
    adds only entries whose `object` id this set lacks; returns how many.
  - `apply_overrides` matches an edit by id (same model, ≤ 25 m) first, else the nearest unmatched generated object of
    the same model within 25 m of `generated_at`; a generated object takes at most one edit.
  - `generate_from` reads `objects.toml` (via `Source`, new field `objects: ObjectEdits`, loaded by `read_source`)
    and `overrides.toml`; the merged `Overrides` is `old` entries whose id `objects.toml` does not have, then the
    `objects.toml` entries.

- [ ] **Step 1: Write the failing tests**
  - `an_edit_follows_its_object_by_place`: a `Moved` edit whose id no longer exists, the same model 3 m from
    `generated_at` under another id → applied to that object, no orphan.
  - `a_fallback_takes_one_object_once`: two edits, one object near both → one applied, the other orphaned.
  - `objects_win_over_old_overrides`: both files edit `road/1:1-2/0` → the `objects.toml` action is applied, once.
  - `migration_takes_only_what_is_missing`: `migrate` with an old file of 3 entries, one already present → 2 added,
    positions round-trip to within 0.01 m through `to_overrides`.
  - `a_build_with_only_overrides_is_unchanged`: the existing overrides build tests pass unchanged.
- [ ] **Step 2: Run** the named tests: FAIL.
- [ ] **Step 3: Implement** as specified.
- [ ] **Step 4: Run**: PASS. **Step 5:** Docs as listed; CHANGELOG, Changed: "Edits of generated objects live in
  `edits/objects.toml` in latitude and longitude and follow their object by place when its name changed;
  `edits/overrides.toml` is still read and is moved over by the editor."
- [ ] **Step 6: Commit** `feat: object edits from objects.toml, matched by name then by place, overrides migrated`.

### Task 5: Placed models and bridge replacements in the build

**Files:**
- Modify: `crates/naves-export/src/generate.rs` (`Generated::spans`, `built_spans`, applying models and bridges,
  `object_heights`), `crates/naves-core/src/catalog.rs` (`footprint`, `is_road_part`), `crates/naves-core/src/validate.rs`
  (findings), `crates/naves-export/src/build.rs` (counts), `crates/naves/src/mcp/mod.rs` (build result text),
  `crates/naves/src/gui/levels/roads.rs` (`model_item` uses `footprint`), `docs/manual/src/{project-file,cli}.md`,
  `CHANGELOG.md`
- Test: `crates/naves-export/tests/edits.rs` (or a new `tests/objects_build.rs` reusing its fixture), `crates/naves-core/tests/catalog.rs`

**Interfaces:**
- Consumes: Tasks 3–4.
- Produces:
  - `pub struct BuiltSpan { pub id: String /* its stretch */, pub ways: Vec<i64>, pub at: (f64, f64), pub heading: f64,
    pub length: f64, pub deck: f64 /* deck level at `at`, map metres */, pub width: f64, pub ports: [(f64, f64); 2],
    pub objects: Vec<ObjectId>, pub kind: String /* "Concrete panels", "bridge_wood2", … */ }`;
    `Generated::spans: Vec<BuiltSpan>` — every run of `PlacedKind::Bridge` roads, whichever stage made it (OSM
    bridges and dip bridges); `ways` parsed from the stretch ids by one helper next to where they are made.
  - `PieceCatalog::footprint(&self, model: &str) -> Option<Vec<(f64, f64)>>` (the outline `model_item` draws today,
    moved here) and `is_road_part(&self, model: &str) -> bool` (piece, junction or panel).
  - `Generated::objects_report: ObjectsReport { placed, replaced_bridges, outside: Vec<u64>, broken: Vec<u64> }`;
    findings `edit_outside_map` "Placed model {id} lies outside the map" / "Bridge replacement {id} lies outside the
    map" and `edit_broken` "Bridge replacement {id} finds no bridge within 25 m"; `report.json` `edits` gets
    `models_placed`, `bridges_replaced`, `objects_broken`, `objects_outside`.
  - Rules: a bridge replacement matches the span whose centre is nearest to `at` within 25 m, a span sharing a way
    first; the span's generated objects are removed; the model is placed at the span centre, yaw `yaw_deg` or the
    span heading, scale `scale` or `length / port distance` for a catalog bridge (1 for others), clamped to
    `0.5..=2.0`; height `bridge_object_height(deck + offset_m·scale.height, model, scale)` for a catalog bridge, else
    `deck + offset_m·scale.height`. A placed model: position `to_map(at)`, yaw radians from `yaw_deg`, height the
    final terrain at its origin (`Ground`) plus `offset·scale.height`; road parts are draped as generated pieces are.
    Placed models come after generated objects in the world file, by id.

- [ ] **Step 1: Write the failing tests** (fixture project with a bridge and a fake toolchain, as the bridge tests
  already do)
  - `a_placed_model_is_in_the_world`: one model at a known point → `objects` contains it with `id: None`, the yaw and
    the height of the terrain there; with `offset = 2` and `scale.height = 0.5` → ground + 1.0.
  - `a_bridge_replacement_takes_the_whole_span`: replacing the fixture's bridge → none of the span's generated objects
    remain, one object of the new model at the span centre, scale = span length / port distance (within 1e-6).
  - `a_replacement_without_its_bridge_is_kept`: `at` 40 m off → `edit_broken`, the original bridge built,
    `objects.toml` bytes unchanged.
  - `a_model_outside_the_map_is_kept_and_not_built` (Review Focus 5).
  - `dip_bridges_are_spans`: the dip fixture's plate bridge is in `spans` with its ways.
  - `the_report_counts_object_edits`.
  - catalog: `the_footprint_is_the_selector_outline`.
- [ ] **Step 2: Run** the named tests: FAIL.
- [ ] **Step 3: Implement** as specified.
- [ ] **Step 4: Run**: PASS; `make test` green.
- [ ] **Step 5: Docs** (`project-file.md`: how models and bridges are placed; `cli.md`: report fields); CHANGELOG,
  Added: "Builds place the models of `edits/objects.toml` and replace whole bridges by a model scaled to the span."
- [ ] **Step 6: Commit** `feat: builds place models and replace bridges from objects.toml`.

### Task 6: Fit shapes for placed road parts and replaced bridges

**Files:**
- Modify: `crates/naves-export/src/generate.rs` (fit pass), `crates/naves-core/src/edits/shape.rs` (if a helper is
  needed to apply map-metre shapes), `docs/manual/src/project-file.md`, `CHANGELOG.md`
- Test: `crates/naves-export/tests/edits.rs` (or `objects_build.rs`)

**Interfaces:**
- Consumes: Task 5 (`BuiltSpan`, `footprint`, `is_road_part`), `apply_terrain_edits` (phase 3).
- Produces: `fn fit_shapes(models: &[(u64, &PlacedModel, (f64, f64) /* map */)], bridges: &[(u64, &BridgeReplacement, &BuiltSpan)],
  catalog: Option<&PieceCatalog>, frame: &MapGeo, heightmap: &Heightmap) -> TerrainEdits` (private to generate.rs):
  shapes in `lat/lon`, `stage = Finish`, `attached = Some(Attached::Model(id))` or `Bridge(id)`, ids from 1 in the
  order of the entries; applied with `apply_terrain_edits(.., Stage::Finish, ..)` after the user's `finish` pass and
  before objects get their heights. Sizes are converted back to real metres (divide by `scale.horizontal`) so that
  `apply_terrain_edits` scales them once. Values per designer's call 3.

- [ ] **Step 1: Write the failing tests**
  - `a_placed_piece_flattens_its_footprint`: a road piece on a 10 % slope → the heights inside its footprint within
    0.05 m of the ground at its origin; outside `footprint + 3 m` unchanged.
  - `earthwork_none_leaves_the_ground`: the same with `earthwork = "none"` → heightmap equals the run without the model.
  - `a_replaced_bridge_meets_the_ground_at_its_ports`: the terrain at each port within 0.1 m of the deck surface
    there.
  - `other_models_have_no_fit`: a non-road model (any path the catalog does not know) → heightmap unchanged.
- [ ] **Step 2: Run**: FAIL. **Step 3: Implement.** **Step 4: Run**: PASS.
- [ ] **Step 5: Docs**: `project-file.md` "Earthwork of placed models"; CHANGELOG, Added: "Placed road pieces and
  replaced bridges get the ground shaped to them (switch off with `earthwork = \"none\"`)."
- [ ] **Step 6: Commit** `feat: placed road parts and replaced bridges get fitted earthwork`.

### Task 7: Game check: a scaled bridge model and placed pieces

**Files:** none new in the repo, except fixes (own `fix:` commits) and the scale range in `edits/objects.rs` and the
manual if the check says so. Notes go to `/var/tmp/naves-edit4/game/notes.md`.

- [ ] **Step 1:** On a `/var/tmp` copy of the working example (Berchtesgaden, 2048, 1:2; source
  `/var/tmp/naves-lots/game2/map`, `dem`/`osm` symlinks kept, `secrets/` not copied into any log), write
  `objects.toml` with: one OSM bridge replaced by `bridge_wood2` (or another catalog bridge) at its computed scale
  (between 1.2 and 1.8), the same bridge kind on a second span at scale 0.6, three placed road pieces with fit on a
  slope, one panel. `naves build` with `MemoryMax=24G`.
- [ ] **Step 2:** Follow AGENTS.md "Testing a built map in the game" and `tools/ingame-check/` (road-sites list with
  the two bridges and the pieces): headless client, own server tree and ports, symlink in the install removed after,
  never change the client's settings. Check per site: walk across, drive across (a vehicle from the test server),
  no falling through, no invisible wall, screenshots; the server's navmesh/AI log has no error for the model.
- [ ] **Step 3: Rule.** Pass → the range stays `0.5..=2.0`. Fail at some scale → narrow the range to what passed
  (Task 3's limit and the manual) in a `fix:` commit; fail at every scale ≠ 1 → fix scale 1 and centre the model
  (designer's call 2), with a test.
- [ ] **Step 4:** The notes file has the sites, scales, results and screenshot paths.

### Task 8: The edit session holds three files

**Files:**
- Modify: `crates/naves/src/gui/edit/mod.rs` (`Snapshot`, `store`, outside-change check), `crates/naves/src/gui/mod.rs`
  (`edit_objects`, deletes that cascade), `crates/naves/src/mcp/host.rs`/`editor.rs` (the snapshot op signature
  where the MCP host calls it), `CHANGELOG.md`
- Test: `crates/naves/src/gui/tests/edit.rs`, new `crates/naves/src/gui/tests/objects.rs`

**Interfaces:**
- Consumes: Task 3, `Source::objects` (Task 4).
- Produces: `Snapshot { ways, terrain, objects: ObjectEdits }`; `store` saves changed files in the order ways,
  terrain, objects and writes back every earlier one if a later save fails; `keeping_ids` covers `objects.next_id`;
  the fingerprint check covers `objects.toml`; `NavesApp::edit_objects(op: impl FnOnce(&mut ObjectEdits, &Source) ->
  Result<T, EditsError>) -> Result<T, String>`; the first save of `objects` in a session whose project has an
  un-migrated `overrides.toml` runs `ObjectEdits::migrate` in the same step and renames the old file after the save
  (`overrides.toml.migrated`; an existing `.migrated` is not overwritten: the new name gets `.1`, `.2`…).
  Deleting a placed model or a bridge replacement also runs `terrain.delete_attached_to` in the same step.

- [ ] **Step 1: Write the failing tests**
  - `undo_restores_three_files`: place a model, add a shape attached to it by hand through `edit_snapshot`, delete the
    model → shape gone; Ctrl+Z → both back byte for byte.
  - `a_failed_third_save_restores_the_others`: make `objects.toml` a directory; an edit of all three files → error,
    `ways.toml` and `terrain.toml` as before.
  - `the_first_object_edit_migrates_overrides`: a project with `overrides.toml` of two entries → after one placed
    model, `objects.toml` has the two converted entries and the model, `overrides.toml.migrated` exists, the build's
    objects are those of before plus the model.
  - `an_outside_change_to_objects_is_not_overwritten`.
  - existing edit and agent tests stay green.
- [ ] **Step 2: Run** `cargo test -p naves --bin naves gui::tests::edit gui::tests::objects gui::tests::agent`: FAIL.
- [ ] **Step 3: Implement** as specified.
- [ ] **Step 4: Run**: PASS. **Step 5:** CHANGELOG, Changed: "The editor moves `edits/overrides.toml` into
  `edits/objects.toml` the first time you change an object; the old file is kept as `overrides.toml.migrated`."
- [ ] **Step 6: Commit** `feat: the edit session holds the object edits too`.

### Task 9: The Objects level: place, move, rotate, scale, duplicate, delete (frontend-design first)

**Files:**
- Create: `crates/naves/src/gui/levels/objects.rs`, `crates/naves/src/gui/edit/place.rs`
- Modify: `crates/naves/src/gui/levels/mod.rs` (`BUILT`), `crates/naves/src/gui/levels/roads.rs` (models fit
  `[Objects, Roads]`, `default_tool` ADD), `crates/naves/src/gui/edit/{overlay,hit,properties}.rs`,
  `crates/naves/src/gui/viewport/map.rs` (footprint, ghost), `crates/naves/src/gui/shortcuts.rs` (T, R, Shift+R on
  Objects; `Duplicate` built), `crates/naves/src/gui/mod.rs` (route, selection, `Target::Model(u64)`),
  `docs/manual/src/{gui,shortcuts}.md`, `CHANGELOG.md`
- Test: `crates/naves/src/gui/tests/place.rs`

**Interfaces:**
- Consumes: `edit_objects` (Task 8), `PieceCatalog::footprint` (Task 5), `ObjectEdits::{add_model, replace_model,
  delete}`.
- Produces: `levels::objects::DEF` with tools ADD (T, "Place"), ROTATE (R), SCALE (Shift+R); `pub const PLACE_TOOLS:
  &[ToolDef]` (Place alone) consulted by `route`/`status_text`/the rail when the picked item is a model on a level
  that is not Objects; `Target::Model(u64)`; `pub fn model_properties(ui, model: &PlacedModel, name: &str, is_road_part:
  bool) -> Option<ModelChange>` with `ModelChange::{Yaw(f64), Scale(f64), Height(HeightMode), Earthwork(Earthwork),
  Delete}` (one edit each, one drag one edit, every widget `.labelled_by`); `NavesApp::place_yaw: f64` (degrees, not
  saved). Place: a click places the picked model at the pointer with `place_yaw` and stays in Place; Alt+wheel turns
  `place_yaw` by 15° (Shift+Alt by 1°). Rotate: press on the selected model, drag around its origin, release → one
  edit, angle snapped to 1°. Scale: drag ratio of the distance to the origin, clamped to the model limits, one edit.
  Ctrl+G duplicates the selected placed model 5 map metres east, selects the copy. G moves it (one edit). X deletes it
  and its attached shapes (Task 8).

- [ ] **Step 1: Write the failing tests**
  - `objects_level_has_its_tools`: key 7 → the rail shows Select, Place, Rotate, Scale; F1 sheet lists T, R, Shift+R.
  - `picking_a_model_switches_to_place`: on Objects; on Roads the rail gains Place and T stays Join.
  - `a_click_places_one_model`: `objects.toml` has the model at the pointer's lat/lon (back-projects within 0.01 m),
    `yaw_deg` = `place_yaw`; one Ctrl+Z removes it.
  - `alt_wheel_turns_the_ghost`; `rotate_drags_one_edit`; `scale_drags_one_edit_and_clamps`.
  - `ctrl_g_duplicates`; `g_moves_a_placed_model`; `x_deletes_a_placed_model`.
  - `a_placed_model_is_drawn_as_its_footprint`: the overlay has its outline and the heading tick; selected → `active`.
  - `the_model_properties_have_names` (every widget `get_by_label`).
  - `the_manual_lists_every_shortcut` stays green.
- [ ] **Step 2: Run** `cargo test -p naves --bin naves gui::tests::place`: FAIL.
- [ ] **Step 3: Implement** as specified and per the design notes.
- [ ] **Step 4: Run**: PASS. **Step 5: Docs** (`gui.md` "Placing models", `shortcuts.md` Objects level); CHANGELOG,
  Added: "The Objects level: place any catalog model, move, turn, scale, duplicate and delete it."
- [ ] **Step 6: Commit** `feat: the Objects level places, turns and scales models`.

### Task 10: Generated objects and bridges in the GUI (frontend-design first)

**Files:**
- Create: `crates/naves/src/gui/edit/built.rs`
- Modify: `crates/naves/src/gui/mod.rs` (picking on Objects and Roads), `crates/naves/src/gui/edit/{hit,overlay,properties}.rs`,
  `crates/naves/src/gui/viewport/map.rs`, `docs/manual/src/gui.md`, `CHANGELOG.md`
- Test: `crates/naves/src/gui/tests/built.rs`

**Interfaces:**
- Consumes: the last build's `Generated` (`objects`, `spans`), `edit_objects`, `ObjectEdits::{set_object_edit,
  reset_object, set_bridge, delete}`.
- Produces: `Target::Built(ObjectId)` and `Target::Span(String)`; on the Objects level a click picks placed models
  first, then generated objects of the last build (within the hit tolerance of their footprint); on the Roads level an
  Alt+click on a bridge picks its span (a plain click still picks the source way). `pub fn built_properties(ui,
  object: &GeneratedObject, edit: Option<&ObjectEdit>, picked_model: Option<&str>) -> Option<BuiltChange>` with
  `BuiltChange::{ReplaceWith(String), Delete, Reset}`; `pub fn span_properties(ui, span: &BuiltSpan, replacement:
  Option<&BridgeReplacement>) -> Option<SpanChange>` with `SpanChange::{Scale(Option<f64>), Offset(f64), Earthwork(Earthwork), Reset}`. G on a selected generated object stores `Moved`, X
  stores `Deleted`, both with the object's id, model, position and yaw at the time (lat/lon, degrees).

  Picking a bridge model in the list while a span is selected replaces it at once (one edit, spec 5.6); picking
  another bridge model replaces the replacement.

- [ ] **Step 1: Write the failing tests** (a `Generated` from the fixture project, as the roads tests use)
  - `a_click_on_objects_picks_a_built_piece`; `g_moves_a_built_piece` (one `[[object]]` with `Moved`);
    `x_deletes_a_built_piece` and the overlay keeps its dashed outline; `reset_removes_the_edit`.
  - `picking_a_model_with_a_piece_selected_offers_replace`: Replace → `Replaced { model }`.
  - `alt_click_on_a_bridge_selects_its_span`; `picking_a_bridge_replaces_the_selected_span` (one `[[bridge]]` with the
    span's centre and ways); `span_scale_and_offset_are_one_edit_each`; `span_reset`.
  - every new property widget has an accessible name.
- [ ] **Step 2: Run** `cargo test -p naves --bin naves gui::tests::built`: FAIL.
- [ ] **Step 3: Implement** as specified and per the design notes.
- [ ] **Step 4: Run**: PASS. **Step 5: Docs** (`gui.md` "Changing what the build made", "Replacing a bridge");
  CHANGELOG, Added: "Generated objects can be moved, deleted and replaced on the Objects level; a bridge is replaced
  as a whole from the Roads level (Alt+click)."
- [ ] **Step 6: Commit** `feat: move, delete and replace generated objects and bridges in the editor`.

### Task 11: MCP tools for terrain and objects

**Files:**
- Create: `crates/naves/src/mcp/terrain.rs`, `crates/naves/src/mcp/objects.rs`
- Modify: `crates/naves/src/mcp/{mod,host,editor}.rs` (`edit_terrain`, `edit_objects` host methods next to
  `edit_ways`; the standalone host loads and saves the file, the editor host goes through `edit_snapshot`), the
  MCP instructions text, the MCP manual page, `CHANGELOG.md`
- Test: `crates/naves/tests/mcp.rs` (or where the road tools are tested), `crates/naves/src/gui/tests/agent.rs`

**Interfaces:**
- Consumes: `Host::edit_ways` pattern, `TerrainEdits` ops, `ObjectEdits` ops, the catalog.
- Produces tools (positions `[x, y]` in map metres like the road tools; sizes and heights in real metres; every edit
  `By::Ai`; each returns the entry as the list tool shows it):
  `terrain_list { rect }`, `terrain_shape_add { kind, points, width_m?, target?, from?, to?, height_m?, blend_m?,
  stage? }`, `terrain_shape_change { id, … }`, `terrain_stroke_add { tool, points, radius_m, strength, stage? }`,
  `terrain_delete { id }`; `objects_list { rect }` (placed models, object edits, bridge replacements, and the built
  spans of the last build with their centre and ways), `model_place { model, point, yaw_deg?, scale?, height? }`,
  `model_change { id, … }`, `object_edit { object, action }`, `bridge_replace { span, model, scale?, offset_m? }`,
  `object_delete { id }`, `catalog_search { query, limit (≤ 50) }` (catalog models whose path or group contains every
  word, with size and footprint). Limits and refusals are those of the edit files; errors say which entry and why.

- [ ] **Step 1: Write the failing tests**
  - `an_agent_adds_a_pad_and_lists_it`; `an_agent_stroke_is_ai`; `terrain_delete_removes_one`.
  - `an_agent_places_a_model_found_by_search`: `catalog_search { query: "asf1 6" }` → a path; `model_place` with it →
    `objects.toml` has it with `by = "ai"`.
  - `an_agent_replaces_a_bridge_by_its_span`.
  - in the editor (`tests/agent.rs`): `an_agent_object_edit_is_one_undo_step` and shows on the map at once.
  - a bad model path → the tool's error names the problem, nothing saved.
- [ ] **Step 2: Run** the MCP tests: FAIL. **Step 3: Implement.** **Step 4: Run**: PASS.
- [ ] **Step 5: Docs**: the MCP manual page lists the tools with one example each; CHANGELOG, Added: "MCP tools for
  terrain edits, placed models, object edits, bridge replacements and a catalog search."
- [ ] **Step 6: Commit** `feat: MCP tools for terrain and object edits`.

### Task 12: End-to-end check

**Files:** none new (fixes go into their own `fix:` commits).

- [ ] **Step 1:** On a `/var/tmp` copy of the working example (2048, 1:2), with an `overrides.toml` of two entries
  written first: in the GUI path (through the session API, as phase 3's `e2e.rs` does, `#[ignore]`d) place three road
  pieces, move and delete one generated piece each, replace one bridge, and one agent `model_place` through the
  standalone MCP host. Build.
- [ ] **Step 2:** Check: `overrides.toml` migrated once (`.migrated` exists, two entries in `objects.toml`); the report
  counts 3+1 models placed, 1 bridge replaced, 2 object edits, nothing broken; the world file has the models with
  the expected heights; the Terrain changes layer shows the fit pads (image to `/var/tmp/naves-edit4/e2e/`); undo of
  every GUI step restores all three files; build time with and without the edits.
- [ ] **Step 3:** `make check` green on the branch, coverage ≥ 85 %.
- [ ] **Step 4:** The game check of Task 7 covers the in-game part; repeat it only for a site a fix in this task
  changed.
