<!--
SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
SPDX-License-Identifier: AGPL-3.0-or-later
-->

# 3D Phase 4: Real Models Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

> **Changed 2026-12-26:** Tasks 1 to 4 and 7 are replaced by the smaller
> `docs/superpowers/specs/2026-12-26-simple-models-design.md` (maintainer's decision). Tasks 5 and 6 stay open.

**Goal:** Every object in the 3D view is drawn with the game's visual mesh, textures and proxies in its resting pose,
with LOD choice, instancing and a per-user cache; the browser shows rendered thumbnails and a turning preview; agents
get `model_info` and `model_preview`.

**Architecture:** `naves-render::models` turns `dayzmake-core` readings (ODOL visual LOD meshes with sections and
proxies, `.rvmat` stages, PAA mipmaps) into GPU meshes and textures, cached per user. A material shader draws diffuse
with alpha test and a normal map. Instances are batched per (model, LOD); LOD by screen size; beyond the view distance
the drape stands in. Stand-ins of phase 3 remain the fallback for any model that does not read. Thumbnails and the
agent's previews come from `dayzmake_core::render`, which draws on the CPU; the turning preview uses our renderer.

**Tech Stack:** Rust 1.99; `dayzmake-core` ≥ 0.7.3 with `index` + `render` (which includes `image`), reached through
phase 1b's `naves-export::game_files::GameFiles`; `naves-render` (wgpu: BC textures where `Features::TEXTURE_COMPRESSION_BC` exists), `naves` GUI and MCP.

**Spec:** `docs/superpowers/specs/2026-12-01-3d-view-design.md` sections 5.0 items 1–4, 5.1 (thumbnails, preview),
5.4 (real models), 5.9, 5.10 (`model_info`, `model_preview`), 7 (phase 4).

**Blocked by:** phase 3 merged (and with it phase 1b, which bumps `dayzmake-core` to 0.7.2 and adds `GameFiles`).
Tasks 5 (thumbnails only) and 6 need phase 1b alone and can come before phase 3; Task 6 also needs
bzed/dayzmake#174 (the turn of the camera), released in 0.7.2 as `render::Turn`. Readers that are missing in
dayzmake-core still go there first, not into Náves (design 5.0).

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
- Thumbnails and `model_preview` use `dayzmake_core::render` and need no graphics adapter.
- **Caches in Náves' own folder** (maintainer, 2026-12-24): pictures in `tools.cache_dir.join("pictures")` through
  `PictureCache::new(dir, version)`, meshes beside them; never a path of dayzmake.
- Coordinates: the vertices of the ODOL reader and the catalogue's boxes are in model space, relative to the bounding
  centre, and a world-file matrix applies to them directly. `render::Scene` has the coordinates of the author
  (vertex + centre). A proxy's transform places the author coordinates of the proxy model:
  `transform * (vertex + centre of the proxy model)`.
- **Reversed classes**: when `ModelCatalog::map_entry` is `reversed` (a mod's `Land_` class; none in the game), the game
  turns the object by 180°. The world matrix stays as the build writes it, so the mesh is turned: `reversed_point` on
  the positions and normals of the model and of its expanded proxies, in model space. This is done after the mesh
  cache, whose files stay in the axes of the model file. The box of phase 3 is turned already.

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

### Task 1: Textures and materials through `GameFiles`

The bump to 0.7.2 and `GameFiles` come from phase 1b Task 1. This task adds what models need on top: a model names its
textures and `.rvmat`s by game path, often in another PBO or mod than the model.

**Files:** Modify `crates/naves-export/src/game_files.rs`; Test `crates/naves-export/tests/game_files.rs`

**Interfaces:**
- Produces: `impl GameFiles { pub fn read_paa(&self, path: &str) -> Result<Paa, GameFilesError>;
  pub fn read_rvmat(&self, path: &str) -> Result<Rvmat, GameFilesError>; }` and `pub fn texture_key(path: &str) -> Option<String>`
  that strips a leading `\`, keeps procedural textures (`#(argb,…)`) out (`None`; Task 3 colours them with `dayzmake_core::rvmat::procedural_colour`), and adds `.paa` when the path has
  no extension (configs and rvmats often leave it out); both read through `read_many` so a model's textures cost one
  header read per PBO.

- [ ] **Step 1: failing tests**: `a_mod_texture_hides_the_game_texture`, `texture_paths_without_extension_find_the_paa`,
  `procedural_textures_are_not_looked_up`, `a_texture_in_another_pbo_than_the_model_is_found`,
  `a_missing_texture_is_an_error_not_a_panic`; synthetic PBOs written with `dayzmake-core`'s PBO writer.
- [ ] **Step 2–4:** FAIL → implement → PASS.
- [ ] **Step 5:** Commit `feat: read model textures and materials by game path`.

### Task 2: Meshes and the cache

**Files:** Create `crates/naves-render/src/models.rs`, `crates/naves-export/src/model_cache.rs`; Test
`crates/naves-export/tests/model_cache.rs`, `crates/naves-render/tests/models.rs`

**Interfaces:**
- Produces: `pub struct ModelMesh { pub lods: Vec<LodMesh>, pub bbox: ([f32; 3], [f32; 3]) }`,
  `pub struct LodMesh { pub resolution: f32, pub positions: Vec<[f32; 3]>, pub normals: Vec<[f32; 3]>,
  pub uvs: Vec<[f32; 2]>, pub indices: Vec<u32>, pub sections: Vec<SectionDraw>, pub proxies: Vec<(String, [[f32; 4]; 3])> }`,
  `pub struct SectionDraw { pub first: u32, pub count: u32, pub texture: Option<String>, pub material: Option<String> }`;
  `pub fn load_model(path: &str, files: &GameFiles, cache: &ModelCache) -> Result<ModelMesh, ModelError>` reading the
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
  `one_draw_call_per_model_and_lod`, `a_reversed_land_class_turns_the_mesh_and_its_proxies`.
- [ ] **Step 2–4:** FAIL → implement → PASS.
- [ ] **Step 5:** Commit `feat: proxies, levels of detail and instancing for real models`.

### Task 5: Thumbnails and the turning preview

**Files:** Create `crates/naves-export/src/thumbnails.rs`; Modify `crates/naves-export/Cargo.toml` (feature `render`),
`crates/naves/src/gui/palette.rs`, `gui/palette_list.rs`, `gui/worker.rs`, `gui/levels/objects.rs` (preview pane:
turning model, 1.8 m figure, drag turns, wheel zooms; name, L × W × H, description, classes, path); Test
`crates/naves-export/tests/thumbnails.rs`, GUI tests

**Interfaces:**
- Consumes: `render::{model_scene, render, entry_scene_options, LookupAssets, PictureCache, PictureKey, RenderOptions,
  View}`; `ModelCatalog::map_entry` (phase 1b), so that a thumbnail shows what the map places.
- Produces: `pub fn thumbnail(catalog: &ModelCatalog, model: &str, size_px: u32, pictures: &PictureCache)
  -> Result<Vec<u8> /* PNG */, ThumbnailError>`. Options: `RenderOptions::new(size, size, Some(view))
  .without_decorations().with_background([0, 0, 0, 0])`; `View::Top` for road pieces and junctions, else
  `View::Angled`. `View::Angled` looks from the south-west; the design's south-east is dropped, any fixed corner does.
- The worker draws the visible rows first, on at most 4 threads with one `LookupAssets` each. Median 4 ms per picture,
  95 % below 60 ms, the slowest about 1 s; all 8422 placeable world models in 26 s, 0.2 s when the cache has them
  (0.7.1, 2026-12-24). So no batch run at the start is needed.
- `PictureCache` limits its folder to 256 MiB and removes the oldest pictures itself.

- [ ] **Step 0:** `/frontend-design:frontend-design` for the preview pane.
- [ ] **Step 1: failing tests**: `thumbnails_are_rendered_once_and_cached`, `the_pictures_are_in_the_given_folder`,
  `a_thumbnail_has_a_transparent_background`, `road_pieces_are_drawn_from_above`,
  `plan_shapes_stand_in_until_a_thumbnail_exists`, `a_model_that_does_not_draw_keeps_its_plan_shape`,
  `the_preview_follows_the_highlight_without_a_click`, `drag_turns_the_preview`.
- [ ] **Step 2–4:** FAIL → implement → PASS.
- [ ] **Step 5:** Commit `feat: rendered thumbnails and a turning preview in the model browser`.

### Task 6: `model_info` and `model_preview` for agents

**Files:** Modify `crates/naves/src/mcp/objects.rs`, `crates/naves/src/mcp/mod.rs` (two tools; read-only, no approval
in approval mode), `crates/naves/src/mcp/guide.md`, agent chat tool list, manual (MCP page), CHANGELOG; Test
`crates/naves/tests/mcp.rs`

**Interfaces:**
- `model_info { model }` → `{ path, name, description, classes, size_m: [l, w, h], footprint, mod, ports? }`: `ports` from the road
  catalog (`PieceCatalog`, by model path: start and end of a piece or a bridge, also the side ports of a junction) as
  `{ x, z, heading_deg }`, the rest from `ModelInfo`. A model that is not in the road catalog has no `ports`.
- `model_preview { model, views?: ["top" | "side" | "angle"], turn_deg?: 0 | 90 | 180 | 270 (default 0),
  size_px? (≤ 1024, default 512) }` → PNG images drawn by
  `dayzmake_core::render` with its decorations (metre grid with labels, ground line, size), in `spawn_blocking`, through
  the same `PictureCache`. `size_px` below 64, the smallest picture of the core, is raised to 64.
- `turn_deg` turns the camera around the model for every view of the call, so that an agent can see all four sides, for
  example to find the door of a house before it turns it towards a road. It is the option of
  `render::RenderOptions` that bzed/dayzmake#174 adds; the plan assumes a released `dayzmake-core` with it
  (maintainer, 2026-12-24), and this task raises the version to that release. The guide says which side each view
  shows at 0 and which way the turn goes, as the core documents it.

- [ ] **Step 1: failing tests**: `model_info_returns_the_catalog_fields`, `model_info_of_a_junction_has_its_ports`,
  `model_preview_returns_three_pngs_by_default`,
  `size_px_is_held_to_64_and_1024`, `an_unknown_model_is_a_tool_error`, `a_turn_of_180_shows_the_back`,
  `a_turn_that_is_not_a_quarter_is_a_tool_error`, `preview_tools_need_no_approval`.
- [ ] **Step 2–4:** FAIL → implement → PASS; `make fastcheck`.
- [ ] **Step 5:** Commit `feat: agents can look at models before placing them`.

### Task 7: Benchmark and acceptance (manual)

- [ ] **Step 1:** Add a benchmark scene (`crates/naves-render/benches/` or an example) for the design 5.9 view; record
  fps with terrain + roads and with all generated objects.
- [ ] **Step 2:** `tools/ingame-check` vs the 3D view from the same camera at three sites (a house, a bridge, a forest
  edge once vegetation exists); record in `docs/research/2026-12-xx-3d-phase4-check.md`; commit.
