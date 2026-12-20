<!--
SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
SPDX-License-Identifier: AGPL-3.0-or-later
-->

# 3D Phase 5: The Vegetation Brush Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** On the Vegetation level, B paints density strokes with a fill preset, R cuts vegetation out, T places one
tree; strokes are stored in `edits/vegetation.toml`, filled by the vegetation generator, and previewed live in both
views.

**Architecture:** A stroke is stored as points (lat, lon), radius in real metres, preset id, density factor and mode.
At build time each stroke becomes a `fill::FillArea` (its buffered polyline) handed to `fill::fill` together with the
generator's own areas: `Add` raises or lowers density where it overlaps a fill, `Clear` wins over every fill. The
preview calls `fill::fill` on the stroke's tiles only. Single trees are placed models in `objects.toml` (phase 4 tools).

**Tech Stack:** Rust 1.99; `naves-core` (`fill`, `vegetation`, `edits`), `naves` GUI (`edit/brush.rs`, `levels`,
`viewport`), `naves-render` (stand-ins or real models for the preview).

**Spec:** `docs/superpowers/specs/2026-12-01-3d-view-design.md` 5.8, 7 (phase 5); fill API in
`docs/superpowers/plans/2026-12-18-naves-vegetation.md` Task 2 (it replaces the plan of 2026-12-05; `fill` takes the tiles to
fill and closures for "blocked", "share" and "choose").

**Blocked by:** the vegetation plan (Tasks 1, 2, 6 at least: `fill`, presets) and phase 3 (3D hits). Phase 4 makes the
preview show real trees; without it the preview shows stand-ins.

## Global Constraints

- AGENTS.md in full; `edits/vegetation.toml` is untrusted input: fuzz target, limits (10 000 strokes, 10 000 points per
  stroke, radius 0.5–500 m real, density factor 0–4), atomic writes like the other edit files.
- UI starts with `/frontend-design:frontend-design`; keys: Vegetation level B brush, R cut out, T one tree; `,` `.`
  size, Ctrl+`,` `.` strength (as terrain).
- The stored edit is the stroke (as terrain strokes); never the trees.
- The same stroke from 2D and 3D gives the same file content.

## Review Focus

1. **A stroke whose preset id no longer exists** (a preset removed from `naves.toml`): expected the stroke is kept
   byte for byte and reported as a broken edit; it fills nothing. Task 1 test `an_unknown_preset_is_a_broken_edit_kept_as_is`.
2. **A stroke across the map edge**: expected clipped at fill time, stored unclipped. Task 2 test `a_stroke_over_the_edge_is_clipped_at_fill_time`.
3. **Overlapping Add strokes with factors 2 and 0.5**: expected factors multiply where they overlap, then the base
   density × `[vegetation] density`. Task 2 test `overlapping_strokes_multiply`.
4. **A very fast drag** (points 50 m apart): expected the stroke is resampled so the buffered area has no gaps. Task 3
   test `fast_drags_are_resampled_without_gaps`.
5. **Undo of a stroke while its preview is computing**: expected the preview is dropped, no stale trees. Task 3 test
   `undo_drops_a_pending_preview`.

---

### Task 1: `edits/vegetation.toml`

**Files:** Create `crates/naves-core/src/edits/vegetation.rs`, `fuzz/fuzz_targets/vegetation_edits.rs` (+ seeds);
Modify `crates/naves-core/src/edits.rs`; manual (edit files page), CHANGELOG; Test `crates/naves-core/tests/edits_vegetation.rs`

**Interfaces:**
- Produces: `pub struct VegetationStroke { pub id: u64, pub points: Vec<(f64, f64)> /* lat, lon */, pub radius_m: f64,
  pub preset: String, pub density: f64, pub mode: FillMode, pub by: By }`, `pub struct VegetationEdits { pub next_id: u64,
  pub strokes: Vec<VegetationStroke> }`, read/write like `edits::objects`.

- [ ] **Step 1: failing tests**: `strokes_round_trip`, `limits_are_enforced_on_read`, `an_unknown_preset_is_a_broken_edit_kept_as_is`,
  `writes_are_atomic`.
- [ ] **Step 2–4:** FAIL → implement → PASS (fuzz 10 s).
- [ ] **Step 5:** Commit `feat: the vegetation edit file`.

### Task 2: Strokes into the generator

**Files:** Modify `crates/naves-core/src/vegetation.rs` (strokes → `FillArea`s, before `fill::fill`),
`crates/naves-core/src/fill.rs` (overlap rule for density factors if Task 2 of the vegetation plan did not settle it);
Test `crates/naves-core/tests/vegetation.rs`

**Interfaces:**
- Produces: `pub fn stroke_area(stroke: &VegetationStroke, frame: &MapGeo, scale: &Scale) -> FillArea` (polyline
  buffered by `radius_m × scale.horizontal`, id `veg/stroke/<id>`).

- [ ] **Step 1: failing tests**: `an_add_stroke_in_a_meadow_makes_trees`, `a_clear_stroke_removes_forest`,
  `overlapping_strokes_multiply`, `a_stroke_over_the_edge_is_clipped_at_fill_time`, `stroke_trees_are_seeded_and_stable`.
- [ ] **Step 2–4:** FAIL → implement → PASS.
- [ ] **Step 5:** Commit `feat: painted vegetation strokes are filled by the generator`.

### Task 3: The tools and the preview

**Files:** Modify `crates/naves/src/gui/edit/brush.rs` (vegetation mode), `gui/edit/tools.rs` (B, R, T on the
Vegetation level), `gui/levels/` (a Vegetation level item list: the presets from `vegetation::presets`, tree models
from the catalog), `gui/viewport/mod.rs` (`StrokePreview` with trees), `gui/worker.rs` (preview fills of the stroke's
tiles); manual (Vegetation level), CHANGELOG; GUI tests

- [ ] **Step 0:** `/frontend-design:frontend-design` for the brush circle and preset list.
- [ ] **Step 1: failing tests**: `b_paints_a_stroke_with_the_selected_preset`, `r_paints_a_clear_stroke`,
  `t_places_one_tree_as_a_placed_model`, `fast_drags_are_resampled_without_gaps`, `undo_drops_a_pending_preview`,
  `strokes_from_2d_and_3d_store_the_same`.
- [ ] **Step 2–4:** FAIL → implement → PASS; `make check`.
- [ ] **Step 5:** Commit `feat: paint forests and clearings with a brush`.
