<!--
SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
SPDX-License-Identifier: AGPL-3.0-or-later
-->

# 3D Phase 7: Game Ground Textures Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Near the camera the 3D view draws the ground with the game's own surface textures, blended by the masks the
build writes, as the game blends them; the 2D picture stays for the distance.

**Architecture:** The build already writes per tile a palette of four materials (ground plan) and a mask. The view
loads, per visible tile within `GROUND_DETAIL_M`, the tile's four materials' colour (`_ca`) and detail (`_nopx`)
textures through `naves-export::game_files::GameFiles` (phase 1b), and a terrain shader variant blends them by the mask's RGB channels
(black = slot 0, red, green, blue = 1–3), fading to the drape beyond the distance. Phase 2's drape input is the seam
(design 5.3).

**Tech Stack:** Rust 1.99; `naves-render` (`terrain.wgsl`, `gpu.rs`), `naves-export` (`layers::Palette`, the masks),
`naves-export::game_files::GameFiles` (`read_paa` from phase 4 Task 1) and
`dayzmake-core` `paa`.

**Spec:** `docs/superpowers/specs/2026-12-01-3d-view-design.md` 5.3 ("Game ground textures"), 7 (phase 7); the ground
plan `2026-12-05-naves-ground.md` (per-tile palettes) and `docs/formats/terrain-layers.md` (mask colours, AVGC/MAXC).

**Blocked by:** the ground plan (Task 3: `Palette`, per-tile materials) and phase 1b (`GameFiles`, `dayzmake-core`
0.7.1). Uses phase 4 Task 1 (`read_paa`) and Task 3
(`texture_pixels`) if merged; otherwise those two pieces come first here.

## Global Constraints

- AGENTS.md in full; textures only in the per-user cache.
- The blend follows what the game shows, judged by side-by-side photos (Task 3), not a guessed formula; the first
  version is a linear mask blend with both textures of a slot tiled as the build's own tile material tiles them.
- **One tiling**: the game reads it from the tile material that the build writes (`naves-export::rvmat::tile_material`:
  10 repeats per tile image for `_nopx` and `_ca`), not from a material of the game. The number becomes
  `pub const LAYER_REPEAT` there, used by the writer and by the view. `GameFiles` holds the game and the mods, not the
  build, and is not needed for it.
- `GROUND_DETAIL_M` start 300 m at full scale, a setting; beyond it the drape only.
- The 2D map and `naves build` are unchanged.

## Review Focus

1. **A tile whose palette names a material whose PAA is missing** (DLC folder absent): expected the drape on that
   tile, one warning. Task 1 test `a_missing_ground_texture_keeps_the_drape`.
2. **A palette with fewer than four slots used**: expected unused slots never sampled (no black ground). Task 2 test
   `unused_slots_are_not_sampled`.
3. **The camera far above the map** (all tiles beyond the distance): expected no ground texture is loaded. Task 1 test
   `nothing_loads_beyond_the_detail_distance`.
4. **A mask edited by a terrain stroke** (surface paint): expected only the touched tiles reload. Task 2 test
   `a_mask_change_reloads_only_its_tiles`.
5. **Seams between tiles with different palettes**: expected each side blends its own palette; the view shows what
   the game shows (Task 3 photos). Task 2 test `each_tile_uses_its_own_palette`.

---

### Task 1: Ground textures per tile

**Files:** Create `crates/naves-render/src/ground.rs`; Modify `crates/naves-export/src/rvmat.rs` (`LAYER_REPEAT`), `crates/naves/src/gui/worker.rs` (palettes and masks from
the last build); Test `crates/naves-render/tests/ground.rs`

**Interfaces:**
- Produces: `pub struct TileGround { pub tile: (u32, u32), pub slots: [Option<SlotTextures>; 4], pub mask: image::RgbImage }`,
  `pub struct SlotTextures { pub colour: TexturePixels, pub detail: TexturePixels, pub uv_scale: f32 /* LAYER_REPEAT */ }`,
  `pub fn tiles_to_load(camera, tiles, detail_m) -> Vec<(u32, u32)>`.

- [ ] **Step 1: failing tests**: `nothing_loads_beyond_the_detail_distance`, `near_tiles_load_their_four_slots`,
  `a_missing_ground_texture_keeps_the_drape`, `the_view_tiles_as_the_tile_material_does` (the written material, read
  back with `dayzmake_core::rvmat::Rvmat`, has `LAYER_REPEAT` in the transform of every layer stage).
- [ ] **Step 2–4:** FAIL → implement → PASS.
- [ ] **Step 5:** Commit `feat: load the game's ground textures for the tiles near the camera`.

### Task 2: The blend shader

**Files:** Modify `crates/naves-render/src/terrain.wgsl`, `crates/naves-render/src/terrain.rs`, `gpu.rs`; Test
`crates/naves-render/tests/ground.rs` (lavapipe)

- [ ] **Step 1: failing tests**: `a_red_mask_shows_slot_1`, `unused_slots_are_not_sampled`, `each_tile_uses_its_own_palette`,
  `the_drape_fades_in_beyond_the_distance`, `a_mask_change_reloads_only_its_tiles`.
- [ ] **Step 2–4:** FAIL → implement → PASS; `make check`.
- [ ] **Step 5:** Commit `feat: the 3D view blends the game's ground textures near the camera`; manual + CHANGELOG.

### Task 3: Compare with the game (manual)

- [ ] **Step 1:** Three sites (meadow/forest edge, rock/snow, a tile seam): `tools/ingame-check` photos and the 3D view
  from the same camera; adjust the detail tiling and blend until they agree; record in
  `docs/research/2026-12-xx-3d-ground-textures.md`; commit.
