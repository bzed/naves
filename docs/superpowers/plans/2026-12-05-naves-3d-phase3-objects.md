<!--
SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
SPDX-License-Identifier: AGPL-3.0-or-later
-->

# 3D Phase 3: Objects as Stand-ins and Placing in 3D Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Every object the build places and every placed model shows in the 3D view as a coloured box at exactly the
transform the world file gets, and the phase 4 object tools (place, move, rotate, scale, delete, duplicate) work in 3D
with a gizmo and free rotation.

**Architecture:** One function `naves_export::transform::object_transform` produces the world-file matrix for every
object; the WRP writer and `naves-render`'s instance buffer both call it (anti-goal 1). `naves-render` gains an
instanced box pass with per-tile culling. Picking returns the hit height and what was hit; the GUI tools take that.
`objects.toml` gains `pitch_deg` and `roll_deg`.

**Tech Stack:** Rust 1.99; `naves-render` (wgpu), `naves` GUI (`viewport`, `edit`), `naves-core` (`objects`,
`edits::objects`), `naves-export` (WRP writing in `build.rs`), a gizmo crate after review (`transform-gizmo-egui`
first), `glam` or the maths type `naves-render` already uses.

**Spec:** `docs/superpowers/specs/2026-12-01-3d-view-design.md` sections 5.4 (stand-ins, `object_transform`, road
pieces), 5.5, 5.7, 6 (anti-goal test), 7 (phase 3).

**Depends on:** phase 1b (`2026-12-05-naves-3d-phase1b-search-and-mods.md`) for the general catalog's bounding boxes
of every model (road pieces alone work without it: start with Tasks 1–3 if 1b is not merged).

## Global Constraints

- AGENTS.md in full; UI work starts with `/frontend-design:frontend-design`; gizmo axes carry letters and differ in
  lightness (colourblind rule).
- **One transform**: nothing but `object_transform` computes a world-file or view matrix for an object.
- Road pieces, junctions and panels keep the engine's rule (no pitch/roll; the view drapes them as Task 1 finds);
  free rotation only for other models (design call 12).
- `pitch_deg`, `roll_deg` default 0 and are skipped when 0, so phase 4 files stay byte-identical on save.
- **Boxes**: `ModelInfo::bounds` (phase 1b) is in the model space of the file, relative to the bounding centre. The
  position of a world-file object is the origin of that space (`measure::Placement::WorldFile`), so the matrix of
  `object_transform` applies to the box as it is, without an offset. Only an object that a script creates by its model
  path is moved by the centre; the build writes none.
- `measure::placement_height` with `Placement::WorldFile` gives the height that puts the zero of the author or the
  lowest point on the ground. The rule was checked in the game with scales 0.5, 1 and 2; compare
  `object_transform` with it in a test instead of finding a rule of our own. It holds for upright objects only: it takes
  the heights of the unturned model, and pitch and roll move both points. For a pitched or rolled object only
  `position + s * turn(v)` holds; its origin keeps the height of the upright object, and Task 7 checks it in the game.
- The game turns a world-file object by 180° when it gives it a `Land_` class with `reversed`. No `Land_` class of the
  game has it (2026-12-24), a mod's can. The box of `ModelInfo::bounds` is then turned already; the matrix is not.
- Drawing tests run on lavapipe in CI (as phase 2); logic tests need no GPU.
- `naves build` and `naves mcp` must not get slower or need a GPU.

## Review Focus

1. **A placed model whose model path is not in any catalog** (mod removed, typo): expected a grey box of 1 m with a
   problem marker, never a missing object or a crash. Task 4 test `an_unknown_model_draws_a_marked_unit_box`.
2. **Pitch/roll of 90° or NaN in `objects.toml`**: expected NaN rejected on read with the line; ±90° allowed and
   written; the WRP matrix stays orthonormal × scale. Task 2 tests `nan_pitch_is_a_read_error`,
   `extreme_rotations_stay_orthonormal`.
3. **Clicking where an object and the terrain behind it overlap on screen**: expected the nearer hit wins;
   Alt+click picks across levels as in 2D. Task 3 test `the_nearest_hit_wins`.
4. **A drag across the horizon during a move**: expected the move ignores points without a hit and continues. Task 6
   test `a_move_drag_across_the_horizon_keeps_the_last_hit`.
5. **100 000 generated objects** (forests later): expected culling keeps the frame under the phase 2 budget with
   boxes. Task 4 test `culling_drops_tiles_outside_the_frustum` and the Task 7 measurement.

---

### Task 1: How the engine lays a road piece on a slope and a crest (manual)

- [ ] **Step 1:** If the grid height solve plan's Task 1 (`docs/formats/terrain-cell.md`) is done, reuse its answer.
  Else build its test project (a straight piece across a 20 % grade break and on a 15 % side slope) and photograph it
  with `tools/ingame-check` from the side.
- [ ] **Step 2:** Record in `docs/formats/road-objects.md` part 2: rigid on its origin, or bent to the ground; commit
  `docs: how the engine lays road pieces on uneven ground`.

### Task 2: `object_transform` and free rotation

**Files:** Create `crates/naves-export/src/transform.rs`; Modify `crates/naves-core/src/objects.rs` (`piece_transform`
becomes a call into the new function's rule or is removed in favour of it), `crates/naves-export/src/build.rs` (WRP
objects through `object_transform`), `crates/naves-core/src/edits/objects.rs` (`PlacedModel { pitch_deg: f64,
roll_deg: f64 }`), `crates/naves/src/mcp/mod.rs` (`objects_place`/`objects_change` take `pitch_deg`, `roll_deg`); manual
(objects.toml fields, MCP), CHANGELOG; Test `crates/naves-export/tests/transform.rs`

**Interfaces:**
- Produces: `pub enum Orientation { Draped, Free { pitch_rad: f64, roll_rad: f64 } }`,
  `pub fn object_transform(object: &PlacedObject, orientation: Orientation, ground: &Heightmap) -> [f32; 12]` (the 8WVR
  layout of `piece_transform`: rotation columns × scale, then x, height, y); `Draped` for road pieces, junctions, panels
  per Task 1; `pub fn object_matrix(t: &[f32; 12]) -> [[f32; 4]; 4]` for the renderer (same numbers, view axes).
- The signature needs the model's bounding centre and `has_own_origin` as well: a world file positions the bounding
  centre, and only what the build generates with a height of its own is written by it (`docs/formats/binarize-world.md`,
  "Where a world file puts a model").

- [ ] **Step 1: failing tests**: `yaw_only_equals_the_old_piece_transform` (bit-identical to today's output for road
  pieces), `the_wrp_writer_and_the_view_agree` (anti-goal test: objects with pitch, roll, scale, offset; WRP bytes
  decoded vs `object_matrix`), `nan_pitch_is_a_read_error`, `extreme_rotations_stay_orthonormal`,
  `zero_pitch_roll_are_not_written`, `the_height_of_an_upright_object_agrees_with_the_core`.
- [ ] **Step 2–4:** FAIL → implement → PASS.
- [ ] **Step 5:** Commit `feat: one transform for the world file and the view; pitch and roll for placed models`.

### Task 3: Hits with height and object

**Files:** Modify `crates/naves/src/gui/viewport/mod.rs` (`WorldPoint { x, y, z: Option<f64> }`, `ViewEvent` carries
`hit: Hit`), `crates/naves-render/src/camera.rs` (ray vs object boxes), `crates/naves/src/gui/viewport/terrain.rs`,
`crates/naves/src/gui/edit/hit.rs`; Test `crates/naves-render/tests/pick.rs`, GUI tests

**Interfaces:**
- Produces: `pub enum Hit { Terrain, Object(ObjectKey), None }`, `ObjectKey = ObjectRef` (generated `ObjectId` or placed
  `u64`); `naves_render::pick(ray, terrain, instances) -> Option<(f64 /* t */, Hit)>`: terrain march, then instance
  boxes of the tiles crossed; nearest wins. Tools that need only a ground point ignore `z` and `hit`; the 2D map sends
  `z: None, hit: Hit::Terrain`.

- [ ] **Step 1: failing tests**: `a_ray_hits_a_box_before_the_terrain_behind_it`, `the_nearest_hit_wins`,
  `a_ray_over_the_horizon_hits_nothing`, `2d_events_are_terrain_hits_without_height`.
- [ ] **Step 2–4:** FAIL → implement → PASS.
- [ ] **Step 5:** Commit `feat: view events say what was hit and how high`.

### Task 4: Stand-in boxes in the renderer

**Files:** Create `crates/naves-render/src/objects.rs`, `objects.wgsl`; Modify `crates/naves-render/src/gpu.rs`
(`Scene.objects: Vec<Instance>`, instanced draw after the terrain), `crates/naves/src/gui/worker.rs` (object list from
the last build + `edits/objects.toml`, transforms via `object_transform`, boxes from the catalog); Test
`crates/naves-render/tests/objects.rs` (GPU tests on lavapipe), logic tests without GPU

**Interfaces:**
- Produces: `pub struct Instance { pub key: ObjectKey, pub matrix: [[f32; 4]; 4], pub bbox_min: [f32; 3],
  pub bbox_max: [f32; 3], pub kind: StandInKind }`, `pub enum StandInKind { Road, Bridge, Building, Plant, Prop, Unknown }`
  with colours from the GUI theme tokens; `pub fn visible_tiles(camera, tiles) -> Vec<usize>`.

- [ ] **Step 1: failing tests**: `a_box_renders_at_its_transform` (offscreen, pixel at the projected centre has the
  kind colour), `culling_drops_tiles_outside_the_frustum`, `an_unknown_model_draws_a_marked_unit_box`.
- [ ] **Step 2–4:** FAIL → implement → PASS.
- [ ] **Step 5:** Commit `feat: objects as stand-in boxes in the 3D view`.

### Task 5: Place in 3D

**Files:** Modify `crates/naves/src/gui/edit/place.rs` (hang the model at the hit point; on an object use the hit
height as `HeightMode` offset; Alt+wheel turns), `crates/naves/src/gui/edit/overlay.rs` (preview box); GUI tests

- [ ] **Step 1: failing tests**: `place_puts_the_model_at_the_terrain_hit`, `place_on_a_deck_uses_the_hit_height`,
  `alt_wheel_turns_the_hanging_model`.
- [ ] **Step 2–4:** FAIL → implement → PASS.
- [ ] **Step 5:** Commit `feat: place models in the 3D view`.

### Task 6: The gizmo

**Files:** Modify `Cargo.toml` (gizmo crate after review, or our own in `crates/naves/src/gui/edit/gizmo.rs` if every
candidate fails), `crates/naves/src/gui/edit/tools.rs` (G, R, Shift+R in 3D drive the gizmo; Shift+X world/local; Shift+G
sets pitch/roll from the terrain normal; vertical axis sets the height offset), manual (3D editing), CHANGELOG; GUI tests

- [ ] **Step 0:** `/frontend-design:frontend-design` for the gizmo look; crate review in the commit message; `make deny`.
- [ ] **Step 1: failing tests**: `dragging_the_x_arrow_moves_along_x_only`, `the_pitch_ring_is_absent_for_road_pieces`,
  `shift_g_takes_pitch_and_roll_from_the_ground`, `the_vertical_arrow_sets_the_height_offset`,
  `a_move_drag_across_the_horizon_keeps_the_last_hit`, `edits_from_3d_equal_edits_from_2d` (same move by both views →
  same `objects.toml`).
- [ ] **Step 2–4:** FAIL → implement → PASS; `make check`.
- [ ] **Step 5:** Commit `feat: move, turn and scale objects with a gizmo in 3D`.

### Task 7: Acceptance (manual)

- [ ] **Step 1:** Measure frame rate with all generated objects as boxes on Berchtesgaden 2048 (design 5.9 target:
  ≥ 60 fps terrain + roads).
- [ ] **Step 2:** One site with a pitched, a rolled and a scaled placed model and a bridge: `tools/ingame-check` photo and the 3D view from the
  same camera; same place, height, rotation. Record in `docs/research/2026-12-xx-3d-phase3-check.md`; commit.
