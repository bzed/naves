<!--
SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
SPDX-License-Identifier: AGPL-3.0-or-later
-->

# Ground and Climate Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Every OSM ground tag gets its ground class, OSM wins over WorldCover, snow and sand exist, and a world
`climate` setting picks the world class and the material of each class; each terrain tile carries its own palette of
four materials.

**Architecture:** `SurfaceClass` grows to the design's class set; `surface::build_surfaces` gets the OSM ground tags
(from the feature table `Kind::Ground`) as the first source. `naves-export::layers` stops assuming one fixed material
per slot: per tile it ranks the classes by cell count, takes four into slots 0–3, maps the rest to their nearest class
and writes the tile's rvmat from that palette. `config.rs` inherits the climate's world class and adds the climate's
addons to `requiredAddons`.

**Tech Stack:** Rust 1.99; `naves-core` (`surface`, `landcover`, `osm`, `osmkind`, `project`), `naves-export`
(`layers`, `rvmat`, `config`, `generate`), `dayzmake-core` config index (feature `index`) for the in-game spike's
class checks.

**Spec:** `docs/superpowers/specs/2026-11-28-ground-and-vegetation-design.md` (sections 1–5.2, 5.7, 5.8 ground rules)

**Order:** after the rail and water plans in the agreed order; it does not depend on their code (water beds stay
soil as today until the water plan lands, then its bed class takes the first row).

## Global Constraints

- AGENTS.md in full; no game data in tests (material names are strings we write; the install is read at run time).
- **Four slots per tile** (black, red, green, blue = slots 0–3); no fifth slot.
- Climate setting `[world] climate = "temperate" | "cold" | "dry"`, default `temperate`; world classes: temperate
  `Enoch` (today), cold and dry as the spike finds (`Sakhal`? Nasdara's class) — Task 1 decides, the plan's tests use
  the constants Task 1 commits.
- Snow line `[ground] snow_line_m` real metres, defaults temperate 2900, cold 1200, dry 4500; grass line
  `[ground] grass_line_m` real metres, default 2100 (today's constant). Both in real metres, compared after
  `scale.height` as today's `grass_limit_m` does.
- Old projects without the new settings build the same ground as before except where OSM ground tags now apply
  (design 6: the regression test pins the new result).
- New rules: `ground_class_merged` (information, share per class), `ground_material_missing` (warning).
- CHANGELOG `Added`/`Changed` lines; manual: project files page (`[world] climate`, `[ground]`), a ground page.

## Review Focus

1. **A tile where five or more classes are about equally common**: expected four kept, the rest merged by the fixed
   table, merges reported, no seam artefact in the mask (merged cells take the slot of their target). Task 3 test
   `five_equal_classes_merge_the_rarest_by_the_table`.
2. **Overlapping OSM ground areas** (a `landuse=meadow` inside `natural=scrub` inside `landuse=forest`): expected the
   smallest area wins (most specific drawing), deterministic. Task 2 test `the_smallest_overlapping_area_wins`.
3. **A climate whose DLC addon folder is missing on this machine**: expected `ground_material_missing` and the
   temperate material for that class, the build continues. Task 4 test `a_missing_climate_material_falls_back_and_warns`.
4. **A project with `climate = "arctic"`**: expected a project-file error naming the allowed values, not a default.
   Task 4 test `an_unknown_climate_is_an_error`.
5. **Neighbouring tiles with different palettes**: expected the mask colour of a class at the shared edge is that of
   each tile's own slot; nothing reads a neighbour's palette. Task 3 test `each_tile_writes_its_own_palette`.

---

## File Structure

| File | Responsibility |
|---|---|
| `docs/formats/terrain-layers.md` | Task 1 findings appended: per-tile palettes, seams, mixed surface addons, world classes |
| `crates/naves-core/src/surface.rs` | the class set, OSM ground source, snow line |
| `crates/naves-core/src/surface/osm_ground.rs` | OSM ground tags → class, area precedence |
| `crates/naves-core/src/climate.rs` | `Climate`, world class, material per class per climate |
| `crates/naves-core/src/project.rs` | `[world] climate`, `[ground]` settings |
| `crates/naves-export/src/layers.rs` | per-tile palette, merging, masks |
| `crates/naves-export/src/rvmat.rs` | tile rvmat from a palette |
| `crates/naves-export/src/config.rs` | world class and `requiredAddons` from the climate |

---

### Task 1: Slot and climate spike (manual, gates Tasks 3 and 4)

- [ ] **Step 1:** Synthetic 1 km project, two neighbouring tiles: tile A palette `en_grass1, en_stones, en_forest_con,
  en_soil`, tile B `sakhal_snow, en_stones, nasdara_sand, en_grass2`; a strip of grass crossing the seam. Build with a
  hand-patched rvmat (scratch branch, not committed) and add `DZ_Surfaces_Sakhal`, `DZ_Surfaces_Nasdara` (names from
  the config index: `dayzmake api config CfgPatches` on the install) to `requiredAddons`.
- [ ] **Step 2:** `tools/ingame-check` photos at the seam and on each material; check clutter on snow/sand tiles.
- [ ] **Step 3:** With the config index, find the world classes for cold and dry (`CfgWorlds` → `Sakhal`, Nasdara's)
  and what inheriting them brings (weather, temperature, snowfall entries).
- [ ] **Step 4:** Append findings to `docs/formats/terrain-layers.md` (per-tile palettes work or not, seam look,
  mixed addons, clutter, world classes, DLC note); commit `docs: per-tile ground palettes and climate worlds checked in game`.
  If per-tile palettes do not work, stop and bring it to the maintainer: Tasks 3–4 change shape.

### Task 2: Ground classes and the OSM ground source

**Files:** Modify `crates/naves-core/src/surface.rs`, `crates/naves-core/src/landcover.rs`, `crates/naves-core/src/osm.rs`
(stop dropping grass/forest tags for ground; the road-related comment goes); Create `crates/naves-core/src/surface/osm_ground.rs`;
Test `crates/naves-core/tests/surface.rs`

**Interfaces:**
- Produces: `SurfaceClass` gains `Snow, Sand, Meadow, Scrub, Farmland, Orchard, ForestConifer, ForestDeciduous,
  Settlement, WaterBed` beside `Grass, Rock, Forest (= ForestConifer, kept as an alias for old code paths during the
  change), Soil, Tarmac`; `pub fn osm_ground_class(tags: &BTreeMap<String, String>, climate: Climate) -> Option<SurfaceClass>`
  per the table of design 5.2; `SurfaceSources` gains `osm_ground: Vec<(LandPolygon, SurfaceClass)>`; order of
  sources: water bed, tarmac, OSM ground (smallest area first), WorldCover (`surface_of(code, climate)`: 60 → Sand in
  `dry`, else Rock; 70 → Snow), procedural (rock by slope or above the grass line, snow above the snow line, else grass).

- [ ] **Step 1: failing tests** (one per table row, design 6): `an_osm_meadow_over_worldcover_cropland_is_meadow`,
  `worldcover_snow_is_snow`, `a_dry_climate_turns_worldcover_bare_into_sand`, `allotments_are_grass`,
  `farmland_is_farmland`, `the_smallest_overlapping_area_wins`, `above_the_snow_line_is_snow`,
  `the_grass_line_setting_moves_the_rock_line`, `an_old_project_builds_the_pinned_ground` (synthetic project; golden
  grid committed).
- [ ] **Step 2–4:** FAIL → implement → PASS.
- [ ] **Step 5:** Commit `feat: OSM ground tags, snow and sand as ground classes`.

### Task 3: Per-tile palettes

**Files:** Modify `crates/naves-export/src/layers.rs` (replace the fixed `SURFACES` slot order by a palette per tile),
`crates/naves-export/src/rvmat.rs` (`tile_material` takes the palette); Test `crates/naves-export/tests/layers.rs`

**Interfaces:**
- Produces: `pub struct Palette { pub slots: [Option<SurfaceClass>; 4] }`,
  `pub fn tile_palette(counts: &BTreeMap<SurfaceClass, u32>) -> (Palette, BTreeMap<SurfaceClass, SurfaceClass>)`
  (the four largest by count, ties by class order; every other class mapped by `nearest(class)` — fixed table:
  Meadow → Grass, Farmland → Soil, Settlement → Soil, Orchard → Grass, Scrub → Grass, Snow → Rock, Sand → Soil,
  ForestConifer ↔ ForestDeciduous, WaterBed → Soil, Tarmac → Soil; if the target is not in the palette, follow the
  table again, last resort slot 0); `tile_material(grid, tx, ty, prefix, &Palette, &Materials)`;
  `LayerSet.merged: BTreeMap<SurfaceClass, u64>` for `ground_class_merged`.

- [ ] **Step 1: failing tests**: `four_classes_fill_four_slots`, `five_equal_classes_merge_the_rarest_by_the_table`,
  `each_tile_writes_its_own_palette`, `the_mask_colour_follows_the_tile_slot`, `merges_are_counted`.
- [ ] **Step 2–4:** FAIL → implement → PASS.
- [ ] **Step 5:** Commit `feat: four ground materials per tile, chosen per tile`.

### Task 4: Climate

**Files:** Create `crates/naves-core/src/climate.rs`; Modify `crates/naves-core/src/project.rs`,
`crates/naves-export/src/config.rs` (world class, `requiredAddons` from the materials used),
`crates/naves-export/src/layers.rs` (`Materials` per climate), `crates/naves-export/src/generate.rs` (checks), manual, CHANGELOG;
Test `crates/naves-core/tests/project.rs`, `crates/naves-export/tests/config.rs`, `crates/naves-export/tests/layers.rs`

**Interfaces:**
- Produces: `pub enum Climate { Temperate, Cold, Dry }` (serde lowercase, default Temperate);
  `Climate::world_class(self) -> &'static str` (from Task 1); `pub struct Material { pub name: &'static str,
  pub addon: &'static str, pub nopx: String, pub ca: String }`; `pub fn material(class: SurfaceClass, climate: Climate)
  -> Material` per design 5.1 (temperate: `en_grass1`, `en_flowers1` for meadow, `en_stones`, `en_forest_con`/`_dec`,
  `en_soil`, `en_stubble` for farmland, snow `sakhal_snow`, sand `nasdara_sand`; cold and dry columns as the design
  table); `Project.world.climate`, `Project.ground { snow_line_m: Option<f64>, grass_line_m: f64 }`.
  At build time a material whose PBO is missing (checked with the install's addons folders) falls back to the
  temperate material and reports `ground_material_missing`.

- [ ] **Step 1: failing tests**: `climate_round_trips_and_defaults_to_temperate`, `an_unknown_climate_is_an_error`,
  `cold_inherits_the_cold_world_class`, `required_addons_list_the_used_surface_addons` (sorted, no duplicates),
  `a_missing_climate_material_falls_back_and_warns`, `snow_line_defaults_by_climate`.
- [ ] **Step 2–4:** FAIL → implement → PASS; `make check`.
- [ ] **Step 5:** Commit `feat: a world climate picks the world class and the ground materials`.

### Task 5: Game check (manual)

- [ ] **Step 1:** Build Berchtesgaden 2048 (temperate) and two small synthetic maps (`cold`, `dry`).
- [ ] **Step 2:** `tools/ingame-check` sites: a meadow in a forest clearing, the Watzmann's snow, a glacier, a tile
  seam with different palettes; the cold and dry maps' weather and clutter.
- [ ] **Step 3:** Record merges per class from the report and the photos in `docs/research/2026-12-xx-ground-results.md`; commit.
