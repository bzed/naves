<!--
SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
SPDX-License-Identifier: AGPL-3.0-or-later
-->

# 3D Phase 4: Real Models Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Every object in the 3D view is drawn with the game's visual mesh, textures and proxies in its resting pose,
with LOD choice, instancing and a per-user cache; the browser shows rendered thumbnails and a turning preview; agents
get `model_info` and `model_preview`.

**Architecture:** `naves-render::models` turns `dayzmake-core` readings (ODOL visual LOD meshes with sections and
proxies, `.rvmat` stages, PAA mipmaps) into GPU meshes and textures, cached per user. A material shader draws diffuse
with alpha test and a normal map. Instances are batched per (model, LOD); LOD by screen size; beyond the view distance
the drape stands in. Stand-ins of phase 3 remain the fallback for any model that does not read.

**Tech Stack:** Rust 1.99; `dayzmake-core` with `index` + `image` (needs the release that closes
**bzed/dayzmake#153**: file index for textures and materials, path lookup across game and mods, reading many entries
per PBO); `naves-render` (wgpu: BC textures where `Features::TEXTURE_COMPRESSION_BC` exists), `naves` GUI and MCP.

**Spec:** `docs/superpowers/specs/2026-12-01-3d-view-design.md` sections 5.0 items 1–4, 5.1 (thumbnails, preview),
5.4 (real models), 5.9, 5.10 (`model_info`, `model_preview`), 7 (phase 4).

**Blocked by:** bzed/dayzmake#153 released, and phase 3 merged. Task 1 is the bump; do not work around the issue in
Náves (design 5.0: reusable readers go into dayzmake-core first).

## Global Constraints

- AGENTS.md in full; no game data in tests or the repo: meshes and textures only in the per-user cache (XDG cache dir),
  keyed by archive path, size and mtime; tests use synthetic ODOL (dayzmake-core's test builder pattern) and PAAs made
  with `Paa::from_dynamic_image`.
- Designer's calls fixed by the spec: diffuse (`_co`, `_ca` with alpha test) + normal map (`_nohq`), no specular; BC
  upload where supported, else `Paa::to_dynamic_image`; procedural `#(argb,…)color(…)` as a plain colour; view
  distance 2000 m at full scale as a setting `view_distance_m`; proxies resolved recursively up to depth 4; no
  animations, resting pose.
- Performance target (design 5.9): ≥ 30 fps with forests, ≥ 60 fps terrain + roads, on the maintainer's AMD/radv, at
  50 m above a valley in Berchtesgaden 2048; the plan records the numbers.
- Offscreen previews and thumbnails use `OffscreenRenderer`; without an adapter: MCP tool error, GUI keeps plan shapes.

## Review Focus

1. **A model whose visual LOD has a `mesh_error`** (unknown normal format): expected the next LOD, else the stand-in
   box, and one warning per model, not per instance. Task 2 test `an_undecodable_lod_falls_back_once`.
2. **A proxy cycle** (A proxies B proxies A) or a proxy to a missing model: expected depth limit 4 stops it; missing
   proxies are skipped with a warning. Task 4 tests `a_proxy_cycle_stops_at_depth_4`, `a_missing_proxy_is_skipped`.
3. **A texture of 8192² or a corrupt mipmap chain**: expected the largest mipmap ≤ 2048² is used; a corrupt one falls
   back to a flat colour. Task 3 tests `huge_textures_start_at_a_smaller_mipmap`, `a_corrupt_texture_is_a_flat_colour`.
4. **An adapter without BC support** (some GL backends): expected decoded RGBA upload, same picture within tolerance.
   Task 3 test `without_bc_the_decoded_path_matches`.
5. **Cache poisoned by an older Náves version or a changed archive**: expected the stale entry is ignored and
   rebuilt. Task 2 test `a_stale_cache_entry_is_rebuilt`.

---

### Task 1: dayzmake-core with the file index

**Files:** Modify `Cargo.toml` files (version with #153), `Cargo.lock`; Test the existing suite

- [ ] **Step 1:** `cargo add` the released version (features `index`, `image`, and the ones already used); read the
  release's changes for the dependency review; `make deny`, `make check`.
- [ ] **Step 2:** Commit `build: dayzmake-core <version> for the file index` (review in the message).

### Task 2: Meshes and the cache

**Files:** Create `crates/naves-render/src/models.rs`, `crates/naves-export/src/model_cache.rs`; Test
`crates/naves-export/tests/model_cache.rs`, `crates/naves-render/tests/models.rs`

**Interfaces:**
- Produces: `pub struct ModelMesh { pub lods: Vec<LodMesh>, pub bbox: ([f32; 3], [f32; 3]) }`,
  `pub struct LodMesh { pub resolution: f32, pub positions: Vec<[f32; 3]>, pub normals: Vec<[f32; 3]>,
  pub uvs: Vec<[f32; 2]>, pub indices: Vec<u32>, pub sections: Vec<SectionDraw>, pub proxies: Vec<(String, [[f32; 4]; 3])> }`,
  `pub struct SectionDraw { pub first: u32, pub count: u32, pub texture: Option<String>, pub material: Option<String> }`;
  `pub fn load_model(path: &str, files: &FileLookup, cache: &ModelCache) -> Result<ModelMesh, ModelError>` reading the
  visual LODs (`MeshLods::Resolutions` of the resolutions below 1000) through dayzmake-core.

- [ ] **Step 1: failing tests**: `a_synthetic_model_loads_its_visual_lods`, `an_undecodable_lod_falls_back_once`,
  `the_cache_round_trips`, `a_stale_cache_entry_is_rebuilt`.
- [ ] **Step 2–4:** FAIL → implement → PASS.
- [ ] **Step 5:** Commit `feat: read and cache the game's model meshes`.

### Task 3: Textures and materials

**Files:** Create `crates/naves-render/src/textures.rs`, `crates/naves-render/src/material.wgsl`; Modify
`crates/naves-render/src/gpu.rs`; Test `crates/naves-render/tests/textures.rs` (GPU on lavapipe), logic tests

**Interfaces:**
- Produces: `pub enum TexturePixels { Bc { format: wgpu::TextureFormat, mips: Vec<(u32, u32, Vec<u8>)> },
  Rgba { mips: Vec<(u32, u32, Vec<u8>)> }, Flat([u8; 4]) }`, `pub fn texture_pixels(paa: &Paa, bc: bool) -> TexturePixels`;
  `pub struct MaterialRef { pub diffuse: String, pub normal: Option<String>, pub alpha_test: bool }`,
  `pub fn material_of(section, lod_textures, lod_materials, rvmat_reader) -> MaterialRef` (diffuse = section texture or
  the stage whose texture ends `_co`/`_ca`; normal = stage ending `_nohq`; alpha test for `_ca`).

- [ ] **Step 1: failing tests**: `dxt1_uploads_as_bc1_when_supported`, `without_bc_the_decoded_path_matches`,
  `huge_textures_start_at_a_smaller_mipmap`, `a_corrupt_texture_is_a_flat_colour`, `procedural_colours_are_flat`,
  `ca_textures_are_alpha_tested`.
- [ ] **Step 2–4:** FAIL → implement → PASS.
- [ ] **Step 5:** Commit `feat: game textures and materials in the 3D view`.

### Task 4: Proxies, LOD, instancing

**Files:** Modify `crates/naves-render/src/models.rs`, `crates/naves-render/src/objects.rs`; Test `crates/naves-render/tests/models.rs`

**Interfaces:**
- Produces: `pub fn expand_proxies(model, loader, depth_limit: u8) -> Vec<(String, [[f32; 4]; 4])>`;
  `pub fn choose_lod(mesh: &ModelMesh, screen_px: f32) -> usize`; draw batches keyed `(model, lod)`, sorted for
  determinism; instances beyond `view_distance_m × scale` dropped.

- [ ] **Step 1: failing tests**: `a_house_draws_its_window_proxies`, `a_proxy_cycle_stops_at_depth_4`,
  `a_missing_proxy_is_skipped`, `small_on_screen_picks_a_coarser_lod`, `beyond_the_view_distance_nothing_draws`,
  `one_draw_call_per_model_and_lod`.
- [ ] **Step 2–4:** FAIL → implement → PASS.
- [ ] **Step 5:** Commit `feat: proxies, levels of detail and instancing for real models`.

### Task 5: Thumbnails and the turning preview

**Files:** Modify `crates/naves/src/gui/palette.rs`, `gui/palette_list.rs`, `gui/levels/objects.rs` (preview pane:
turning model, 1.8 m figure, drag turns, wheel zooms; name, L × W × H, description, classes, path), `crates/naves-export/src/model_cache.rs`
(thumbnail PNGs: road pieces from above, others from the south-east at an angle); GUI tests

- [ ] **Step 0:** `/frontend-design:frontend-design` for the preview pane.
- [ ] **Step 1: failing tests**: `thumbnails_are_rendered_once_and_cached`, `plan_shapes_stand_in_until_a_thumbnail_exists`,
  `the_preview_follows_the_highlight_without_a_click`, `drag_turns_the_preview`.
- [ ] **Step 2–4:** FAIL → implement → PASS.
- [ ] **Step 5:** Commit `feat: rendered thumbnails and a turning preview in the model browser`.

### Task 6: `model_info` and `model_preview` for agents

**Files:** Modify `crates/naves/src/mcp/objects.rs`, `crates/naves/src/mcp/mod.rs` (two tools; read-only, no approval
in approval mode), `crates/naves/src/mcp/guide.md`, agent chat tool list, manual (MCP page), CHANGELOG; Test
`crates/naves/tests/mcp.rs`

**Interfaces:**
- `model_info { model }` → `{ path, name, description, classes, size_m: [l, w, h], footprint, mod, ports? }`
- `model_preview { model, views?: ["top" | "side" | "angle"], size_px? (≤ 1024, default 512) }` → PNG images, 1 m grid
  on the ground; rendered with `spawn_blocking`; tool error `no graphics adapter` without one.

- [ ] **Step 1: failing tests**: `model_info_returns_the_catalog_fields`, `model_preview_returns_three_pngs_by_default`,
  `size_px_over_1024_is_clamped`, `without_an_adapter_preview_is_a_tool_error`, `preview_tools_need_no_approval`.
- [ ] **Step 2–4:** FAIL → implement → PASS; `make check`.
- [ ] **Step 5:** Commit `feat: agents can look at models before placing them`.

### Task 7: Benchmark and acceptance (manual)

- [ ] **Step 1:** Add a benchmark scene (`crates/naves-render/benches/` or an example) for the design 5.9 view; record
  fps with terrain + roads and with all generated objects.
- [ ] **Step 2:** `tools/ingame-check` vs the 3D view from the same camera at three sites (a house, a bridge, a forest
  edge once vegetation exists); record in `docs/research/2026-12-xx-3d-phase4-check.md`; commit.
