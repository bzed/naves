<!--
SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>

SPDX-License-Identifier: AGPL-3.0-or-later
-->

# Soft ground edges Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or
> superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** every border between two ground classes gets a soft band in the terrain mask (default 4 m, per-cell width,
0 = hard), with paths and road beds hard.

**Architecture:** the per-cell edge width (a `u8`) and an "edited" bit live **inside `SurfaceGrid`**, so they travel
wherever the grid already travels (build, GUI `MapData`, previews, MCP cache) without new plumbing. `naves-export` gets
a `blend` module: a distance-to-border pre-pass and a per-pixel class mix computed from integer global mask
coordinates. The mask writer (gradient or dither, decided by a game check) and the satellite image use the mix.

**Tech Stack:** Rust 1.99, edition 2024; `naves-core` (`surface.rs`, `project.rs`), `naves-export` (`layers.rs`, new
`blend.rs`, `generate.rs`); rayon; no new crates.

**Spec:** `docs/superpowers/specs/2026-12-12-ground-soft-edges-design.md`

**Order:** Tasks 1–4 run before `2026-12-12-ground-editor.md`; Task 5 (which waits for the game check of Task 0)
runs before the editor plan's Task 4, which changes the same functions.

## Global Constraints

- AGENTS.md applies in full: test first (run the new tests and see them fail, then pass); no `unwrap`/`expect`/
  `panic`/unchecked indexing in library code (`get`/`get_mut`); no truncating or sign-changing `as` casts without
  `#[expect(..., reason)]` (prefer `f64` over `f32` to avoid them; `i64::cast_unsigned` for hashing); `#[expect]` not
  `#[allow]`; `thiserror` in libraries; `tracing` not `println!`; byte-for-byte reproducible output; SPDX header on
  every new file (see any existing `.rs`).
- Every cargo/make run: `nice -n 19 ionice -c3`, `CARGO_BUILD_JOBS=12`, wrapped in
  `systemd-run --user --scope -p MemoryMax=24G -p CPUQuota=1200%`. Temp files only under `/tmp` or `/var/tmp`.
- Edge width unit: **map metres**, stored as `u8` in steps of `EDGE_STEP_M = 0.125` (0 = hard, 255 = 31.875 m).
  Project setting `[ground] edge_m`, default **4.0**, valid range **0.0..=32.0** (values above 31.875 clamp to 255).
- Memory per cell: class (1 byte) + edge (1 byte) + edited (1 **bit**, a `Vec<u64>` bitset). Nothing else per cell is
  kept alongside the grid; transient per-call buffers are fine.
- `SurfaceGrid::from_fn` (used by tests) gives edge **0** everywhere, so existing layer tests stay byte-identical.
- Paths (`paint_paths_with`) and road beds (`paint_roads`) set the edge of the cells they paint to **0**. Lots keep the
  edge they have.
- Every band computation derives positions from the **integer global mask coordinate** and picks classes in
  `SurfaceClass::ALL` order before mapping to slots.
- Each commit passes `make check` (coverage floor 85 %); user-visible changes add a `CHANGELOG.md` line under
  `## [Unreleased]` and update `docs/manual/` in the same commit.

## Review Focus

- A tile-overlap pixel must produce the same class in both tiles → `overlap_pixels_agree_in_neighbouring_tiles` (Task 5).
- A map whose grid is all edge 0 must produce exactly today's masks → `masks_follow_cell_classes` oracle (Task 4), kept
  green through Task 5.
- A one-cell path through grass at the default 4 m keeps its class at its centre → `path_cells_stay_hard` (Task 2),
  `hard_cell_keeps_own_class` (Task 3).
- `edge_m` NaN, negative or > 32 is an error naming the key, also through `project_set` → Task 1 tests.
- A band reaching a class that the tile never counted must take that class's nearest palette class, not slot 0 →
  `class_from_beyond_the_tile_uses_nearest_slot` (Task 5).

---

### Task 0: Game check — gradient or dither (controller, not a subagent)

The controller runs this after asking the maintainer. Output: a section *Mixed mask pixels* in
`docs/formats/terrain-layers.md` and the decision **B (gradient)**, **A (dither)** or **maintainer decides**, written
into Task 5 below.

- [x] **Step 1:** on a scratch branch (never merged), a flat synthetic project whose mask PNGs are replaced before
  `png_to_paa` (`build.rs:460`) by an env-var hook, with patterns: pure slots; 50/50 red/black; 0→100 % red-over-black
  ramp across 20 m; 33/33/33 mix; two- and three-class dither (white noise and 4×4 Bayer).
- [x] **Step 2:** photograph each with `tools/ingame-check` up close, at 30 m and at 60 m; note the clutter.
- [x] **Step 3:** write the result into `docs/formats/terrain-layers.md`, commit (`docs:`), fill in Task 5's decision.

### Task 1: `[ground] edge_m` project setting

**Files:**
- Modify: `crates/naves-core/src/project.rs` (`GroundSettings` `:98-120`; validation near `:555`; the default `ground`
  JSON in `Project::with_value` `:464`)
- Test: `crates/naves-core/tests/project.rs`
- Docs: the manual page that documents `[ground]` (grep `grass_line_m` in `docs/manual/src`), `CHANGELOG.md`

**Interfaces:**
- Produces (`naves_core::project`): `GroundSettings { pub edge_m: f64, .. }` with `#[serde(default = "default_edge_m")]`;
  `pub const DEFAULT_EDGE_M: f64 = 4.0;` `pub const EDGE_M: RangeInclusive<f64> = 0.0..=32.0;`

- [ ] **Step 1: Failing tests:** `ground_edge_default_is_4`; `ground_edge_reads_value` (`edge_m = 0.0` → 0.0);
  `ground_edge_out_of_range_is_rejected` (`-1.0`, `32.5`, `nan` → error text contains `ground.edge_m`);
  `project_set_ground_edge_without_ground_table` (`with_value("ground.edge_m", 2.0)` on a project without `[ground]`
  → `edge_m == 2.0`, `grass_line_m` default).
- [ ] **Step 2: Implement** field, default, check (`"ground.edge_m must be between 0 and 32"`, in the style of
  `grass_line_m`), and `"edge_m": DEFAULT_EDGE_M` in the `with_value` default JSON. Manual row: "`edge_m`: width of the
  soft band between two ground classes, in metres of the map; 0 is a hard edge; paths and road beds are always hard".
  Changelog: "Soft edges between ground classes (`[ground] edge_m`)."
- [ ] **Step 3: Commit** `feat: [ground] edge_m sets the width of soft ground edges`.

### Task 2: Edge width and edited bit in `SurfaceGrid`

**Files:**
- Modify: `crates/naves-core/src/surface.rs` (`SurfaceGrid` `:151-330`, `build_surfaces` `:772`)
- Modify: `crates/naves-export/src/generate.rs:2015-2060` (`paint_paths_with`, `paint_roads`)
- Test: `crates/naves-core/tests/surface.rs` (create if missing), `crates/naves-export/tests/road_bed.rs`

**Interfaces:**
- Consumes: `GroundSettings::edge_m` (Task 1).
- Produces (all in `naves_core::surface`):
  - `pub const EDGE_STEP_M: f64 = 0.125;` `pub fn edge_units(metres: f64) -> u8` (round to steps, clamp 0..=255,
    NaN or negative → 0)
  - private fields `edges: Vec<u8>`, `edited: Vec<u64>` (bitset)
  - `pub fn cell_index(&self, col: u32, row: u32) -> Option<usize>`;
    `pub fn cell_at(&self, x: f64, y: f64) -> (u32, u32)` (the clamped cell `at` uses; `at` calls it)
  - `pub fn class_of(&self, index: usize) -> Option<SurfaceClass>`, `pub fn set_class(&mut self, index: usize, class: SurfaceClass)`
  - `pub fn edge_of(&self, index: usize) -> u8`, `pub fn set_edge(&mut self, index: usize, units: u8)`,
    `pub fn fill_edge(&mut self, units: u8)`
  - `pub fn is_edited(&self, index: usize) -> bool`, `pub fn mark_edited(&mut self, index: usize)`,
    `pub fn clear_edited(&mut self, index: usize)`
  - `pub struct RowSpan { pub row: u32, pub from: u32, pub to: u32 }` (columns `from..to`, end exclusive);
    `pub fn stroke_spans(&self, line: &[(f64, f64)], width_m: f64) -> Vec<RowSpan>` and
    `pub fn polygon_spans(&self, outer: &[(f64, f64)], holes: &[Vec<(f64, f64)>]) -> Vec<RowSpan>`: exactly the cells
    `stroke` and `fill_polygon` paint today, one span per covered run (spans of one row do not overlap; a stroke's
    segments may cover the same cells, merge them per row). `stroke` and `fill_polygon` become wrappers over them.
  - `pub fn stroke_hard(&mut self, line: &[(f64, f64)], width_m: f64, class: SurfaceClass)`: `stroke` plus edge 0.
  - `build_surfaces` calls `fill_edge(edge_units(project.ground.edge_m))`; `from_fn` leaves 0.
  - `paint_paths_with` and `paint_roads` use `stroke_hard`.

- [ ] **Step 1: Failing tests** (core): `from_fn_grid_is_hard_and_unedited`; `build_surfaces_uses_project_edge`
  (`edge_m = 2.5` → every `edge_of` is 20); `edge_units_rounds_and_clamps` (0.0→0, 0.125→1, 4.0→32, 31.875→255,
  40.0→255, NaN→0, −1.0→0); `stroke_spans_match_stroke` and `polygon_spans_match_fill_polygon` (several lines/rings
  incl. self-crossing and off-map: same cells both ways); `edited_bits_set_and_clear_one_cell`.
  (`road_bed.rs`): `path_cells_stay_hard` (grid edge 32, one path → its cells 0, others 32); `road_bed_cells_are_hard`.
- [ ] **Step 2: Implement.** `PartialEq` of `SurfaceGrid` compares edges and bits too.
- [ ] **Step 3: Commit** `feat: the ground grid holds an edge width per cell; paths and road beds are hard`.

### Task 3: Distance to border and class mix (`naves-export/src/blend.rs`)

**Files:**
- Create: `crates/naves-export/src/blend.rs`; `pub mod blend;` in `crates/naves-export/src/lib.rs`
- Test: `crates/naves-export/tests/blend.rs`

**Interfaces:**
- Consumes: Task 2 accessors.
- Produces:
  - `pub const NOISE_SHARE: f64 = 0.25;` `pub const SAMPLES: usize = 24;`
  - `pub struct BorderDistance { /* u8 per cell, saturating */ }`; `pub fn border_distance(grid: &SurfaceGrid) -> BorderDistance`
    — per cell, the Chebyshev distance in **cells** to the nearest cell of another class, saturating at 255
    (two-pass chamfer over the grid, O(cells), transient); `pub fn cells(&self, index: usize) -> u8`.
  - `pub enum ClassMix { One(SurfaceClass), Mixed([f64; 14]) }` — `Mixed` weights indexed in `SurfaceClass::ALL` order,
    sum 1.
  - `pub fn class_mix(grid: &SurfaceGrid, border: &BorderDistance, gx: i64, gy: i64, px_m: f64, map_size_m: f64) -> ClassMix`
    — (`gx`, `gy`) global mask pixel, column from the west, row from the north, negative in the west/north overlap;
    centre `x = (gx as f64 + 0.5) * px_m`, `y = map_size_m - (gy as f64 + 0.5) * px_m` (use `f64::from` on an `i32`
    after `i32::try_from`, or an `#[expect]` with reason).

Algorithm:

```text
(col,row) = grid.cell_at(x,y); i = index; c = class_of(i); w = edge_of(i) * EDGE_STEP_M
if w == 0: One(c)
reach = w/2 * (1 + 2*NOISE_SHARE)                     # disc radius plus noise offset
if border.cells(i) as f64 * cell_m > reach + cell_m: One(c)    # fast path
noise: h(ix, iy, ch) = splitmix64(ix.cast_unsigned() ^ (iy.cast_unsigned() << 32) ^ ch) mapped to [-1, 1]
       lattice every 8 pixels: ix = gx.div_euclid(8), fx = gx.rem_euclid(8) / 8 (same for y);
       n_ch = bilinear of h at the 4 lattice corners with (fx, fy), ch = 0 for x, 1 for y
centre = (x + n_0 * NOISE_SHARE * w, y + n_1 * NOISE_SHARE * w); r = w/2
for k in 0..SAMPLES: golden-angle spiral, radius r*sqrt((k+0.5)/SAMPLES), angle k*2.39996323
    weight (1 - d/r)^2 with d the sample's distance from centre; class = class at grid.cell_at(sample)
sum per class (ALL index); normalise; zero any weight < 1/255; renormalise; one class left → One(it)
```

- [ ] **Step 1: Failing tests:** `far_from_border_is_own_class`; `hard_cell_keeps_own_class` (edge 0 both sides);
  `band_has_the_edge_width` (vertical border at x = 100 m, edge 4 m, 1 m cells, `px_m = 0.5`: every pixel with
  |x − 100| > 3.5 m is `One`; the pixel column nearest x = 100 m has both classes with weight in 0.2..0.8 on average
  over 64 rows); `mixed_weights_sum_to_one`; `same_pixel_same_mix`; `fast_path_agrees_with_full_path` (for pixels where
  the fast path fires, the full computation also gives `One` of the same class);
  `border_distance_counts_cells` (a 1-cell island: neighbours 1, cells 3 away 3; a uniform grid saturates at 255).
- [ ] **Step 2: Implement.**
- [ ] **Step 3: Commit** `feat: class mix for soft ground edges`.

### Task 4: Oracle test for today's masks (before the mask changes)

**Files:** Test: `crates/naves-export/tests/layers.rs`

- [ ] **Step 1:** write `masks_follow_cell_classes`: a multi-class `from_fn` grid over at least 2×2 tiles with a
  class border crossing a tile seam; `build_layers`; decode every `m_*_lca.png`; for every pixel compute the class of
  the cell under its centre (from the integer global coordinate as in Task 3), the tile's palette from the public
  `tile_palette` on that tile's counts, and the expected slot colour; assert equal. It must **pass on the current code**.
- [ ] **Step 2:** make `tile_counts` and `render_tile` take positions from the integer global coordinate (the same
  formula as Task 3) instead of `pixel_pos`; the oracle stays green.
- [ ] **Step 3: Commit** `test: masks follow the cell classes; one pixel position for counts and masks`.

### Task 5: Mask and satellite from the class mix

**Decision from Task 0:** **A (dither)**, with **white noise instead of the Bayer matrix**. Implement only A. The game check of 2026-12-12 (`docs/formats/terrain-layers.md`, *Mixed mask pixels*) showed that the client draws one layer per point, the one with the largest share: a gradient (B) gives the same hard edge as no band, at its middle. A dither interleaves both layers and their clutter; white noise looked natural, a 4×4 Bayer matrix showed a regular grid of blocks several metres wide. So in Step 2 **A** the threshold is not `B[..]` but a hash of the global pixel, `(splitmix64(gx as u64 * K1 ^ gy as u64 * K2) >> 11) as f64 / 2^53` (fixed constants, no RNG state), which keeps the build reproducible and the overlap pixels of neighbouring tiles equal.

**Files:**
- Modify: `crates/naves-export/src/layers.rs` (`TileSlots::slot` `:539`, `render_tile` `:600-690`, `build_layers` `:739`)
- Test: `crates/naves-export/tests/layers.rs`

**Interfaces:**
- Consumes: Task 3, Task 4's global coordinate (`gx = tx * (tile_px - 2 * overlap_px) + px - overlap_px`, rows alike,
  in `i64`).
- Produces: `build_layers` signature unchanged. `TileSlots::slot` falls back to `palette.merge(class)` (then slot 0)
  for a class neither in the palette nor in `merged`.

- [ ] **Step 1: Failing tests:** `overlap_pixels_agree_in_neighbouring_tiles` (exactly two classes, border
  perpendicular to a tile seam, edge 8 m: for every overlap pixel, the class read back through each tile's palette is
  the same (A), or the per-class weights are the same (B)); `class_from_beyond_the_tile_uses_nearest_slot` (Meadow
  just outside tile A's overlap, Grass in A, edge 16 m: band pixels in A use Grass's slot, never slot 0's other
  class); `soft_build_is_reproducible`; `satellite_mixes_class_colours_in_band` (no imagery: a band pixel's colour lies
  between the two class colours after the same shading). `masks_follow_cell_classes` stays green (its grid is hard).
- [ ] **Step 2: Implement.** One `border_distance` per `build_layers` call, before the tile loop. Per pixel
  `class_mix`; `One(c)` → today's path. **A:** cumulative weights in `ALL` order against the 4×4 Bayer threshold
  `(B[gy.rem_euclid(4)][gx.rem_euclid(4)] + 0.5) / 16`, pick the class, then `slots.slot(class)`. **B:** integer
  weights summing to 255 (largest remainder, ties in `ALL` order), summed per `slots.slot(class)`; R/G/B = slots 1–3,
  alpha 255. Satellite (no imagery): weighted mean of class colours, then the existing shading.
- [ ] **Step 3: Commit** `feat: soft edges between ground classes in the terrain mask`.

### Task 6: Docs, timing and the game check (controller)

- [ ] **Step 1:** `docs/manual/src/ground.md`: section *Soft edges* (the band, `edge_m`, paths and roads hard, seams
  between tile palettes stay hard); `docs/formats/terrain-layers.md`: how band pixels are written. `make check` → PASS.
  Commit `docs: soft ground edges`.
- [ ] **Step 2:** time `naves build` of Berchtesgaden at 2048 (copy under `/var/tmp`) on `main` and on the branch; the
  build may get at most 15 % slower overall. Record both in the PR.
- [ ] **Step 3 (asks first):** game check of the Watzmann snow/rock edge and a forest edge with `tools/ingame-check`;
  findings into `docs/research/2026-12-11-ground-results.md`.
