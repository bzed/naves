<!--
SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
SPDX-License-Identifier: AGPL-3.0-or-later
-->

# Forests, Hedges and Trees on the Map as Built: Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Forests, scrub, orchards, parks, hedges, tree rows, tree groups and single trees from OpenStreetMap and
WorldCover, with the right models for place, altitude and climate, standing on the map **as it was built**: clear of
the roads, tracks and channels where they ended up, and moved with them where they stood beside one.

**Architecture:** Three new parts in `naves-core`. `surround` describes what was built (lines with their OSM line and
their built line, shapes that are kept free) and answers "is this place free" and "where does this roadside feature
go now"; every line stage fills it, and it is the only thing vegetation reads about roads, rails and water. `fill` is
the generic placement (Poisson-disc per 256 m tile, seeded, local). `vegetation` turns land cover, OSM and altitude
into fills and into the forest floor. `naves-export` reads the plant models from the install and runs the stage in
one call from `generate_from`, after the earthwork.

**Tech Stack:** Rust 1.99; `naves-core` (`surface`, `landcover`, `osm`, `osmkind`, `features`, `roadplace`,
`objects`, `project`, `validate`), `naves-export` (`generate`, `build`, `catalog_read`); `rayon` (in the tree); a
Poisson-disc crate and a seeded RNG crate chosen by review in Task 1.

**Spec:** `docs/superpowers/specs/2026-11-28-ground-and-vegetation-design.md`, sections 3, 4, 5.3 to 5.8, 6, and
**section 9 (review of 2026-12-18), which wins where it disagrees with the rest**. For the brush that will reuse the
fill: `docs/superpowers/specs/2026-12-01-3d-view-design.md` 5.8.

**Replaces:** `docs/superpowers/plans/2026-12-05-naves-vegetation.md`.

**State of the tree this was written against:** `main` at 2f43b047. Ground classes, climate and the tile palette
(spec 5.1, 5.2) are merged. Railways and the corridor step are on the branch `railways` (PR #60) and change
`generate.rs` heavily; the water stage is not started. Tasks 1 to 8 and 10 touch only new files and can run now.
Task 9 puts one call into `generate_from`; if PR #60 has merged by then, the call goes at the same point of its
pipeline (after the terrain is final and before the lots are painted) and Task 13 is done right after it.

## Global Constraints

- `AGENTS.md` in full. Crate search and review before writing Poisson sampling, an RNG or a spatial index; the review
  goes into the commit message; `make deny` after a `Cargo.toml` change.
- Every command that builds or tests runs as `nice -n 19 ionice -c3 …` with at most 4 jobs (`CARGO_BUILD_JOBS=4`,
  `-j 4`). `make fastcheck` passes before every commit. `make check` is never run locally.
- **Same input, same output**, also with `rayon`: tiles are computed in parallel and collected in tile order; no
  `HashMap` iteration, no thread-order dependence.
- **Seed:** `[vegetation] seed` (u64, default 0; `naves new` writes it explicitly). Every random choice comes from
  `rng_for(seed, parts, tile)`.
- **Units** (spec 5.5): spacing, intervals, densities per hectare and keep-free distances are **map metres**; edge
  band, cluster and hole sizes, the riparian strip and the follow distance are **real metres × `scale.horizontal`**;
  altitudes are **real metres** (map height ÷ `scale.height`).
- **The map as built** (spec 9.2): no vegetation code reads an OpenStreetMap road, rail or waterway line to decide
  where something is kept free. It reads `Surroundings`.
- Keep-free distances: the table of spec 9.2 rule 5, exactly.
- Figures of spec 5.3 to 5.5 exactly: no trees above 45°, density halved from 35°; tile 256 m; forest 6 m spacing and
  about 250 trees per ha, sizes 3:2:1 = 50:35:15 %; edge band 15 m real; undergrowth 1 bush per 200 m²; scrub 3 m and
  1 tree per 400 m²; orchard rows 8 m × 6 m; tree row every 8 m; hedge every 1.5 m ± 0.3 m; riparian 10 m real, 1 per
  150 m²; clusters under 0.1 ha real are groups, holes under 0.05 ha real close; scale 0.9 to 1.1. From spec 9: follow
  within 15 m real and 30°, gap 0.5 m; line gaps: half width + 5 m real, moved by more than 3 m, forest within 15 m;
  earthwork: young growth from 1 m, ground from 0.5 m; open areas of 0.25 ha real or more stay open inside an OSM
  forest; park 1 tree per 600 m²; vineyard rows 2 m; tree edits match within 3 m.
- `[vegetation] density = 1.0` scales every fill. The default fill densities are set by Task 14.
- `VEGETATION_ENABLED: bool = false` and `Stages::vegetation` until Task 14; with it off the build is byte for byte
  the build of today (a test pins it).
- Trees are never put into `Generated::objects`; they have their own list (spec 9.3).
- No game data in the repo: the tag file holds model names and our tags only.
- Each task adds the `validate::Rule` ids it emits, with their entry in the manual.
- In-game work follows `AGENTS.md` *Testing a built map in the game*: own server tree and ports, one game at a time,
  the client's settings are never changed, the game runs in a headless sway of its own with its sound in a null sink
  and under a memory cap (`systemd-run --user --scope -p MemoryMax=…`: server 8G, client 14G), and only processes
  started by the run are stopped.

## Review Focus

1. **A road that was moved 20 m into a hedge-lined meadow, with the hedge 2 m (map) from the OSM line.** Expected:
   the hedge stands on the same side of the road as built, clear of it, unbroken; the old alignment keeps nothing
   free. Task 4 test `a_hedge_beside_a_moved_road_follows_it_on_its_side`.
2. **A dropped side path through forest and a tunnel under forest.** Expected: forest closes over both; no strip is
   kept free for a line that has no pieces. Task 3 test `a_dropped_line_and_a_tunnel_keep_nothing_free`, Task 7 test
   `forest_closes_over_a_line_that_left`.
3. **An OSM forest polygon with 50 000 vertices, or one that crosses itself.** Expected: no panic, even-odd filling,
   time linear in the cells it covers. Task 2 test `a_self_intersecting_area_fills_by_even_odd_and_does_not_panic`.
4. **A road nudged by one metre.** Expected: only the trees of the tiles the road's keep-free strip touches and of
   their eight neighbours change; every other tree keeps id, place and model. Task 2 test
   `a_change_moves_only_the_tile_and_its_neighbours`.
5. **A map with a million trees.** Expected: the build streams per tile, peak memory for the trees stays under
   200 bytes per tree, and nothing is quadratic in the tree count (edits, checks, export). Task 2 test
   `fill_streams_per_tile`, Task 10 test `a_thousand_edits_on_a_million_trees_stay_fast`.

---

## File Structure

| File | Responsibility |
|---|---|
| `crates/naves-core/src/surround.rs` | `Surroundings`, `BuiltLine`, `KeptShape`, the builders for roads, OSM shapes and areas |
| `crates/naves-core/src/surround/mask.rs` | `ExclusionMask`: is a place free for a tree or a bush |
| `crates/naves-core/src/surround/follow.rs` | roadside features follow the built line |
| `crates/naves-core/src/surround/earthwork.rs` | how far the terrain was moved; the ground rule on earthwork |
| `crates/naves-core/src/fill.rs`, `fill/poisson.rs`, `fill/rng.rs` | the generic fill |
| `crates/naves-core/src/vegetation.rs` | switch, constants, `VegetationReport` |
| `crates/naves-core/src/vegetation/forest.rs` | where forest is (raster of tree-cover share), groups, line gaps |
| `crates/naves-core/src/vegetation/bands.rs` | altitude bands, leaf type, the forest floor |
| `crates/naves-core/src/vegetation/tags.rs` | the tag file |
| `crates/naves-core/src/vegetation/fills.rs` | presets and the fill table |
| `crates/naves-core/src/vegetation/edits.rs` | tree edits by id, then by place |
| `crates/naves-core/data/vegetation-tags.toml` | the tag file (names only), built in with `include_str!` |
| `crates/naves-export/src/tree_catalog.rs` | the install's plant models with bounding boxes, cached |
| `crates/naves-export/src/vegetation_stage.rs` | the stage: one function called from `generate_from` |
| `fuzz/fuzz_targets/vegetation_tags.rs` | fuzz target and seeds |

---

### Task 0: Spike: the object budget and the model facts (manual; gates everything else)

**Files:** Create `crates/naves-export/examples/tree-scatter.rs` (deleted again in Step 5),
`docs/research/2026-12-xx-vegetation-spike.md`

- [ ] **Step 1:** The example builds the Berchtesgaden project (`terrain_size` 2048) and appends N trees to the
  world's objects: uniform random places (fixed seed) on cells of class forest, five models (`t_PiceaAbies_3f`,
  `t_PiceaAbies_2f`, `t_FagusSylvatica_2f`, `t_LarixDecidua_2f`, `b_corylusAvellana_2s`, paths from the install),
  upright, random yaw. Run with N = 250 000, 500 000, 1 000 000.
- [ ] **Step 2:** Record per N: build time and peak memory, world file size, binarize time under Proton, `naves
  navmesh` time, and with `tools/ingame-check` the frame rate at three fixed views against a Livonia forest at the
  same view distance.
- [ ] **Step 3:** Look and record: does the in-game map (M) draw forest for these trees; does a tree stand on its
  origin or on the centre of its bounding box (compare its height with the rule "terrain height at the trunk, sunk by
  slope × 0.3 m"); does scale 0.9 and 1.1 look right; what the digits and the letters `f`, `s`, `fb`, `sb` in the
  names mean (look at six models); is there a hedge model in `DZ\plants*`; which `CfgPatches` names the four plant
  PBOs have; a vineyard candidate.
- [ ] **Step 4:** Write the note. **Gate:** if 250 000 trees are not playable, stop and take the result to the
  maintainer; the design changes before any code.
- [ ] **Step 5:** Remove the example; commit the note: `docs: vegetation spike, object budget and plant models`.

### Task 1: Crates, the seed and the settings

**Files:** Modify `Cargo.toml`, `crates/naves-core/Cargo.toml`, `crates/naves-core/src/project.rs`,
`docs/manual/src/project-file.md`; Create `crates/naves-core/src/fill/rng.rs`; Test
`crates/naves-core/tests/project.rs`, `crates/naves-core/tests/fill.rs`

**Interfaces:**
- Produces: `pub struct VegetationSettings { pub seed: u64, pub density: f64 }` as `Project::vegetation`
  (`[vegetation]`, defaults 0 and 1.0, `density` in 0.0..=4.0);
  `pub fn rng_for(seed: u64, parts: &[&str], tile: (i32, i32)) -> FillRng` (the reviewed crate's generator behind a
  type alias); `pub fn hash_of(seed: u64, parts: &[&str], tile: (i32, i32), n: u32) -> u64`.

- [ ] **Step 1:** Review `fast_poisson`, `poisson-diskus`, `poisson_diskus` and for the generator `rand_chacha`,
  `rand_pcg`, `rand_xoshiro` (source read, advisories, maintenance, licence, no panic on input, the same stream on
  every platform and across patch versions). Task 2 needs candidates inside one square tile from a given generator.
  If no Poisson crate does that, Bridson's algorithm is written in `fill/poisson.rs` and the commit says why.
- [ ] **Step 2: failing tests:** `vegetation_settings_round_trip_and_default`,
  `a_density_outside_0_to_4_is_refused`, `rng_for_is_stable` (the first four values for
  `rng_for(7, &["forest"], (3, -2))` pinned), `rng_for_differs_by_tile_and_part`.
- [ ] **Step 3:** Run `nice -n 19 ionice -c3 cargo test -p naves-core --test fill --test project --locked -j 4`:
  FAIL.
- [ ] **Step 4:** Implement; PASS; `make deny`.
- [ ] **Step 5:** Commit `build: seeded RNG and Poisson-disc sampling for fills` (with the review).

### Task 2: The fill

**Files:** Create `crates/naves-core/src/fill.rs`, `fill/poisson.rs`; Test `crates/naves-core/tests/fill.rs`

**Interfaces:**
- Consumes: `rng_for`, `hash_of` (Task 1); `objects::GeneratedObject`, `objects::ObjectId`.
- Produces (the vegetation brush of the 3D plan builds `FillArea`s from strokes; keep this shape):
  ```rust
  pub const TILE_M: f64 = 256.0;
  pub enum Form { Tree, Bush }
  pub struct FillPreset { pub id: String, pub form: Form, pub models: Vec<(String, f64)>, pub spacing_m: f64,
      pub density_per_ha: f64, pub max_slope_deg: f64, pub half_density_from_deg: f64, pub scale: (f64, f64),
      pub tilt_deg: f64 }
  pub enum FillMode { Add, Clear }
  pub struct FillArea { pub id: String, pub rings: Vec<Vec<(f64, f64)>>, pub preset: String,
      pub density_factor: f64, pub mode: FillMode }
  pub struct FillLine { pub id: String, pub points: Vec<(f64, f64)>, pub preset: String, pub interval_m: f64,
      pub side_jitter_m: f64 }
  pub struct FillPoint { pub id: String, pub at: (f64, f64), pub preset: String }
  pub struct FillContext<'a> { pub seed: u64, pub density: f64, pub map_size_m: f64, pub heightmap: &'a Heightmap,
      pub presets: &'a BTreeMap<String, FillPreset>,
      pub blocked: &'a (dyn Fn((f64, f64), Form) -> bool + Sync),
      pub share: &'a (dyn Fn(&str /* preset */, (f64, f64)) -> f64 + Sync),   // accepted with this probability
      pub choose: &'a (dyn Fn(&FillPreset, (f64, f64), f64 /* 0..1 */) -> Option<String> + Sync) }
  pub fn weighted(models: &[(String, f64)], r: f64) -> Option<String>;
  pub fn fill(ctx: &FillContext<'_>, areas: &[FillArea], lines: &[FillLine], points: &[FillPoint],
      tiles: Option<&[(i32, i32)]>) -> Vec<GeneratedObject>;
  ```
  Ids: `ObjectId { preset: "veg", feature: "<fill id>:<tile x>:<tile y>", slot: n }`; the result is sorted by tile,
  then fill, then `n`.

**The algorithm the signature does not give:**
1. Per tile and per area fill, candidates are drawn in the tile's square from `rng_for(seed, [area id], tile)` at
   `spacing_m`, then thinned in the order drawn to `density_per_ha × density_factor × ctx.density` (the factors of
   overlapping `Add` areas of one preset multiply). A candidate needs: inside the rings (even-odd), no `Clear` area
   over it, `share(preset, at)` above the candidate's own random number, the slope rule on `heightmap`, not
   `blocked`.
2. Across a tile border: a candidate with another tile's candidate of the same fill within `spacing_m` is dropped if
   its `hash_of` is the lower one. This is judged on the candidates of step 1, not on what survived, so a tile needs
   its eight neighbours' candidates and nothing else.
3. Between fills in one tile, in the order of `areas`: a later fill's candidate within 1.5 m of an earlier fill's
   object is dropped.
4. Lines: points every `interval_m` from the line's start, alternating sides by `side_jitter_m`, each checked with
   `blocked`. Points: one object, checked with `blocked`.
5. Model from `choose`, yaw and scale from the generator, tilt only for `Form::Bush`.
6. Tiles run with `rayon` and are collected in tile order.

- [ ] **Step 1: failing tests:** `poisson_spacing_holds`, `density_is_met_within_5_percent`,
  `output_is_identical_across_runs_and_thread_counts`, `a_change_moves_only_the_tile_and_its_neighbours`,
  `nothing_where_blocked`, `clear_wins_over_add`, `overlapping_add_factors_multiply`, `share_thins_towards_zero`,
  `slope_rules_drop_and_halve`, `lines_place_at_intervals_with_jitter`,
  `a_self_intersecting_area_fills_by_even_odd_and_does_not_panic`, `fill_streams_per_tile` (a 4 km square of forest
  at 250 per ha with `tiles` given one at a time never holds more than the objects of nine tiles),
  `only_the_asked_tiles_are_filled`.
- [ ] **Step 2:** Run `nice -n 19 ionice -c3 cargo test -p naves-core --test fill --locked -j 4`: FAIL.
- [ ] **Step 3:** Implement.
- [ ] **Step 4:** Run again: PASS.
- [ ] **Step 5:** Commit `feat: a seeded, tile-local fill`.

### Task 3: The surroundings as built, and the exclusion mask

**Files:** Create `crates/naves-core/src/surround.rs`, `surround/mask.rs`; Modify `crates/naves-core/src/lib.rs`,
`crates/naves-core/src/roadnet.rs` (`stretch_ways`, if no such helper exists); Test
`crates/naves-core/tests/surround.rs`

**Interfaces:**
- Consumes: `fill::Form`; `roadplace::PlacedNetwork`, `roadnet::RoadGraph`, `features::Feature`,
  `catalog::PieceCatalog`, `lot::LotArea`, `osmdata::OsmData`, `osm::OsmLand`, `osmkind::index`.
- Produces:
  ```rust
  pub enum LineKind { Road, Path, Rail, Water }
  pub struct BuiltLine { pub id: String, pub kind: LineKind,
      pub original: Vec<(f64, f64)>,        // the OSM line (after the user's way edits), map metres
      pub built: Vec<Vec<(f64, f64)>>,      // runs of the centre line as built; empty: nothing was built
      pub half_width_m: f64 }
  pub enum KeepKind { Road, Path, RailBed, WaterBank, Lot, Building, Deck, PlacedModel, PowerLine, MinorPowerLine,
      Aerialway, Piste, Cutline, Aeroway }
  pub enum Outline { Strip { line: Vec<(f64, f64)>, half_m: f64 }, Ring { outer: Vec<(f64, f64)>,
      holes: Vec<Vec<(f64, f64)>> } }
  pub struct KeptShape { pub kind: KeepKind, pub outline: Outline, pub trees_m: f64, pub bushes_m: f64 }
  pub fn keep_free_m(kind: KeepKind, form: Form) -> f64;            // the table of spec 9.2 rule 5
  pub struct Surroundings { pub lines: Vec<BuiltLine>, pub kept: Vec<KeptShape> }
  impl Surroundings { pub fn merge(&mut self, other: Surroundings); }
  pub fn road_surroundings(graph: &RoadGraph, net: &PlacedNetwork, features: &[Feature],
      catalog: Option<&PieceCatalog>) -> Surroundings;
  pub fn area_surroundings(lots: &[LotArea], decks: &[Vec<(f64, f64)>], placed: &[Vec<(f64, f64)>])
      -> Surroundings;
  pub fn osm_surroundings(data: &OsmData, land: &OsmLand, frame: &MapGeo, scale: &Scale, water_lines: bool)
      -> Surroundings;
  pub struct ExclusionMask { /* shapes in a grid of 64 m buckets */ }
  impl ExclusionMask {
      pub fn new(surroundings: &Surroundings, map_size_m: f64) -> ExclusionMask;
      pub fn blocked(&self, at: (f64, f64), form: Form) -> bool;
      pub fn nearest(&self, at: (f64, f64), within_m: f64) -> Option<(KeepKind, f64 /* to the edge, <0 inside */)>;
  }
  ```
- `road_surroundings` keeps free exactly what `generate::paint_roads` paints, without its 2 m margin: a strip under
  every placed piece, junction and cap (`start` to `end`, half of `width`); a placed bridge is not a road strip (its
  deck comes from `area_surroundings`); a stretch that is neither a bridge nor a tunnel and has nothing placed keeps
  its own line free at the family's width; a tunnel keeps nothing. Paths: every `FeatureKind::Path` at its width.
  One `BuiltLine` per road way of `features`: `original` is the feature's points, `built` the centre lines of the
  pieces whose stretch id names that way (the way ids of a stretch id as `generate::earthwork_strips` reads them:
  split at `|`, the part before `/`, then before `:`).
- `osm_surroundings`: buildings (`Kind::Building`, rings), power (`power=line`, `minor_line`), aerialways, pistes
  (areas and ways), `man_made=cutline` (trees kept off half the `width` tag × scale, default 4 m), `aeroway=runway`,
  `taxiway`, `apron`, `helipad`; lakes and river areas (`land.polygons` of the water bed) as `WaterBank` rings; and,
  only with `water_lines` (true until the water stage supplies banks), the waterway lines as `WaterBank` strips and
  `BuiltLine`s of `LineKind::Water` with the nominal half widths of spec 9.3 and `built` equal to `original`.

- [ ] **Step 1: failing tests:** `keep_free_m_is_the_table` (every row), `a_placed_piece_keeps_its_strip_free`,
  `a_dropped_line_and_a_tunnel_keep_nothing_free`, `a_deck_keeps_trees_from_under_the_bridge`,
  `bushes_grow_under_a_power_line_and_trees_do_not`, `a_built_line_pairs_the_osm_line_with_its_pieces`,
  `an_unplaced_stretch_keeps_its_own_line`, `buildings_lakes_lots_and_placed_models_are_kept_free`,
  `waterway_lines_have_nominal_widths_until_the_water_stage`, `the_mask_answers_a_million_points_in_a_second`
  (10 000 shapes; guards the bucket grid).
- [ ] **Step 2:** Run `nice -n 19 ionice -c3 cargo test -p naves-core --test surround --locked -j 4`: FAIL.
- [ ] **Step 3:** Implement (crate search for the nearest-shape lookup first: `rstar` is the candidate the corridor
  design names; a bucket grid needs no crate).
- [ ] **Step 4:** Run again: PASS.
- [ ] **Step 5:** Commit `feat: the surroundings as built and the exclusion mask`.

### Task 4: Roadside features follow the line; earthwork

**Files:** Create `crates/naves-core/src/surround/follow.rs`, `surround/earthwork.rs`; Test
`crates/naves-core/tests/surround.rs`

**Interfaces:**
- Consumes: `Surroundings`, `ExclusionMask`, `keep_free_m` (Task 3).
- Produces:
  ```rust
  pub const FOLLOW_REAL_M: f64 = 15.0;   pub const FOLLOW_ANGLE_DEG: f64 = 30.0;
  pub const FOLLOW_SEARCH_M: f64 = 25.0; pub const FOLLOW_GAP_M: f64 = 0.5;
  pub enum Followed { Stays, Moved((f64, f64)), Dropped }
  pub fn follow_point(at: (f64, f64), form: Form, s: &Surroundings, mask: &ExclusionMask, scale_h: f64)
      -> Followed;
  pub struct FollowedLine { pub runs: Vec<Vec<(f64, f64)>>, pub moved_m: f64, pub dropped_m: f64 }
  pub fn follow_line(points: &[(f64, f64)], form: Form, s: &Surroundings, mask: &ExclusionMask, scale_h: f64)
      -> FollowedLine;
  pub const YOUNG_ONLY_FROM_M: f64 = 1.0; pub const GROUND_FROM_M: f64 = 0.5;
  pub struct Earthwork { /* |shaped − base| per terrain cell */ }
  impl Earthwork { pub fn new(base: &Heightmap, shaped: &Heightmap) -> Earthwork;
      pub fn moved_m(&self, at: (f64, f64)) -> f64; }
  pub fn earthwork_ground(surfaces: &mut SurfaceGrid, earth: &Earthwork, shaped: &Heightmap) -> usize;
  ```

**The rule of `follow_point`** (spec 9.2 rule 3):
1. The nearest `original` of a `BuiltLine` of kind `Road`, `Rail` or `Water` within `FOLLOW_REAL_M × scale_h`:
   its closest point `o`, the side of the line `at` lies on, the distance `d`. None: `Stays`.
2. `built` is empty, or no point of `built` lies within `FOLLOW_SEARCH_M` of `o`: `Stays` (the line left; the mask
   decides).
3. `b` is the point of `built` nearest to `o`, `n` its normal towards that side. The new place is
   `b + n × max(d, half_width_m + keep_free_m(kind of the line, form) + FOLLOW_GAP_M)`.
4. The new place is `blocked` for `form`: `Dropped`. Else `Moved` (or `Stays` when it is within 0.1 m of `at`).

`follow_line` resamples the line every 2 m, applies the rule to every sample whose segment runs within
`FOLLOW_ANGLE_DEG` of the line's direction at `o`, leaves the others where they are, and cuts the line into runs
where a sample is dropped or blocked. `earthwork_ground` sets, on cells moved by `GROUND_FROM_M` or more: rock where
the finished slope is above 35°; else grass where the class is farmland, meadow, orchard or settlement; it returns
the number of cells changed and leaves every other class alone.

- [ ] **Step 1: failing tests:** `a_hedge_beside_a_moved_road_follows_it_on_its_side` (road moved 20 m, hedge 2 m
  from the OSM line: every hedge point is at half width + 1.5 m or more from the built centre, on the same side, and
  the run is unbroken), `a_tree_too_close_to_a_real_width_road_is_pushed_to_its_edge`,
  `a_feature_far_from_any_line_stays`, `a_feature_beside_a_dropped_road_stays`,
  `a_hedge_that_ends_at_a_road_is_not_bent_along_it`, `a_follower_with_no_free_place_is_dropped_and_counted`,
  `earthwork_is_the_height_difference`, `a_steep_cut_in_a_meadow_is_rock_and_a_flat_fill_is_grass`,
  `forest_floor_on_earthwork_stays`.
- [ ] **Step 2:** Run `nice -n 19 ionice -c3 cargo test -p naves-core --test surround --locked -j 4`: FAIL.
- [ ] **Step 3:** Implement.
- [ ] **Step 4:** Run again: PASS.
- [ ] **Step 5:** Commit `feat: hedges and trees follow the road as built; ground on earthwork`.

### Task 5: The tree catalog from the install

**Files:** Create `crates/naves-export/src/tree_catalog.rs`; Modify `crates/naves-export/src/lib.rs`; Test
`crates/naves-export/tests/tree_catalog.rs`

**Interfaces:**
- Produces: `pub struct TreeModel { pub path: String, pub bbox_min: [f32; 3], pub bbox_max: [f32; 3],
  pub pbo: String }`, `pub fn tree_catalog(tools: &Tools, cache_dir: &Path) -> Result<Vec<TreeModel>,
  CatalogReadError>`: every `.p3d` of the plant PBOs found in the install's `Addons`, `sakhal/Addons` and
  `nasdara/addons` (the names from Task 0; folder names matched without case), sorted by path, read and cached by
  PBO stamp the way `catalog_read::road_catalog` does. Check `dayzmake_core::index` (feature `index`) first and use
  it if it lists models by PBO; else the reader `road_catalog` uses.

- [ ] **Step 1: failing tests** (a synthetic install from the test PBO helper and the ODOL test builder):
  `tree_catalog_reads_plant_pbos_in_every_addons_folder`, `the_catalog_is_cached_by_stamps`,
  `an_unreadable_model_is_a_warning_not_an_error`, `a_missing_dlc_folder_is_not_an_error`.
- [ ] **Step 2:** Run `nice -n 19 ionice -c3 cargo test -p naves-export --test tree_catalog --locked -j 4`: FAIL.
- [ ] **Step 3:** Implement.
- [ ] **Step 4:** Run again: PASS.
- [ ] **Step 5:** Commit `feat: read the game's plant models`.

### Task 6: The tag file

**Files:** Create `crates/naves-core/src/vegetation.rs`, `vegetation/tags.rs`,
`crates/naves-core/data/vegetation-tags.toml`, `fuzz/fuzz_targets/vegetation_tags.rs`, seeds in
`fuzz/corpus/vegetation_tags/`; Modify `crates/naves-core/tests/fuzz_seeds.rs`, `fuzz/Cargo.toml`,
`docs/manual/src/project-file.md`; Test `crates/naves-core/tests/vegetation_tags.rs`

**Interfaces:**
- Produces: `pub enum Leaf { Broadleaved, Needleleaved }`, `pub enum Stand { Forest, Solitary }`,
  `pub enum Kind { Tree, Bush, Dead, Stump }`, `pub enum Variant { Winter, Frozen, LateFall, Dark, TrailMarker }`,
  `pub struct TreeTags { pub species: String, pub leaf: Leaf, pub kind: Kind, pub size: u8 /* 1..=3 */,
  pub stand: Stand, pub climate: Vec<Climate>, pub variant: Option<Variant>, pub hedge: bool, pub fruit: bool,
  pub riparian: bool }`;
  `pub const SHIPPED_TAGS: &str` (`include_str!`);
  `pub fn read_tags(text: &str) -> Result<BTreeMap<String, TreeTags>, TagsError>` (keys are model names in lower
  case; limits: 100 000 entries, names of 256 characters; a model listed twice is an error that names both lines);
  `pub fn project_tags(project_dir: &Path) -> Result<BTreeMap<String, TreeTags>, TagsError>` (the shipped file, with
  the entries of `vegetation-tags.toml` beside `naves.toml` replacing those of the same model);
  `pub fn usable(tags: &BTreeMap<String, TreeTags>, catalog: &[(String, f64 /* crown radius */)])
  -> (BTreeMap<String, TreeTags>, Vec<Violation>)`.
- The first content: by the name rules confirmed in Task 0 (species from the name, size from the digit, stand from
  the letters), every model of the four plant PBOs, `_Trail_*` tagged `TrailMarker` and so never chosen.

- [ ] **Step 1: failing tests:** `tags_parse`, `a_duplicate_model_is_a_parse_error`,
  `a_missing_model_is_skipped_and_reported` (`vegetation_model_missing`), `an_untagged_model_is_information`
  (`vegetation_model_untagged`), `the_shipped_tag_file_parses`, `a_project_file_replaces_an_entry`,
  `fuzz_seeds_vegetation_tags`.
- [ ] **Step 2:** Run `nice -n 19 ionice -c3 cargo test -p naves-core --test vegetation_tags --test fuzz_seeds
  --locked -j 4`: FAIL.
- [ ] **Step 3:** Implement; add the two rule ids and their manual entries.
- [ ] **Step 4:** Run again: PASS; `cargo +nightly fuzz run vegetation_tags -- -max_total_time=10`.
- [ ] **Step 5:** Commit `feat: the vegetation tag file`.

### Task 7: Where forest is, which trees, and the forest floor

**Files:** Create `crates/naves-core/src/vegetation/forest.rs`, `vegetation/bands.rs`; Modify
`crates/naves-core/src/project.rs` (`[[vegetation.band]]`), `docs/manual/src/project-file.md`; Test
`crates/naves-core/tests/vegetation.rs`

**Interfaces:**
- Consumes: `LandCover`, `surface::osm_ground_polygons`, `SurfaceGrid`, `Surroundings` (Task 3).
- Produces:
  ```rust
  pub struct TreeGroup { pub at: (f64, f64), pub area_m2: f64 }           // map metres
  pub struct Forest { /* tree-cover share per surface cell, 0..=255 */ }
  impl Forest {
      pub fn share(&self, at: (f64, f64)) -> f64;          // bilinear, 0..=1
      pub fn is_forest(&self, at: (f64, f64)) -> bool;     // share >= 0.5
      pub fn edge_distance_m(&self, at: (f64, f64)) -> f64; // to the nearest cell that is not forest
      pub fn groups(&self) -> &[TreeGroup];
      pub fn osm_leaf(&self, at: (f64, f64)) -> Option<Leaf>;
  }
  pub fn forest(project: &Project, hm: &Heightmap, sources: &SurfaceSources<'_>, surfaces: &SurfaceGrid)
      -> Result<Forest, SurfaceError>;
  pub fn close_line_gaps(forest: &mut Forest, s: &Surroundings, scale_h: f64) -> usize;
  pub struct Band { pub below_m: f64, pub broadleaved: f64, pub density: f64,
      pub trees: Vec<(String /* species prefix */, f64)>, pub bushes: Vec<(String, f64)> }
  pub fn default_bands(climate: Climate) -> Vec<Band>;
  pub fn band_at(bands: &[Band], real_height_m: f64) -> Option<&Band>;
  pub fn paint_forest_floor(surfaces: &mut SurfaceGrid, forest: &Forest, bands: &[Band], hm: &Heightmap,
      scale: &Scale) -> usize;
  ```
- `forest`, in this order: WorldCover tree cover (codes 10 and 95) is forest; an OSM `landuse=forest` or
  `natural=wood` area adds forest, except on a connected WorldCover area of codes 20, 30 or 60 of 0.25 ha real or
  more inside it; cells whose decided class in `surfaces` is meadow, grass, farmland, orchard, scrub, settlement,
  sand, rock, snow, water bed or tarmac **by an OSM area** are not forest; connected forest under 0.1 ha real becomes
  a `TreeGroup` and is not forest; holes under 0.05 ha real close. Without land cover only the OSM areas count.
- `default_bands(Temperate)`: below 800 m: broadleaved 0.6, trees `fagus` 25, `quercus` 12, `fraxinus` 8, `acer` 8,
  `betula` 7, `picea` 30, `pinus` 10; below 1400 m: broadleaved 0.35, `picea` 50, `fagus` 35, `larix` 10, `acer` 5;
  below 1800 m: broadleaved 0, `picea` 70, `larix` 30; below 2000 m: broadleaved 0, density 0.3, `larix` 50,
  `picea` 50, bushes `betula` (size 1), `picea` (size 1); above: none. `Cold`: `betula` 50, `picea` 50 at every
  height below 1200 m. `Dry`: `pinus` 70, `olea` 30 below 1500 m. A species prefix matches the start of a tag's
  `species`, without case; a prefix no usable model has is skipped and the rest keeps its proportions.
- `paint_forest_floor`: a forest cell is `ForestDeciduous` where OSM says broadleaved, or OSM says nothing and the
  band's `broadleaved` is 0.5 or more, else `ForestConifer`; a cell of a forest class that is not forest becomes
  `Grass`. Edited cells are not touched.

- [ ] **Step 1: failing tests:** `tree_cover_is_forest`, `small_clusters_become_groups`, `small_holes_close`,
  `an_osm_meadow_cuts_a_clearing`, `an_osm_forest_adds_forest_where_the_cover_has_none`,
  `a_large_open_area_inside_an_osm_forest_stays_open`, `without_land_cover_the_osm_areas_are_the_forest`,
  `the_share_is_smooth_across_the_edge`, `forest_closes_over_a_line_that_left` (a dropped path and a road moved by
  10 m through forest; a road moved by 2 m changes nothing), `bands_pick_by_real_height`,
  `a_band_table_from_the_project_replaces_the_defaults`, `the_floor_follows_osm_then_the_band`,
  `a_tree_group_stands_on_grass`.
- [ ] **Step 2:** Run `nice -n 19 ionice -c3 cargo test -p naves-core --test vegetation --locked -j 4`: FAIL.
- [ ] **Step 3:** Implement.
- [ ] **Step 4:** Run again: PASS.
- [ ] **Step 5:** Commit `feat: forest outline, altitude bands and the forest floor`.

### Task 8: The fill table

**Files:** Create `crates/naves-core/src/vegetation/fills.rs`; Modify `crates/naves-core/src/project.rs`
(`[[fill]]` overrides), `docs/manual/src/project-file.md`; Test `crates/naves-core/tests/vegetation.rs`

**Interfaces:**
- Consumes: Tasks 2, 3, 4, 6, 7.
- Produces:
  ```rust
  pub const PRESET_IDS: [&str; 13] = ["forest", "forest_edge", "undergrowth", "scrub", "corridor_scrub", "orchard",
      "vineyard", "park", "tree_row", "hedge", "tree_group", "single_tree", "riparian"];
  pub fn presets(climate: Climate, overrides: &[FillPreset]) -> BTreeMap<String, FillPreset>;
  pub struct Fills { pub areas: Vec<FillArea>, pub lines: Vec<FillLine>, pub points: Vec<FillPoint>,
      pub followers_moved: usize, pub followers_dropped: usize }
  pub struct VegetationInput<'a> { pub project: &'a Project, pub osm: Option<&'a OsmData>, pub frame: &'a MapGeo,
      pub forest: &'a Forest, pub surfaces: &'a SurfaceGrid, pub surroundings: &'a Surroundings,
      pub mask: &'a ExclusionMask, pub earth: &'a Earthwork, pub heightmap: &'a Heightmap,
      pub bands: &'a [Band], pub tags: &'a BTreeMap<String, TreeTags> }
  pub fn vegetation_fills(input: &VegetationInput<'_>) -> Fills;
  pub fn share_at(input: &VegetationInput<'_>, preset: &str, at: (f64, f64)) -> f64;
  pub fn choose_model(input: &VegetationInput<'_>, preset: &FillPreset, at: (f64, f64), r: f64) -> Option<String>;
  ```
- Fills (figures in Global Constraints): `forest`, `forest_edge` and `undergrowth` are one map-wide area each, cut
  to the forest by `share_at` (`forest`: `Forest::share`; `forest_edge`: inside forest within 15 m real of its edge;
  `undergrowth`: `is_forest`); `scrub` on OSM scrub areas and cells of the scrub class; `corridor_scrub` at half the
  scrub density on the strips of `PowerLine`, `MinorPowerLine` and `Aerialway` where they cross forest; `orchard`,
  `vineyard` in rows along the area's long axis; `park` on `leisure=park`, `garden`, `landuse=cemetery`, off where
  an OSM tree node lies inside the area; `tree_group` one area per `TreeGroup` (a disc of its size, at least one
  tree); `riparian` along `LineKind::Water` lines as built, outside forest; `tree_row` and `hedge` lines through
  `follow_line`; `single_tree` points through `follow_point`.
- `choose_model`: for `forest`, `forest_edge`, `undergrowth`, `tree_group`, `tree_row` and `single_tree` without a
  species, the band at the point (real height) filtered by the OSM leaf type there, the preset's sizes and stand,
  the climate, and no variant except `Winter`/`Frozen` on snow cells under `Cold`; where `Earthwork::moved_m` is
  `YOUNG_ONLY_FROM_M` or more, sizes 1 and 2 only; a single tree with `species` or `genus` takes a model of that
  species if the tags have one; under `Dry`, models tagged for palms, fig and oleander only within 200 m of water or
  settlement ground; other presets `fill::weighted` over their models (`hedge`: tags `hedge`; `orchard`: `fruit`;
  `riparian`: `riparian`).

- [ ] **Step 1: failing tests:** `a_forest_fills_at_about_250_per_ha`, `edges_get_bushes_and_small_trees`,
  `a_forest_road_has_trees_3_m_from_its_edge_and_none_on_it`, `an_orchard_is_in_rows`,
  `a_vineyard_is_rows_of_bushes`, `a_hedge_is_every_1_5_m`, `a_tree_row_keeps_8_m_at_any_scale`,
  `a_single_osm_tree_uses_its_species`, `a_park_gets_scattered_trees_unless_osm_maps_them`,
  `riparian_strips_follow_the_stream_as_built`, `a_power_line_through_forest_is_a_strip_of_bushes`,
  `osm_leaf_type_wins_over_the_band`, `only_young_growth_on_fresh_earthwork`, `no_palms_in_the_alps`,
  `nothing_above_the_tree_line`, `a_preset_from_the_project_replaces_the_default`.
- [ ] **Step 2:** Run `nice -n 19 ionice -c3 cargo test -p naves-core --test vegetation --locked -j 4`: FAIL.
- [ ] **Step 3:** Implement.
- [ ] **Step 4:** Run again: PASS.
- [ ] **Step 5:** Commit `feat: the vegetation fills`.

### Task 9: The stage, switched off

**Files:** Create `crates/naves-export/src/vegetation_stage.rs`; Modify `crates/naves-export/src/generate.rs`
(`Stages::vegetation`, `Generated::{vegetation, vegetation_heights, vegetation_report}`, one call),
`crates/naves-export/src/build.rs` (`world_objects`, the model set, `requiredAddons` with the plant addons of
Task 0), `crates/naves-export/src/config.rs`, `crates/naves-core/src/vegetation.rs`
(`VEGETATION_ENABLED`, `VegetationReport`); Test `crates/naves-export/tests/vegetation.rs`,
`crates/naves-export/tests/generate.rs`

**Interfaces:**
- Consumes: everything above.
- Produces:
  ```rust
  pub const VEGETATION_ENABLED: bool = false;
  pub struct VegetationReport { pub trees: usize, pub per_km2: f64, pub by_fill: BTreeMap<String, usize>,
      pub by_band: BTreeMap<String, usize>, pub forest_share: f64, pub typed_by_osm: f64, pub typed_by_band: f64,
      pub followers_moved: usize, pub followers_dropped: usize, pub line_gap_cells: usize,
      pub earthwork_cells: usize }
  pub struct VegetationBuilt { pub objects: Vec<PlacedObject>, pub heights: Vec<f32>,
      pub report: VegetationReport, pub violations: Vec<Violation> }
  pub fn ground_for_vegetation(/* project, sources, heightmap, base, surroundings */ …, surfaces: &mut SurfaceGrid)
      -> Result<(Forest, Earthwork, Vec<Band>), BuildError>;      // earthwork_ground, forest, gaps, floor
  pub fn vegetation(/* the VegetationInput parts, tools, cache dir, overrides */ …)
      -> Result<VegetationBuilt, BuildError>;
  ```
- In `generate_from`, only with `stages.vegetation`: the surroundings are built from the road network, the lots,
  the deck outlines of `spans`, the outlines of the placed models and the OSM shapes, right after the finish edits;
  `ground_for_vegetation` runs directly after `decide_ground` and before `paint_lots`, so that lots, paths, the
  user's ground edits and the road beds still win; `vegetation` runs after `paint_roads`. A tree's height: the
  terrain at its trunk minus slope × 0.3 m, with the offset of the model's origin found in Task 0.
- `build.rs` writes the trees after the other objects; `report.json` gets `vegetation`.

- [ ] **Step 1: failing tests:** `with_vegetation_off_the_build_is_unchanged` (objects, surfaces and report equal
  to the build without this code, on the synthetic project of `tests/generate.rs`), `with_it_on_a_forest_has_trees`,
  `no_tree_on_a_road_piece_a_lot_a_deck_or_a_placed_model`, `trees_are_not_in_generated_objects`,
  `the_forest_floor_is_under_the_trees_and_the_road_bed_wins`, `two_builds_give_the_same_trees`,
  `the_report_has_vegetation_measures`, `the_world_file_has_the_trees_after_the_roads`.
- [ ] **Step 2:** Run `nice -n 19 ionice -c3 cargo test -p naves-export --test vegetation --test generate --locked
  -j 4`: FAIL.
- [ ] **Step 3:** Implement.
- [ ] **Step 4:** Run again: PASS; `make fastcheck`.
- [ ] **Step 5:** Commit `feat: forests, hedges and trees on the map as built (switched off)`.

### Task 10: Tree edits survive rebuilds

**Files:** Create `crates/naves-core/src/vegetation/edits.rs`; Modify
`crates/naves-export/src/vegetation_stage.rs` (edits whose id has the preset `veg` go here, not to
`apply_overrides`); Test `crates/naves-core/tests/vegetation_edits.rs`

**Interfaces:**
- Produces: `pub const TREE_MATCH_M: f64 = 3.0;`
  `pub fn apply_tree_edits(generated: Vec<GeneratedObject>, edits: &[PinnedEdit])
  -> (Vec<PlacedObject>, Vec<OrphanedEdit>)`: the tree with the edit's id if it stands within `TREE_MATCH_M` of
  where the edit was made; else the nearest tree of the same model within `TREE_MATCH_M` that no other edit took;
  else the orphan rule: a moved or replaced tree becomes an object of its own, a deleted one removes every generated
  tree within `TREE_MATCH_M` of its place and is reported once. The lookup is a grid of 8 m buckets.
- The cut-out area of the Vegetation level (`edits/vegetation.toml`) belongs to the 3D phase 5 plan and is not built
  here; that plan feeds `FillMode::Clear` areas into `fill`.

- [ ] **Step 1: failing tests:** `an_edit_follows_its_tree_within_3_m`,
  `an_edit_beyond_3_m_becomes_a_placed_object`, `a_deleted_tree_that_is_gone_clears_3_m`,
  `two_edits_do_not_take_the_same_tree`, `a_thousand_edits_on_a_million_trees_stay_fast` (under two seconds in a
  debug build).
- [ ] **Step 2:** Run `nice -n 19 ionice -c3 cargo test -p naves-core --test vegetation_edits --locked -j 4`: FAIL.
- [ ] **Step 3:** Implement.
- [ ] **Step 4:** Run again: PASS.
- [ ] **Step 5:** Commit `feat: tree edits survive rebuilds`.

### Task 11: Checks, manual, changelog

**Files:** Modify `crates/naves-core/src/validate.rs`, `crates/naves-export/src/vegetation_stage.rs`,
`docs/manual/src/SUMMARY.md`, `docs/manual/src/ground.md`, `docs/manual/src/settings.md`, `CHANGELOG.md`; Create
`docs/manual/src/vegetation.md`; Test `crates/naves-core/tests/validate.rs`

**Interfaces:**
- Produces the rules `tree_on_road`, `tree_in_water`, `tree_on_rail`, `tree_in_building` (a tree inside a kept
  shape's own outline: the mask failed), `tree_above_tree_line`, and `vegetation_followers_dropped` (information,
  one per build with the count and the worst site), beside the two of Task 6:
  `pub fn check_vegetation(trees: &[PlacedObject], mask: &ExclusionMask, bands: &[Band], hm: &Heightmap,
  scale: &Scale, report: &VegetationReport) -> Vec<Violation>`.
- The manual page says what is placed from which tags, the settings (`[vegetation]`, `[[vegetation.band]]`,
  `[[fill]]`, `vegetation-tags.toml`), that hedges and roadside trees move with a road, and what the report holds.

- [ ] **Step 1: failing tests:** one per rule id; `a_clean_build_has_no_tree_findings`.
- [ ] **Step 2:** Run `nice -n 19 ionice -c3 cargo test -p naves-core --test validate --locked -j 4`: FAIL.
- [ ] **Step 3:** Implement; write the manual page and the changelog line.
- [ ] **Step 4:** Run again: PASS; `make fastcheck` (it builds the book).
- [ ] **Step 5:** Commit `feat: vegetation checks and manual`.

### Task 12: The editor shows a forest

**Files:** Modify `crates/naves/src/gui/viewport/map.rs`, `crates/naves/src/gui/worker.rs`,
`crates/naves/src/gui/levels/objects.rs`, `docs/manual/src/gui.md`, `CHANGELOG.md`; GUI tests in
`crates/naves/src/gui/tests/`

- [ ] **Step 0:** `/frontend-design:frontend-design` for the tree marks and the layer switch. Map items keep the
  DayZ look; the switch follows the dark, colourblind-safe chrome.
- [ ] **Step 1: failing tests:** `trees_are_drawn_only_when_zoomed_in` (a mark per tree below 2 m per pixel, none
  above: the forest ground class shows the forest there), `the_tree_layer_can_be_switched_off`,
  `trees_are_not_in_the_object_list`, `a_tree_can_be_selected_when_zoomed_in` (it then has the id `veg/…` and takes
  the move and delete edits of every generated object).
- [ ] **Step 2:** Run `nice -n 19 ionice -c3 cargo test -p naves --locked -j 4 gui::tests`: FAIL.
- [ ] **Step 3:** Implement: the marks are drawn from `Generated::vegetation` through a grid of the visible tiles,
  never by walking all trees.
- [ ] **Step 4:** Run again: PASS.
- [ ] **Step 5:** Commit `feat: the map view shows generated trees`.

### Task 13: Rails and water add their surroundings (after PR #60; again when the water stage is merged)

**Files:** Modify `crates/naves-core/src/surround.rs`, `crates/naves-export/src/vegetation_stage.rs`,
`crates/naves-export/src/generate.rs`; Test `crates/naves-core/tests/surround.rs`,
`crates/naves-export/tests/vegetation.rs`

**Interfaces:**
- Produces: `pub fn rail_surroundings(beds: &[RailBed], lines: &[(String, Vec<(f64, f64)>)] /* OSM line by way */)
  -> Surroundings` (`RailBed` strips as `KeepKind::RailBed`, platforms and rail points as `PlacedModel` shapes, one
  `BuiltLine` of `LineKind::Rail` per way with its bed's centre line as `built`); with the water stage
  `pub fn water_surroundings(channels: …) -> Surroundings` (banks as `WaterBank`, the moved reaches as `built`) and
  `osm_surroundings(…, water_lines: false)`.
- The corridor step needs nothing of its own: a moved road is a road whose pieces lie elsewhere, a dropped road has
  no pieces, and both are already what `road_surroundings` reads.

- [ ] **Step 1: failing tests:** `no_tree_on_a_rail_bed_or_within_4_m`, `a_hedge_beside_a_moved_track_follows_it`,
  `a_road_the_corridor_moved_keeps_its_new_strip_free_and_frees_the_old`,
  `a_road_the_corridor_dropped_keeps_nothing_free`, `with_rails_off_the_trees_are_those_without_this_task`; with
  water: `no_tree_in_a_dug_channel`, `riparian_trees_stand_on_the_moved_reach`.
- [ ] **Step 2:** Run the two test files: FAIL.
- [ ] **Step 3:** Implement.
- [ ] **Step 4:** Run again: PASS; `make fastcheck`.
- [ ] **Step 5:** Commit `feat: vegetation keeps clear of railways` (and later `… of channels`).

### Task 14: Densities, the game check, the switch (manual; the maintainer turns it on)

**Files:** Modify `crates/naves-core/src/vegetation/fills.rs` (default densities),
`crates/naves-core/src/vegetation.rs` (the switch, only on the maintainer's word), `CHANGELOG.md`; Create
`docs/research/2026-12-xx-vegetation-results.md`

- [ ] **Step 1:** Berchtesgaden 2048 with `[vegetation] density` 0.25, 0.5, 1.0: trees, build time, peak memory,
  world file size, binarize time, navmesh time; `followers_moved`, `followers_dropped`, `line_gap_cells`,
  `earthwork_cells`.
- [ ] **Step 2:** `tools/ingame-check`: the frame rate at the three views of Task 0 against Livonia; and by eye: a
  meadow clearing in forest, the tree line on the Watzmann, a hedge beside a road, a single OSM tree, a road cut
  through forest (young growth on the slope, no tree on the road), a bridge (nothing through the deck), a power
  line strip, a road that the clean-up or the corridor step moved or dropped, the forest on the in-game map, and a
  small synthetic map under `cold` and one under `dry`.
- [ ] **Step 3:** Set the default densities to the largest playable value; write the results note; commit
  `feat: vegetation densities from the measurement`.
- [ ] **Step 4:** Put the results and the open question of spec 9.4 (rule 6: young growth or full forest on earthwork) to the maintainer. On their word:
  `VEGETATION_ENABLED = true`, the changelog line, `make fastcheck`, commit `feat: switch vegetation on`.

### Task 15: The tree line (spec 9.5; before Task 14 Step 2)

**Files:** Modify `crates/naves-core/src/vegetation/bands.rs`, `crates/naves-core/src/vegetation/fills.rs`,
`crates/naves-core/src/vegetation/fills/choose.rs`, `crates/naves-core/src/vegetation/forest.rs` (the forest floor
reads the band too), `crates/naves-core/src/validate.rs`, `crates/naves-core/src/project.rs` (a band with bushes only),
`crates/naves-core/data/vegetation-tags.toml` if a model needs a tag, `docs/manual/src/vegetation.md`,
`docs/manual/src/project-file.md`, `CHANGELOG.md`; Test `crates/naves-core/tests/vegetation_bands.rs` (new or the
existing bands test), `crates/naves-export/tests/vegetation.rs`

**Interfaces:**
- `pub fn effective_height_m(hm: &Heightmap, height_scale: f64, at: (f64, f64), seed: u64, south_up: bool) -> f64`
  (real height + noise + aspect term, spec 9.5), and `pub fn band_for(bands: &[Band], effective_m: f64, roll: f64)
  -> Option<&Band>` (the linear 100 m transition; `roll` in [0, 1) from the fill's stream). `band_at` stays for
  callers that want the hard band (the report's `by_band`), or is replaced everywhere — say which in the report.
- `pub struct TreeLine { factor_density: f64, max_size: u8, scale: f64 }` from the distance below the tree line.
- The default temperate bands get the dwarf-pine belt 2000 to 2300 m (bushes only).

- [ ] **Step 1: failing tests:** `the_boundary_of_a_band_is_not_one_contour` (along a constant real height the band
  changes at several places), `the_transition_mixes_both_bands_over_100_m`, `a_south_slope_carries_trees_higher`,
  `trees_get_smaller_and_sparser_towards_the_tree_line`, `above_the_tree_line_only_dwarf_pine_patches`,
  `no_dwarf_pine_on_rock_or_above_45_degrees`, `a_band_with_bushes_only_is_allowed_one_with_nothing_is_refused`,
  `tree_above_tree_line_uses_the_effective_height`, `the_tree_line_is_reproducible_and_tile_local` (same seed, same
  trees; an edit two tiles away changes nothing), and one pipeline test through `generate_with` with the stage on.
- [ ] **Step 2:** Run them: FAIL.
- [ ] **Step 3:** Implement; manual (`vegetation.md`: the tree line, the belt, which models stand in for the dwarf
  pine and that the game has no *Pinus mugo*); changelog line.
- [ ] **Step 4:** Run again: PASS; the off digest unchanged; `make fastcheck`.
- [ ] **Step 5:** Commit `feat: a tree line that wanders, thins out and ends in dwarf pines`.

### Task 16: Dense pine stands and a tree line per climate (spec 9.6; after Task 14 Steps 1–3)

**Files:** Modify `crates/naves-core/src/vegetation/bands.rs` (profiles), `crates/naves-core/src/vegetation/fills.rs`,
`crates/naves-core/src/vegetation/fills/choose.rs`, `crates/naves-core/src/validate.rs`, `crates/naves-core/src/project.rs`
(an optional `tree_line_profile` override), `crates/naves-core/data/vegetation-tags.toml` (`b_pinusbrutia_1s` stays dry-only:
the belt names the model itself, ruling of 2026-12-19), `docs/manual/src/vegetation.md`, `docs/manual/src/project-file.md`, `CHANGELOG.md`; Test
`crates/naves-core/tests/` (the bands/tree-line tests of Task 15), `crates/naves-export/tests/vegetation.rs`.

**Interfaces:**
- `pub enum TreeLineProfile { Alpine, Boreal, Dry }` with `pub fn for_climate(Climate) -> Self` and the numbers of the
  spec 9.6 table as associated data (wander, aspect sign and size, transition, thinning depth and floor, belt depth,
  stand share, stand species rule). The Task 15 constants become the alpine profile's values.
- A stand noise with its own salt (not the clump salt 5 and not the wander salts).
- The project file: `[vegetation] tree_line_profile = "alpine" | "boreal" | "dry"` (optional; default from the climate).

Also fix the deferred minors of Task 15 (ledger): `vegetation.md:784-785` (the belt pines are chosen in code and need a
tagged `pinussylvestris` of the climate; say what a custom belt gets); the validator accepts only the belt's
dwarf-pine plants (spec 9.6 Checks); the `tree_may_grow_at` upper-bound-only edge case; `too_many_arguments` on
`check_vegetation` (a small struct).

- [ ] **Step 1: failing tests:** `dense_stands_keep_full_density_below_the_tree_line`,
  `a_stand_holds_conifers_only`, `outside_stands_the_forest_still_thins`, `the_belt_has_closed_thickets`,
  `stands_are_reproducible_and_tile_local`, `pinus_brutia_is_part_of_the_default_belt`,
  `the_belt_falls_back_without_the_nasdara_archive`, `each_climate_has_its_own_tree_line_profile`,
  `a_dry_map_carries_trees_higher_on_north_slopes`, `the_profile_can_be_set_in_the_project_file`,
  `tree_above_tree_line_accepts_only_belt_plants`; one pipeline test per profile through `generate_with` with the
  stage on.
- [ ] **Step 2:** Run them: FAIL.
- [ ] **Step 3:** Implement; manual (stands, profiles and their table, the belt models, the override); changelog line.
- [ ] **Step 4:** Run again: PASS; the off digest unchanged; `make fastcheck`.
- [ ] **Step 5:** Commit `feat: dense pine stands and a tree line for each climate`.
- [ ] **Step 6 (game, when the maintainer has freed it):** rebuild the Watzmann sites and the small cold and dry maps
  at density 0.5 and photograph them (`game-run.sh` of Task 14; game sound to the output the maintainer names, never
  a null sink, never a `wireplumber` restart); add the sheets and a verdict to the results note.

### Task 17: The in-game check without a silent sink (maintainer, 2026-12-20)

**Files:** Modify `tools/ingame-check/run.sh`, its README, and its Python tests if they cover the sink.

The maintainer's rule is that the game's sound goes to a real output. (The first idea was that silent sinks left behind
by killed runs cause the client's audio start crashes; the results note found client deaths on both outputs, heap aborts
and radv "CS rejected", so the cause is not tied to the sink and is open.) `run.sh` creates no sink any more: the game sound goes to
the sink in `NAVES_GAME_SINK` (an environment variable; without it, the default sink), and before a start the script
removes sinks named `naves-ingame-check-<pid>` whose PID is gone, and only those. It never restarts `wireplumber` or
`pipewire`. Test: a stub `pw-cli`/`wpctl` on `PATH` checks that no sink is created and that only orphaned sinks are
destroyed. Commit `fix: the in-game check plays into a real output and clears orphaned silent sinks`.

### Task 18: Scrub with altitude, conifer-only stands, thickets that close (spec 9.7)

**Files:** Modify `crates/naves-core/src/vegetation/fills.rs` (scrub share follows the tree line; belt stand scale and
spacing), `crates/naves-core/src/vegetation/fills/choose.rs` (`ScrubBush` by band; `Undergrowth`/`EdgeBush` needleleaved
in a stand), `docs/manual/src/vegetation.md`, `CHANGELOG.md`; Test `crates/naves-core/tests/vegetation.rs` (or the
tree-line tests of Tasks 15/16), `crates/naves-export/tests/vegetation.rs`.

- [ ] **Step 1: failing tests:** `scrub_above_the_broadleaved_bands_has_no_lowland_shrubs`,
  `scrub_in_the_belt_takes_the_belt_plants`, `no_scrub_bush_above_the_last_band`, `scrub_thins_towards_the_tree_line`,
  `a_stand_has_conifer_undergrowth_only`, `belt_stand_plants_are_larger_and_closer`,
  `outside_belt_stands_nothing_changes` (scale and spacing as before), and the pipeline test of Task 16 for the alpine
  profile still passing.
- [ ] **Step 2:** Run them: FAIL.
- [ ] **Step 3:** Implement; manual (scrub with altitude, stand bushes, belt thickets); changelog line.
- [ ] **Step 4:** Run again: PASS; the off digest unchanged; `make fastcheck`.
- [ ] **Step 5:** Commit `feat: scrub follows the altitude, stands are conifers through, belt thickets close`.
- [ ] **Step 6 (game):** Watzmann at 1.0 and 0.5: the real stand at map (1725, 1485) (`sites-wm16e.json` site 6), two
  belt stands and one former scrub site at about 1,900 m real; eye and 30 m top views; verdict in the results note.
  Same game rules as Task 16 Step 6.

### Task 19: Density that varies across the map (spec 9.8)

**Files:** Modify `crates/naves-core/src/project.rs` (`[vegetation] density_variation`, 0 to 1, default 0.5, checked
like `density`), `crates/naves-core/src/vegetation/bands.rs` (the density noise, lattices 8 and 9, wavelengths 600 m and
200 m real, scaled with `horizontal(scale)` like the other noises), the place where a fill's acceptance is computed
(`crates/naves-core/src/fill.rs`, the `keep` probability, through the context like `share`, or in
`crates/naves-core/src/vegetation/fills.rs`; the implementer picks the seam that keeps `fill.rs` free of vegetation
knowledge), `docs/manual/src/project-file.md`, `docs/manual/src/vegetation.md`, `CHANGELOG.md`; Test
`crates/naves-core/tests/vegetation.rs`, `crates/naves-core/tests/project.rs` (or where `[vegetation]` is tested),
`crates/naves-export/tests/vegetation.rs`.

- [ ] **Step 1: failing tests:** `density_variation_zero_gives_the_uniform_density` (the plants of today, same count and
  places), `forest_density_varies_between_loose_and_closed` (on a large flat forest the counts per 200 m real square
  spread over at least a factor 1.6 at variation 0.5, and no square exceeds the uniform density),
  `the_density_noise_depends_on_place_and_seed_only` (tile-locality: one tile's plants unchanged when a far tile's input
  changes), `stands_and_belt_thickets_keep_their_full_density`, `rows_lines_single_trees_parks_orchards_are_not_varied`,
  `density_variation_outside_0_to_1_is_rejected` (project file error names the key).
- [ ] **Step 2:** Run them: FAIL.
- [ ] **Step 3:** Implement; manual (both pages) and changelog line.
- [ ] **Step 4:** Run again: PASS; the off digest unchanged; `make fastcheck`.
- [ ] **Step 5:** Commit `feat: the forest density varies across the map`.

### Task 20: The test client without sound and on one GPU (spec 9.8)

**Files:** Modify `tools/ingame-check/run.sh`, `tools/ingame-check/audio.sh` (or a new `env.sh`), its README and Python
tests.

- `NAVES_GAME_AUDIO=off` (the default) starts the client with `WINEDLLOVERRIDES` switching off `winepulse.drv` and
  `winealsa.drv` for this process only; `NAVES_GAME_AUDIO=on` keeps today's way (`NAVES_GAME_SINK`). Nothing is written to
  the Wine prefix, no sink is made, `wireplumber` and `pipewire` are never restarted. An existing `WINEDLLOVERRIDES` in the
  environment is extended, not replaced.
- `NAVES_GAME_GPU` names the GPU as a PCI address (`0000:03:00.0`); without it the script picks the discrete GPU (the
  first `/sys/class/drm/card*` whose PCI device is not the CPU's integrated GPU; on this machine the RX 9070 at
  `0000:03:00.0`). The script exports `WLR_RENDER_DRM_DEVICE=/dev/dri/by-path/pci-<addr>-render` for sway and
  `MESA_VK_DEVICE_SELECT=<vendor>:<device>` for the game, read from sysfs, and fails with a clear message if the address
  has no render node.
- Every start of the client appends one line to `starts.tsv` in the run's output folder: time, audio mode, GPU, outcome
  (`connected`, `crashed` with the last lines of the log named, `timeout`), so crash rates can be compared between runs.
- Tests: a stub `sway`/`proton` (or the existing seam of `test_audio.py`) checks the environment the client gets in both
  audio modes and with and without `NAVES_GAME_GPU`, that an existing `WINEDLLOVERRIDES` is kept, and the `starts.tsv`
  line.
- Commit `fix: the in-game check runs the client without sound and on one GPU`.
- **Game step:** one run of the `road-sites` example (or the Task 18 sites) with the defaults: does the client start and
  connect without sound? Note the result in the results note; if it does not start, `NAVES_GAME_AUDIO=on` becomes the
  default and the note says why.

### Task 21: Sunk dwarf pines, judged in the game (spec 9.8)

**Files:** Modify `crates/naves-core/src/project.rs` (`[vegetation] belt_pine_sink_m`, 0 to 20, default 0, and
`belt_pine_scale`, a range like the presets' scale, default today's), `crates/naves-core/src/vegetation/fills.rs` (the
belt's small pines, `DWARF_PINE_SPECIES` size 1, get that sink below the terrain height on top of the slope sink, and
that scale), manual, changelog; Test `crates/naves-core/tests/vegetation.rs`.

- [ ] **Step 0:** Measure the height of `t_pinussylvestris_1f` and `t_pinussylvestris_1s` (and the `_summer` variant) from
  the game's model (bounding box through dayzmake), and write it into the results note.
- [ ] **Step 1: failing tests:** `belt_pines_sink_by_the_set_depth`, `belt_pines_take_the_set_scale`,
  `other_plants_are_not_sunk` (belt bushes, forest pines below the line), `defaults_change_nothing` (off digest and the
  stage-on plants as before).
- [ ] **Step 2–4:** FAIL, implement, PASS, `make fastcheck`.
- [ ] **Step 5:** Commit `feat: the dwarf-pine belt's small pines can be sunk and scaled`.
- [ ] **Step 6 (game):** Watzmann at 1.0 with the client of Task 20: belt sites 4 and 5 and one belt stand, at sink 0, a
  third, half and two thirds of the measured height, each at scale 1.0 and 0.7; eye and 30 m top views; a sheet per depth.
  The maintainer picks; the picked values become the defaults in a follow-up commit.

### Task 22: The belt pines as picked: 1f, scale 1.0, sunk 0.6 to 1.0 m (spec 9.8, "The pick")

**Files:** Modify `crates/naves-core/src/project.rs`, `crates/naves-core/src/vegetation/fills.rs` (and `fills/choose.rs`
or wherever the belt's small pines are chosen), `crates/naves-export/src/vegetation_stage.rs` if a signature changes,
`docs/manual/src/project-file.md`, `docs/manual/src/vegetation.md`, `CHANGELOG.md`, the results note's open questions;
Test `crates/naves-core/tests/{project,vegetation}.rs`, `crates/naves-export/tests/vegetation.rs`.

- `belt_pine_sink_m` becomes two numbers, `0 <= smallest <= largest <= 20`, default `[0.6, 1.0]`. The key was never
  released, so the single number is not accepted any more. `[0, 0]` gives unsunk pines.
- `belt_pine_scale` default becomes `[1.0, 1.0]` (today's default, none, gives 0.54 to 0.66).
- The depth is uniform in the range, from a hash of the vegetation seed and the place (its own salt-free lattice or hash
  key, not shared with another random choice), the same function for generated and edited pines.
- The belt's own recipe picks size-1 Scots pines with `stand = 'forest'` (`1f` and variants) only; where the catalogue has
  none it falls back to every size-1 Scots pine as today. The forest, scrub below the belt and every other plant keep
  their models, places and scales.

- [ ] **Step 1: failing tests:** `belt_pines_sink_between_the_two_depths` (all inside 0.6 to 1.0 m at the defaults, spread
  over at least 80 % of the range, the same in a second run, tile-local), `an_edited_pine_gets_the_depth_of_its_place`,
  `the_belt_has_1f_pines_only`, `without_a_1f_model_the_belt_keeps_the_small_pines`, `belt_pines_stand_at_scale_one`,
  `belt_pine_sink_range_is_checked` (NaN, negative, reversed, too deep, a single number), round trip.
- [ ] **Step 2–4:** FAIL, implement, PASS; the off digest unchanged; no new `tree_above_tree_line` finding; `make fastcheck`.
- [ ] **Step 5:** Commit `feat: the belt's small pines are 1f at full size, sunk 0.6 to 1.0 m`.
- [ ] **Step 6 (game):** the small Watzmann project of Task 21 with no belt keys set: sites 4, 5, 7 and the close view of
  site 8, eye and 30 m top; one sheet; a line in the results note. Game rules and client defaults as in Task 21.
