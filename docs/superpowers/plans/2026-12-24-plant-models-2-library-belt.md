<!--
SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
SPDX-License-Identifier: AGPL-3.0-or-later
-->

# Plant Models 2: Library and Belt Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** `naves build` ships our own plant models, and the alpine belt is planted with the two *Pinus mugo* models.

**Architecture:** `naves-export::plant_library` holds the files of `models/` in the program and joins them to the plant catalogue, the `P:` drive and the mod. `naves-core` keeps models with the tag
`belt` apart from the automatic choice and gives them to the belt only, by height. A last pass in the export lets these plants follow the slope.

**Tech Stack:** Rust 1.99, `naves-core`, `naves-export`, `naves`. No new dependency (`sha2` is in the workspace already).

**Spec:** `docs/superpowers/specs/2026-12-24-plant-models-design.md`, sections 5.5, 5.6 and 8.

## Global Constraints

- Tasks 1 and 2 need the files of plan 1, Task 5. Tasks 3 to 5 do not: their tests use tags and crown radii only.
- `AGENTS.md` in full; test first; `make fastcheck` before every commit, its own return code checked; never `make check`; never a bare `git stash`.
- Every build or test: `systemd-run --user --scope -q -p MemoryMax=24G -p CPUQuota=400% nice -n 19 ionice -c3 env CARGO_BUILD_JOBS=4 CARGO_INCREMENTAL=0 CARGO_PROFILE_DEV_DEBUG=0 CARGO_PROFILE_TEST_DEBUG=0 <cmd>`.
- `VEGETATION_ENABLED` stays `false`. With the stage off, the build is byte for byte the one of before (`OFF_DIGEST` unchanged).
- Only the **alpine profile on a temperate map with the default bands** changes. Boreal, dry, an alpine profile on a cold or dry map, own `[[vegetation.band]]` entries, and a `[[fill]]` `dwarf_pine` with `models` keep today's plants.
- Game paths: `naves\plants\pinus_mugo\b_pinusmugo_flat.p3d` and `…\b_pinusmugo_full.p3d`. Addon `Naves_Plants`, archive `addons/naves_plants.pbo`, prefix `naves\plants`.
- Numbers: flat share 0 up to a quarter of the belt's height, 1 from 70 % on, linear between; scale 0.85 to 1.15; crown cover 1.1 in thickets, 1.0 in patches before the factor of the place (0.5 to 1.0 with it);
  slope: flat full slope up to 35°, full-grown half the slope up to 15°.
- Heights within the belt are **effective** heights in real metres. Coordinates of transforms are (east, up, north); a `Tilt` leans towards `azimuth`, clockwise from north.

## Review Focus

1. A project whose own `vegetation-tags.toml` replaces or removes one of the two models: the belt falls back to today's plants as a whole, with no half-*mugo* belt (Task 3).
2. A belt with no band below it, or an effective height outside the belt after the noise: the share stays between 0 and 1 (Task 4).
3. A `[[fill]]` that names a library model in the lowlands, and nothing else on the map uses one: the archive and the addon are there (Task 2).
4. A plant at the edge of the map or on a cliff: finite tilt within the limit, no panic (Task 5).
5. The player replaces a *mugo* by a game bush, or the other way round: the lean and height of the new plant are right (Task 5).

## Files

| File | Responsibility |
|---|---|
| `crates/naves-export/src/plant_library.rs` (new) | list, files, sizes, slope rule of our models |
| `crates/naves-export/src/{tree_catalog,vegetation_stage,build}.rs` | catalogue, stage, `P:` drive, second archive |
| `crates/naves-core/src/vegetation/belt.rs` (new) | which model where in the belt, crown cover |
| `crates/naves-core/src/vegetation/{tags,fills,fills/choose}.rs`, `data/vegetation-tags.toml` | the tag `belt`, wiring |
| `crates/naves-export/tests/plant_library.rs`, `crates/naves-core/tests/vegetation_mugo.rs` (new) | tests |

---

### Task 1: The library

**Files:** create `plant_library.rs`, `tests/plant_library.rs`; modify `lib.rs`, `crates/naves-export/Cargo.toml` (`sha2.workspace` or the version of `naves-core`, dev-dependency).

**Interfaces, produces:**

```rust
/// How a plant follows the slope: this share of it, up to `max_deg`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SlopeRule { pub share: f64, pub max_deg: f64 }
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LibraryModel { /** lower case, backslashes */ pub path: &'static str,
    pub bbox_min: [f32; 3], pub bbox_max: [f32; 3], pub slope: SlopeRule }
pub const LIBRARY_ADDON: &str = "Naves_Plants";
pub const LIBRARY_PBO: &str = "naves_plants.pbo";
pub const LIBRARY_PREFIX: &str = "naves\\plants";
pub const LIBRARY: [LibraryModel; 2];
/// The shipped files, path below the prefix with `/`, sorted by path, `config.cpp` included.
pub const LIBRARY_FILES: &[(&str, &[u8])];
/// Any case, `/` or `\`.
pub fn library_model(path: &str) -> Option<&'static LibraryModel>;
/// Writes every file below `dest`.
pub fn write_library(dest: &Path) -> std::io::Result<()>;
```

- [ ] **Step 1:** Failing tests: `every_file_of_built_is_in_the_library` (walks `models/pinus_mugo/built` and `models/config.cpp` from `CARGO_MANIFEST_DIR`; `SOURCES.sha256` is not shipped), `a_model_is_found_in_any_case`, `the_sizes_are_those_of_the_models` (`Odol::read`, boxes within 1e-4 m),
  `the_shipped_models_are_made_from_the_sources` (each line of `SOURCES.sha256` matches the file), `source_and_shipped_model_have_the_same_levels_and_materials`, `every_texture_and_material_is_shipped_or_a_known_game_path` (allowed: starts with `#(`, the two penetration surfaces `coniferFoliage.bisurf` and `wood.bisurf`, the game's `t_piceaabies_lod1_dxt5.paa`),
  `the_levels_stay_within_their_limits` (2000, 1000, 450, 8 triangles; counted in the source model), `the_library_is_smaller_than_15_mb`, `write_library_writes_every_file`.
- [ ] **Step 2:** If the released dayzmake-core has `P3D::check`: raise the dependency to it and add `the_sources_pass_the_model_check` (no `Error`; each `Warning` code is in a list in the test). Its review and `make deny` as `AGENTS.md` asks. If it is not released, leave the test out and say so in the pull request.
- [ ] **Step 3:** They fail. Implement with `include_bytes!`. They pass. `debian/copyright` gets a paragraph for `models/*` (CC0-1.0). Commit `feat: the plant library of Náves`.

### Task 2: Catalogue and build

**Files:** modify `tree_catalog.rs`, `vegetation_stage.rs`, `build.rs`, `crates/naves-core/data/vegetation-tags.toml`, `crates/naves-core/src/vegetation/tags.rs`; tests in `tests/plant_library.rs` and `tests/vegetation.rs`.

**Interfaces, consumes:** Task 1. **Produces:** `tree_catalog::plant_catalog(tools: &Tools, cache_dir: &Path) -> Result<TreeCatalog, CatalogReadError>` (the game's catalogue plus `LIBRARY`, sorted by path, library models with `pbo = LIBRARY_PBO`; the cache holds only
the game's); `TreeTags::belt: bool` (`#[serde(default)]`).

Tag lines (and `belt` explained in the header of the file: "chosen by the dwarf-pine belt only"):

```toml
'naves\plants\pinus_mugo\b_pinusmugo_flat.p3d' = { species = 'pinusmugo', leaf = 'needleleaved', kind = 'bush', size = 1, stand = 'solitary', climate = ['temperate'], belt = true }
'naves\plants\pinus_mugo\b_pinusmugo_full.p3d' = { species = 'pinusmugo', leaf = 'needleleaved', kind = 'bush', size = 2, stand = 'solitary', climate = ['temperate'], belt = true }
```

A **marked model is never chosen automatically** until Task 3: `VegetationInput::tags` gets the tags without them; edits and `check_vegetation` get all tags.

- [ ] **Step 1:** Failing tests: `the_catalog_has_the_library_beside_the_game`, `the_cache_holds_no_library_model`, `a_fill_may_name_a_library_model` (a `[[fill]]` `forest` with only `b_pinusmugo_flat`: plants of it, no `VegetationModelMissing`), `a_world_with_a_library_plant_ships_the_library`
  (`addons/naves_plants.pbo` with its signature of the project's key; entries equal `LIBRARY_FILES`; prefix; `"Naves_Plants"` in the world's `requiredAddons`), `a_world_without_one_has_no_second_archive`, `binarize_finds_the_library_on_its_drive` (a fake Proton like
  `PROTON_THAT_LOOKS_FOR_PLANTS`), `a_rebuild_without_library_plants_removes_the_archive`, `no_marked_model_grows_by_itself` (the three climates with their default bands, the whole test map).
- [ ] **Step 2:** They fail. Implement: `plants_of` adds `LIBRARY_ADDON`; `binarize` writes the library to `P/naves/plants`; a function `pack_library(layout, private)` beside `pack_mod` packs a folder of its own. They pass, and `with_vegetation_off_the_build_is_unchanged` too.
- [ ] **Step 3:** `docs/manual/src/vegetation.md` (own models, CC0, may be used elsewhere, the second archive, the tag `belt`), `CHANGELOG.md`. Commit `feat: worlds can hold plant models of Náves`.

### Task 3: The belt's own plants

**Files:** create `vegetation/belt.rs`, `tests/vegetation_mugo.rs`; modify `fills.rs` (`VegetationInput`), `vegetation_stage.rs`, `tests/common/veg.rs`.

**Interfaces, produces:**

```rust
/// The two models of the belt.
#[derive(Debug, Clone, PartialEq)]
pub struct BeltPlants { pub flat: String, pub full: String, pub flat_radius_m: f64, pub full_radius_m: f64 }
/// The tags that the automatic choice may use, and the belt's plants: marked bushes of the species `pinusmugo` for `climate`, size 1 flat and
/// size 2 full-grown (the first by name). `None` unless both are there with a finite radius above 0.
pub fn split_belt(tags: &BTreeMap<String, TreeTags>, crowns: &BTreeMap<String, f64>, climate: Climate)
    -> (BTreeMap<String, TreeTags>, Option<BeltPlants>);
// VegetationInput gets
pub belt_plants: Option<&'a BeltPlants>,
/// The plants of the belt, if this project's belt uses them (Global Constraints: alpine, temperate, default bands, no models of its own).
pub(super) fn belt_plants<'a>(input: &VegetationInput<'a>) -> Option<&'a BeltPlants>;
```

- [ ] **Step 1:** Failing tests: `the_marked_models_are_taken_out_of_the_tags`, `one_of_the_two_alone_is_no_belt_plant`, `a_radius_that_is_no_number_is_no_belt_plant`, `the_belt_plants_need_the_alpine_profile_and_a_temperate_map`, `own_bands_keep_todays_plants`, `a_fill_with_models_keeps_its_plants`.
- [ ] **Step 2:** They fail. Implement; the stage passes `split_belt`'s results; `Veg` in `tests/common/veg.rs` does the same, and gets `Veg::without_belt_plants(self) -> Veg` for the older tests of the stand-ins. They pass, with the whole `vegetation*` test files: nothing plants *mugo* yet.
- [ ] **Step 3:** Commit `feat: the dwarf-pine belt knows its own plants`.

### Task 4: Planting them

**First do Task 6, Step 1**: the pictures and frame times of the belt as it is now.

**Files:** modify `vegetation/belt.rs`, `fills.rs` (`map_wide`, `dwarf_pine_share`), `fills/choose.rs` (`belt_plant`); tests in `tests/vegetation_mugo.rs`, `tests/vegetation.rs`, `naves-export/tests/vegetation.rs`.

**Interfaces, produces:**

```rust
/// The share of flat plants at the part `t` (0 bottom, 1 top) of the belt's height: 0 to 0.25, 1 from 0.70; 0 for a `t` that is no number.
pub fn flat_share(t: f64) -> f64;
/// The part of the belt's height at an effective height, clamped to 0..1: between the top of the band below (0.0 m without one) and the top of the belt.
pub(super) fn belt_part(input: &VegetationInput<'_>, site: Site) -> f64;
/// The model at `at`: flat if the roll of seed and place (a key of its own, `place_roll`) is below the share.
pub(super) fn belt_model(input: &VegetationInput<'_>, plants: &BeltPlants, site: Site, at: (f64, f64)) -> String;
/// Plants per hectare for a crown cover with plants of `radius_m` and a scale range; the mean of the square of the scale counts.
pub fn plants_per_ha(cover: f64, radius_m: f64, scale: (f64, f64)) -> f64;
```

Rules:
- `belt_plant`: the trees of the Kampfzone first, as today; then, with belt plants, `belt_model` instead of the pines and bushes. The scrub of the belt goes the same way.
- `map_wide`, with belt plants, for patches (cover 1.0) and thickets (cover 1.1): `scale` = (0.85, 1.15) × (preset scale / default scale 0.9 to 1.1, each end); `density_per_ha` = `plants_per_ha(cover, flat radius, scale)` × (preset density / 400);
  `spacing_m` = 0.7 × √(10,000 / `density_per_ha`), at least `MIN_SPACING_M`.
- That density is for flat plants. `dwarf_pine_share` therefore multiplies patches and thickets by A_flat / (w × A_flat + (1 − w) × A_full), with w = `flat_share` at the place and A the crown areas.

- [ ] **Step 1:** Failing unit tests: `flat_share` at 0, 0.25, 0.475, 0.70, 1 and NaN gives 0, 0, 0.5, 1, 1 and 0; `plants_per_ha(1.1, 1.5, (0.85, 1.15))` is 1544.6 ± 1; `belt_part` without a band below, below the belt and above it stays in 0..1.
- [ ] **Step 2:** Failing tests on `Veg` with radii 1.5 and 1.75, whole belt from 2000 to 2300 m: `the_bottom_of_the_belt_is_full_grown_and_the_top_flat` (flat at 2050 m, `northward(2050.0, 0.0)` with the noise in mind: judge by each plant's own effective height, not by the map's), `the_middle_mixes_them` (at the parts 0.45 to 0.50 the flat share is 0.4 to 0.6),
  `the_crown_cover_is_as_designed` (thickets 1.1, patches the mean of the factors of their places, both ±10 %, at flat-only and full-only heights), `the_belt_has_no_stand_ins` (no `piceaabies` bush, no `pinussylvestris` outside the Kampfzone), `the_scales_are_0_85_to_1_15`,
  `the_belt_of_mugo_is_tile_local`, `two_runs_are_the_same`, `a_fill_scale_scales_the_mugo` (`[[fill]] dwarf_pine`, `scale = [1.8, 2.2]`: 1.70 to 2.30).
- [ ] **Step 3:** They fail. Implement. They pass. Tests of the stand-ins (`the_belt_has_closed_thickets`, `the_default_alpine_belt_has_no_pinus_brutia`, `the_thicket_honours_a_fill_scale`, the belt pine sink tests and their like in `naves-export`) keep their numbers and use `without_belt_plants` or own bands;
  do not loosen an assertion. `the_stage_builds_the_alpine_tree_line` gets a *mugo* version.
- [ ] **Step 4:** If the cover comes out more than 10 % low because the spacing leaves too few candidates, lower the factor 0.7 in steps of 0.05, not below 0.5; report the value used.
- [ ] **Step 5:** Manual (the belt's section and the profile table), `CHANGELOG.md`. Commit `feat: the alpine belt is planted with Pinus mugo`.

### Task 5: Following the slope

**Files:** modify `vegetation_stage.rs`; tests in `naves-export/tests/vegetation.rs`, `vegetation_tree_edits.rs`.

**Interfaces, consumes:** `library_model`, `SlopeRule`. **Produces:**

```rust
/// Leans every library plant of `built` with the ground under it and corrects its height. Runs once, after `apply_tree_edits_to`.
pub fn follow_slope(built: &mut VegetationBuilt, heightmap: &Heightmap);
```

For a plant of the library: the gradient `(east, north)` of the ground over its width, from the heights at ± crown radius × scale east and north of it, places outside the map clamped to its edge. Slope angle `s` = atan(|gradient|); follow angle `f` = min(share × s, max). Its lean is the sum of the random lean and
`f` towards downhill, added as vectors (angle × direction). The sink changes from `SINK_PER_SLOPE_M` × tan `s` to `SINK_PER_SLOPE_M` × max(0, tan `s` − tan `f`); `s` in the first term is the slope that `plant_height` used. Everything that is not a library model stays as it is. A height that is not finite: no change.

- [ ] **Step 1:** Failing tests on tilted planes, random lean 0: `a_flat_plant_lies_on_the_slope` (20°: tilt 20° ± 0.1, the up axis of `plant_transform` equals the ground's normal, sink 0), `a_flat_plant_stops_at_35_degrees`, `a_full_grown_one_takes_half` (20°: 10°; 40°: 15°), `it_leans_downhill_in_every_direction` (eight directions),
  `a_game_bush_is_not_changed`, `the_random_lean_stays_on_flat_ground`, `a_plant_at_the_edge_of_the_map_has_a_finite_lean`.
- [ ] **Step 2:** Failing edit tests: `a_moved_mugo_takes_the_slope_of_its_new_place`, `a_mugo_that_replaces_a_bush_follows_the_slope`, `a_bush_that_replaces_a_mugo_does_not`, `an_orphaned_mugo_follows_the_slope`.
- [ ] **Step 3:** They fail. Implement. They pass. Manual, `CHANGELOG.md`. Commit `feat: our plants follow the slope of the ground`.

### Task 6: The belt in the game (controller, with the maintainer)

- [ ] **Step 1:** On the commit **before Task 4**, stage on in a local build of `examples/berchtesgaden`: choose four places (a thicket and a patch, each near and across a slope), write their coordinates and views to `docs/research/<date>-pinus-mugo-belt.md`, take pictures and frame times (three runs) with `tools/ingame-check`.
- [ ] **Step 2:** The same places with Tasks 4 and 5: pictures at noon, frame times, the archive and the log of server and client (no missing file, no signature error with `verifySignatures = 2`).
- [ ] **Step 3:** Judge against the goals: closed mats, no visible line between the two models, no floating edge, no visible repetition, not slower by more than the spread. **The maintainer decides** on density, sizes and shares. Results into the research note. Commit `docs: the belt of Pinus mugo in the game`.

### Task 7: The model browser

Only after `model-catalog` is merged. **Files:** `crates/naves-export/src/model_catalog.rs`, `crates/naves/src/gui/models.rs` and their tests.

- [ ] **Step 1:** Look up how the merged catalogue names its sources. Failing tests: `the_model_catalog_has_the_plant_library` (source "Náves plants", both models with size), `a_library_plant_can_replace_a_tree_and_is_not_offered_as_a_plain_object`.
- [ ] **Step 2:** They fail. Implement. They pass. `docs/manual/src/gui.md`, `CHANGELOG.md`. Commit `feat: the model browser shows the plants of Náves`.
