<!--
SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>

SPDX-License-Identifier: AGPL-3.0-or-later
-->

# Soft ground edges Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or
> superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** every border between two ground classes gets a soft band in the terrain mask (default 4 m, per-cell width,
0 = hard), with paths and road beds hard.

**Architecture:** the per-cell edge width and an "edited" flag live **inside `SurfaceGrid`** (two `u8` per cell next to
the class), so they travel wherever the grid already travels (build, GUI `MapData`, previews, MCP cache) without new
plumbing. `naves-export` gets a `blend` module: a border pre-pass and a per-pixel class weight function on integer
global mask coordinates. The mask writer (gradient or dither, decided by a game check) and the satellite image use the
weights.

**Tech Stack:** Rust 1.99, edition 2024; `naves-core` (`surface.rs`, `project.rs`), `naves-export` (`layers.rs`, new
`blend.rs`, `generate.rs`); rayon; no new crates.

**Spec:** `docs/superpowers/specs/2026-12-12-ground-soft-edges-design.md`

## Global Constraints

- AGENTS.md applies in full: test first; no `unwrap`/`expect`/`panic`/unchecked indexing in library code; no
  truncating `as` casts without `#[expect(..., reason)]`; `#[expect]` not `#[allow]`; `thiserror` in libraries;
  `tracing` not `println!`; byte-for-byte reproducible output; SPDX header on every new file.
- Every cargo/make run: `nice -n 19 ionice -c3`, `CARGO_BUILD_JOBS=12`, under
  `systemd-run --user --scope -p MemoryMax=24G -p CPUQuota=1200%`. Temp files only under `/tmp` or `/var/tmp`.
- Edge width unit: **map metres**, stored as `u8` in steps of `EDGE_STEP_M = 0.125` (0 = hard, 255 = 31.875 m).
  Project setting `[ground] edge_m`, default **4.0**, valid range **0.0..=32.0** (values above 31.875 clamp to 255).
- `SurfaceGrid::from_fn` (used by tests) gives edge **0** everywhere, so every existing layer test stays byte-identical.
- Paths (`paint_paths_with`) and road beds (`paint_roads`) set the edge of the cells they paint to **0**. Lots keep the
  edge they have.
- Every band computation derives positions from the **integer global mask coordinate** and picks classes in
  `SurfaceClass::ALL` order before mapping to slots.
- Each commit passes `make check`; user-visible changes add a `CHANGELOG.md` line under `## [Unreleased]` and update
  `docs/manual/` in the same commit.

## Review Focus

- A tile-overlap pixel must produce the same mask class and satellite colour in both tiles → test
  `overlap_pixels_agree_in_neighbouring_tiles` (Task 4).
- A map whose grid is all edge 0 must produce exactly today's bytes → test `hard_edges_give_todays_masks` (Task 4).
- A one-cell path through grass at the default 4 m must still show as its class at the path centre → test
  `path_cells_stay_hard` (Task 2) and `hard_cell_keeps_own_class` (Task 3).
- `edge_m` NaN, negative or > 32 in `naves.toml` is a parse error naming the key → test in Task 1.
- A band must never give a pixel a class the tile palette lacks → test `band_never_adds_a_fifth_class` (Task 4).

---

### Task 0: Game check — gradient or dither (controller, not a subagent)

The controller runs this after asking the maintainer (in-game checks are asked for first). Output: a section *Mixed
mask pixels* in `docs/formats/terrain-layers.md` and the decision **B (gradient)**, **A (dither)** or **ask the
maintainer**, recorded at the top of Task 4 in this plan.

- [ ] **Step 1:** build a synthetic flat test project (as the 2026-12-11 ground check did, see
  `docs/research/2026-12-11-ground-results.md`) whose mask PNGs are replaced, **before** the build's PNG → PAA step,
  with patterns: pure slots; 50/50 red/black; 0→100 % red-over-black ramp across 20 m; a 3-way 33/33/33 mix; a
  two-class and a three-class dither band (white-noise and 4×4 ordered). The replacement is a throwaway patch on a
  scratch branch (an env var read in `build.rs` before `png_to_paa`), never merged.
- [ ] **Step 2:** photograph each pattern with `tools/ingame-check` up close, at 30 m and at 60 m; note clutter on
  each.
- [ ] **Step 3:** write the result into `docs/formats/terrain-layers.md`, commit (`docs:`), record the decision here.

### Task 1: `[ground] edge_m` project setting

**Files:**
- Modify: `crates/naves-core/src/project.rs:98-120` (`GroundSettings`), validation near `:555`
- Test: `crates/naves-core/tests/project.rs`
- Docs: `docs/manual/src/` project file reference (the page documenting `[ground]`), `CHANGELOG.md`

**Interfaces:**
- Produces: `GroundSettings { pub edge_m: f64, .. }` with `#[serde(default = "default_edge_m")]`;
  `pub const DEFAULT_EDGE_M: f64 = 4.0;` `pub const EDGE_M: RangeInclusive<f64> = 0.0..=32.0;` (in `project.rs`).

- [ ] **Step 1: Write the failing tests** `ground_edge_default_is_4`, `ground_edge_reads_value` (`edge_m = 0.0` → 0.0),
  `ground_edge_out_of_range_is_rejected` (for `-1.0`, `32.5`, `nan`: `Project` parse/validate error whose text contains
  `ground.edge_m`).
- [ ] **Step 2: Run** `cargo test -p naves-core --test project ground_edge` → FAIL (unknown field / no field).
- [ ] **Step 3: Implement** the field, default and the check (`"ground.edge_m must be between 0 and 32"`), in the
  style of `grass_line_m`.
- [ ] **Step 4: Run** → PASS. Manual: one row for `edge_m` ("width of the soft band between two ground classes, in
  metres of the map; 0 is a hard edge; paths and road beds are always hard"). Changelog: "Soft edges between ground
  classes: `[ground] edge_m`".
  Note: the changelog line goes in now but the feature only shows after Task 4; that is fine on a branch.
- [ ] **Step 5: Commit** `feat: [ground] edge_m sets the width of soft ground edges`.

### Task 2: Edge width and edited flag in `SurfaceGrid`

**Files:**
- Modify: `crates/naves-core/src/surface.rs` (`SurfaceGrid` ~`:151-330`, `build_surfaces` ~`:772`)
- Modify: `crates/naves-export/src/generate.rs:2015-2060` (`paint_paths_with`, `paint_roads`)
- Test: `crates/naves-core/tests/surface.rs` (create if missing, else the existing surface test file), `crates/naves-export/tests/generate*.rs` (the file that tests `paint_roads`/`paint_paths_with`)

**Interfaces:**
- Consumes: `GroundSettings::edge_m` (Task 1).
- Produces (all in `naves_core::surface`):
  - `pub const EDGE_STEP_M: f64 = 0.125;`
  - `pub fn edge_units(metres: f64) -> u8` (round to steps, clamp 0..=255, NaN → 0)
  - `SurfaceGrid` new private fields `edges: Vec<u8>`, `flags: Vec<u8>`; `pub const FLAG_EDITED: u8 = 1;`
  - `pub fn cell_index(&self, col: u32, row: u32) -> Option<usize>`
  - `pub fn cell_at(&self, x: f64, y: f64) -> (u32, u32)` (the clamped cell `at` already uses)
  - `pub fn class_of(&self, index: usize) -> Option<SurfaceClass>`, `pub fn set_class(&mut self, index: usize, class: SurfaceClass)`
  - `pub fn edge_of(&self, index: usize) -> u8`, `pub fn set_edge(&mut self, index: usize, units: u8)`, `pub fn fill_edge(&mut self, units: u8)`
  - `pub fn is_edited(&self, index: usize) -> bool`, `pub fn mark_edited(&mut self, index: usize)`
  - `pub fn stroke_cells(&self, line: &[(f64, f64)], width_m: f64) -> Vec<usize>` and
    `pub fn polygon_cells(&self, outer: &[(f64, f64)], holes: &[Vec<(f64, f64)>]) -> Vec<usize>`: the cell indices
    `stroke` and `fill_polygon` paint today, sorted and deduplicated. `stroke` and `fill_polygon` become thin wrappers
    over them (same results, existing tests unchanged).
  - `pub fn stroke_hard(&mut self, line: &[(f64, f64)], width_m: f64, class: SurfaceClass)`: `stroke` plus edge 0.
  - `build_surfaces` fills the edge with `edge_units(project.ground.edge_m)`; `from_fn` leaves 0.

- [ ] **Step 1: Write the failing tests** (core): `from_fn_grid_is_hard_and_unedited`; `build_surfaces_uses_project_edge`
  (a project with `edge_m = 2.5` → every `edge_of` is 20); `edge_units_rounds_and_clamps` (0.0→0, 0.125→1, 4.0→32,
  31.875→255, 40.0→255, NaN→0, -1.0→0); `stroke_cells_match_stroke` and `polygon_cells_match_fill_polygon` (paint a grid
  both ways on a few lines and rings, same cells); `mark_edited_sets_only_that_cell`.
  (export): `path_cells_stay_hard` (a grid with edge 32, `paint_paths_with` one path → those cells edge 0, others 32);
  `road_bed_cells_are_hard` (same for `paint_roads`).
- [ ] **Step 2: Run** `cargo test -p naves-core surface` and the export test → FAIL (missing items).
- [ ] **Step 3: Implement.** Bounds via `get`/`get_mut`, never indexing. `SurfaceGrid`'s `PartialEq` now compares
  edges and flags too (derive).
- [ ] **Step 4: Run** the two crates' tests → PASS; `make lint`.
- [ ] **Step 5: Commit** `feat: the ground grid holds an edge width per cell; paths and road beds are hard`.

### Task 3: Border pre-pass and class weights (`naves-export/src/blend.rs`)

**Files:**
- Create: `crates/naves-export/src/blend.rs` (SPDX header), add `pub mod blend;` in `crates/naves-export/src/lib.rs`
- Test: `crates/naves-export/tests/blend.rs`

**Interfaces:**
- Consumes: Task 2's `SurfaceGrid` accessors.
- Produces:
  - `pub const NOISE_SHARE: f64 = 0.25;` (noise amplitude = `NOISE_SHARE * w`)
  - `pub struct BorderMap { /* one bit or byte per cell */ }`;
    `pub fn border_map(grid: &SurfaceGrid) -> BorderMap`: marks every cell within
    `(31.875 m / 2) * (1.0 + 2.0 * NOISE_SHARE)` of a cell whose class differs (two separable passes of a
    max-filter / distance on cell indices, O(cells)). `pub fn near_border(&self, index: usize) -> bool`.
  - `pub struct Weights(Vec<(SurfaceClass, f32)>)`: classes in `SurfaceClass::ALL` order, weights > 0 summing to 1.
  - `pub fn class_weights(grid: &SurfaceGrid, border: &BorderMap, gx: i64, gy: i64, px_m: f64, map_size_m: f64) -> Weights`
    where (`gx`, `gy`) is the global mask pixel (column from the west, row from the north, may be negative in the
    overlap) and the pixel centre is `x = (gx + 0.5) * px_m`, `y = map_size_m - (gy + 0.5) * px_m`.

Algorithm (the part the signature does not fix):

```text
cell = grid.cell_at(x, y); i = index(cell)
if !border.near_border(i) or edge_of(i) == 0: return [(class_of(i), 1.0)]
w = edge_of(i) * EDGE_STEP_M; r = w / 2
(nx, ny) = smooth value noise at (gx, gy) — integer-lattice hash (splitmix64 of (gx >> 3, gy >> 3) etc.), bilinear,
           in [-1, 1] — times NOISE_SHARE * w
sample a fixed pattern of 24 points (golden-angle spiral) in the disc of radius r around (x + nx, y + ny),
each weighted by (1 - d/r)^2 ... (centre counts more); look each up with integer cell indices;
sum weights per class, normalise; drop classes below 1/255
```

- [ ] **Step 1: Write the failing tests:** `far_from_border_is_own_class` (uniform grid → one class, weight 1);
  `hard_cell_keeps_own_class` (two-class border, edge 0 → own class on both sides);
  `band_has_the_edge_width` (vertical border at x = 100 m, edge 4 m, 1 m cells, `px_m = 0.5`: pixels with
  |x − 100| > 2 m + noise (≤ 3 m) have one class; at x = 100 m both classes have weight between 0.2 and 0.8);
  `weights_sum_to_one_in_class_order`; `same_pixel_same_weights` (two calls, equal);
  `border_map_marks_band_only` (cells 40 m from the border are not marked).
- [ ] **Step 2: Run** `cargo test -p naves-export --test blend` → FAIL.
- [ ] **Step 3: Implement** as above. No floats from `pixel_pos`; integer → f64 once.
- [ ] **Step 4: Run** → PASS; `make lint`.
- [ ] **Step 5: Commit** `feat: class weights for soft ground edges`.

### Task 4: Mask and satellite from the weights

**Decision from Task 0:** _(controller fills in: A or B)_. Implement only that variant.

**Files:**
- Modify: `crates/naves-export/src/layers.rs` (`render_tile` ~`:600-690`, `build_layers` ~`:739`)
- Test: `crates/naves-export/tests/layers.rs`

**Interfaces:**
- Consumes: Task 3 (`border_map`, `class_weights`), `TileSlots::slot`.
- Produces: `build_layers` signature unchanged (the grid carries the edges). `GridTile` global coordinate:
  `gx = tx * (tile_px - 2 * overlap_px) + px - overlap_px`, same for rows; computed in `i64`.

- [ ] **Step 1: Write the failing tests:** `hard_edges_give_todays_masks` (an existing multi-class fixture with
  `from_fn` → masks equal to the bytes the current code writes; capture them with the current code first and compare
  to a hash constant); `overlap_pixels_agree_in_neighbouring_tiles` (a border crossing a tile seam, edge 8 m: decode
  the two masks, map each overlap pixel's slot back to its class through each tile's palette → same class (A) / same
  class weights (B)); `band_never_adds_a_fifth_class` (five classes meeting in one tile, edge 16 m: every mask pixel
  is one of the palette's slots and its class is one the tile counts gave); `soft_build_is_reproducible` (two builds,
  identical bytes); `satellite_mixes_class_colours_in_band` (no imagery: a band pixel's colour lies between the two
  class colours, after the same shading).
- [ ] **Step 2: Run** `cargo test -p naves-export --test layers` → FAIL.
- [ ] **Step 3: Implement.** `build_layers` makes one `border_map` per call (before the tile loop). Per pixel:
  `class_weights` → **A**: cumulative weights in `SurfaceClass::ALL` order against a threshold from a 4×4 ordered
  (Bayer) matrix indexed by `(gx mod 4, gy mod 4)` (or what Task 0 found better), pick the class, then
  `slots.slot(class)`; **B**: integer weights summing to 255 (largest remainder, ties in `ALL` order), summed per
  `slots.slot(class)`, R/G/B = slots 1–3, alpha 255. Satellite (no imagery): weighted mean of class colours, then the
  existing shading.
- [ ] **Step 4: Run** → PASS; time a 2048 build of Berchtesgaden (`naves build`, real project under `/var/tmp`) before
  and after; the layer step may get at most 50 % slower. Record both times in the commit message.
- [ ] **Step 5: Commit** `feat: soft edges between ground classes in the terrain mask`.

### Task 5: Docs and the game check

- [ ] **Step 1:** `docs/manual/src/ground.md`: a section *Soft edges* (what the band is, `edge_m`, paths and roads
  hard, seams between tile palettes stay hard); `docs/formats/terrain-layers.md`: how Náves writes band pixels.
- [ ] **Step 2:** `make check` (all steps) → PASS. Commit `docs: soft ground edges`.
- [ ] **Step 3 (controller, asks first):** rebuild Berchtesgaden, photograph the Watzmann snow/rock edge and a forest
  edge with `tools/ingame-check`; add the photos' findings to `docs/research/2026-12-11-ground-results.md`.
