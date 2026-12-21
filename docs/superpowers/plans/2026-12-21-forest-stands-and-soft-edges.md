<!--
SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
SPDX-License-Identifier: AGPL-3.0-or-later
-->

# Forest Stands and Soft Edges Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Forests made of stands with their own species, age and closeness, trees spaced by their crowns, and forest
edges that wander and fade out through hedges, small trees and a few fruit trees.

**Architecture:** `fill` gets a second way to place an area: crown spacing (draw a tree, find it a place), tile by
tile in four passes. `vegetation::stands` says what stand a place belongs to and what it is like. `vegetation::forest`
adds woods, named species and the distance outside the forest. `fills` and `fills/choose` join them; `naves-export`
hands over the crown radii.

**Tech Stack:** Rust 1.99, `naves-core`, `naves-export`, `rayon`. No new dependency.

**Spec:** `docs/superpowers/specs/2026-11-28-ground-and-vegetation-design.md`, section 9.9 (it wins over 5.5 and 9.8).

## Global Constraints

- `AGENTS.md` in full; test first; `make fastcheck` before every commit, its own return code checked (no pipe); never
  `make check`; never a bare `git stash`.
- Every build or test command: `systemd-run --user --scope -q -p MemoryMax=24G -p CPUQuota=400% nice -n 19 ionice -c3
  env CARGO_BUILD_JOBS=4 <cmd>`.
- `VEGETATION_ENABLED` stays `false` in every commit.
- Same input, same output: independent of thread count and of which tiles are asked for; no `HashMap` order; every
  random number from `hash_of`/`rng_for` with a key of its own (no existing key or lattice number reused).
- Units: spacing and crowns in map metres; stand sizes and edge widths in real metres × `scale.horizontal`.
- No game data in the repo: crown radii come from the install at run time; tests use made-up radii.
- Figures of spec 9.9 exactly.
- Fills other than `forest`, `tree_group` and `forest_edge` place the same plants as before (except where a forest
  plant that moved is within 1.5 m).

## Review Focus

1. A project with `[[fill]] id = "forest"`: its spacing, density and models are used as before (Task 4).
2. Tile sets: one tile asked alone equals the same tile of the whole map, with crowns of 13 m at the tile border
   (Task 1), and with the whole recipe (Task 4).
3. A forest tagged with a species the game does not have (`species=Abies alba`): grows as if untagged, never empty
   (Task 4).
4. A forest beside a field, a road and a garden: no bush on any of them (Task 5).
5. A 1-cell-wide or tiny wood, and a map that is all forest: no panic, no empty wood, no edge at the map border
   (Tasks 2 and 5).

---

### Task 1: Crown spacing in `fill`

**Files:** Create `crates/naves-core/src/fill/crowns.rs`; modify `crates/naves-core/src/fill.rs`, every
`FillPreset { .. }` and `FillContext { .. }` literal; test `crates/naves-core/tests/fill.rs`.

**Interfaces, produces:**

```rust
/// In FillPreset: trees are spaced by their crowns; `spacing_m` is then the least distance, `density_per_ha` unused.
pub crowns: bool,
/// In FillContext; None: presets with `crowns` place nothing.
pub crowns: Option<CrownSpacing<'a>>,

pub struct CrownSpacing<'a> {
    /// The stand of a place for a preset key, and its closeness k.
    pub stand: &'a (dyn Fn(&str, (f64, f64)) -> StandSpacing + Sync),
    /// The crown radius of a model at scale 1, in metres.
    pub radius_m: &'a (dyn Fn(&str) -> f64 + Sync),
}
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct StandSpacing { pub key: u64, pub closeness: f64 }
```

**The algorithm** (tests do not determine it):

- Candidate pool of a tile: `poisson::sample_square` at a part of `spacing_m` (fine enough that small crowns reach the
  cover, measured in this task), at least 0.5 m; `n` in an id stays the pool index.
  A pool point is dropped when it is outside the map or the rings, in a `Clear` area, `blocked`, steeper than
  `max_slope_deg`, or its `share` is 0. Overlap of areas of one preset: first in the list wins, factors multiply.
- Tiles have the colour `(x mod 2) + 2 (y mod 2)`; colours are done in the order 0 to 3, tiles of one colour in
  parallel. The asked tiles are widened first: a tile of colour c needs its neighbours of colours below c, and those
  theirs. Widened tiles are computed and not returned.
- In a tile, stands go in ascending key. A stand's points are ordered by `hash_of` of their index. Repeat: draw the
  next model number `u` of the stand (stream keyed by preset, stand key and tile); walk the live points; at each,
  `choose(preset, at, u)` (`None`: the point dies), scale from the point's own hash, radius = `radius_m × scale`; the
  first point where every placed tree of the preset is at least `max(spacing_m, (k1 + k2)/2 × (r1 + r2))` away takes
  it. No point found: the draw is skipped; the stand is full in this tile
  when its cover target is reached or 8 draws in a row found no place (a rare large tree must not end a stand of small
  ones). A placed tree kills the points nearer than `spacing_m`.
- `k` = closeness ÷ sqrt(`density` × the area's factor); a `k` that is not finite and positive places nothing. A radius
  that is not finite and positive counts as `spacing_m / 2`.
- Placed trees see: those of the tile so far, of the finished neighbour tiles, and the `FillPoint`s of the same preset
  key (they are there first, with their own model and scale).
- Afterwards each placed tree is kept with probability `share`, halved from `half_density_from_deg`, from a hash of
  its own. Only kept trees are returned and fill `Occupied` (which later areas ask), but the spacing between tiles
  uses all placed trees, so that thinning changes nothing else.
- Neighbour lookups use a grid of cells, not a scan over the tile.

- [ ] **Step 1: failing tests** in `tests/fill.rs`: `crowned_trees_keep_the_distance_of_their_crowns` (two models, radii
  4 and 10, k 0.7: every pair of the output ≥ `0.7 (r1 s1 + r2 s2)` − 1e-9, also across tile borders);
  `a_mix_keeps_its_proportions` (choose gives the radius-10 model for `u < 0.9`, else radius 2: over 16 tiles the large
  one is ≥ 0.85 of the trees); `crowned_tiles_are_the_same_alone_and_together` (all tiles of a 4 × 4 map against each asked
  alone, radius 13); `no_seam_at_tile_borders` (trees per m² in the 10 m strips along borders within 15 % of the rest,
  radius 4, 16 tiles); `crowns_cover_half_the_ground` (radii 2, 4, 7, 10 alone, k 0.85, scale 1: covered ground on a 1 m
  grid ≥ 0.5); `density_zero_plants_nothing_with_crowns`; `a_thinned_share_keeps_the_places` (share 0.5: output is a subset of
  share 1); `a_centre_point_keeps_its_crown_free`; `without_crown_spacing_a_crowned_preset_is_empty`.
- [ ] **Step 2:** run `cargo test -p naves-core --test fill`; the new tests fail.
- [ ] **Step 3:** implement; every existing preset gets `crowns: false`, every existing context `crowns: None`.
- [ ] **Step 4:** the new and all old fill and vegetation tests pass.
- [ ] **Step 5:** commit `feat: fills can space trees by their crowns`.

### Task 2: Woods, named species and the distance outside

**Files:** modify `crates/naves-core/src/vegetation/forest.rs`; move `species_key` from `fills.rs` to
`crates/naves-core/src/surface/osm_ground.rs` beside `osm_leaf`; test `crates/naves-core/tests/vegetation.rs`.

**Interfaces, produces:**

```rust
/// A connected forest (4-neighbours).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Wood { pub first_cell: (u32, u32), pub area_m2: f64 }  // area in map square metres
impl Forest {
    /// The wood at a place; for a place outside, the wood of the nearest of the 8 cells at the outside distance.
    pub fn wood(&self, at: (f64, f64)) -> Option<Wood>;
    /// Species prefixes OSM names for the forest area (`species`, else `genus`; `;` lists), empty for none.
    pub fn osm_species(&self, at: (f64, f64)) -> &[String];
    /// Smooth distance to the outline in map metres: positive inside, negative outside, bilinear between cell centres.
    pub fn signed_edge_m(&self, at: (f64, f64)) -> f64;
}
/// `Quercus robur; Fagus sylvatica` as `["quercusrobur", "fagussylvatica"]`; unusable parts are skipped.
pub fn osm_species(tags: &BTreeMap<String, String>) -> Vec<String>;
```

Woods are stored as runs per row, not one number per cell; the species index per cell is allocated only when an area
names one. All are refreshed wherever `refresh_distances` is (closing line gaps included). The signed distance is
half a cell from 0 at both sides of an outline; the map border is no outline; the distances stay capped at 255 cells.

- [ ] **Step 1: failing tests:** `a_wood_knows_its_area_and_its_first_cell` (two blocks, one 100 × 100 m: area within 5 %,
  distinct first cells, `None` far outside); `woods_joined_by_a_closed_line_gap_are_one`;
  `osm_names_the_species_of_a_forest` (species; genus only; both; a `;` list; untagged beside it is empty);
  `the_signed_distance_is_positive_inside_and_negative_outside` (block edge at x = 500: at 490 about 10, at 510 about
  −10, within 1.5 cells, monotone between); `an_all_forest_map_has_no_edge`; `a_wood_one_cell_wide_is_found`.
- [ ] **Step 2:** they fail. **Step 3:** implement. **Step 4:** all vegetation tests pass.
- [ ] **Step 5:** commit `feat: the forest knows its woods, named species and outside distance`.

### Task 3: The character of a stand

**Files:** create `crates/naves-core/src/vegetation/stands.rs`; modify `vegetation.rs` (`pub mod stands;`), make
`value_noise` in `bands.rs` `pub(super)`; test: create `crates/naves-core/tests/vegetation_stands.rs`.

**Interfaces, consumes** Task 2's `Wood`. **Produces:**

```rust
pub const SMALL_WOOD_BELOW_HA: f64 = 5.0;   // real
pub const STAND_GRID_REAL_M: f64 = 190.0;
pub const CLOSEST: f64 = 0.65;
pub const LOOSEST: f64 = 0.85;
pub enum Age { Young, Middle, Old }
impl Age { pub fn sizes(self) -> &'static [(u8, f64)] }
pub struct Stand { pub key: u64, pub monoculture: bool, pub age: Age, /* private rolls */ }
/// The stand at a place: the wood's when it is under 5 ha real, else the cell of the bent, jittered grid.
pub fn stand_at(seed: u64, scale: &Scale, wood: Option<Wood>, at: (f64, f64)) -> Stand;
impl Stand {
    /// min(LOOSEST, CLOSEST + 0.4 × variation × roll)
    pub fn closeness(&self, variation: f64) -> f64;
    /// The weights of `species` (prefix, share) in this stand; `named` from OSM replaces the drawn main species and
    /// makes the stand a monoculture of them. Zero total shares give zeros. Same order as the input, named ones that
    /// are not in it appended.
    pub fn weights(&self, species: &[(String, f64)], named: &[String]) -> Vec<(String, f64)>;
}
```

The grid: the nearest of the jittered points (jitter ±0.4 of a cell) of the 5 × 5 cells around the place, after the
place was moved by two value noises of up to 25 m real, wavelength 80 m real, on lattices no other noise uses.

- [ ] **Step 1: failing tests:** `a_small_wood_is_one_stand` / `a_large_forest_is_split` (4 km² real: mean stand area
  between 2 and 5 ha real, over 95 % of the stands between 0.8 and 8 ha); `the_scale_does_not_change_the_real_size`
  (scale 0.5 and 1.0); `half_the_stands_are_monocultures` (4000 stands: 0.47 to 0.53); `ages_have_their_shares`
  (±0.03); `a_monoculture_gives_its_main_species_95_percent`; `spruce_leads_the_monocultures` (temperate lowest band: over half of
  the monocultures are `picea`); `a_mixed_stand_keeps_every_species` (each weight between 0.3 and 1.7 of its share);
  `osm_names_win`; `closeness_stays_in_its_range` (variation 0, 0.5, 1); `stands_depend_on_seed_and_place_only`.
- [ ] **Step 2:** fail. **Step 3:** implement. **Step 4:** pass.
- [ ] **Step 5:** commit `feat: forest stands with their own species, age and closeness`.

### Task 4: Forests and tree groups grow in stands

**Files:** modify `crates/naves-core/src/vegetation/fills.rs`, `fills/choose.rs`,
`crates/naves-export/src/vegetation_stage.rs`; tests `crates/naves-core/tests/vegetation.rs`,
`crates/naves-export/tests/vegetation.rs`; docs `docs/manual/src/vegetation.md`, `project-file.md`, `CHANGELOG.md`.

**Interfaces, consumes** Tasks 1 to 3. **Produces:** `VegetationInput::crowns: &'a BTreeMap<String, f64>` (model path in
lower case, crown radius at scale 1), used by Task 5.

- `presets()`: `forest` and `tree_group` get `crowns: true, spacing_m: 3.0`. `project_presets`: an override has
  `crowns: false`.
- `place_fills` passes `CrownSpacing`: the stand's closeness with the project's `density_variation`; `CLOSEST` in a dense
  stand of 9.6. `forest` and `tree_group` no longer multiply by `varied_density`.
- `GROUP_FACTOR` becomes 1 and the hole of a group's disc goes for a crowned preset (the centre tree keeps its own
  crown free); with an override both stay as they are.
- `choose` for `forest` and `tree_group` outside dense stands: species first (from `Stand::weights` of the band's
  trees, limited to species that have an eligible model of the asked leaf type; named species limited to those with a
  model of the climate), then the size by the stand's age, then the model. The tables per species, leaf, flags and age
  go into `ModelCache`, made when first needed; cached and uncached agree. If this finds nothing, the old recipe
  answers. `tree_group` keeps solitary models.

- [ ] **Step 1: failing tests** (core; made-up radii by species: spruce and pine 4, beech 7, oak 10, others 5, size 1
  half): `oaks_stand_further_apart_than_spruces` (two maps, `species=Quercus robur` and `Picea abies`: trees per ha less than a
  third for the oak); `a_monoculture_is_at_least_90_percent_one_species` (per stand with 30 trees or more);
  `half_the_ground_is_under_crowns` (temperate forest at `density_variation` 0.5 and 1: covered ground inside, away from the edge, ≥ 0.5);
  `an_osm_species_makes_the_wood`; `an_unknown_osm_species_counts_as_untagged` (`Abies alba`: same objects as untagged);
  `a_leaf_type_limits_the_main_species`; `a_fill_of_the_project_keeps_its_spacing`; `a_forest_tile_is_the_same_alone`;
  `a_tree_group_keeps_its_crowns_apart`; `density_scales_the_forest` (0, 0.5, 1, 2: none, fewer, more).
  Export: `the_stage_hands_over_the_crowns` (a fake catalogue with a wide and a narrow model gives wide and narrow spacing).
- [ ] **Step 2:** fail. **Step 3:** implement. Old tests that pin the old numbers (250 per ha, sizes 50:35:15, the density
  noise on the forest) are changed to the figures of 9.9, each named in the report with the reason; no other old test
  may be loosened.
- [ ] **Step 4:** both crates' tests pass. **Step 5:** manual (stands, crowns, `density`, `density_variation`, OSM species) and
  changelog in the same commit: `feat: forests grow in stands and are spaced by their crowns`.

### Task 5: The soft edge

**Files:** as Task 4, without the export crate unless a test needs it.

**Interfaces, consumes** `Forest::signed_edge_m`, `VegetationInput::crowns`, `stand_at`.

- One function in `fills.rs` gives the shifted distance in real metres: `edge_real_m(input, at) -> f64` =
  `signed_edge_m / scale.horizontal` + 6 × noise in −1..1 (0.65/0.35 of wavelengths 45 and 17 m real, own lattices).
- `forest` share: 0 up to 10, linear to 1 at 18, times the band density; it replaces `Forest::share` there.
  `forest_edge` share: outside, linear from 0 at −10 to 1 at 0, times clumps (0 where the noise of wavelengths 30 and
  12 m real is in its lower 40 %); 1 from 0 to 10; linear to 0 at 18. `undergrowth`: from 0 inwards.
- Outside the forest cells all three are 0 unless the ground is `Grass`, `Meadow` or `Scrub`.
- `choose` for `forest_edge`: below 0 only bushes; from 0 the bush share falls linearly from 0.9 to 0.3 at 15 and
  stays; trees are sizes 1 and 2 with a crown radius up to 5 m (if the band has none, the smallest there is); tree
  species follow the stand's weights.
- Fruit trees: temperate climate and lowest band only, 0.06 of the edge's trees, 0.20 where settlement ground lies
  within 300 m real (rings at 100, 200 and 300, 8 directions): `fruit` models of `malus`, `pyrus`, `prunus` with a
  crown up to 5 m, without a variant; none available: a normal edge tree.
- The dense stands of 9.6 and the tree line keep their rules for the edge.

- [ ] **Step 1: failing tests:** `the_edge_wanders` (straight outline: the innermost line of forest trees per 10 m differs by
  more than 4 m real along 400 m); `the_edge_goes_from_bushes_to_small_trees_to_forest` (share of bushes by distance falls;
  no size 3 tree within 4 m real inside the unshifted outline); `bushes_reach_into_a_meadow_but_not_onto_a_field` (meadow: some
  outside, none beyond 16 m real; farmland, settlement and orchard ground: none); `nothing_of_the_edge_stands_on_a_road`;
  `edge_trees_are_small` (radius ≤ 5); `fruit_trees_stand_at_lowland_edges` (0.03 to 0.10 of the edge trees far from villages, 0.13 to
  0.27 near; none above 800 m real, none on a cold or dry map); `an_all_forest_map_has_no_edge_plants`;
  `a_tiny_wood_still_has_plants` (0.15 ha real); `the_soft_edge_is_tile_local`; `half_scale_halves_the_edge`.
- [ ] **Step 2:** fail. **Step 3:** implement (old edge tests: as in Task 4). **Step 4:** pass.
- [ ] **Step 5:** manual, changelog, commit `feat: soft forest edges with hedges, small trees and fruit trees`.

### Task 6: Measure and look

**Files:** `docs/research/2026-12-19-vegetation-results.md` (new section), then constants only if the pictures ask for it.

- [ ] **Step 1:** build the full Berchtesgaden example and the small Watzmann map with vegetation switched on locally
  (not committed): plants per fill, stage time and peak memory against `main` (868,366 plants on the full map at density 1.0).
- [ ] **Step 2:** measured on the built full map: covered ground in closed forest per stand (none under 0.5 with 0.5 ha
  or more of undisturbed ground), trees per ha for spruce, beech and oak stands, share of monocultures.
- [ ] **Step 3:** game pictures: a spruce monoculture, an old broadleaved stand, a border between two stands, an edge at a meadow, an
  edge at a field, an edge near a village with fruit trees, one aerial view. Fps on the full map: 3 games, 240 Hz
  output, against the 1.0 row of the note.
- [ ] **Step 4:** results note, commit `docs: stands and soft edges in the game`.
