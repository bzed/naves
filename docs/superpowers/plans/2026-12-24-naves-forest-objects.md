<!--
SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
SPDX-License-Identifier: AGPL-3.0-or-later
-->

# Forest Objects and Rocks Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Hunting stands, feeding places, traps, anthills, wood piles and rocks stand in the forests and mountains of a map, each in a sensible
place and at the right height, and the trees stand at the right height too.

**Architecture:** First the ground levels: every height Náves computes is the height of a model's *author's zero*; only `build.rs` turns it into the
position of the world file by adding the model's centre. Then `naves-core::forestry` picks the places (`mapped`, `random`), seats the models (`seat`),
takes the user's edits and tells the `Surroundings` what stays free of trees; `naves-export` runs it between the forest outline and the vegetation.
`naves-core::rocks` works the same way: big rocks before the trees, stones after them.

**Tech Stack:** Rust 1.99, `naves-core`, `naves-export`, `naves`. No new dependency.

**Spec:** `docs/superpowers/specs/2026-12-24-forest-objects-design.md`. "5.x" is one of its sections.

## Global Constraints

- **Start only after `model-catalog` is merged.** It brings `dayzmake-core` 0.7.1, `staged_models::{StagedModels, bounding_centre}`, `centres_of` and `to_centre` in
  `build.rs`, `boxed_model_bytes` for tests, and the right height for models placed by hand. Names below are those of `main` at 28ec004e and of that branch on 2026-12-24
  (not yet committed there); look them up again.
- `AGENTS.md` in full; test first; `make fastcheck` before every commit, its own return code checked (no pipe); never `make check`; never a bare `git stash`.
- Every build or test command: `systemd-run --user --scope -q -p MemoryMax=24G -p CPUQuota=400% nice -n 19 ionice -c3 env CARGO_BUILD_JOBS=4
  CARGO_PROFILE_DEV_DEBUG=0 CARGO_PROFILE_TEST_DEBUG=0 CARGO_INCREMENTAL=0 <cmd>`.
- `FOREST_OBJECTS_ENABLED` and `ROCKS_ENABLED` are `false` until the maintainer switches them on. Both need the vegetation stage. Switched off, world and mission are byte for
  byte those of before.
- The stages change no terrain, ground class or forest outline.
- **Heights:** `heights` hold the author's zero in metres. Ground is `Heightmap::sample_game` of the finished terrain. Nothing but `build.rs` adds a centre.
- Lengths are map metres. Coordinates of transforms are (east, up, north); a yaw is clockwise from north; model x points to (cos, −sin), model z to (sin, cos) in (east, north).
- Slope at most 15°, shack 12°, mapped stands and racks any. A corner of a random object is buried at most 0.6 m.
- Random numbers only from `fill::rng` with `[vegetation] seed`. No map iteration order in the output.
- No game data in the repository. The tables of Task 2 are our own measurements.

## Review Focus

1. A map with no forest, no OpenStreetMap file or a forest smaller than one tile: nothing placed, no archive needed, a report of zeros, no error (Task 7).
2. A mapped stand or an edited object at the very edge of the map or outside it: no panic, nothing written outside the map (Tasks 3 and 6).
3. A stand on a slope that falls to the view side, so that the ladder is uphill: no leg hangs, the ladder is not buried deeper than 0.6 m (Task 2).
4. An `edits/objects.toml` with edits of forest objects opened while the stage is off: kept with a warning, not built as an orphan (Task 7).
5. The same `amenity=hunting_stand` as a node and as an area around it, or two nodes at one place: one stand, not two in each other (Task 3).

## Files

| File | Responsibility |
|---|---|
| `crates/naves-core/src/seat.rs` (new) | box of a model around its author's zero; height and lean on the ground |
| `crates/naves-core/src/forestry.rs` (new) | `FOREST_OBJECTS_ENABLED`, `FOREST_PRESET`, `ForestryInput`, `ForestryBuilt`, `build` |
| `crates/naves-core/src/forestry/models.rs` (new) | the model table |
| `crates/naves-core/src/forestry/space.rs` (new) | is a place free; what an object keeps free |
| `crates/naves-core/src/forestry/mapped.rs`, `random.rs`, `edits.rs` (new) | OSM objects; tiles, candidates, choice; the user's edits |
| `crates/naves-core/src/rocks.rs`, `rocks/{amount,place}.rs` (new) | rocks |
| `crates/naves-core/src/{objects,osmkind,project,surround,validate}.rs`, `surround/mask.rs` | `Tilt`, tag, settings, keep-free kinds, finding |
| `crates/naves-export/src/{build,generate,vegetation_stage,mission,catalog_read}.rs` | centres, stages, loot, model check |
| `crates/naves-export/examples/ground-levels.rs` (new) | measures the ground levels of a real build |
| `crates/naves/src/gui/edit/built.rs`, `gui/trees.rs` | the objects in the editor |
| `crates/naves-core/tests/{seat,forestry,rocks}.rs`, `crates/naves-export/tests/{forestry,rocks}.rs` (new) | tests |

---

## Part A: ground levels

### Task 1: Plants stand on the ground

Today a plant's *centre* is written at ground height, so a big spruce is 12 m too deep (3.6).

**Files:** modify `naves-export/src/build.rs` (`centres_of`, `world_objects`), `vegetation_stage.rs` (doc comment "Known to be wrong"), `naves-core/src/project.rs`
(`BELT_PINE_SINK_DEFAULT_M`); create `examples/ground-levels.rs`; docs `vegetation.md`, `project-file.md`, `docs/formats/binarize-world.md`, `CHANGELOG.md`; test
`naves-export/tests/build.rs`.

**Interfaces, produces:**

```rust
// build.rs: also reads the plants' models from the P: drive
fn centres_of(drive: &Path, tools: &Tools, objects: &[PlacedObject], plants: &BTreeSet<String>)
    -> Result<BTreeMap<String, [f32; 3]>, BuildError>;
```

- [ ] **Step 1: Failing tests** in `tests/build.rs`, with the vegetation stage on and a synthetic plant archive whose model is `boxed_model_bytes([-1.,-6.,-1.], [1.,6.,1.], [0.5, 5.0, 0.0])`:
  - `a_tree_stands_with_its_zero_on_the_ground`: for every tree of the staged 8WVR, `position − M·centre` has the height `ground − slope·SINK_PER_SLOPE_M` at its own (x, z), within 1 cm, for scales other than 1 too;
  - `a_leaning_bush_stands_with_its_zero_on_the_ground`: the same for a bush with a tilt (its position is off sideways as well);
  - `the_belt_pines_keep_their_look`: the default of `belt_pine_sink_m` is `(2.5, 2.9)`.
- [ ] **Step 2:** Run `cargo test -p naves-export --test build -- zero_on_the_ground belt_pines`. Expected: FAIL, trees 5 m·scale too low.
- [ ] **Step 3: Implement.** `world_objects` applies `to_centre` to the transform that `plant_transform` returns, for plants too.
- [ ] **Step 4: `ground-levels.rs <build dir>`**: reads the staged 8WVR with `EditableWorld::read`, the centres of the used models from the game install, and prints per model: count and the
  5th, 50th and 95th percentile of `zero height − ground`. Reading the 8WVR is enough, since `binarize_keeps_the_written_position` pins that `binarize` moves nothing.
- [ ] **Step 5:** Tests pass; `make fastcheck`; commit `fix: trees stand on the ground, not with their middle at ground height`.
- [ ] **Step 6: Look.** Build Berchtesgaden (1024) with vegetation on, run `ground-levels` (trees: median −0.3 to 0 m) and photograph with `tools/ingame-check` the sites of `docs/research/2026-12-18-vegetation-spike.md` and of the
  belt. **Show the maintainer the pictures before Part B is merged:** the forest is taller now, and the densities were judged on sunk trees. Commit the results note `docs/research/<date>-ground-levels.md`.

### Task 2: Model table and seating

**Files:** create `seat.rs`, `forestry.rs` (constants only), `forestry/models.rs`; move `Tilt` from `vegetation_stage.rs` to `naves-core/src/objects.rs` (re-export it); modify `lib.rs`; test `tests/seat.rs`.

**Interfaces, produces:**

```rust
// seat.rs — the box is in the author's frame, metres, y up, ground of the author at y = 0
pub struct ModelBox { pub min: [f64; 3], pub max: [f64; 3] }
impl ModelBox { pub fn outline(&self, at: (f64, f64), yaw: f64, scale: f64) -> [(f64, f64); 4]; }
pub struct Seat { pub zero_m: f64, pub buried_m: f64, pub tilt: Tilt }
/// Upright: the zero at the ground of `at`, lowered until no corner of the outline is under the lowest point of the model.
pub fn seat_upright(b: &ModelBox, at: (f64, f64), yaw: f64, hm: &Heightmap) -> Seat;
/// Leaning with the ground by at most `max_lean` (radians), the zero `sink_m` under the ground, lowered further until no
/// corner of the outline shrunk to 70 % hangs.
pub fn seat_leaning(b: &ModelBox, at: (f64, f64), yaw: f64, scale: f64, max_lean: f64, sink_m: f64, hm: &Heightmap) -> Seat;

// forestry/models.rs
pub enum ObjectKind { Stand, Shack, Rack, WoodPile, Trap, Anthill }
pub struct ForestModel { pub path: &'static str, pub kind: ObjectKind, pub shape: ModelBox,
    /// The way the ladder points in model axes (x, z).
    pub ladder: Option<(f64, f64)>,
    /// The class with loot in `mapgroupproto.xml`.
    pub loot_class: Option<&'static str> }
pub static FOREST_MODELS: [ForestModel; 11];
pub fn forest_model(path: &str) -> Option<&'static ForestModel>;   // any case, `/` or `\`
/// Height, lean and buried depth of a model of the table by the rule of its kind.
pub fn seat_of(model: &ForestModel, at: (f64, f64), yaw: f64, hm: &Heightmap) -> Seat;
```

`seat_upright`: `zero = min(ground(at), lowest corner − min.y)`, `buried = highest corner − zero`. `seat_of`: stands, shack, rack, traps `seat_upright`; anthill `seat_leaning` (15°, sink 0); wood
piles upright with the zero at the ground of `at`, because the engine leans them.

The table, in the author's frame (`min` then `max`, x y z):

| Model | min | max | ladder |
|---|---|---|---|
| `dz\structures\residential\misc\misc_deerstand1.p3d` | −2.308 −0.151 −1.298 | 0.266 7.057 1.366 | +z |
| `…\misc_deerstand2.p3d` | −2.348 −1.252 −1.816 | 1.634 6.087 1.619 | +z |
| `…\misc_feedshack.p3d` | −5.378 −0.933 −2.226 | 2.244 5.621 2.227 | −x |
| `…\misc_feedrack.p3d` | −0.944 −0.341 −0.769 | 0.978 1.859 0.754 | – |
| `dz\structures_bliss\specific\forest\forest_beetletrap1.p3d` | −0.057 −0.307 −0.320 | 0.053 1.307 0.329 | – |
| `…\forest_beetletrap2.p3d` | −0.067 −0.197 −0.535 | 0.067 1.397 0.535 | – |
| `…\forest_beetletrap3.p3d` | −0.288 −0.103 −1.102 | 0.286 1.803 1.102 | – |
| `…\forest_anthill.p3d` | −1.422 −0.122 −1.405 | 1.374 0.990 1.336 | – |
| `dz\structures\industrial\misc\misc_woodpile_forest1.p3d` | −1.479 −0.017 −0.778 | 1.243 1.576 1.236 | – |
| `…\misc_woodpile_forest2.p3d` | −1.232 −0.017 −0.766 | 1.312 1.530 1.246 | – |
| `…\misc_woodpile_forest3.p3d` | −1.369 −0.029 −0.893 | 1.088 1.469 1.443 | – |

- [ ] **Step 1: Failing tests** on planes (`Heightmap` with cell 4 m, tolerance 1 cm):
  - `on_flat_ground_the_zero_is_on_the_ground`: all models, `zero_m` = ground, `buried_m` = 0;
  - `a_stand_on_12_degrees_does_not_hang`: stand 1, slope along its z: `zero_m` = ground − 0.125, `buried_m` = 0.415, for the ladder uphill and downhill within 2 cm of that (Review Focus 3);
  - `a_shack_across_the_slope_is_buried_too_deep`: 12° along x: `buried_m` > 0.6 both ways; along z 0.473;
  - `the_outline_turns_clockwise`: shack at yaw 90° points its ladder (−x) to north;
  - `a_leaning_rock_has_no_hanging_edge`: `seat_leaning` with a 6 × 4 × 6 box, 40° slope, 25° lean: at each corner of the 70 % outline the ground is at or above the underside there;
  - `a_place_at_the_edge_of_the_map_does_not_panic`.
- [ ] **Step 2:** Run `cargo test -p naves-core --test seat`. Expected: does not compile.
- [ ] **Step 3: Implement.** **Step 4:** Tests pass. **Step 5:** `make fastcheck`; commit `feat: seat a model on the ground by its real box`.

---

## Part B: forest objects

### Task 3: Free places and mapped objects

**Files:** create `forestry/space.rs`, `forestry/mapped.rs`; modify `osmkind.rs`, `surround.rs`, `surround/mask.rs`, `validate.rs`, `power/poles/search.rs` (exhaustive matches); test `tests/forestry.rs`.

**Interfaces, produces:**

```rust
// forestry.rs
pub const FOREST_OBJECTS_ENABLED: bool = false;
pub const FOREST_PRESET: &str = "forest";
pub struct ForestryInput<'a> { pub project: &'a Project, pub osm: Option<&'a OsmData>, pub frame: &'a MapGeo, pub forest: &'a Forest,
    pub bands: &'a [Band], pub earth: &'a Earthwork, pub surfaces: &'a SurfaceGrid, pub surroundings: &'a Surroundings, pub heightmap: &'a Heightmap,
    /// Species weights of the place, as the vegetation uses them.
    pub conifer_share: &'a dyn Fn((f64, f64)) -> f64 }
pub struct ForestObject { pub id: ObjectId, pub model: &'static ForestModel, pub at: (f64, f64), pub yaw: f64, pub seat: Seat }
// space.rs
pub struct Space<'a> { /* input, shapes in a grid index, objects placed so far */ }
impl Space<'_> {
    pub fn new(input: &ForestryInput) -> Space;
    /// Margins, moved ground, slope and buried depth of 5.4; `mapped` drops the limits a mapped object does not have.
    pub fn fits(&self, model: &ForestModel, at: (f64, f64), yaw: f64, mapped: bool) -> Option<Seat>;
    pub fn take(&mut self, object: &ForestObject);
}
pub fn kept_free(o: &ForestObject) -> Vec<KeptShape>;   // the table of 5.5; the view sector and the ladder strip are rings
// mapped.rs
pub fn mapped(input: &ForestryInput, space: &mut Space) -> (Vec<ForestObject>, Vec<LeftOut>);
```

- `KeepKind` gets `ForestObject` and `StandView`. `Space` ignores `StandView` for piles, traps, anthills and racks; no power pole search or finding reacts to either. The strip before a ladder is a `StandView` too.
- A mapped object that is left out is a finding (`Rule::ForestObjectLeftOut`, a warning) with its OpenStreetMap element and place.
- Margins (5.4): 1 m; road and rail 2 m; a row of piles 1 m to the road. `PowerLine`, `MinorPowerLine`, `Aerialway` block stands and shacks only.
- `osmkind`: `amenity=game_feeding` as `PointObject`; both tags also for areas. Ids: `forest/node/<id>/0`, `forest/way/<id>/0`, `forest/relation/<id>/0`.
- An object within 5 m of an earlier mapped one of the same kind is the same object and is skipped (nodes first, then ways, then relations, by id).
- The search ring is 1 m steps outwards, 16 directions per ring; the first free place wins. A place off the map is not free.
- Direction (5.2): within 30 m of the edge, the view is the uphill direction of `−signed_edge_m` (central differences, 8 m); else the best of 16 directions by open share up to 60 m, then
  by drop, then `hash_of`.

- [ ] **Step 1: Failing tests:** `a_mapped_stand_on_a_road_moves_off_it`; `a_mapped_stand_without_a_free_place_is_left_out`; `raised_no_is_a_stand`; `a_feeding_place_is_a_shack_where_it_fits_else_a_rack`;
  `the_ladder_points_into_the_forest` (straight forest line, all four sides: angle to the inward normal under 10°); `node_and_area_give_one_stand` and `two_nodes_at_one_place_give_one_stand` (Review Focus 5);
  `a_mapped_stand_at_the_map_edge` and `outside_the_map_is_nothing` (Review Focus 2); `the_view_is_a_sector` (a tree point 25 m in front is blocked in `ExclusionMask`, 35 m in front and 10 m behind is not);
  in `osmkind`: `game_feeding_is_a_point_object`.
- [ ] **Step 2:** `cargo test -p naves-core --test forestry`: fails. **Step 3: Implement. Step 4:** passes. **Step 5:** `make fastcheck`; commit `feat: mapped hunting stands and feeding places find their place`.

### Task 4: Random hunting stands

**Files:** create `forestry/random.rs`; modify `project.rs`; test `tests/forestry.rs`.

**Interfaces, produces:**

```rust
// project.rs: table [forest_objects], per km² of forest, each 0..=50
pub struct ForestObjectSettings { pub hunting_stand: f64 /*2.0*/, pub feed_shack: f64 /*1.2*/, pub feed_rack: f64 /*3.0*/,
    pub beetle_trap: f64 /*1.7*/, pub anthill: f64 /*10.0*/, pub wood_piles: f64 /*2.0*/ }
// random.rs
pub const TILE_M: f64 = 128.0;
pub struct Candidate { pub tile: (i32, i32), pub number: u32, pub at: (f64, f64), pub yaw: f64, pub model: &'static ForestModel, pub weight: f64 }
/// The order in which candidates are taken: greater first; `u^(1/weight)` with `u` from `hash_of(seed, ["forest", kind, "order"], tile, number)`.
fn order_key(seed: u64, c: &Candidate, kind: ObjectKind) -> f64;
pub struct Placed { pub objects: Vec<ForestObject>, pub wanted: usize }
pub fn stands(input: &ForestryInput, space: &mut Space, mapped: usize) -> Placed;
```

- `wanted` = `round(density · forest km²) − mapped`, at least 0. Forest: cells of the outline that are no belt and no tree group.
- 16 candidates per tile. A drawn point within 40 m of the edge is moved along the gradient of `signed_edge_m` to 3 m inside; one further away is dropped. Then the rules of 5.3.
- **Clearing:** the connected open area in front, counted on the forest grid; 0.25 to 5 ha is a clearing (weight 2), above that it is the outer line (weight 1), under 0.25 ha the candidate is dropped. A road or
  track 50 to 170 m away doubles the weight.
- Per tile the candidate with the greatest key is kept; then over the map in key order, least distance 300 m (mapped ones count for the distance), until `wanted`. Id: `forest/hunting_stand:<tx>:<ty>/<number>`.

- [ ] **Step 1: Failing tests:** `a_clearing_of_0_3_ha_gets_a_stand` and `a_gap_of_0_1_ha_gets_none`; `every_ladder_points_to_the_forest`; `no_stand_looks_at_a_building` (house 120 m in front) and `none_within_100_m`;
  `stands_keep_300_m`; `mapped_ones_count`; `no_stand_on_moved_ground`; `no_stand_on_a_slope_over_15_degrees`; `a_change_elsewhere_keeps_the_ids` (a road 1 km away: ids and places of the other tiles that were chosen both times are equal);
  `the_same_seed_gives_the_same_stands`; `density_above_50_is_an_error`.
- [ ] **Step 2–5:** as in Task 3; docs `project-file.md` (table), `CHANGELOG.md`; commit `feat: random hunting stands at clearings and forest lines`.

### Task 5: Shacks, racks, wood piles, traps and anthills

**Files:** modify `forestry/random.rs`, `forestry.rs`; test `tests/forestry.rs`.

**Interfaces, produces:** `pub fn build(input: &ForestryInput) -> ForestryBuilt` with
`pub struct ForestryBuilt { pub objects: Vec<ForestObject>, pub left_out: Vec<LeftOut>, pub report: ForestryReport }`; `ForestryReport` has per kind `mapped`, `random`, `wanted`, `moved`, `left_out`.

- 8 candidates per tile and kind, uniform in the tile; the rules of 5.3 and 5.4, in the order stands, shacks, racks, wood piles, traps, anthills.
- A **row of piles** starts from the nearest unpaved road or track with forest on both sides within 20 m: the anchor is the nearest point of the road, the side is drawn, yaw so that model x runs along the road. Length 2 to 5 with weights
  2, 5, 2, 1; model drawn per pile. Slot = `number · 8 + index`. The free test runs per pile.
- An **anthill group** has 1 (75 %), 2 or 3 hills, slot = `number · 4 + index`. `wanted` counts hills, for piles it counts rows.
- A **conifer stand** is `conifer_share(at) >= 0.5`.

- [ ] **Step 1: Failing tests:** `the_shack_ladder_points_to_the_road`; `a_shack_keeps_10_to_100_m_from_the_road`; `piles_stand_parallel_1_m_beside_the_track`; `a_row_that_does_not_fit_is_shorter_never_1`; `traps_and_anthills_only_among_conifers`;
  `no_two_objects_touch` (all kinds, density 50); `under_a_power_line_no_stand_and_no_shack`; `density_0_places_none_but_the_mapped`; `a_map_without_forest_places_nothing`.
- [ ] **Step 2–5:** as before; commit `feat: feeding places, wood piles, beetle traps and anthills in the forest`.

### Task 6: The user's edits

**Files:** create `forestry/edits.rs`; test `tests/forestry.rs`.

**Interfaces, produces:** `pub fn apply_forest_edits(built: &mut ForestryBuilt, edits: &[PinnedEdit], heightmap: &Heightmap) -> EditedForest`, with
`EditedForest { objects: Vec<PlacedObject>, zeros_m: Vec<f32>, tilts: Vec<Tilt>, kept: Vec<KeptShape>, orphans, applied }`; `orphans` and `applied` as in `EditedPower`.

- Matched by id. Heights are taken anew: a model of the table by `seat_of`, any other with its zero on the ground, upright. `kept` comes from the objects as edited; a foreign model keeps 3 m free around its point.
- A moved or replaced random object whose candidate was not chosen is built all the same, from `generated_at`, `generated_yaw` and the edit. A deletion of one does nothing and counts as applied. Only a mapped object that is gone is an orphan.
- Outside the map: not built, reported as orphan.

- [ ] **Step 1: Failing tests:** `a_moved_stand_takes_the_ground_of_its_new_place`; `a_turned_shack_is_seated_anew`; `a_deleted_one_keeps_nothing_free_and_is_not_replaced`; `a_replacement_by_a_foreign_model_stands_on_its_zero`;
  `an_edited_candidate_that_lost_stays`; `a_mapped_one_that_is_gone_is_an_orphan`; `an_edit_outside_the_map_is_not_built`.
- [ ] **Step 2–5:** as before; commit `feat: edits of forest objects`.

### Task 7: The stage in the build

**Files:** modify `generate.rs`, `build.rs`, `catalog_read.rs`, `gui/edit/built.rs`, `gui/trees.rs`; docs `vegetation.md`, `gui.md`, `project-file.md`; test `naves-export/tests/forestry.rs`.

**Interfaces, produces:**

```rust
// generate.rs
pub struct Leaning { pub objects: Vec<PlacedObject>, pub zeros_m: Vec<f32>, pub tilts: Vec<Tilt> }
// Generated: pub forestry: Leaning, pub forestry_report: Option<ForestryReport>;  Stages: pub forest_objects: bool
// catalog_read.rs
/// The box and centre of each installed model of the table, off by over 0.05 m: an error that names model and both sizes.
pub fn check_forest_models(files: &GameFiles, used: &BTreeSet<String>) -> Result<(), CatalogReadError>;
```

- Runs after `ground_for_vegetation`, before the lots are painted; the kept shapes are merged into `around` before `vegetation()`. Edits with the preset `forest` are taken out where those of `power` are.
- `world_objects` writes a `Leaning` like the plants: `plant_transform`, then `to_centre`. Models go through `StagedModels`; the addons `DZ_Structures_Residential`, `DZ_Structures_Industrial`, `DZ_Structures_Bliss_Specific` are required only when used.
- In the editor they are listed, selected, moved, turned, replaced and deleted like poles, with the text "Placed in the forest" or "From OpenStreetMap <element>".

- [ ] **Step 1: Failing tests** (synthetic map and archives as in `tests/power.rs`): `switched_off_the_world_and_mission_are_unchanged`; `the_written_position_is_the_zero_plus_the_centre` (a turned shack on a slope, a leaning anthill);
  `no_trunk_in_what_an_object_keeps_free`; `far_from_an_object_the_trees_are_the_same`; `a_map_without_forest_or_osm_builds` (Review Focus 1); `edits_wait_while_the_stage_is_off` (Review Focus 4: warning, no object, file unchanged);
  `a_model_of_another_size_is_an_error`; `the_report_counts_each_kind`; `two_builds_are_equal`; a GUI test `a_forest_object_can_be_selected_and_moved`.
- [ ] **Step 2–5:** as before; `CHANGELOG.md`; commit `feat: the forest object stage (switched off)`.

### Task 8: Loot

**Files:** modify `mission.rs`, `build.rs`; test `naves-export/tests/forestry.rs`.

**Interfaces, produces:**

```rust
pub struct LootGroup { pub class: String, pub pos: [f32; 3], pub yaw_deg: f64 }
/// The groups of the finished world, sorted by position. `pos` is the position as written: the model's centre.
pub fn loot_groups(world: &[WorldObject]) -> Vec<LootGroup>;
pub fn write_mission(server_mpmissions: &Path, out_dir: &Path, world: &str, spawn: (f32, f32), loot: &[LootGroup]) -> Result<PathBuf, MissionError>;
```

Form: `<group name="Land_Misc_DeerStand1" pos="x y z" rpy="0 0 yaw" a="90 − yaw"/>`, angles wrapped to ±180. The yaw comes from the transform. The groups are made before the world is written, and only when the stage is on.

- [ ] **Step 1: Failing tests:** `a_stand_has_a_loot_group_at_its_written_position` (exact text, yaw 0, 90, 270); `a_deleted_one_has_none`; `a_stand_placed_by_hand_has_one`; `off_the_list_is_empty`; `the_order_is_by_position`.
- [ ] **Step 2–5:** as before; docs `vegetation.md`; commit `feat: loot in hunting stands and feeding shacks`.

### Task 9: Real build and game check of the forest objects

- [ ] **Step 1:** Build Berchtesgaden (2048) with vegetation and forest objects on. The stage takes at most 5 s. `ground-levels` for every kind: `zero − ground` median within 5 cm of 0, stands and shacks never above 0, at least −0.6 m for random ones.
  Compare the binarized OPRW with the staged 8WVR for these models: equal positions.
- [ ] **Step 2:** Game check with `tools/ingame-check` (copy of the player's settings, own headless sway, only own processes): a stand at the forest line and one at a clearing (from the ground at its feet, and from the platform), a stand on a slope near 12°, a mapped one in deep
  forest, **a stand placed by hand**, a shack, a rack, a trap, an anthill, a row of piles on a slope. Climb a stand and a shack; see loot in both.
- [ ] **Step 3:** If a wood pile or anything else stands wrong, fix the rule in `seat.rs` with a test, not the numbers of one model. Results with pictures into `docs/research/<date>-forest-objects-results.md`; commit `docs: results of the forest objects`.

---

## Part C: rocks

### Task 10: How many rocks, where, and how deep

**Files:** create `rocks.rs`, `rocks/amount.rs`, `rocks/place.rs`; modify `project.rs`; test `naves-core/tests/rocks.rs`.

**Interfaces, produces:**

```rust
pub const ROCKS_ENABLED: bool = false;
pub const ROCK_PRESET: &str = "rock";
pub enum RockGround { ForestLow, ForestHigh, Belt, HighGrass, HighRock, LowRock, HighSnow, SteepGrass }
/// Per hectare of map at density 1: (stones, big rocks), the table of 5.8 with the rise in the forest, the patches (mean 1) and the doubling below rock faces.
pub fn amount(input: &RockInput, at: (f64, f64)) -> (f64, f64);
pub struct RockModel { pub path: &'static str, pub shape: ModelBox, /// How deep the zero lies under the ground at scale 1.
    pub zero_sink_m: f64, pub look: Look }          // Look::{Mossy, Bare, Snow, Grey, Bright}
pub fn big_rocks(input: &RockInput) -> Vec<Rock>;                       // before the trees
pub fn stones(input: &RockInput, trunks: &[(f64, f64)]) -> Vec<Rock>;   // after the trees
pub struct Rock { pub id: ObjectId, pub model: &'static RockModel, pub at: (f64, f64), pub yaw: f64, pub scale: f64, pub seat: Seat }
// project.rs: table [rocks]: density 0..=4 (default 1), big_rocks "grey" (default) | "bright"
```

- Which look on which ground and in which climate, the slopes, the turning and the scale: 5.8.
- `RockInput` is `ForestryInput` plus the `Wander` of the bands; `surroundings` already holds the forest objects.
- `zero_sink_m`: `rock_apart1` 1.8, `rock_apart2` 0, `rock_monolith3` and `4` 1.5, all stones 0. Seat: `seat_leaning`, 25°, sink = (`zero_sink_m` + 0 to 10 % of the height, drawn) · scale.
- Boxes, centre plus box as read from the models: apart1 (−7.028 −1.523 −6.004)–(5.760 6.639 7.734); apart2 (−4.757 −2.646 −4.214)–(4.723 2.228 3.946); monolith3 (−6.382 −1.360 −4.988)–(3.508 4.028 6.026); monolith4
  (−4.363 −1.117 −4.988)–(3.507 4.029 5.596). The `rock_bright_*` have the same. The stones are read with `model_info` when the task is done and checked by the same model check as in Task 7.
- Tiles of 32 m; the expected number is the mean of `amount` at 4 × 4 points of the tile, times its area; the fraction is drawn. Id `rock/stone:<tx>:<ty>/<n>`, `rock/big:<tx>:<ty>/<n>`. A place that is not free is tried 8 times, then dropped.
- A stone keeps its own half width plus 0.3 m from a trunk and 1 m from a road's edge; a big rock 4 m, and none in a `StandView`, before a ladder, under a line, or where the build moved the ground.

- [ ] **Step 1: Failing tests:** `the_table_of_the_design` (each ground at density 1); `more_rocks_higher_in_the_forest`; `more_above_the_belt_than_below_on_rock`; `none_in_fields_meadows_settlements_water`; `twice_as_many_below_a_rock_face`; `the_patches_keep_the_mean`
  (1 km², within 5 %); `none_on_a_road_or_in_a_view`; `no_hanging_edge_on_40_degrees`; `a_monolith_lies_1_5_m_deep_and_shows_40_percent_of_its_height`; `snow_gets_snowy_stones`; `a_map_without_a_tree_line`; `stones_between_the_trunks`; `density_0_is_none`; `density_5_is_an_error`.
- [ ] **Step 2–5:** as before; commit `feat: rocks in the forest and above the tree line`.

### Task 11: Rocks in the build

**Files:** modify `generate.rs`, `build.rs`, `catalog_read.rs`, `gui/edit/built.rs`, `gui/trees.rs`, `examples/berchtesgaden/naves.toml` (`big_rocks = "bright"`); docs `vegetation.md`, `project-file.md`, `gui.md`, `CHANGELOG.md`; test `naves-export/tests/rocks.rs`.

**Interfaces, produces:** `Generated: pub rocks: Leaning, pub rock_report: Option<RockReport>`; `Stages: pub rocks: bool`; `KeepKind::Rock` (trees 1 m, bushes 0.5 m).

- Big rocks run after the forest objects and join `around`; stones run after `vegetation()` with the places of the plants that are trees. Edits of the preset `rock` are matched by place, as `edit_trees` does; a moved rock is seated anew. Shown in the editor only where trees are.

- [ ] **Step 1: Failing tests:** `switched_off_the_world_is_unchanged`; `the_trees_are_the_same_with_and_without_stones`; `trees_keep_1_m_from_a_big_rock`; `a_rock_is_written_with_its_centre` (leaning and scaled); `a_moved_rock_is_seated_anew`; `the_report_counts_rocks_by_ground`; `two_builds_are_equal`.
- [ ] **Step 2–5:** as before; commit `feat: the rock stage (switched off)`.

### Task 12: Real build and game check of the rocks

- [ ] **Step 1:** Build Berchtesgaden (2048) with everything on: under 150 000 rocks, the stage at most 10 s, `ground-levels` for each rock model within 10 % of its height of the table's depth (median).
- [ ] **Step 2:** Pictures: a low forest floor, the belt, a meadow and a scree slope above it, the foot of a rock face, one of each big rock from below on a slope. No edge hangs.
- [ ] **Step 3:** Frame rate above the belt with and without rocks, on a quiet machine. Results note; commit `docs: results of the rocks`. Then the maintainer decides on the switches, together with the vegetation.
