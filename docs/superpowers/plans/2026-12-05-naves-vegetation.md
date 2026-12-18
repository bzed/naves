<!--
SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
SPDX-License-Identifier: AGPL-3.0-or-later
-->

# Forests, Hedges and Trees Implementation Plan

> **Superseded** on 2026-12-18 by `2026-12-18-naves-vegetation.md` (the map as built, the object budget first;
> see section 9 of the design). Kept for the record; do not implement from this file.

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Forests, scrub, orchards, hedges, tree rows, tree groups and single trees from OSM and WorldCover, with the
right models for place, altitude and climate, placed by a seeded, tile-stable fill mechanism that later generators
(fences, power lines, the 3D vegetation brush) reuse.

**Architecture:** A new module `naves_core::fill` is the generic mechanism: a `FillArea`/`FillLine`/`FillPoint` plus a
`FillPreset` (weighted models, spacing, density, slope limit, size mix) and an exclusion mask go in, `PlacedObject`s with
stable ids come out, by Poisson-disc sampling per 256 m tile with neighbour checks. `naves_core::vegetation` turns the
map into fills: forest outline, bands, the tag file of models, the fill table. Edits to trees are matched by id, then by
place. The stage runs after the earthwork and the ground classes.

**Tech Stack:** Rust 1.99; `naves-core` (`surface`, `landcover`, `osm`, `objects`, `edits`, `project`), `naves-export`
(`generate`, a new tree-catalog reader); a Poisson-disc crate and a seeded RNG crate chosen by review in Task 1;
`dayzmake-core` 0.6.3 `index::models` and `odol` (bounding boxes).

**Spec:** `docs/superpowers/specs/2026-11-28-ground-and-vegetation-design.md` (sections 3, 4, 5.3–5.8, 6) and, for the
fill API's shape, `docs/superpowers/specs/2026-12-01-3d-view-design.md` 5.8.

**Depends on:** the ground plan (`2026-12-05-naves-ground.md`, forest floor follows the forest type; climate). The
exclusion mask uses rails and water beds when those stages are on; with them off it uses what exists.

## Global Constraints

- AGENTS.md in full; crate search and review before writing Poisson sampling or an RNG; the review goes into the
  commit message; `make deny` after `Cargo.toml` changes.
- **Seed:** `[world] seed: u64` in the project (new, default 0 for old projects, written explicitly for new ones);
  every random choice draws from `hash(seed, feature id, tile index)` → RNG; no thread-order dependence.
- **Units** (design 5.5): spacing, row/hedge intervals, densities per ha are map metres; edge band width, cluster and
  hole sizes, riparian strip are real metres × `scale.horizontal`; exclusion distances are map metres at game size.
- Figures exactly as design 5.3–5.5 (all **[my call]**): exclusion: roads half width + 3, paths 1, rails bed + 4, water
  bank + 2, buildings footprint + 3, `power=line` 15 each side, `minor_line` 4, aerialways 10, pistes 15; no trees above
  45°, density halved 35°–45°; tile 256 m; forest 6 m min spacing ~250/ha, sizes 3:2:1 = 50:35:15 %; edge band 15 m
  real; undergrowth 1 bush / 200 m²; scrub 3 m + 1 tree / 400 m²; orchard rows 8 m × 6 m; tree row every 8 m; hedge
  every 1.5 m ± 0.3 m; riparian 10 m real, 1 / 150 m²; clusters < 0.1 ha real → group fill, holes < 0.05 ha real closed;
  scale 0.9–1.1; tree edits match by id then within 3 m.
- `[vegetation] density = 1.0` scales all fills; the default fill densities are set by the measurement of Task 9.
- `data/vegetation-tags.toml` holds model names and our tags only; parsed as untrusted input with a fuzz target.
- Each task adds to `validate::Rule` the ids it emits (with their manual entry); Task 8 adds the rest.
- New rules: `tree_on_road`, `tree_in_water`, `tree_on_rail`, `tree_in_building`, `tree_above_tree_line`,
  `vegetation_model_missing`, `vegetation_model_untagged` (information).
- `VEGETATION_ENABLED: bool = false` until the Task 9 measurement and game check; a test pins the build unchanged.

## Review Focus

1. **A forest polygon with 50 000 vertices or a self-intersecting OSM wood**: expected no panic, the fill clips with
   a robust point-in-polygon (even-odd) and the build time stays linear. Task 2 test
   `a_self_intersecting_area_fills_by_even_odd_and_does_not_panic`.
2. **A change in one tile** (a road nudged): expected only that tile and its 8 neighbours get new points; other trees
   keep their ids. Task 2 test `a_change_moves_only_the_tile_and_its_neighbours`.
3. **A tag file naming a model the install lacks, or a model listed twice with different tags**: expected
   `vegetation_model_missing` and the model skipped; a duplicate is a parse error naming both lines. Task 4 tests
   `a_missing_model_is_skipped_and_reported`, `a_duplicate_model_is_a_parse_error`.
4. **An edited tree whose generated tree moved 2 m after a rebuild**: expected the edit follows the nearest tree of the
   same model within 3 m; beyond, the orphan rule. Task 7 tests `an_edit_follows_its_tree_within_3_m` and
   `an_edit_beyond_3_m_becomes_a_placed_object_or_exclusion`.
5. **A huge map at density 1.0 with a low object budget**: expected the build reports trees per km² and does not
   allocate per tree before clipping (stream per tile). Task 9 measurement, and Task 2 test
   `fill_streams_per_tile` (peak memory on a 4 km synthetic forest under a cap set in the test).

---

## File Structure

| File | Responsibility |
|---|---|
| `crates/naves-core/src/fill.rs` | public fill API: `FillPreset`, `FillArea`, `FillLine`, `FillPoint`, `ExclusionMask`, `fill_*` |
| `crates/naves-core/src/fill/poisson.rs` | tiled Poisson-disc sampling (wraps the chosen crate) |
| `crates/naves-core/src/fill/rng.rs` | seed derivation |
| `crates/naves-core/src/vegetation.rs` | switch, constants, stage entry |
| `crates/naves-core/src/vegetation/outline.rs` | forest outline, clusters, holes, OSM add/remove |
| `crates/naves-core/src/vegetation/bands.rs` | altitude bands and leaf type per cell |
| `crates/naves-core/src/vegetation/tags.rs` | the tag file reader |
| `crates/naves-core/src/vegetation/fills.rs` | the fill table (forest, edge, undergrowth, scrub, orchard, rows, hedges, groups, single, riparian) |
| `crates/naves-export/src/tree_catalog.rs` | the install's plant models with bounding boxes, cached |
| `data/vegetation-tags.toml` | the tag file (names only) |
| `fuzz/fuzz_targets/vegetation_tags.rs` | fuzz target + seeds |

---

### Task 1: Crates and the seed

**Files:** Modify `Cargo.toml`, `crates/naves-core/Cargo.toml`, `crates/naves-core/src/project.rs` (`world.seed`);
Create `crates/naves-core/src/fill/rng.rs`; Test `crates/naves-core/tests/project.rs`, `crates/naves-core/tests/fill.rs`

**Interfaces:**
- Produces: `pub fn rng_for(seed: u64, parts: &[&str], tile: (i32, i32)) -> impl rand_core::RngCore` (or the reviewed
  crate's type) — the same inputs always give the same stream; `Project.world.seed`.

- [ ] **Step 1:** Review `fast_poisson`, `poisson-diskus`, `poisson_diskus`, and for the RNG `rand_chacha`, `rand_pcg`,
  `rand_xoshiro` per AGENTS.md (source read, advisories, maintenance, licence, `no panics on input`, determinism across
  platforms and versions). Write the result in the commit message. If no Poisson crate supports a fixed seed and a
  bounded region with an existing-point set, write Bridson's algorithm in `fill/poisson.rs` and say why.
- [ ] **Step 2: failing tests**: `seed_round_trips_and_defaults_to_0`, `rng_for_is_stable` (pinned first 4 values for
  a fixed input — guards against a crate update changing the stream), `rng_for_differs_by_tile_and_part`.
- [ ] **Step 3–4:** implement → PASS; `make deny`.
- [ ] **Step 5:** Commit `build: seeded RNG and Poisson-disc sampling for fills` (with the review).

### Task 2: The fill mechanism

**Files:** Create `crates/naves-core/src/fill.rs`, `fill/poisson.rs`; Test `crates/naves-core/tests/fill.rs`

**Interfaces:**
- Produces (the 3D vegetation brush builds `FillArea`s from strokes — keep this shape):
  ```rust
  pub struct FillPreset { pub id: String, pub models: Vec<(String, f64 /* weight */)>, pub spacing_m: f64,
      pub density_per_ha: f64, pub max_slope_deg: f64, pub half_density_from_deg: f64,
      pub scale: (f64, f64), pub tilt_deg: f64 }
  pub enum FillMode { Add, Clear }
  pub struct FillArea { pub id: String, pub rings: Vec<Vec<(f64, f64)>>, pub preset: String,
      pub density_factor: f64, pub mode: FillMode }
  pub struct FillLine { pub id: String, pub points: Vec<(f64, f64)>, pub preset: String, pub interval_m: f64,
      pub side_jitter_m: f64 }
  pub struct FillPoint { pub id: String, pub at: (f64, f64), pub preset: String }
  pub struct ExclusionMask { /* raster at 1 m or a list of buffered shapes; builder's choice */ }
  impl ExclusionMask { pub fn blocked(&self, at: (f64, f64), radius_m: f64) -> bool; }
  pub struct FillContext<'a> { pub seed: u64, pub heightmap: &'a Heightmap, pub mask: &'a ExclusionMask,
      pub presets: &'a BTreeMap<String, FillPreset>, pub radius: &'a dyn Fn(&str) -> f64 /* crown radius from bbox */,
      pub density_field: &'a dyn Fn((f64, f64)) -> f64 }
  pub fn fill(ctx: &FillContext<'_>, areas: &[FillArea], lines: &[FillLine], points: &[FillPoint])
      -> Vec<PlacedObject>;    // ids "veg/<feature>/<tile>/<n>"; sorted by id
  ```
  `Clear` areas win over every `Add` area and remove generated points inside them. Spacing never below the two crowns'
  radii. Tile 256 m, each tile's RNG from `rng_for(seed, [feature id], tile)`, points within `spacing` of a border
  checked against the neighbour tile's points.

- [ ] **Step 1: failing tests**: `poisson_spacing_holds`, `output_is_identical_across_runs`,
  `a_change_moves_only_the_tile_and_its_neighbours`, `nothing_inside_the_mask`, `clear_wins_over_add`,
  `slope_rules_drop_and_halve`, `lines_place_at_intervals_with_jitter`, `a_self_intersecting_area_fills_by_even_odd_and_does_not_panic`,
  `fill_streams_per_tile`.
- [ ] **Step 2–4:** FAIL → implement → PASS.
- [ ] **Step 5:** Commit `feat: a seeded, tile-stable fill mechanism`.

### Task 3: The tree catalog from the install

**Files:** Create `crates/naves-export/src/tree_catalog.rs`; Modify `crates/naves-export/Cargo.toml` (`dayzmake-core`
feature `index`); Test `crates/naves-export/tests/tree_catalog.rs`

**Interfaces:**
- Produces: `pub struct TreeModel { pub path: String, pub bbox_min: [f32; 3], pub bbox_max: [f32; 3], pub pbo: String }`,
  `pub fn tree_catalog(tools: &Tools, cache_dir: &Path) -> Result<Vec<TreeModel>, CatalogReadError>`: every model under
  `dz\plants`, `dz\plants_bliss`, `dz\plants_sakhal`, `dz\plants_nasdara` (via `dayzmake_core::index::models` over the
  game root — it reads `addons`, `sakhal/addons`, `nasdara/addons`), bbox from `Odol::read` (listing only), cached by
  PBO stamps like the road catalog.

- [ ] **Step 1: failing tests**: `tree_catalog_reads_plant_pbos_in_every_addons_folder` (synthetic install made with
  the test PBO helper and the ODOL test builder), `the_catalog_is_cached_by_stamps`, `an_unreadable_model_is_a_warning`.
- [ ] **Step 2–4:** FAIL → implement → PASS.
- [ ] **Step 5:** Commit `feat: read the game's plant models for the vegetation`.

### Task 4: The tag file

**Files:** Create `crates/naves-core/src/vegetation/tags.rs`, `data/vegetation-tags.toml`, `fuzz/fuzz_targets/vegetation_tags.rs`
(+ seeds in `fuzz/corpus/vegetation_tags/`, run in `make test`); Test `crates/naves-core/tests/vegetation_tags.rs`

**Interfaces:**
- Produces: `pub struct TreeTags { pub species: String, pub leaf: Leaf, pub form: Form, pub size: u8, pub stand: Stand,
  pub climate: Vec<Climate>, pub variant: Option<Variant> }`, `pub fn read_tags(text: &str) -> Result<BTreeMap<String,
  TreeTags>, TagsError>` (limits: 100 000 entries, 256-char names), `pub fn check(tags, catalog) -> Vec<Violation>`.
  First content by name rules (Latin species from the name, size from the digit, stand letters — **verify** by
  rendering a few models with the MCP or in game, as the design asks) — names only.

- [ ] **Step 1: failing tests**: `tags_parse`, `a_duplicate_model_is_a_parse_error`, `a_missing_model_is_skipped_and_reported`,
  `an_untagged_model_is_information`, `the_shipped_tag_file_parses`.
- [ ] **Step 2–4:** FAIL → implement → PASS (fuzz 10 s).
- [ ] **Step 5:** Commit `feat: the vegetation tag file`.

### Task 5: Forest outline, bands and the exclusion mask

**Files:** Create `crates/naves-core/src/vegetation/outline.rs`, `vegetation/bands.rs`; Modify `crates/naves-core/src/project.rs`
(`[[vegetation.band]]`, defaults per climate); Test `crates/naves-core/tests/vegetation.rs`

**Interfaces:**
- Produces: `pub fn forest_outline(cover: &LandCover, osm: &OsmGround, scale: &Scale) -> ForestOutline` with
  `areas: Vec<FillArea-shaped rings>, groups: Vec<rings>` (clusters < 0.1 ha real → groups, holes < 0.05 ha real
  closed, OSM forest/wood added, OSM meadow/grass/farmland/water/lot/building/power corridor removed);
  `pub struct Band { pub below_m: f64, pub mix: Vec<(Selector, f64)>, pub density: f64 }`,
  `pub fn forest_type_at(cell, osm_leaf: Option<Leaf>, bands: &[Band]) -> BandPick`;
  `pub fn exclusion_mask(net, rails, water, lots, buildings, power, pistes) -> ExclusionMask` with the distances of
  Global Constraints.

- [ ] **Step 1: failing tests**: `small_clusters_become_groups`, `small_holes_close`, `an_osm_meadow_cuts_a_clearing`,
  `osm_leaf_type_wins_over_the_band`, `bands_pick_by_real_height`, `the_mask_keeps_roads_rails_water_lots_buildings_free`,
  `power_lines_get_their_corridor`.
- [ ] **Step 2–4:** FAIL → implement → PASS.
- [ ] **Step 5:** Commit `feat: forest outline, altitude bands and the exclusion mask`.

### Task 6: The fill table and the stage

**Files:** Create `crates/naves-core/src/vegetation.rs` (switch), `vegetation/fills.rs`; Modify
`crates/naves-export/src/generate.rs` (stage after earthwork and ground; floor under forest follows its type;
`Stages::vegetation`), `crates/naves-core/src/project.rs` (`[[fill]]` overrides, `[vegetation] density`); Test
`crates/naves-core/tests/vegetation.rs`, `crates/naves-export/tests/generate.rs`

**Interfaces:**
- Produces: `pub fn presets(climate: Climate, tags: &BTreeMap<String, TreeTags>, overrides: &[FillPreset])
  -> BTreeMap<String, FillPreset>` with the ids `forest`, `forest_edge`, `undergrowth`, `scrub`, `orchard`, `tree_row`,
  `hedge`, `tree_group`, `single_tree`, `riparian` (the 3D brush lists these); `pub fn vegetation_fills(...) ->
  (Vec<FillArea>, Vec<FillLine>, Vec<FillPoint>)`; dry climate: palms/fig/oleander only within 200 m of water or
  settlement; cold: `winter`/`frozen` variants on snow cells.

- [ ] **Step 1: failing tests**: one per fill row of design 5.5 (`a_forest_fills_at_about_250_per_ha`, `edges_get_bushes`,
  `an_orchard_is_in_rows`, `a_hedge_is_every_1_5_m`, `a_tree_row_keeps_8_m_at_any_scale`, `a_single_osm_tree_uses_its_species`,
  `riparian_strips_follow_streams_outside_forest`), `no_palms_in_the_alps`, `nothing_above_the_tree_line`,
  `with_vegetation_off_the_build_is_unchanged`.
- [ ] **Step 2–4:** FAIL → implement → PASS.
- [ ] **Step 5:** Commit `feat: forests, hedges and trees from OSM and land cover (switched off)`.

### Task 7: Tree edits by id, then by place

**Files:** Modify `crates/naves-core/src/objects.rs` (`apply_overrides` for `veg/` ids), `crates/naves-core/src/edits/objects.rs`;
Test `crates/naves-core/tests/objects.rs`

**Interfaces:**
- Produces: for ids starting `veg/`: exact id match first; else nearest generated object of the same model within
  `TREE_MATCH_M` 3.0 m of the edit's recorded position; else orphan rule: moved/replaced → placed object, deleted →
  a `Clear` exclusion of radius 3 m fed back to `fill` (and a warning). The Vegetation level's cut-out area (R) is a
  `FillArea { mode: Clear }` from the edit file.

- [ ] **Step 1: failing tests**: `an_edit_follows_its_tree_within_3_m`, `an_edit_beyond_3_m_becomes_a_placed_object_or_exclusion`,
  `a_cut_out_area_survives_any_rebuild`.
- [ ] **Step 2–4:** FAIL → implement → PASS.
- [ ] **Step 5:** Commit `feat: tree edits survive rebuilds`.

### Task 8: Checks, report, docs

**Files:** Modify `crates/naves-core/src/validate.rs`, `crates/naves-export/src/generate.rs` (`vegetation` in
`report.json`: trees per km², per fill, per band; share typed by OSM vs band), `docs/manual/src/` (vegetation page,
settings), `CHANGELOG.md`; Test `crates/naves-core/tests/validate.rs`

- [ ] **Step 1: failing tests**: one per rule id; `the_report_has_vegetation_measures`.
- [ ] **Step 2–4:** FAIL → implement → PASS; `make check`.
- [ ] **Step 5:** Commit `feat: vegetation checks and measures`.

### Task 9: Object budget and game check (manual; sets densities, the maintainer turns the switch on)

- [ ] **Step 1:** Berchtesgaden 2048 at `density` 0.25, 0.5, 1.0 (about 0.2–0.8 M trees): build time, peak memory,
  world file size, binarize time under Proton.
- [ ] **Step 2:** `tools/ingame-check`: frame rate at three fixed views against a Livonia forest at the same view;
  a meadow clearing, the tree line on the Watzmann, a hedge, a single OSM tree; a small cold and dry map.
- [ ] **Step 3:** Set the default densities to the largest playable value; `docs/research/2026-12-xx-vegetation-results.md`;
  commit. The maintainer decides on `VEGETATION_ENABLED = true`.
