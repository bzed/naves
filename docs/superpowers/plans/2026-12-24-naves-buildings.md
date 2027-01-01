<!--
SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
SPDX-License-Identifier: AGPL-3.0-or-later
-->

# Buildings Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** The buildings of OpenStreetMap stand on the map as models of the game that can be entered and looted: farms keep their group, villages and towns
are rows of houses along small streets, at any horizontal scale.

**Architecture:** `naves-export` reads the building models of the install into a cached catalogue of plain data (`BuildingModel`). `naves-core::buildings` works in two
steps on that data: `plan` (before the road clean-up) chooses who stays, with which model, and which roads change; `place` (after roads, rails, water and lots) sets the
buildings and shapes the free ground. `generate.rs` runs both and hands the result to power lines, vegetation, loot and the report.

**Tech Stack:** Rust 1.99, `naves-core`, `naves-export`, `naves`, `dayzmake-core` 0.7.2, `rstar` (already there). A geometry crate only if it passes the review in Task 3.

**Spec:** `docs/superpowers/specs/2026-12-24-buildings-design.md`. "6.x" is one of its sections. Figures: `docs/research/2026-12-24-buildings-study.md`.

## When which part can start

| Part | Tasks | Waits for |
|---|---|---|
| A proof in the game | 1, 2 | `model-catalog` merged |
| B catalogue | 3 to 6 | `model-catalog` merged; Task 2 has no "no" |
| C small streets | 7 | `railways` merged |
| D singles, farms, hamlets | 8 to 15 | B and C |
| E villages and towns | 16 to 21 | D |
| F switch on | 22 | E, and the maintainer |

Each part is a branch and a pull request of its own. A "no" in Task 2 stops the plan and goes to the maintainer.

## Global Constraints

- `AGENTS.md` in full; test first; `make fastcheck` before every commit, its own return code checked (no pipe); never `make check`; never a bare `git stash`.
- Every build or test command: `systemd-run --user --scope -q -p MemoryMax=24G -p CPUQuota=400% nice -n 19 ionice -c3 env CARGO_BUILD_JOBS=4
  CARGO_PROFILE_DEV_DEBUG=0 CARGO_PROFILE_TEST_DEBUG=0 CARGO_INCREMENTAL=0 <cmd>`.
- `BUILDINGS_ENABLED` and `SMALL_STREETS_ENABLED` are `false` until the maintainer switches them on. While both are off, world, mission and report are byte for byte those of before.
- `railways` (PR #60) and `model-catalog` (PR #92) are merged. Names of existing code were written down before that: look them up in `main`; where they differ, the code wins and the report says so.
- No game data in the repository, also not in fixtures or pictures. The tag file holds model paths and our own numbers only. The game install is only read.
- **Loot in the game is not tested or judged in this plan** (maintainer, 2026-12-25): it needs economy configuration, a task of its own much later. The build writes the entries of `mapgrouppos.xml`; that no loot appears is no finding and does not hold up the switch.
- Main roads (`motorway`, `trunk`, `primary`, `secondary`), railways and water are never moved, narrowed or removed for a building.
- Lengths are map metres unless "real" is said; real = map / `scale.horizontal`. Buildings and roads are never scaled.
- **Heights** are of the author's zero. Only `build.rs` (`to_centre`) adds the model's centre. A yaw is clockwise from north; model x points to (cos, −sin), model z to (sin, cos) in (east, north).
- Random numbers only from `fill::rng::hash_of` with `[buildings] seed` and the building's id. No map iteration order in the output; the same bytes with 1 and 8 threads.
- The whole stage adds at most 20 s to the build of Berchtesgaden (1:2, `terrain_size` 2048).
- Wine and Proton only in an own headless sway; never kill a process that is not ours; never change the player's settings.

## Review Focus

1. A project without OpenStreetMap, or with OpenStreetMap but no building on the map: no catalogue is read, no error, a report of zeros (Task 14).
2. A building at the edge of the map, half outside, or pushed over the edge: nothing written outside the map, no panic (Tasks 8 and 12).
3. Broken input: a ring that crosses itself, has two corners, no area, or a relation without a closed outer ring: left out and counted, the others are built (Task 8).
4. Two buildings drawn on each other (a building and its `building:part`, or the same house as way and relation): one house, not two pushed apart (Task 8).
5. A server install that lacks an archive, or a game update that changes models: the build says which file is missing; the catalogue is rebuilt, and an edit that names a model that is gone is reported, not fatal (Tasks 5 and 13).

## Files

| File | Responsibility |
|---|---|
| `crates/naves-core/src/flat.rs` (new) | rectangles in the plane: overlap, gap, push; hull and smallest rectangle |
| `crates/naves-core/src/buildings.rs` (new) | constants, `BuildingModel`, `BuildingId`, `plan`, `place`, `BuildingReport` |
| `…/buildings/read.rs`, `group.rs` | OpenStreetMap to `Site`s; groups and roles |
| `…/buildings/models.rs` | category and model of a site; variety |
| `…/buildings/network.rs` | road rules 2 to 5: `RoadChanges` |
| `…/buildings/sides.rs`, `choose.rs` | street sides and foot points; density budget and thinning |
| `…/buildings/ground.rs` | the height of a building and the ground under it |
| `…/buildings/space.rs`, `face.rs` | obstacles and distances; which way it faces |
| `…/buildings/spread.rs`, `rows.rs`, `landmarks.rs` | the three ways to place |
| `…/buildings/edits.rs` | the user's edits and wanted buildings |
| `crates/naves-export/src/building_catalog.rs`, `building_catalog/{shape,tags}.rs` (new) | the catalogue from the install; detection; tag file |
| `crates/naves-export/data/buildings.toml` (new) | our tags |
| `crates/naves-export/src/building_stage.rs` (new) | what `generate.rs` calls: inputs, fixed ground, objects, surroundings |
| `crates/naves-export/examples/{building-sheet,building-check}.rs` (new) | contact sheet; the figures of section 8 of the spec |
| `crates/naves-core/src/{features,netclean,surround,project,validate}.rs`, `edits/objects.rs`, `power/clearance.rs` | small streets, changes, keep-free kinds, settings, findings, "wanted", roofs |
| `crates/naves-export/src/{generate,build,mission}.rs` | stages, addons, loot, report |
| `crates/naves/src/{gui,mcp}` | buildings in the editor, bringing one back |
| `docs/manual/src/buildings.md` (new) | user documentation |
| `crates/naves-core/tests/{flat,buildings_plan,buildings_roads,buildings_place,buildings_ground}.rs`, `crates/naves-export/tests/{building_catalog,buildings}.rs` | tests |

---

## Part A: proof in the game

### Task 1: Loot for any model of the world

The addons of placed models are already declared (`build_mods.rs`: `Chosen::general_archives`, `declare`, merged with `model-catalog`); Task 14 extends that to the buildings of the stage.

**Files:** modify `naves-export/src/{mission,build}.rs`; test `naves-export/tests/{mission,build}.rs`.

**Interfaces, produces:**

```rust
// mission.rs — Task 8 of the forest-objects plan has the same types with `loot_groups(world)`; whichever comes second changes to this form, with `proto`
pub struct LootGroup { pub class: String, pub pos: [f32; 3], pub yaw_deg: f64 }
/// The objects whose class (`Land_<file name>`, any case) is a group of `mapgroupproto.xml`, sorted by position (x, z, y), then class.
/// `pos` is the position as written to the world: the model's centre. The class is spelled as in the proto file.
pub fn loot_groups(world: &[WorldObject], proto: &BTreeMap<String, String>) -> Vec<LootGroup>;
/// Lower-case name → name as written, of every group of the mission's `mapgroupproto.xml`; empty when there is no such file.
pub fn loot_classes(server_mpmissions: &Path) -> Result<BTreeMap<String, String>, MissionError>;
pub fn write_mission(server_mpmissions: &Path, out_dir: &Path, world: &str, spawn: (f32, f32), loot: &[LootGroup]) -> Result<PathBuf, MissionError>;
```

- Text of an entry: `<group name="…" pos="x y z" rpy="0 0 yaw" a="90 − yaw"/>`, angles wrapped to ±180, six decimals. The yaw comes from the written transform. The study checked this on 17 432 official entries.
- `mapgroupproto.xml` is read from the source mission (`dayzOffline.enoch`). In `mapgrouppos.xml` the old groups go as before and the new ones stand before `</map>`. Values go through the XML writer, never by hand into the text. No loot group at all: the file is byte for byte that of before.
- Loot is written for every world object with a loot class, also those placed by hand. Before this, hand-placed houses had none, so `CHANGELOG.md` gets a line.

- [ ] **Step 1: Failing tests:** `a_house_placed_by_hand_has_a_loot_group` (exact text for yaw 0, 90 and 270; model with centre `[0.5, 3.0, 0.0]`, so the position is off the zero); `a_model_without_a_class_in_the_proto_has_none`; `the_class_is_spelled_as_in_the_proto`;
  `the_groups_are_sorted`; `a_mission_without_a_proto_file_builds`; `a_damaged_proto_file_is_an_error_that_names_it`; `a_world_without_placed_models_is_unchanged`.
- [ ] **Step 2:** `cargo test -p naves-export --test mission --test build -- loot_group proto groups`. Expected: does not compile.
- [ ] **Step 3: Implement. Step 4:** the tests pass.
- [ ] **Step 5:** `make fastcheck`; docs `project-file.md` (placed models get loot); commit `feat: loot for buildings placed by hand`.

### Task 2: Ten buildings in the game

Nothing here is merged except the note. The project is a copy of `examples/berchtesgaden` in a `mktemp -d /var/tmp/naves-proof.XXXXXX`.

- [ ] **Step 1:** Write `edits/objects.toml` with `[[model]]` entries on a flat meadow near the spawn: two houses, a row house, a church, a barn, a garage, a police station, a shop, a hut and a school, at yaws 0, 30, 90, 180, 270; and one house on a slope of about 10 %. Put
  a flat terrain shape under half of them. Build.
- [ ] **Step 2:** Server and headless client as in `AGENTS.md`, "Testing a built map". Photograph every building and answer: does it look right, at its yaw with the door where expected; does its height fit the ground; does no ground show inside; does a door open. Infected and navmesh are not tested (maintainer, 2026-12-25: they work when the buildings are right).
- [ ] **Step 3:** Note `docs/research/<date>-buildings-proof.md`: a table building × question and one verdict each for doors, rotation, pad. Commit `docs: proof of ten buildings in the game`.
- [ ] **Step 4: Decide.** Doors or rotation "no": stop, tell the maintainer.

---

## Part B: the catalogue

### Task 3: Rectangles in the plane

**Files:** create `naves-core/src/flat.rs`; modify `lib.rs`; test `naves-core/tests/flat.rs`.

**Interfaces, produces:**

```rust
pub type Point = (f64, f64);
/// A turned rectangle; `along` is the unit vector of the long side.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Rect { pub centre: Point, pub along: Point, pub half: (f64, f64) }
impl Rect {
    pub fn corners(&self) -> [Point; 4];
    pub fn grown(&self, by: f64) -> Rect;
    pub fn contains(&self, p: Point) -> bool;
    /// Distance from the outline, 0 inside.
    pub fn distance(&self, p: Point) -> f64;
}
/// How far `a` must move to be `gap` from `b`, and the unit direction (away from `b`); None when they are that far apart.
pub fn push(a: &Rect, b: &Rect, gap: f64) -> Option<(f64, Point)>;
pub fn hull(points: &[Point]) -> Vec<Point>;                     // counter-clockwise, no point twice; empty under 3
pub fn smallest_rect(points: &[Point]) -> Option<Rect>;          // smallest area; None for no area
```

- `push`: the nearest points `gap` or more apart: None. Apart, but nearer: along the line of the nearest points, by what is missing. Touching or overlapping: the side direction of either rectangle with the smallest penetration (separating axes, as in the study's prototype), by that and the gap.
- **Crate first:** review `geo` (hull, `MinimumRotatedRect`, boolean operations) and `parry2d` as `AGENTS.md` asks. `push` is ours either way. The commit message has the result; if one passes, `hull` and `smallest_rect` wrap it.

- [ ] **Step 1: Failing tests:** `two_rects_10_apart_need_no_push`; `an_overlap_is_pushed_along_the_shorter_way` (two 10 × 4 rectangles, 3 m overlap: 3 + gap); `squares_far_enough_apart_corner_to_corner_need_no_push` (10 m squares at (0, 0) and (13, 13), gap 4); `a_corner_too_near_is_pushed_along_the_shortest_way`; `a_turned_rect_is_pushed_square_to_its_side`; `the_smallest_rect_of_a_turned_house`; `a_line_has_no_rect`; `not_a_number_gives_none`;
  property test `after_the_push_they_are_the_gap_apart` (tolerance 1e-6) on random pairs.
- [ ] **Step 2–5:** fails to compile; implement; passes; `make fastcheck`; commit `feat: turned rectangles in the plane`.

### Task 4: Outline, foundation and entrances of a model

**Files:** create `naves-export/src/building_catalog/shape.rs`, `naves-core/src/buildings.rs` (types only); test `naves-export/tests/building_catalog.rs`.

**Interfaces, produces:**

```rust
// naves-core::buildings — plain data, serde; lengths in the author's frame, x and z of the plane, y up, zero = the author's zero
pub enum EntranceKind { Door, Opening }
pub struct Entrance { pub at: Point, pub dir: Point /* out of the house, unit */, pub width: f64, pub sill: f64, pub stairs: bool, pub kind: EntranceKind }
pub struct Shape { pub rect: Rect, pub outline: Vec<Point> /* convex */, pub height: f64, pub depth: f64 /* foundation below the zero, >= 0 */,
    pub floor: Option<f64> /* lowest floor */, pub entrances: Vec<Entrance>, pub enterable: bool }
// naves-export::building_catalog::shape
pub struct Meshes { pub collision: OdolMesh, pub roadway: Option<OdolMesh>, pub lift: f32 /* centre.y when auto-centred */ }
pub fn meshes(bytes: &[u8]) -> Result<Option<Meshes>, String>;    // None: no collision mesh
pub fn shape_of(m: &Meshes) -> Option<Shape>;                     // None: no body between 0.3 and 2.5 m, or under 9 m² or 1.8 m
```

The method is that of the study (section 3); its values:

1. `y += lift`. Parts: selections `Component…`; a part belongs to a door when over half of its points are in a selection matching `^(doors?|gate|vrata|dvere)[_a-z]*\d*$` (any case).
2. Outline: the convex hulls (x, z) of all parts that are no door and reach between 0.3 and 2.5 m, joined; `outline` is the hull of that, `rect` its `smallest_rect`.
3. A grid of 0.15 m (0.25 m when the box with 3 m margin is 4000 m² or more). Blocked at height `h`: the slices of all parts, **doors shut**, at `h + 0.6` and `h + 1.2`. *Outside* is what a flood from the grid's corner reaches.
4. **Door**: a door selection at least 1.4 m high and 0.5 m wide. Sample both sides at 0.5, 0.75 and 1.0 m, in the middle and at ±0.3 of the width. More than 60 % outside on exactly one side: an entrance towards that side. On both sides: a gate, no entrance. On neither: an inner door.
5. **Opening**: floor (roadway triangles, |normal.y| > 0.7, height −0.4 to 1.6 m) with a roof above (slices 2.4 to 6.5 m over the floor), reached by the flood with all doors shut, and the edge to the open at least 0.8 m wide. `dir` points to the open side.
6. `stairs`: roadway on the outer side of the entrance that the flood reaches (the outline holds the steps too) within 2 m of it, at least 0.15 m above the zero and lower than the sill. `enterable`: an entrance whose inner side has floor within 1.5 m.

- [ ] **Step 1: Failing tests** with synthetic models (a helper `house(walls, doors, floor)` that builds meshes from boxes): `a_door_faces_out`; `two_doors_on_two_sides`; `an_inner_door_is_no_entrance`; `an_open_side_is_an_opening`; `a_porch_is_no_opening_into_the_house`; `a_locked_block_has_no_entrance`;
  `stairs_are_seen` (sill 0.9 m); `the_foundation_is_depth_not_height`; `an_auto_centred_model_is_lifted`; `a_garden_gate_is_no_entrance`; `a_mesh_with_a_bad_index_is_an_error`; `not_a_number_is_an_error`.
- [ ] **Step 2–5:** fails to compile; implement; passes; `make fastcheck`; commit `feat: read outline and entrances of a building model`.
- [ ] **Step 6:** Ignored test `the_install_has_the_studys_entrances` (`needs the DayZ Server`): of the models with the study's name filter, 314 ± 5 have an outside door, 182 ± 10 only an opening; `village_pub` has three entrances. Run it once; a difference is looked into, not waved through.

### Task 5: The catalogue and its tags

**Files:** create `naves-export/src/building_catalog.rs`, `building_catalog/tags.rs`, `data/buildings.toml`, `fuzz/fuzz_targets/building_tags_parse.rs`; modify `naves-core/src/buildings.rs`, `REUSE.toml`; test `tests/building_catalog.rs`, `tests/fuzz_seeds.rs`.

**Interfaces, produces:**

```rust
// naves-core::buildings
pub enum Category { House, RowHouse, Apartment, Shop, Office, Hotel, Church, Chapel, School, Hospital, FireStation, Police, Barn, Stable, Greenhouse,
    Workshop, Warehouse, Industrial, Garage, Shed, Hut, Station, Special }
pub enum Style { City, Village, Rural, Any }
pub struct BuildingModel { pub path: String /* lower case, `\` */, pub shape: Shape, pub category: Category, pub style: Style, pub weight: f64, pub storeys: u8, pub usage: Vec<String>, pub loot: bool, pub archive: String /* file name, for messages */ }
// naves-export
pub struct BuildingCatalog { /* sorted by path */ }
impl BuildingCatalog {
    /// From the cache, else read from the server install. `cache_dir`: `Tools::cache_dir`.
    pub fn open(server: &Path, cache_dir: &Path) -> Result<BuildingCatalog, BuildingCatalogError>;
    pub fn models(&self) -> &[BuildingModel];
    pub fn get(&self, path: &str) -> Option<&BuildingModel>;     // any case, `/` or `\`
    pub fn warnings(&self) -> &[String];
}
pub fn parse_tags(text: &str) -> Result<Tags, BuildingCatalogError>;
```

- **Which models**: `dz\structures…` of the base game's archives, through `GameFiles::open(server, &[])`; `structures_bliss` (Livonia) included, Sakhal and Nasdara left out; not `_dam` or `_snow` names; no walls, roads, rail, ruins, signs, wrecks, furniture, bridges, lamps, poles, tanks, containers (the study's filter `BAD` of folder and name parts, as a table in the code), rectangle side at most 150 m.
- **Tag file**: `[model."<path>"]` with optional `category`, `style`, `weight` (0 to 10, default 1), `storeys`, `exclude`, `entrances` (replace the found ones), `enterable` (wins over what follows from the entrances), `floor` (-5 to 5 m, replaces the found one). Unknown key, unknown category, a path not lower case or refused by `check_model_path`: an error with the line. A tagged model the install lacks: a warning. At most 5000 entries.
- **Category without a tag**, first that fits: model property `map` (`house`, `church`, `chapel`, `hospital`, `busstop` → Special…), then folder and name (`church`, `chapel`, `barn`, `cowshed`/`stable`, `greenhouse`, `garage`, `shed`, `hut`, `school`, `hospital`/`health`, `police`, `firestation`, `hotel`, `shop`/`store`/`market`/`pub`, `office`, `warehouse`,
  `workshop`, `industrial`, `rail`+`station`), then folder `residential\houses`: `House`, over 250 m² or 4 storeys `Apartment`. Else `Special`. `storeys = max(1, round((height − 1.5) / 2.9))`.
- **Cache**: `<cache>/buildings/catalog.json`, with `cached`/`write_cache`; key = file list of the archives with size and time, the hash of `mapgroupproto.xml`, the hash of the tag file, `EPOCH: u32`. A damaged cache is rebuilt.
- Reading runs in chunks of 60 files over `rayon` and keeps the order. A model that cannot be read is a warning.

- [ ] **Step 1: Failing tests** on a synthetic install: `the_cache_is_used_the_second_time`; `a_changed_archive_rebuilds_it` and `a_changed_proto_rebuilds_it` and `a_changed_tag_file_rebuilds_it`; `a_missing_archive_folder_names_it` (Review Focus 5); `a_damaged_model_is_a_warning`; `a_tag_wins_over_the_rule`;
  `an_excluded_model_is_not_there`; `the_damaged_and_snow_variants_are_left_out`; `an_unclear_model_is_special`; `the_order_does_not_depend_on_threads`; `the_shipped_tag_file_parses`; `an_unknown_category_names_the_line`.
- [ ] **Step 2–5:** fails; implement; passes; seeds for the fuzz target run in `make test`; `make fastcheck`; commit `feat: a catalogue of the game's buildings`.

### Task 6: The contact sheet and the tags

**Files:** create `naves-export/examples/building-sheet.rs`; fill `data/buildings.toml`.

- [ ] **Step 1:** `building-sheet <out.html>` writes, per model that is not `Special`, an inline SVG from above in one scale: the collision triangles as grey lines, rectangle, zero, and per entrance an arrow (doors blue, openings orange) with the sill height; name, category, style, storeys, usage, size. Sorted by category and size. It
  draws from the collision mesh, so it needs no client. Nothing of it is committed.
- [ ] **Step 2:** Look at all models of the sheet that are used on Livonia or Chernarus (356 in the study). Correct in the tag file: wrong or missing entrances (`barn_metal_big` in both colours, `boathouse`, `city_stand_news2`, `slum_house2`, `lighthouse`, the open sheds), wrong categories, `row_house` for the town houses that stand wall to wall, `exclude` for what
  should never be chosen.
- [ ] **Step 3:** Test `every_category_that_is_chosen_has_a_model` (ignored, needs the server): each category except `Special` and `Station` has at least one enterable model or is named in the neighbour table of Task 9.
- [ ] **Step 4:** Give the maintainer the sheet's path. `make fastcheck`; commit `feat: tags of the building models`.

---

## Part C: small streets

### Task 7: Residential streets become small

**Files:** modify `naves-core/src/features.rs`, `naves-export/src/generate.rs` (`Stages.small_streets`, `DEFAULT` from the constant); create `naves-export/examples/building-check.rs` with the subcommand `streets`; test `naves-core/tests/buildings_roads.rs`, `naves-export/tests/generate.rs`; docs `project-file.md`, `CHANGELOG.md`.

**Interfaces, produces:**

```rust
// features.rs
pub const SMALL_STREETS_ENABLED: bool = false;
/// 6.6 rule 1: the `City` roads become `Asf3`. Bridges and roundabouts too; a road with `naves:keep` stays.
pub fn small_streets(features: &mut [Feature]);
```

`classify` is not changed: the editor and the lot rules see the same classes; `generate` calls `small_streets` on `read.features` when the switch is on. `living_street`, `residential` and `service` are all that is `City`.

- [ ] **Step 1: Failing tests:** `residential_living_and_service_become_asf3`; `tertiary_and_above_are_unchanged`; `a_kept_road_keeps_its_width`; `a_car_park_on_a_small_street_stays_paved` (lot surface equal with and without); `switched_off_the_features_are_equal`.
- [ ] **Step 2–4:** fails; implement; passes.
- [ ] **Step 5: Measure before anything is switched on.** `building-check streets <project>` plans the roads twice and prints: junction pieces by kind, overlays, findings by rule, components, length by family, with and without. Run it on Berchtesgaden (2048). Expected: the `city`/`city` crossroads pieces are gone and become overlays; no more components; findings by rule not above before + 5 %. More is looked into here.
- [ ] **Step 6: In the game** with `tools/ingame-check`: a crossroads of two small streets, a T, a small street at a main road, a roundabout; before and after. Note `docs/research/<date>-small-streets.md` with the table and the maintainer's verdict; pictures stay outside the repository.
- [ ] **Step 7:** `make fastcheck`; commit `feat: residential streets as small roads (switched off)`. The maintainer decides on this switch by itself.

---

## Part D: singles, farms and hamlets

### Task 8: Reading, grouping, settings

**Files:** create `buildings/read.rs`, `buildings/group.rs`; modify `buildings.rs`, `project.rs`; test `naves-core/tests/buildings_plan.rs`, `tests/project.rs`; docs `project-file.md`.

**Interfaces, produces:**

```rust
// project.rs: table [buildings], deny_unknown_fields
pub struct BuildingSettings { pub enabled: bool /*true*/, pub density: f64 /*0.155, 0..=0.4*/, pub seed: u64 /*0, at most i64::MAX*/ }
// buildings.rs
pub const BUILDINGS_ENABLED: bool = false;
pub const BUILDING_PRESET: &str = "building";
/// Way before relation, then the number. Object id: `building/way/<n>/0`, `building/relation/<n>/0`.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
pub enum BuildingId { Way(i64), Relation(i64) }
impl BuildingId { pub fn object(self) -> ObjectId; pub fn of(id: &ObjectId) -> Option<BuildingId>; }
// read.rs
/// One building of OpenStreetMap: its real size at its scaled place.
pub struct Site { pub id: BuildingId, pub rect: Rect /* centre in map metres, sides in real metres */, pub area_m2: f64 /* real */, pub tags: BTreeMap<String, String>, pub around: Option<Landuse>, pub inside: Vec<BTreeMap<String, String>> }
pub enum Landuse { Farmyard, Industrial, Commercial, Retail, Residential }
pub struct ReadSites { pub sites: Vec<Site> /* by id */, pub skipped: SkippedSites { pub small: usize, pub kind: usize, pub broken: usize, pub outside: usize, pub double: usize } }
pub fn read_sites(osm: &OsmData, frame: &MapGeo, scale: &Scale) -> ReadSites;
// group.rs
pub enum GroupKind { Single, Farm, Village, Town }
pub enum Role { Landmark, Main, Outbuilding }
pub struct Group { pub kind: GroupKind, pub members: Vec<usize> /* into sites, by id */ }
pub fn groups(sites: &[Site], scale: &Scale) -> Vec<Group>;       // in the order of the lowest id
pub fn roles(sites: &[Site], groups: &[Group], scale: &Scale) -> Vec<Role>;
```

- Skipped: under 12 m², `building` = `roof`, `ruins`, `carport`, `service`, `construction`, `no`; rings without area or that cross themselves; centre outside the map. The rectangle is `smallest_rect` of the ring, both sides multiplied by √(area / rectangle area).
- **Double**, judged with the real sizes at the real, unscaled places (at 1:3 two real neighbours overlap): of two sites where one's rectangle holds the other's centre and they overlap by 60 % of the smaller one, the smaller goes, if also a point of the smaller outline (its centroid; where that lies outside itself, as for a U or a courtyard house, the middle of its widest stretch west to east) is in the real outline of the other, holes excepted (else a house in the nook or courtyard of an L or U would go); equal areas: the higher id. The one that stays takes over the tags that decide role or category where it lacks them. `building:part` without `building` is no site.
- `inside`: tags of nodes and areas with `shop`, `office`, `amenity`, `tourism`, `craft` in the ring. `around`: the smallest landuse area that holds the centre.
- Groups: centres within 51 m **real** (maintainer, 2026-12-28; the measurement in `docs/research/2026-12-28-town-measurement.md` is at 55 m), directly or through others (`rstar`, union-find). 1 or 2 single, 3 to 8 farm, 9 to 60 village, over 60 town. Roles by 6.3 point 3; "larger building beside" is within 25 m real in the same group.

- [ ] **Step 1: Failing tests:** `the_borders_of_the_group_sizes` (2, 3, 8, 9, 60, 61); `the_group_does_not_depend_on_the_scale`; `an_l_shaped_house_keeps_its_area`; `a_roof_and_a_shed_of_11_m2_are_left_out`; `broken_rings_are_counted_and_the_rest_is_read` (Review Focus 3); `a_house_and_its_part_are_one` and `a_way_and_a_relation_on_each_other_are_one`, `two_neighbours_at_1_to_3_stay_two`
  (Review Focus 4); `a_house_across_the_map_edge` (Review Focus 2: centre inside is read, centre outside not); `a_way_and_a_relation_with_one_number_differ`; `a_church_is_a_landmark`; `a_garage_and_a_small_house_beside_a_larger_one_are_outbuildings`; `a_lone_hut_of_30_m2_is_a_main_building`; `the_order_of_the_input_does_not_count`; `density_over_0_4_is_an_error`.
- [ ] **Step 2–5:** `cargo test -p naves-core --test buildings_plan`: does not compile; implement; passes; `make fastcheck`; commit `feat: read and group the buildings of OpenStreetMap`.

### Task 9: Category and model

**Files:** create `buildings/models.rs`; test `buildings_plan.rs`.

**Interfaces, produces:**

```rust
pub struct ModelSet<'a> { /* models by category, sorted by path */ }
impl<'a> ModelSet<'a> { pub fn new(models: &'a [BuildingModel]) -> ModelSet<'a>; }
pub fn category(site: &Site, group: GroupKind, role: Role, first_on_farm: bool, touches: bool) -> Category;
pub struct Standing { pub group: GroupKind, pub role: Role }
/// What an empty category takes its models from.
pub fn neighbours(category: Category) -> &'static [Category];
/// Per site: a main building of a town with less than 0.5 m to another one (rule 2).
pub fn touching(sites: &[Site], groups: &[Group], roles: &[Role], scale: &Scale) -> Vec<bool>;
/// Rules 1 to 4 and 6 of 6.5, looking only at the site itself. None: neither the category nor a neighbour has a model.
pub fn provisional<'a>(site: &Site, category: Category, standing: Standing, set: &ModelSet<'a>, seed: u64) -> Option<&'a BuildingModel>;
/// Rule 5, over the chosen sites in the order of their ids.
pub fn vary<'a>(chosen: &[(usize, &'a BuildingModel)], sites: &[Site], standing: &[Standing] /* of every site */, set: &ModelSet<'a>, seed: u64,
    fits: &mut dyn FnMut(usize /* site */, &BuildingModel /* now */, &BuildingModel /* instead */) -> bool) -> Vec<&'a BuildingModel>;
/// Each side of the model is 0.7 to 1.25 times that of the site.
pub fn fits(site: &Site, model: &BuildingModel) -> bool;
/// The next smaller model of the category (area), for a landmark that does not fit; or the next lower one by `shape.height` (halls all have one storey), for a site without a height:
/// one that is larger on neither side, only when there is none any lower one. The caller of `shorter` checks room, fit and budget again.
pub fn smaller<'a>(than: &BuildingModel, set: &ModelSet<'a>) -> Option<&'a BuildingModel>;
pub fn shorter<'a>(than: &BuildingModel, set: &ModelSet<'a>) -> Option<&'a BuildingModel>;
/// What may stand in for a building that finds no place (Ruling 63 and 64): the models of the category of `first` whose sides are within
/// `MOST_OF_REAL` and, unless it is a landmark, `LEAST_OF_REAL` of those of the real building `wall`, with a smaller outline than `first`, the
/// largest first, ties by path. Height is no order; a model of the size of `first` or of one already listed, within 5 % on both sides, is left out.
pub fn stand_ins<'a>(first: &BuildingModel, wall: &Rect, landmark: bool, set: &ModelSet<'a>) -> Vec<&'a BuildingModel>;
```

- Category in the order: own tags (`railway=station|halt`, always `Station`; then `building`, `amenity`, `shop`, `tourism`, `office`, `craft`, `historic`, `man_made`; the generic `building=public|civic|commercial` count after all of these), `inside`, `around`, then group and size (6.5 rule 1). `farm_auxiliary` and `cowshed`: Stable from 150 m², `barn`: Barn. On a farm the others are Barn from 120 m², Stable never by size, Shed below 60 m², Workshop between.
- Score, higher wins: size match `1 / (1 + |ln(L/l)| + |ln(W/w)|)` (never negative, as factors follow), weight 4; storeys equal to `building:levels` 1, one off 0.5; enterable 1; loot 0.5; the whole times the tag's `weight`, and times 0.5 when the style does not fit (city: town; village: village and single; rural: farm and single; any: everywhere). Difference under 1e-9 is a tie: smaller `hash_of(seed, ["building", id, path])`.
- Fit 0.7 to 1.25 for both sides; long with long. None fits: nearest size of the category; empty category: this table, then None. RowHouse→House, Apartment→House, Office→Shop→House, Hotel→Apartment, Chapel→Church→Hut, School→Office, Hospital→School, FireStation→Garage, Police→Office, Stable→Barn, Greenhouse→Shed, Workshop→Warehouse→Barn,
  Industrial→Warehouse, Garage→Shed, Hut→Shed, Station→None.
- `vary`: a model of one of the three nearest already done sites is taken only if no other scores and is within 10 % of the provisional length and width and `fits`. RowHouse and landmarks are left alone.

- [ ] **Step 1: Failing tests:** `each_tag_of_the_table`; `yes_in_a_village_is_a_house_and_above_250_m2_an_apartment_house`; `the_first_building_of_a_farm_is_the_house`; `touching_town_houses_are_row_houses`; `a_shop_inside_makes_a_shop`; `a_long_house_gets_a_long_model`; `nothing_fits_takes_the_nearest_size`;
  `an_empty_category_uses_its_neighbour_and_then_none` (the install test of Task 6 then uses this table, not its copy); `special_is_never_chosen`; `a_city_model_goes_to_the_town_when_both_fit`; `a_lower_barn_is_found_although_both_have_one_storey`; `the_choice_does_not_depend_on_the_order`; `another_seed_gives_other_ties`; `neighbours_differ_when_a_similar_model_exists`; `vary_keeps_the_size_within_10_percent`.
- [ ] **Step 2–5:** as before; commit `feat: choose a model for a building`.

### Task 9b: Castles and palaces (done, between Task 10b and Task 11)

A ruin is read, and is a castle, only with a castle tag; bare ruins get nothing and do not count for group sizes.

`Category::{Castle, Palace}`, the tag file key `palace = "big" | "small"` (`BuildingModel::palace`), `Site::long_m` and, in `buildings/models.rs`:

```rust
pub struct Part<'a> { pub model: &'a BuildingModel, pub along: f64, pub across: f64, pub yaw: f64 } // map metres from the middle of the whole, frame of the long side, front to -across, yaw clockwise
pub fn palace<'a>(site: &Site, scale: &Scale, set: &ModelSet<'a>) -> Vec<Part<'a>>;
pub fn smaller_palace<'a>(parts: &[Part<'a>], set: &ModelSet<'a>) -> Vec<Part<'a>>;
pub fn whole(parts: &[Part]) -> Option<Rect>; // centre (0, 0), along (1, 0)
```

`provisional` gives None for `Category::Palace`: callers ask `palace`; empty means a category without a model. Rules: design 6.5.

### Task 10: Roads that change with the buildings

**Files:** create `buildings/network.rs`; modify `naves-core/src/netclean.rs` (only to share `rebuilt`), `naves-export/src/generate.rs` (`fitted_graph_switched` and its callers get `changes: &RoadChanges`); test `naves-core/tests/buildings_roads.rs`.

**Interfaces, produces:**

```rust
pub enum RoadRule { GreyRoad, FarmRoad, ServiceRoad, Driveway, NarrowBlock }
pub enum Extent { Remove, /// Keep only this part, in metres along the stretch.
    Cut { from_m: f64, to_m: f64 } }
/// A farm lane can become gravel and be cut as well; two rules never fight for one entry.
pub struct StretchChange { pub gravel: Option<RoadRule>, pub extent: Option<(RoadRule, Extent)>,
    /// The parts inside villages and towns, in metres along the stretch as it was: ascending, apart from each other.
    pub grey: Vec<(f64, f64)> }
/// By the stretch ids of `build_graph(features)`.
pub struct RoadChanges { pub stretches: BTreeMap<String, StretchChange>, /// Driveway features by `Feature::id`: removed, or the part that stays, in metres along the feature's points.
    pub driveways: BTreeMap<String, Extent> }
/// Right after `build_graph`/`split_rails`, before anything else reads the graph. Changes that name no stretch are ignored.
pub fn apply(graph: &RoadGraph, changes: &RoadChanges) -> RoadGraph;
pub enum StreetClass { Service, LivingStreet, Residential, Unclassified, Tertiary, Track, Main }    // Ord: least important first
/// By way id, from the `highway` tags after the user's way edits. A stretch has the highest class of its ways (`Stretch::made_of`).
pub fn street_classes(ways: &OsmWays) -> BTreeMap<i64, StreetClass>;
pub struct Served<'a> { pub sites: &'a [Site], pub groups: &'a [Group], pub chosen: &'a [bool], pub classes: &'a BTreeMap<i64, StreetClass>,
    pub scale: &'a Scale }
/// Needs only the groups, not who was chosen.
pub fn grey_roads(graph: &RoadGraph, sites: &[Site], groups: &[Group], scale: &Scale, out: &mut RoadChanges);
/// In this order: `service_roads` reads in `out` which driveways stay.
pub fn farm_roads(graph: &RoadGraph, served: &Served, exempt: &dyn Fn(&Stretch) -> bool, at_lots: &dyn Fn(&Stretch) -> bool, out: &mut RoadChanges);
pub fn driveways(features: &[Feature], served: &Served, lots: &[LotArea], out: &mut RoadChanges);
pub fn service_roads(graph: &RoadGraph, features: &[Feature], served: &Served, exempt: &dyn Fn(&Stretch) -> bool, out: &mut RoadChanges);
/// Never changed: held by the user, bridge, tunnel, roundabout, main road; inside a lot, or as near to one as `lot::paving::beside` looks
/// (`core_reach_m(half width, cell) + cell`).
pub fn exempt(lots: &[LotArea], cell_m: f64) -> impl Fn(&Stretch) -> bool;
/// Only the part about the lots: a farm road leads on to a lot also past a road the user holds or a bridge.
pub fn at_lots(lots: &[LotArea], cell_m: f64) -> impl Fn(&Stretch) -> bool;
```

**Done in two parts, each with its own review:** 10a `RoadChanges`, `apply`, `grey_roads`, the wiring in `generate.rs` and the report; 10b `street_classes`, `exempt`, `farm_roads`, `service_roads`, `driveways`.

- All lengths in a `StretchChange` are along the stretch **before** any change. Order in `apply`: `Remove` wins over everything; then the cut; then gravel, which drops the grey parts; then the split at the ends of the grey parts that are left.
- `apply` rebuilds the crossings; a cut end gets a new node id like the lot step's cut access; two stretches that meet in a plain node after a removal stay two (the clean-up handles that). It is the identity for empty changes.
- **What a building stands at** (all three rules): the nearest road that vehicles use, at most 40 m from its wall; of roads that are equally near, the most important. The 40 m are real metres: the sites and the lines are taken back to their real places by `Served::scale`. Bridges and tunnels serve nothing.
- **`street_classes`** gives no class to a way with an unknown or missing `highway` value, to one marked `naves:keep=yes` and to a parking aisle. A stretch made partly of such a way is never changed.
- **Farm road**: a `service`, `residential` or `unclassified` stretch that only buildings of one farm stand at, and that ends there: all that can be reached from it without passing one of its two end nodes serves this farm or nothing. That end is where the farm hangs on the network (it takes the place of the "main road of the group").
  It goes on if this leads to a building of another group, a `tertiary` road or above, a lot, the edge of the map or more than 200 stretches. What lies behind the end is judged at once, so a yard with a ring of roads has one surface. All buildings count, chosen or not. The class comes from `street_classes`, because after Task 7 a residential and a tertiary road have the same family and may be one stretch.
- **Service road** (farms, villages, towns): stays when a chosen building stands at it, when a lot is within `exempt`'s reach, when a street path that stays begins at it, or when it joins paved roads that are not joined otherwise (a track or a road that became gravel is no way round for a paved one; the search gives up after 5000 stretches, and the road then stays). Dead ends are cut 2 m behind the foot point of the last building they serve, never shorter than 15 m, never on a level crossing, and only if that saves 10 m.
  A path that stays (a driveway, or an aisle of a car park, also one the user holds) counts like a building at the place where it leaves the road; at a node with other roads it needs only the last of them. A driveway that goes holds nothing.
  Judged in the order of stretch ids, on the graph with the changes so far; when one goes, the roads at its ends are judged again. Only what lies at least half beside buildings of a place goes, or a dead end that ends at such buildings with no chosen one near: a road from a village into the mountains stays. A road stays if a bridge or tunnel would end in nothing without it.
- **The default is brown** (maintainer, 2026-12-26: "stick to the livonia/chernarus version, we can decide later"): `StreetPieces::Brown`, no grey parts and no split, also with small streets on; the report then lists the small streets with `small_street` only.
  The grey roads below stay in the code as an option that is off (`StreetPieces::Grey`, `GreyBrownSideArms`), chosen by tests and `building-check`, not by a project. The choice is made later.
- **Grey roads inside villages and towns** (the option; maintainer, 2026-12-25; design 6.6, rule 1): there every road of the 7 m family gets `RoadLook::Grey`, also `tertiary` and `unclassified`. Those two do not get the
  `small_street` mark, so they keep their rank and barriers. Outside, the family stays brown, also where a street was made small. Task 7 makes all small streets grey wherever they are; this replaces it: `features::small_streets` only sets family and mark, and the colour comes from `apply`. Whether junctions follow variant A or B
  (`StreetPieces`) is decided with the choice between brown and grey.
- **Inside** is a point of the road within 40 m (real) of the rectangle of any building of a village or town, chosen or not. Gaps under 200 m (real) between inside parts are closed, inside parts under 50 m (map) are left brown,
  and an edge nearer than 25 m (map) to an end of the stretch moves to that end. The numbers are named constants and were judged on the example.
- **Short remains** (coordinator, 2026-12-26): a brown rest under 50 m (map) between a grey part and an end of its stretch becomes grey, each end judged on its own (also on a stretch that is brown elsewhere: a road that comes from outside and ends 48 m behind the village is grey to its end), unless the stretch goes on there as a brown 7 m road through a plain node or as the through road.
  After that a whole stretch under 50 m whose 7 m neighbours at its ends all have the other colour takes theirs: one pass, by the colours before it. Kept roads do not change; roads of other families do not count.
- **A road marked `naves:keep`** keeps its colour too: the design does not touch it by any rule.
- **Small streets without buildings**: villages and towns are read from OpenStreetMap whenever small streets are on, also with buildings off (no game file is needed). Rules 2 to 5 need the choice of buildings and stay off then.
- **A road that crosses the edge** of a village or town is split there with a new node, because `look` belongs to a whole stretch. The two parts stay one road: rank, heights and pieces run on, only the colour changes.
  A split changes no line: it is put on a point of the line that is nearer than `SPECK_M`, and the corridor step gets the road in one piece (`one_piece`, `in_colours`).
- **`Change::Gravel`** sets the family and also clears `small_street` and `look`. `stretch_rank` (`roadnet.rs`), `stretch_height_rank` (`profile.rs`) and `beside` (`lot/paving.rs`) read the mark before the family, so a gravel road that
  keeps it would still count as a town street.
- **`exempt`** takes the width of `City` for a small street, as `paving::beside` does, so that both see the same roads near a lot.
- **Report**: each street that was changed is listed with its rule (design 6.6), also those of rule 1. This has to be there **before `SMALL_STREETS_ENABLED` can go on**.
- **Driveways** of dropped buildings go; one that passes a chosen building ends at that building's foot point here and at the wall in Task 14. One stays as far as the last driveway that hangs on it and stays. One that comes back to the road, or is joined to no road, stays whole or goes whole. No turning loop is left open: a driveway is cut before a loop or behind it, two that stay and meet both go on to that place, and unneeded ones that close such a loop over at most 50 m (real) stay with it. Those at a lot (within their own width: the lot step does not look at painted paths), at the edge of the map or without a class are not touched.
  Which ones stay depends on the buildings and on all roads, not on the service roads that go: the rule comes before `service_roads`.

- [ ] **Step 1: Failing tests:** for each rule one case that applies and one that must not: `a_farm_lane_becomes_gravel`, `a_road_to_the_next_village_stays_paved`; `a_service_road_of_a_dropped_house_goes`, `one_of_a_chosen_house_is_cut_behind_it`, `one_that_joins_two_roads_stays_only_if_needed`; `a_kept_road_is_untouched`; `a_main_road_is_untouched`;
  `aisles_of_a_farm_car_park_are_untouched` and `the_lot_keeps_its_surface` (`surfaces_with_sources` equal with and without); `a_residential_road_that_is_one_stretch_with_a_tertiary_one_is_no_farm_road`; `a_driveway_ends_at_its_house`; `every_7_m_road_in_a_village_is_grey`, `a_tertiary_road_in_a_town_keeps_its_rank_and_barriers`, `a_7_m_road_outside_stays_brown`, `a_road_is_split_at_the_edge_of_the_village`;
  `a_gravel_road_is_no_small_street_and_has_no_look`, `a_gravel_road_ranks_as_gravel`; `a_small_street_is_exempt_as_far_from_a_lot_as_a_town_street`; `each_changed_street_is_in_the_report_with_its_rule`; `no_changes_is_the_same_graph`; property tests `the_network_never_falls_apart` and `the_network_never_falls_apart_with_the_choice_of_the_buildings` (random graphs and choices: `components(after) <= components(before)`).
- [ ] **Step 2–5:** as before; commit `feat: farm roads, service roads and driveways follow the buildings`.

### Task 11: Height and ground

**Files:** create `buildings/ground.rs`; test `naves-core/tests/buildings_ground.rs`.

**Interfaces, produces:**

```rust
pub const SLOPE: f64 = 1.0 / 1.5;  pub const SLOPE_REACH_M: f64 = 40.0;  pub const PAD_M: f64 = 1.5;  pub const MOVE_MAX_M: f64 = 2.5;  pub const MOVE_MAX_LANDMARK_M: f64 = 4.0;
/// One model of a building where it stands (yaw in radians clockwise from north). The functions below take the standing
/// parts of ONE building, one element for a house, several for a palace, and give one zero for all of them.
pub struct Placed<'a> { pub model: &'a BuildingModel, pub at: Point, pub yaw: f64 }
/// The ground while buildings are placed: for each vertex the heights it may still take.
pub struct Ground<'a> { /* base: &Heightmap, lo, hi: Vec<f32> */ }
pub struct Seat { pub zero_m: f64, pub shaped: bool, pub step_m: f64 /* highest entrance step left */, pub gap_m: f64 /* widest gap under a foundation */, /* the ranges it asks for */ }
pub enum NoHeight { Fixed /* held ground or a neighbour */, TooMuchEarth }
impl<'a> Ground<'a> {
    /// `fixed`: one flag per vertex, in the order of `Heightmap::h`: road, rail, water, lot, or shaped by the user.
    pub fn new(base: &'a Heightmap, fixed: &[bool]) -> Ground<'a>;
    pub fn seat(&self, parts: &[Placed], max_move_m: f64) -> Result<Seat, NoHeight>;
    /// For what the user put there: never fails. `seat` with `MOVE_MAX_LANDMARK_M`; where no height satisfies the bounds
    /// within that, just high enough that no ground shows inside, the ground as it is (`shaped: false`, `step_m`, `gap_m`).
    pub fn seat_anyway(&self, parts: &[Placed]) -> Seat;
    pub fn take(&mut self, seat: &Seat);
    pub fn finish(self) -> (Heightmap, EarthReport { pub pads: usize, pub cut_m3: f64, pub fill_m3: f64, pub worst_m: f64 });
}
/// On the finished terrain, over every cell the outline touches: ground above the floor, foundation in the air. None: fine.
pub fn check(hm: &Heightmap, parts: &[Placed], zero_m: f64) -> Option<GroundFault>;
pub enum GroundFault { Buried { over_m: f64 } /* over the floor */, Hanging { gap_m: f64 }, NoData /* also off the map */ }
```

The bounds are the part the signatures do not settle. With the outline turned to its place, `d(v)` the distance of vertex `v` from the outline and `S` = `SLOPE`:

```text
up    = 0.3, or floor − clear when that is less     (no ground or grass inside; may be negative: the zero over the ground)
        floor: the model's; None: the lowest sill at or under 2 m; none of both: up = 0.3
        clear = 0.2; Barn, Stable, Garage, Shed, Workshop, Warehouse, Industrial: 0.02
down  = depth − 0.2, never under 0.1 − up                                     (foundation reaches the ground; the floor wins)
near an entrance without stairs (2 m in front, over its width; sill at most 2 m, higher ones are upper floors): down = min(down, max(0.4 − sill, 0.1 − up))
        (the floor wins where the two contradict each other, about 50 of 808 models; `step_m` tells the step that is left)
wanted range of v for a zero z:  [ z − down − S·e(v),  z + up + S·e(v) ]
        e(v) = 0 for every vertex of a cell within PAD_M of the outline or under the ground in front of an entrance, else
        its distance from the hull of those vertices. (With e = max(0, d(v) − PAD_M) by the outline, a corner of a cell
        the outline stands in may rise metres, and ground shows inside.) Of several parts the intersection.

1. As it is: from the ground sampled every 0.5 m inside and on the outline (`sample_game`):
     z in [ max(ground) − up,  min(ground + down) ]. Not empty → z = mean ground, held to it; nothing is shaped.
2. Else from the vertices of all cells the pad touches, each with its range [lo, hi] (fixed: lo = hi = its height; free: unbounded;
   under a placed neighbour: that one's range):   z in [ max(lo − up − S·e),  min(hi + down + S·e) ].   Empty → Fixed.
     z = the zero whose largest move of a free vertex, pad and slope, is smallest; of those within 1 cm of that the nearest to the mean ground.
     From its height now (not from the base: what a neighbour moved is not counted again) a vertex moves by max(z − (now + down), (now − up) − z, 0),
     so this is found exactly, again until the slope meets nothing new. Of several parts `down` is at least 0.1 − the smallest `up`.
3. New height of a free vertex = base held to the intersection of its range and the wanted range. A vertex may end at most max(`max_move_m`, what a neighbour has moved it) from the base, and
   unchanged further than `SLOPE_REACH_M` from the pad: both narrow the interval of z; empty → TooMuchEarth.
   Outwards from the pad, only vertices the slope reaches change; a fixed vertex next to a changed one must lie in its wanted range, else Fixed.
`take` narrows the ranges; `finish` holds every base height to its final range. So neighbours that touch are solved together.
```

- In step 2 a neighbour's vertices take part only where the pads touch the same cell. A shape with `depth < 0.2` uses `down = 0` (it stands on the ground, `up` as above).

- [ ] **Step 1: Failing tests** (cells of 4 m and 16 m each): `flat_ground_stays`; `a_gentle_slope_stays_and_the_foundation_covers_it`; `a_steep_slope_gets_a_pad_within_the_slope_limit`; `a_house_beside_a_street_that_climbs_8_percent_stands` (street 7 m, house 10 × 8 m, 4 m from the edge, depth 1.8 m); `at_15_percent_it_has_no_height`;
  `no_fixed_vertex_moves`; `a_cut_of_3_m_is_refused_and_allowed_for_a_landmark`; `the_step_at_a_door_is_at_most_0_4_m` and `stairs_allow_more`; `a_door_on_an_upper_floor_does_not_count`; `a_house_without_a_known_floor_uses_its_lowest_sill`; `a_low_floor_wins_over_a_high_sill` (floor 0.1 m, sill 1.0 m, flat ground: stands unshaped, floor 0.2 m clear, `step_m` over 0.4); `two_neighbours_on_a_slope_share_the_ground_between_them`; `no_ground_above_a_low_floor`; `a_house_with_a_floor_of_0_08_m_stands_0_12_m_over_the_highest_ground` and `a_barn_with_the_same_floor_stands_level`; `a_users_house_at_15_percent_stands_and_tells_its_step` (beside a street); `a_users_house_gets_its_free_ground_shaped_up_to_a_landmarks_limit`; `a_users_house_on_a_mountainside_leaves_the_mountain`; `a_chain_of_houses_does_not_add_up`; `shaped_ground_ends_40_m_from_the_pad`;
  `a_shaped_house_takes_the_zero_with_the_least_earth` (against a scan in 1 cm steps); `a_shaped_house_is_allowed_where_the_mean_would_ask_for_too_much`; `a_house_at_the_map_edge_does_not_panic`;
  `a_palace_stands_on_one_height`; property test `after_finish_check_is_clean` (random terrain, random places: every accepted seat passes `check` with 5 cm tolerance).
- [ ] **Step 2–5:** as before; commit `feat: the height of a building and the ground under it`.

### Task 12: Room, facing and spreading

**Files:** create `buildings/space.rs`, `face.rs`, `spread.rs`; modify `surround.rs` (`BuiltLine::main`), `generate.rs` (`Stages.keep_surroundings`, `Generated.surroundings`, for measuring); test `naves-core/tests/buildings_place.rs`; `building-check place`.

**Interfaces, produced:**

```rust
// space.rs
pub enum Obstacle { SmallRoad, MainRoad, RailBed, Water, Lot, Building, PlacedModel, Entrance } // distance_m()
pub struct Space { /* road, rail, water, lot and model shapes of Surroundings, then the buildings placed, in an rstar tree */ }
impl Space {
    pub fn new(around: &Surroundings, map_size_m: f64) -> Space;
    pub fn take(&mut self, rect: Rect, entrances: &[Rect] /* face::fronts */, row_house: bool);
    /// The pushes of what is nearer than its distance; empty: free. Off the map counts as a push back in.
    pub fn conflicts(&self, rect: &Rect, row_house: bool) -> Vec<(f64, Point)>;
    pub fn blockers(&self, rect: &Rect, row_house: bool) -> BTreeSet<Obstacle>;
    pub fn crosses_road(&self, from: Point, to: Point) -> bool;
}
// face.rs. A building's place is the middle of its turned rectangle, not the model's zero.
pub fn footprint(shape: &Shape, centre: Point, yaw: f64) -> Rect;
pub fn zero_at(shape: &Shape, centre: Point, yaw: f64) -> Point;
pub fn fronts(shape: &Shape, centre: Point, yaw: f64) -> Vec<Rect>;
/// `wall`: a wall of the real building (`along`) and its half length along and across it.
pub fn best_yaw(m: &Shape, at: Point, wall: &Rect, road: Option<Point> /* unit */, yard: Option<Point> /* unit */, space: &Space) -> f64;
pub fn palace_shape(parts: &[Part]) -> Option<Shape>;
pub fn palace_places(parts: &[Part], centre: Point, yaw: f64) -> Vec<(Point /* zero */, f64 /* yaw */)>;
// spread.rs
pub struct Item { pub site: usize, pub wish: Rect /* footprint */, pub reach_m: f64, pub worth: f64, pub row_house: bool }
pub enum WhyDropped { NoRoom, NoStanding }
pub enum Fate { At(Point), Dropped(WhyDropped) }
pub fn spread(items: &[Item], space: &Space, stands: &dyn Fn(usize, Point) -> bool) -> Vec<Fate>;
pub fn worth(area_m2: f64, landmark: bool, farm_house: bool) -> f64;
// place.rs: the buildings of one group on the ground as it is (design 6.7)
pub enum Built<'a> { Model(&'a BuildingModel), Palace(Vec<Part<'a>>) } // shape(), placed(centre, yaw), path()
pub struct GroupItem<'a> { pub item: Item, pub wall: Rect, pub road: Option<Point>, pub yard: Option<Point>,
    pub built: Built<'a>, pub max_move_m: f64, pub yaw: f64 }
pub enum NoPlace { Room, Ground }
pub enum Build<'a> { Stands { standing: Built<'a>, centre: Point, yaw: f64, seat: Seat }, Dropped(NoPlace) }
pub fn place_group<'a>(items: &[GroupItem<'a>], space: &mut Space, ground: &mut Ground<'_>, set: &ModelSet<'a>) -> Vec<Build<'a>>;
```

- Distances (6.7): small road 1.5, main road 3, rail bed 6, water 3, lot 1, building 4 (row houses among themselves 0), placed model 1, the ground in front of a door 0. `BuiltLine` gets `pub main: bool` (family `Asf1` or `Asf2`), set by `road_surroundings`; a road strip on a main line keeps 3 m.
- Water as built: the bed of every reach (dry or not), the wet runs of the sheets, lakes and river areas. OSM building outlines, paths, power lines, pistes, cutlines, aeroways and forest shapes are not obstacles.
- `best_yaw`: score of 6.7; the main entrance is any of the widest doors, the one that faces best; ties go to the entrance nearest to the road, then the smaller yaw. Front is within 45° of the way to the yard or road, back within 45° of the opposite.
  Entrances with a sill over 2 m do not count. An opening over 6 m wide is an open side: it counts for the facing only when the model has no other entrance, and 2 m in front of its middle 3 m only are kept.
- **Yaw is fixed before spreading** (`best_yaw` at the wish, with the earlier groups): `spread` moves the rectangle and never turns it, so `take` books what stands.
- `spread` (the study's): 60 steps, then 25 per round; in a step every item moves by 1.3 × the mean of its pushes (pushes of the map in one direction count once), half of each push between two items; then back into `reach_m` around its wish and never across a road. After each round, of the conflicts over 0.3 m left (two row houses: 0.01 m), the item with the least `worth / (1 + sum of pushes)` in each goes unless the one it lost to goes too; at most 60 rounds, after that every item still in conflict goes. A dropped item tries its wish and the rings around it again on the final state, the more important first; at
  the very end each placed item takes the nearest ring place where it stands if that is at least 1 m nearer than where
  the pushes left it, one pass, the more important first.
- `stands(item, centre)` is asked for the places that are free after a round, once per place; where it says no, the item takes the nearest free place to its wish on rings of 2 m and 16 directions within its reach where it says yes, else it goes (`NoStanding`). Items are worked on in the order of (site, wish, reach, worth, row), so their given order does not count.
- Reach: 60 m for every building (Ruling 66: 81 % of the farm buildings stand instead of 67 % at 30 m); a landmark had 40 m of its own
  until Task 19b, fix round 1, and has the same reach as any other building since.
- A palace of several parts (Task 9b) is placed as one item with `palace_shape` (the rectangle of `whole`, without the entrances between two parts); `palace_places` gives its parts.
- For Task 14: `place_group` instead of `spread` and a `seat` loop. Its first round spreads with the ground as before the
  group, so that the buildings do not refuse each other for ground they will take; then each is seated and taken, ground
  and space, the more important first (`worth`, then `site`); one that finds no ground there is spread again among what is
  taken, with the ground as it is, up to 4 rounds; one still left is tried with the models that may stand in for it
  (`stand_ins`: within the sides of Ruling 63 and a smaller outline than the one chosen first, the largest first, one per
  round; a palace `smaller_palace`), turned again with `best_yaw` at its wish, until the list is through. Per building: what stands (model or parts), centre, yaw, `Seat`, or why it is dropped: room or
  ground.

- [ ] **Step 1: Failing tests:** `two_houses_on_each_other_move_apart`; `a_house_on_a_road_moves_to_its_side`; `nobody_crosses_a_road`; `nobody_moves_over_30_m`; `the_shed_goes_before_the_house`; `a_farm_at_1_to_2_keeps_its_five_buildings`; `a_house_pushed_over_the_edge_of_the_map_comes_back_or_goes` (Review Focus 2);
  `the_door_faces_the_road_not_the_back`; `a_long_barn_keeps_its_direction`; `an_entrance_is_not_put_against_a_wall`; `an_upper_door_does_not_turn_the_house`; `an_open_side_is_no_door`; `on_a_farm_the_door_faces_the_yard`; `a_house_keeps_3_m_from_water_and_6_from_a_rail_bed`; property test `no_overlap_is_left` (random groups and roads);
  `a_dropped_house_takes_the_free_place_beside_it`; `a_house_pushed_too_far_comes_back`; `neighbours_on_a_slope_do_not_lose_each_other`; `a_house_that_fits_nowhere_gets_a_lower_model`; `what_is_taken_is_what_stands`; `the_group_does_not_depend_on_the_order`.
- [ ] **Step 2–5:** as before; commit `feat: spread buildings where there is room`.

### Task 13: The user's edits and wanted buildings

**Files:** create `buildings/edits.rs`; modify `naves-core/src/edits/objects.rs`, `naves/src/mcp/{objects,mod}.rs`; test `naves-core/tests/{object_edits,buildings_plan}.rs`, seeds of `object_edits_parse`; docs `project-file.md`, `mcp.md`.

**Interfaces, produces:**

```rust
// edits/objects.rs: [[wanted]] in edits/objects.toml, at most MAX_OBJECT_EDITS, ids from next_id
pub struct Wanted { pub id: u64, pub object: ObjectId, #[serde(default)] pub by: By }
impl ObjectEdits { pub fn set_wanted(&mut self, object: ObjectId, by: By) -> Result<u64, EditsError>; /* `delete(id)` removes it */ }
// buildings/edits.rs
pub enum UserSite { Put { at: Point, yaw: f64, model: String }, Gone, Wanted }
pub struct UserSites { pub by_id: BTreeMap<BuildingId, UserSite>, pub orphans: Vec<OrphanedEdit>, pub applied: Vec<ObjectId> }
pub fn user_sites(edits: &[PinnedEdit], wanted: &[ObjectId], sites: &[Site]) -> UserSites;
```

- The match is by id alone; model and place of `generated_*` do not count. A moved building keeps the model in `generated_model`; a replaced one stands at `generated_at`, `generated_yaw`, or, if it also was moved, at that place. `Put` runs before everything, `Gone` is not chosen, `Wanted` counts as a landmark in choice and placing.
- An id without a building in OpenStreetMap: moved and replaced become orphans and objects of their own (`orphan_object`), a deletion is silent, a wanted one is a warning.
- A model that is not in the catalogue is put with its zero on the ground and no pad; one that is in no archive any more is the existing `ModelError::NotFound` for hand-placed models, softened for building edits to a finding `building_model_missing` and the site is chosen anew (Review Focus 5).
- MCP: the object edit tool takes `kind: "wanted"`; list and delete show it.

- [ ] **Step 1: Failing tests:** `an_edit_survives_another_model_and_density`; `a_way_and_a_relation_with_one_number_are_not_mixed_up`; `a_deleted_building_is_not_chosen`; `a_wanted_building_is_a_landmark`; `a_wanted_id_that_is_gone_is_a_warning`; `a_model_that_is_gone_is_reported_and_chosen_anew`; `the_file_round_trips_with_wanted`; `a_wanted_id_of_another_preset_is_an_error`;
  MCP: `a_building_is_wanted_and_unwanted_again`.
- [ ] **Step 2–5:** as before; commit `feat: edits of buildings, and wanted buildings`.

### Task 14: The stage in the build

**Files:** create `naves-export/src/building_stage.rs`, `docs/manual/src/buildings.md`; modify `buildings.rs`, `generate.rs`, `build.rs`, `naves-core/src/{surround,validate}.rs`, `power/{clearance,poles/search}.rs`, `SUMMARY.md`, `CHANGELOG.md`; test `naves-export/tests/buildings.rs`.

**Interfaces, produces:**

```rust
// naves-core::buildings
pub struct PlanInput<'a> { pub sites: &'a ReadSites, pub graph: &'a RoadGraph /* build_graph(features) without the rails */, pub classes: &'a BTreeMap<i64, StreetClass>, pub features: &'a [Feature], pub lots: &'a [LotArea], pub water: WaterTest<'a>,
    pub models: &'a [BuildingModel], pub user: &'a UserSites, pub settings: &'a BuildingSettings, pub scale: &'a Scale, pub cell_m: f64 }
pub struct Chosen { pub site: usize, pub model: usize, pub group: usize, pub role: Role }
pub struct BuildingPlan { pub chosen: Vec<Chosen>, pub groups: Vec<Group>, pub changes: RoadChanges, pub dropped: Vec<(BuildingId, DropReason)> }
pub fn plan(input: &PlanInput) -> BuildingPlan;
pub struct PlaceInput<'a> { pub plan: &'a BuildingPlan, pub sites: &'a ReadSites, pub models: &'a [BuildingModel], pub user: &'a UserSites, pub around: &'a Surroundings, pub base: &'a Heightmap, pub fixed: &'a [bool], pub settings: &'a BuildingSettings, pub scale: &'a Scale }
pub struct PlacedBuilding { pub id: BuildingId, pub model: usize, pub at: Point, pub yaw: f64, pub zero_m: f64, pub moved_m: f64 }
pub enum DropReason { Density, NoRoom, NoHeight, NoModel, UserDeleted, NotYet /* villages and towns before part E */ }
pub struct BuildingsBuilt { pub buildings: Vec<PlacedBuilding> /* by id */, pub heightmap: Heightmap, pub dropped: Vec<(BuildingId, DropReason)>, pub violations: Vec<Violation>, pub report: BuildingReport }
pub fn place(input: &PlaceInput) -> BuildingsBuilt;
// Stages: pub buildings: bool, pub small_streets: bool;  Generated: pub building_report: Option<BuildingReport>
```

**The farm dwelling** (`first_on_farm` of `category`) is found by this stage: the largest main building for which the flag changes the category (the largest decides, ties go to the lower id), one per farm group and also one per `landuse=farmyard` in any other group (also in a town) or alone, and none where the farm or farmyard already has a main building that its own tags make a house
(never one tagged `barn` or the like; those are the ones for which the flag changes the category). `Site` records only the kind of the area around, so this stage has to
keep which farmyard it is: `Site::farmyard`, the number of the `landuse=farmyard` area that holds the centre.

Where in `generate_in_pool`:

1. `BuildingCatalog::open`, `read_sites`, `user_sites` and `plan` after the lots are read and before `place_roads`. Only when `stages.buildings && project.buildings.enabled` and there is a site. The graph is made from the features **after** `small_streets`, as the build's own graph is, else the stretch ids differ. `place_roads` gets `&plan.changes`; the driveways are cut in `read.features` by `changes.driveways` (an `Extent` along the points of the feature).
2. `overrides.edits` of the preset `building` are taken out where those of `power` are; with the stage off they wait in the file with a warning.
3. `around` is also made for this stage, without the `KeepKind::Building` rings of OpenStreetMap. `place` runs right after it, before the power lines. Its heightmap replaces `heightmap`; no earlier object stands on ground it may change, as roads, rails, water, lots and the outlines of placed models are fixed.
4. **Fixed ground**: vertices within `conform::core_reach_m` of a road or rail strip, `Dug::water`, lot areas with their shoulder, the held masks of both `apply_terrain_edits` stages and of the fit pads, footprints of placed models. `buildings::held_ground(map, around) -> Vec<bool>` (naves-core): the corners of the cells a road's or a rail deck's
   surface lies on, segment by segment and at every bend, the outline of a road bridge and of every solid object (that is how
   every road piece, junction and cap holds its ground), rails, water and lots as before.
5. Placed outlines go into `around` as `KeepKind::Building`, the 2 m in front of entrances as the new `KeepKind::Entrance` (trees and bushes 0 m from its edge), and driveways are cut at the wall before the paths are painted.
6. Objects: `PlacedObject { id: Some(id.object()), scale: 1.0, … }`, sorted into `objects`, height `zero_m`, pitch 0. `Chosen::general_archives` takes their models too, so the world requires the addons of their archives. Roofs (outline, zero + height) join the power stage as a new input `roofs: &[DeckSurface]` that a wire keeps 1 m above.

- A palace (Task 9b) is placed as one rectangle (`whole`), its parts become one `PlacedBuilding` each; without room `smaller_palace` (not `smaller` or `shorter`), empty parts are a category without a model.
- In this part `plan` chooses only singles and farms; bigger groups are `NotYet`, and their roads do not change. `place`: user's buildings, then groups in the order of their lowest id: landmarks of the group as items with their worth, `spread`, `best_yaw`, `Ground::seat`. No height: the nearest free place within reach, tried on rings of 2 m and 16 directions, then
  `shorter`, then `NoHeight`. The model of `shorter` can be another size: room, fit and budget are checked again.
- Findings (`Rule`): `landmark_dropped`, `building_no_free_entrance`, `building_pad_at_limit` (over 2 m of the 2.5), `building_category_without_model`, `building_model_missing`, `building_step` (a user's building with a step over 0.4 m or a visible foundation), `building_check` (overlap, on a road, rail or water, ground inside, foundation in the air: a bug of ours).
  No `mapgroupproto.xml` is a warning.
- Report section `buildings`: the fields of 6.10; `dropped` lists id, kind and reason, sorted.

- [ ] **Step 1: Failing tests** (synthetic map, install and fake tools as in `tests/power.rs`): `switched_off_world_mission_and_report_are_unchanged`; `without_osm_or_without_buildings_no_catalogue_is_read` (Review Focus 1: the install has no building archive, the build passes, zeros in the report); `disabled_in_the_project_is_like_switched_off`; `the_changes_find_their_stretches_with_small_streets_on_and_off`;
  `a_farm_stands_on_the_map` (positions = zero plus centre, turned); `a_house_has_its_loot_and_its_addon`; `the_lane_of_the_farm_is_gravel`; `no_tree_in_a_house_and_a_tree_where_a_dropped_one_was`; `no_pole_in_a_house_and_a_wire_1_m_above_a_roof`; `no_road_vertex_and_no_shaped_vertex_moves` (terrain edits of both stages);
  `a_moved_house_gets_its_ground_and_its_neighbour_makes_room`; `a_house_moved_to_a_street_of_15_percent_stands_and_is_reported`; `edits_wait_while_the_stage_is_off`; `the_report_counts_add_up` (read = placed + dropped); `two_builds_are_equal` and `with_1_and_8_threads`; `a_house_added_2_km_away_changes_nothing_here`; `a_catalogue_model_missing_from_the_install_names_the_archive`.
- [ ] **Step 2–5:** as before; manual page: what is built, why some are missing, settings, edits; commit `feat: farms and single houses (switched off)`.

### Task 15: Buildings in the editor; first look

**Files:** modify `naves/src/gui/edit/built.rs` and the objects list; docs `gui.md`; test `naves/src/gui/tests/built.rs`.

- [ ] **Step 1:** Invoke `/frontend-design:frontend-design`. Placed buildings are selected, moved, turned, replaced and deleted like poles, with the text "Building from OpenStreetMap way 123". A list "Buildings not placed" (from the last build: name or address, kind, reason) has the action "Bring back", which calls `set_wanted`; a wanted one shows "Wanted" and "Undo". Both read the
  build's `dropped`, nothing is computed in the GUI.
- [ ] **Step 2: Failing tests:** `a_building_can_be_moved_and_deleted`; `a_dropped_building_can_be_brought_back_and_undone`; `the_list_says_why`. Implement; pass; `make fastcheck`; commit `feat: buildings in the editor`.
- [ ] **Step 3: Real build** of Berchtesgaden (1:2, 2048) with the stage on, and `building-check summary <project>` (new subcommand): counts by group and reason, moved distance (median, 90 %), pads, earth, time of the stage, `check` over all. Expected: farms and hamlets keep at least 80 %, no `building_check` finding, plan and place under 10 s.
- [ ] **Step 4: Game check** with `tools/ingame-check`: three farms (flat, slope, beside a main road), a mountain hut, a lone house on a steep site, a chapel. Per site: from the road, the front door, inside. Walk in. A fault is fixed in its rule with a test. Note `docs/research/<date>-buildings-farms.md`; show the maintainer the pictures. Commit
  `docs: farms and single houses in the game`.

---

## Part E: villages and towns

### Task 16: Measure before building

Rows, heights beside streets and the group distance have not been tried (spec, section 7). This task may change numbers of Tasks 17 to 20.

- [ ] **Step 1:** `building-check groups <project>`: the sizes of all groups at 40, 45, 50, 55 and 60 m, the ten largest with place names. If one group at 55 m joins two places with different `place` names, propose the distance that parts them.
- [ ] **Step 2:** `building-check heights <project>`: for every main building of villages and towns within 40 m real of a small street, a house model of its size, set at its foot point at 2 to 10 m from the edge of the street as built: share with `Ok`, `Fixed`, `TooMuchEarth`, by street grade (0–5, 5–8, 8–10, 10–15, over 15 %), with the ground free of neighbours.
- [ ] **Step 3:** The same as pictures from above (SVG over the hillshade: streets, houses green or red) of Berchtesgaden town, Schönau and one village. Show them with the figures to the maintainer.
- [ ] **Step 4:** Note `docs/research/<date>-town-measurement.md`. If over 20 % of the houses beside streets up to 10 % grade get no height, stop and discuss 6.8 before Task 19. Commit `docs: group sizes and heights beside the streets`.

### Task 17: Street sides and the density limit

**Files:** create `buildings/sides.rs`, `buildings/choose.rs`; test `buildings_plan.rs`.

**Interfaces, produces:**

```rust
// sides.rs
pub struct SideId { pub stretch: String, pub left: bool }                 // Ord
pub struct Foot { pub side: SideId, pub along_m: f64, pub away_m: f64 /* real, wall to edge */ }
/// Main buildings and landmarks of villages and towns; None: the yard. Within 40 m real of the wall; corner: nearer road, then bigger, then lower way id.
pub fn feet(sites: &[Site], groups: &[Group], roles: &[Role], graph: &RoadGraph, scale: &Scale) -> Vec<Option<Foot>>;
// choose.rs
pub struct Candidate { pub site: usize, pub role: Role, pub outline_m2: f64 /* of the provisional model */, pub front_m: f64 /* its side along the road */, pub foot: Option<Foot> }
/// Square metres of map: real buildings at scaled places, each grown 25 m, joined, shrunk 15 m, less water. On a grid of 2 m.
pub fn built_up_m2(sites: &[Site], members: &[usize], water: WaterTest) -> f64;
pub fn choose(cands: &[Candidate], sites: &[Site], budget_m2: f64, side_len_m: &BTreeMap<SideId, f64>, min_gap_m: f64 /* 4 */) -> Vec<bool>;
/// Once, after the final sides: drops what a side cannot hold any more, then gives the free budget to dropped ones by the greatest cost of their loss.
pub fn settle(chosen: &mut [bool], cands: &[Candidate], sites: &[Site], budget_m2: f64, side_len_m: &BTreeMap<SideId, f64>, min_gap_m: f64);
```

- `built_up_m2`: two exact distance transforms on the group's grid (crate review: `distance-transform` style crates; else a small own Felzenszwalb one in `buildings/choose.rs`).
- `choose`, 6.4: landmarks and wanted all, counted against the budget; the rest of the budget 80 : 20. A main building may go only while a main building or landmark that is still in stands within 10 m (rectangles of the provisional models at scaled places). Side shares by real area; a side's cap is its length less gaps; what is over goes to the others in proportion, repeated until nothing is
  over. Yards count as one side per group. Next to go in a side: the smallest `sqrt(real area) × gap`, gap = the free length between its two neighbours when it is gone (at a row's end: to the end); ties: higher id. A side over its **length** thins even without crowding.
- Outbuildings: at most two per main building that stays, nearest first (25 m real), until 20 % is used.
- The order (a) to (d) of 6.3 is in `plan`: narrow blocks (Task 18), feet and `choose`, `service_roads`, feet again and `settle`.

- [ ] **Step 1: Failing tests:** `a_corner_house_belongs_to_the_nearer_road`; `the_dense_stretch_is_thinned_first`; `small_houses_do_not_all_go_for_a_big_one`; `nine_large_houses_far_apart_each_with_a_shed_lose_none`; `a_group_under_its_budget_loses_nothing`; `a_landmark_over_the_budget_stays`; `the_budget_is_80_to_20`; `three_sheds_of_one_house_are_two`;
  `a_side_holds_no_more_than_its_length`; `what_a_side_cannot_use_goes_to_the_others`; `built_up_ground_of_one_house` (100 m² square: 100/0.12 ± 5 %); `built_up_ground_leaves_out_the_lake`; `density_0_keeps_landmarks_only_where_crowded`; `settle_hands_out_the_rest_once`; `the_choice_does_not_depend_on_the_input_order`.
- [ ] **Step 2–5:** as before; commit `feat: how many buildings a town keeps`.

### Task 18: Blocks too narrow for houses

**Files:** create `buildings/network/narrow.rs`, modify `buildings/network.rs`, `buildings/network/served.rs`, `netclean/face.rs`, `buildings/plan.rs`; test `buildings_roads.rs`; `building-check sides` measures it.

**Interfaces, produces:** `pub fn narrow_blocks(graph: &RoadGraph, features: &[Feature], served: &Served, lots: &[LotArea], landmarks: &[SideId], exempt: &dyn Fn(&Stretch) -> bool, out: &mut RoadChanges) -> NarrowBlocks`, `pub const NARROW_M: f64 = 16.0`, `pub struct NarrowBlocks { blocks, narrow, taken, kept }` for the report. `netclean::face::free_radius_of` is the walk of one face generalized to a block of several.

- Blocks are the inner faces of the graph's drivable stretches (reuse `netclean::face`) that hold a centre of a village or town building. Width = twice `netclean::face::free_radius` (it takes the half widths off). Under 16 m: of the small stretches between this block and another inner block, without a landmark's foot, the least important goes
  (service, living street, residential, unclassified, tertiary; then shorter; then higher id), and the two blocks are one. Narrowest block first, ties by the lowest stretch id around it; again until none is left.
- **What the code decides** (the design's 6.6 says the same): a block is a face of the stretches `drivable` is true for; its width is in map metres with `built_width` (a small street is the 7 m family even where `small_street` is only a flag); a stretch goes only when the other side of it is another inner face, so the number of parts never grows; the classes come from `Served::class`; the reasons a street stays are `user`, `bridge`, `roundabout`, `main_road`, `lot` (from `exempt`), `landmark`, `changed`, `path`, `crossing` and `bridge_head` (from `service_roads`), and `outside` and `class`. The street paths form sets, paths that meet in a node hanging on one another; a set is held when one of its paths is one that no rule may cut (an aisle of a car park, a path at a lot or within its own width of one, at the edge of the map, with a point that is no number, or one the user holds — `fixed_path`, which `driveways` uses too), and a held set keeps every street it touches.
- Only the joined block is measured anew; the widths of the others are kept, and the faces are walked once. A block is the faces it has grown to and keeps whether a village or town building lies in any of them: a face without one is a block too, joined by another but never acting on its own, and a block joined twice is measured whole. The take-away moves whole blocks and never picks a street twice, so it ends. The example (108 villages and towns, 2989 stretches) takes 0.14 s.
- `plan` calls it first in `road_changes`, as 6.3 rule 4 (a) asks, but only when no member of a village or town is `NotYet`: today every one of them is, so the plan is as it was. Task 20 changes that one condition. The sides of the landmarks come from `feet` on the graph before the rule.
- A set of paths that is not held, that touches a street that went and no road that stays, goes wholly with it — a driveway hanging on a driveway too, not only a service one; `driveways` then keeps that word (`entry().or_insert`) instead of taking it back.

- [x] **Step 1: Failing tests:** `two_streets_14_m_apart_become_one`; `at_30_m_both_stay`; `the_service_road_goes_before_the_residential_one`; `a_main_road_and_a_landmarks_street_stay`; `a_street_the_user_holds_stays`; `a_dead_end_is_no_block`; `a_block_without_buildings_is_left_alone`; `a_street_with_a_car_park_aisle_stays`; `the_driveway_of_a_removed_street_goes`; `three_narrow_blocks_in_a_row_are_judged_again_after_each`; `the_houses_of_the_removed_street_belong_to_the_other` (with `feet`); `the_narrow_blocks_do_not_depend_on_the_input_order`; property test of Task 10 with this rule on. Fix round 1 added `an_empty_block_beside_a_narrow_one_widens_it`, `a_joined_block_that_is_joined_again_is_measured_whole`, `a_track_between_two_blocks_stays`, `a_street_of_class_main_stays`, `a_driveway_into_a_car_park_keeps_the_street`, `a_driveway_with_an_aisle_behind_it_keeps_the_street`, `the_driveways_on_a_driveway_go_with_it`, `a_set_of_driveways_that_joins_another_road_stays`, and the property test `the_narrow_blocks_are_done_when_the_blocks_are_joined` (random grids of 3 to 5 streets by 3 to 5, empty blocks, streets missing: no block grows, a second run takes nothing, the order of the ways does not matter).
- [x] **Step 2–5:** as before; commit `feat: one street where two leave no room for houses`.

### Task 19a: Rows of houses along a street (geometry)

**Files:** create `buildings/rows.rs`; test `buildings_rows.rs`. Done on `buildings-towns`; no height (19b) and no
wiring into `stage.rs` (Task 20), `BUILDINGS_ENABLED` stays off.

**Interfaces, as built:**

```rust
// rows.rs, exported from buildings.rs as the other modules are
pub struct RowItem { pub wish_m: f64, pub half_m: f64, pub worth: f64, pub row_house: bool }
/// The places nearest to the wishes (least squares) that keep the order and the gaps and stay in [from, to]; None when
/// they do not fit. `gaps[i]` is the least room between item i and i + 1.
pub fn places(items: &[RowItem], gaps: &[f64], from: f64, to: f64) -> Option<Vec<f64>>;
/// The side of a street as it was built: the centre line, its half width, whether it is a main road, which side, the
/// free parts, and the way from a place on the planned stretch to one on the front.
pub struct Front { /* ... */ }
pub fn front(side: &SideId, stretch: &Stretch, followers: &Followers, space: &Space) -> Option<Front>;
impl Front {
    pub fn half_m(&self) -> f64;
    pub fn main(&self) -> bool;
    pub fn left(&self) -> bool;
    pub fn parts(&self) -> &[(f64, f64)];
    pub fn length_m(&self) -> f64;
    pub fn away_min_m(&self) -> f64;
    pub fn foot(&self, along_m: f64) -> Option<f64>;
}
pub struct RowHouse<'a> { pub shape: &'a Shape, pub along_m: f64, pub away_m: f64, pub wall: Rect,
                          pub worth: f64, pub row_house: bool }
pub struct Stand { pub centre: Point, pub yaw: f64, pub rect: Rect, pub at_m: f64, pub away_m: f64 }
/// In the order of `houses`; why a house has no place where it has none.
pub fn row(houses: &[RowHouse], front: &Front, space: &Space) -> Vec<Result<Stand, NoStand>>;
pub enum NoStand { NotANumber, NoPart, PartFull, Curve, Taken(BTreeSet<Obstacle>) }
```

- **`places`** needs no iteration: subtract the sum of the half widths and gaps before each item from its wish, solve
  the isotonic regression of these values by pooling neighbours that are out of order (each pool at its mean), hold it to
  `[from + first half, to - rest]`, and add the sums again. A wish beyond a bound is that bound, and a pool is compared
  held, so that two pools the bounds keep apart are not pooled needlessly. Crate review (`pav_regression`,
  `sklears-isotonic`): both solve the unbounded variant only, so the 25 lines are ours; the commit message says why.
- **Carrying over**: the planned line is sampled every 2 m and carried to the built one with `Followers::course_near` and
  `built_beside`, search 40 m — the reach is a parameter now, the followers of vegetation and power keep their 25 m. A
  sample without a built line is a hole and ends the run before it; a sample that does not move on, as at a corner whose
  plans share the built point, is left out and the run goes on; a step forward across a gap starts a new one. Every run
  that goes on is kept, so a street built in two pieces has a part in each and none in the hole between them.
- **Front**: along each run in steps of 0.5 m a probe 0.5 m wide and 8 m deep, from the least distance to the road
  outwards, asked with `Space::conflicts`; every obstacle cuts it with its distance, and only a push of more than
  `LEFT_M` counts, so the rounding of a millimetre and the chord of a curve do not. Parts under 6 m are left out, and a
  main road is one whose family says so or whose line as built does.
- **Row**: `best_yaw` at the wished place with the road's direction as the wall's and the real sides along and across it;
  the yaw plus the road's direction is kept and that of the road at the foot is taken off again, so a house turns with
  the road and not against it. A house goes to the nearest part within 60 m of its wish — the reach of the farms —;
  an overfull part gives its least worth to the nearest part with room, else the house goes. The distance to the road is
  the real one, held between 2 and 10 m (3 and 10 at a main road) and evened out in two passes, unless the real ones
  differ by over 5 m. Two houses nearer to each other than their gap — a curve pulls a row together — are told apart by
  widening that pair's gap by what is missing (at least 0.25 m and a quarter of the gap); when the part is full even then, the lesser of the two
  goes. A rectangle in conflict is tried at other distances in steps of a metre, nearest to its own first, then dropped.
  The ground before its doors stays free of the row both ways, and no house has its middle across a road.
- The result does not depend on the order of the houses: they are worked in a canonical order (the wish, then the worth,
  the sizes, the real distance, the index), and only houses that agree in all of it tie by the index.

- [x] **Step 1: Failing tests:** `wishes_that_fit_are_kept`; `crowded_wishes_are_shared_evenly`;
  `the_row_stays_inside_its_part`; `row_houses_touch`; property `places_equals_brute_force` (up to 5 items, 0.25 m grid,
  a search by dynamic programming: cost never above the search's); property `order_and_gaps_hold`;
  `on_a_curve_nobody_overlaps` (inside and outside of a curve of 15 m radius); `a_church_cuts_the_front_in_two`;
  `a_crossing_road_cuts_the_front`; `a_road_moved_10_m_takes_its_row_along`; `a_road_moved_35_m_too`;
  `a_street_that_was_not_built_has_no_front`; `the_distances_are_evened_out`; `a_house_set_far_back_stays_back`;
  `at_a_main_road_3_m_stay_free`; `a_river_behind_the_house_brings_it_nearer`; `the_door_faces_the_street`;
  `an_overfull_part_loses_the_least_worth`; property `a_bent_street_keeps_its_row` (nobody overlaps, nobody in an
  obstruction, the order kept, the same result for a reversed input).
- [x] **Step 2–5:** as before; commit `feat: rows of houses along the streets`, then `building-check rows`.

### Task 19b: The houses of a street on the ground, and points of interest

**Files:** create `buildings/street.rs`; modify `rows.rs`, `face.rs` and `place.rs`; test `buildings_street.rs`. Done on
`buildings-towns`; no wiring into `stage.rs` (Task 20), `BUILDINGS_ENABLED` stays off.

What for: `row` gives places by geometry alone, and of the 996 houses beside the streets of Berchtesgaden 678 got one; 104
were in a full part and 57 had no part, and about 150 had a road, a lot or water behind them. The study: at one place with
one model the ground refuses 44 % of the houses beside streets, with 20 m along the street and other models 21 %. The
maintainer: spread rather than drop; an ordinary house may go when there is no room; a point of interest stays if at all
possible.

**Interfaces, as built:**

```rust
// street.rs, exported from buildings.rs as the other modules are
pub struct HouseWish { pub along_m: f64, pub away_m: f64, pub wall: Rect, pub worth: f64, pub row_house: bool }
pub struct SideHouse<'a> { pub house: HouseWish, pub model: &'a BuildingModel, pub max_move_m: f64 }
/// In the order of `houses`.
pub fn place_side<'a>(houses: &[SideHouse<'a>], front: &Front, space: &mut Space,
                      ground: &mut Ground<'_>, set: &ModelSet<'a>) -> Vec<Build<'a>>;
// rows.rs, split out of `row` so that the street places use them and nothing is copied
impl Front { pub fn moved(&self, along_m: f64) -> Option<Point>; }
// face.rs
pub const LANDMARK_FRONT_M: f64 = 10.0;
pub fn landmark_fronts(shape: &Shape, centre: Point, yaw: f64, road: Option<Point>, yard: Option<Point>) -> Vec<Rect>;
// place.rs
pub(super) struct Where { pub centre: Point, pub yaw: f64, pub max_move_m: f64, pub row_house: bool }
pub(super) fn take_seat(built: &Built<'_>, kept: &[Rect], at: &Where, space: &mut Space, ground: &mut Ground<'_>) -> Option<Seat>;
pub(super) fn take_room(shape: &Shape, at: &Where, seat: &Seat, kept: &[Rect], space: &mut Space, ground: &mut Ground<'_>);
```

- **`place_side`** takes `row` first, with the models the houses were chosen as, and seats those the ground takes where
  the row puts them, the more worth first, in the row's order of worth. The others go the more worth first on what those
  left: their foot place, or where the row would have put them, ±20 m along the front in 1 m steps, each with the
  distances to the road that `row` tries (their own first, 1 m apart, 2 or 3 to 10 m), ordered by the move along plus the
  change of the distance, ties to the earlier place. A place in a hole of the front or beyond its ends is none. The room
  is asked first (`in_the_way` against the space, which has the houses of this side in it) and the ground — the slow part
  — only for a place that is free; an answer for one model, place and turn is kept while nothing is taken.
- **The models that may stand in for it** (`stand_ins`) are tried next, turned with `best_yaw` as in `row`; when the
  ground refused the model the house was chosen as — not the room — the ones whose foundation reaches at least as deep as
  that model's come first, each half in the order of `stand_ins` (a stable sort). On a slope that is what decides.
- **Dropped** with `NoPlace::Ground` when a free place was refused by the ground, else with `NoPlace::Room`.
- **The result does not depend on the order of `houses`**: they are worked the more worth first, then by the wish, the
  model's path and the sizes, so only houses that agree in all of it tie by the index.
- **`Front::moved(along_m)`** is the built point less the planned one at that foot, read the way `Front::foot` reads the
  place, so that a caller can carry a landmark along with its road. The front keeps the planned points of its samples for
  it (one more `Vec<Point>`).
- **Ten metres before the main door**: `landmark_fronts` is `fronts` with the main entrance — the widest door of the
  ground floor, of equally wide ones the one that faces the road or the yard best — `LANDMARK_FRONT_M` deep. `take_seat`
  gives the space that for a landmark (`GroupItem::landmark`), two metres for everything else; plants, findings and the
  check keep their two metres, and it holds on farms.

- [x] **Step 1: Failing tests** (`tests/buildings_street.rs`): `a_house_on_good_ground_stands_where_the_row_puts_it`;
  `a_steep_spot_sends_it_along_the_street`; `nothing_within_20_m_drops_it_with_the_ground_as_the_reason`;
  `a_deeper_foundation_comes_first_on_a_slope`; `a_smaller_model_fits_before_the_river`;
  `a_full_part_still_takes_a_small_house_in_the_gap`; `no_house_stands_in_a_hole_of_the_front`; `row_houses_still_touch`;
  `the_landmark_stays_beside_the_moved_road`; `ten_metres_stay_free_before_a_church`; `a_palace_stands_beside_a_street`;
  property `houses_of_a_bent_street_keep_their_side_and_the_ground` (nobody overlaps, each on its side, each within 20 m
  of the row's place or its foot, every seat holds on the finished ground, the same result for a shuffled input).
- [x] **Step 2–5:** commit `feat: the houses of a street find ground, other places and other models`, then `feat: ten
  metres before the main door of a landmark`, then the tool: `building-check rows` places the landmarks of a group with
  `place_group` first and then the sides, main roads first, each front made anew on the space as it then is, and prints
  what stands and how, the reasons of what does not, the move along the street, the check and the time.

**Fix round 1 of the review** (commits `fix:` and `perf:`, the figures below with the tool of this round):

- **60 m along the street, from the foot**: a house is tried up to `REACH_M` from its foot — in steps of a metre up to
  20 m from the place the row found and of two beyond, the nearest first. `ALONG_M` is gone. Of the 948 houses 635 stand
  (612 of them had a place by the row in the room as it is), 102 go for the room and 204 for the ground.
- **One reach**: `LANDMARK_REACH_M` (40 m) is gone; landmarks, single buildings and farms all have `REACH_M` in
  `stage.rs`, the example and the design. That also ends the special case of a hotel in a village, which was given 40 m
  while its role there is a house again. 42 of the 48 points of interest stand and one of the 2 palaces: a landmark that has a place only as a smaller model takes it before the others are placed.
- **The points of interest of all groups come first** in the tool: the landmarks and the palaces of every group, groups
  in the order of their lowest id, then the sides of all groups.
- **The cache of the ground's answers is gone**: it held the model and the place but not the turn or the limit, so a
  second house of the same model at the same place got the answer of another one.
- **`Ground::seat` refuses early**: the ground that cannot change (the cells under the building that no zero can move)
  says `Fixed` before the mean and the pads are worked out; a unit test holds the early and the late answer against each
  other over random ground with held strips, value for value and reason for reason.
- **The places of one model are asked side by side** (`rayon`, `find_map_first`): the first place in order that takes
  the house stands, so the answer does not depend on the threads. Together with the early refusal the tool needs 5.3 s
  instead of 15 s, with the same houses standing and the same earth (408 pads, 3.97 m the worst).
- **The orders of the row and of the street compare every field** of a house — the distance to the road, the wall of the
  real building, `row_house` and the limit — so that only two houses that agree in all of it tie on their index.
- **The check of the tool includes the landmarks and the palaces with all their parts**, counts an overlap only beyond
  the sliver the room leaves itself (`LEFT_M`), and the table of the ten places has a pair of columns for the houses and
  one for the points of interest.

### Task 20a: The plan chooses in villages and towns

**Files:** modify `buildings/plan.rs`, `choose.rs`, `sides.rs`, `findings.rs`, `report.rs`, `stage.rs` (one constant),
`buildings.rs`; test `buildings_plan.rs`, `buildings_stage.rs`, `buildings_report.rs`, `buildings_findings.rs`,
`naves-export/tests/buildings.rs`; the example `building-check`; the GUI's list of what is not placed. Done on
`buildings-towns`; `BUILDINGS_ENABLED` stays off, and `stage::place` spreads a village or a town with `place_group` as it
does a farm until 20b.

**Interfaces, as built:**

```rust
// plan.rs
pub struct BuildingPlan<'a> {
    // ... chosen, groups, changes, dropped, roles, categories as before ...
    /// The side of the street each site belongs to as the plan leaves the roads, in the order of the sites (6.7).
    pub feet: Vec<Option<Foot>>,
    /// How long each side of every stretch is as the plan leaves them, in map metres (6.4, rule 5).
    pub side_len_m: BTreeMap<SideId, f64>,
    /// How many buildings of the villages and towns came back after the roads had changed (6.4, rule 8).
    pub raised: usize,
    /// How many sites vary gave another model (6.5, rule 5).
    pub varied: usize,
}
// choose.rs
pub const GAP_M: f64 = 4.0;
pub fn front_m(rect: &Rect) -> f64;
/// The free length of the sides and the free budget of one group, as vary asks them; what a model takes is booked.
pub struct Account<'a> { /* ... */ }
impl<'a> Account<'a> {
    pub fn new(cands: &'a [Candidate], keeps: &'a [bool], side_len_m: &BTreeMap<SideId, f64>, budget_m2: f64) -> Self;
    pub fn holds(&mut self, site: usize, other: &BuildingModel) -> bool;
}
// sides.rs
pub fn side_lengths(graph: &RoadGraph) -> BTreeMap<SideId, f64>;
```

- The order of design 6.3 rule 4, as built: (a) `narrow_blocks`, now always; (b) `feet` on the graph as (a) leaves it,
  `side_lengths`, then `choose` and `settle` per village and town with `budget = density * built_up_m2(sites, members, &|_| false)`;
  (c) `farm_roads`, `driveways`, `service_roads`, with what (b) keeps; (d) `feet` and `side_lengths` on the graph after
  all changes, then `settle` once per group — what it brings back changes no road any more — and `vary` last, its `fits`
  an `Account` per village and town and `true` for singles and farms.
- **The candidates** are as `wanted_of` of the tool made them, but complete: a palace counts with the rectangle of all its
  parts (`whole`); a building the user wants back has `wanted: true` and is a landmark; one the user deleted is no
  candidate; one the user put has `built` from the catalogue where the edit names a model of it, `foot: None` (it is no
  part of a row) and counts against the budget with the outline of that model, or a `FOREIGN_SIDE_M` square when it names
  none; one without a model stays `NoModel`.
- `DropReason::NotYet` is gone from core, export and the GUI: who is not chosen is `Density`, and
  `dropped_buildings` of the report lists every building that was left out, with its reason.
- [x] **Step 1: Failing tests:** `a_town_keeps_to_its_density` (a synthetic grid town at 1:2); `a_village_under_its_budget_loses_nothing`; `a_narrow_block_goes_before_the_choice`; `a_service_road_of_dropped_houses_goes`; `a_driveway_of_a_dropped_house_goes`; `settle_gives_back_what_a_changed_side_frees`; `a_wanted_house_comes_back`; `a_deleted_house_leaves_its_budget_to_the_others`; `a_put_house_counts_against_the_budget`; `variety_never_overfills_a_side_or_the_budget`; `a_street_that_changes_moves_no_group_out_of_reach`; `every_side_of_a_stretch_is_as_long_as_it`; the property test `the_plan_does_not_depend_on_the_order_of_the_sites`. The tests that pinned `NotYet` say what holds now: `the_buildings_of_a_village_are_chosen` (was `villages_and_towns_are_not_yet_and_keep_their_roads`), `a_wanted_building_in_a_village_is_placed`, `each_farmyard_of_a_town_has_its_dwelling`, the reasons of `buildings_report.rs` and of the GUI's `not_placed`.
- [x] **Step 2–5:** the tool: `building-check sides` and `rows` take the choice, the feet and the models from `plan`
  (`wanted_of` and `RowChoice` gone); `sides` prints by kind of group what is read, chosen and left out, the landmarks,
  the covered share at the median and for the largest town, the changes of the roads by rule, how many buildings `settle`
  chose back, how many sites `vary` gave another model, and the time of the plan. Commit `feat: the plan chooses in
  villages and towns`.

### Task 20b: Yards, and the town as a whole — as built

**Files:** `buildings/stage.rs`, `place.rs`, `street.rs`, `buildings.rs`, `naves-export/src/building_stage.rs`,
`naves-export/examples/building-check.rs`; tests `naves-core/tests/buildings_stage.rs`,
`naves-export/tests/buildings.rs`; docs 6.7 and the manual.

- [`place`] takes the road graph after the plan's changes and the `Followers` of the ways as built (`PlaceInput::graph`
  and `PlaceInput::followers`), and the scale, for the one distance the rules give in real metres. The build gives the
  graph as `apply(prepared.graph(), plan.changes)` — the one `BuildingPlan::feet` is named by — and the followers from the
  surroundings as built.
- The buildings of every group are read first (`group_plan`), so that the **points of interest of all villages and towns**
  are placed before the first house of any group: one `place_group` per group, each wish moved with its road
  (`Front::moved` at its foot). Then the groups in the order of their lowest id: a single and a farm with `place_group` as
  before, a village and a town in three steps — the sides of the streets (`place_side`, main roads first and then by
  `SideId`, each front made anew on the room as it then is), the yard (`place_group` with `REACH_M` for the main
  buildings without a side or whose side has no front), and the outbuildings (one `place_group`, `YARD_REACH_M` = 15 m).
- `GroupItem::behind` is the half-plane of an outbuilding: no corner of it nearer to the road than the front wall of its
  main building, the wall of it that looks most towards its road. `keeps_behind` holds it in every place the placing takes, pushed, ringed or with a stand-in.
- An outbuilding belongs to the nearest main building of its group that stands, centre to centre at the scaled places,
  ties by id, within 40 real metres. Its wish is behind its back wall at the space's 4 m, as far sideways as it really
  stands and held to the width of that building, its walls along its walls; `best_yaw` decides which way its door looks,
  the way to its main building counting as the yard. An outbuilding that finds no place, or whose main building does not
  stand, is dropped and not tried again over the map.
- The last resort over all groups stays one pass for everything but the outbuildings; a house of a side that found no
  place goes there too, with its wish at its place moved with the road. `moved_m` counts from that wish.
- `BuildingsBuilt` gains `saved` (how many buildings stand only because of the last resort) and `took_s` (`StepTimes`,
  the time of each step), so the tool reads its figures from it instead of placing the map a second time.
- `building-check place` prints the figures of the village run as well (by the part each building plays, the palaces, the
  ten largest places, the doors blocked, the saved ones, the times of the steps); `building-check rows` is the same run.
  `place_marks`, `place_sides`, `place_one_side`, `landmark_move`, `Wanted`, `Mark`, `RowFigures`, `PlaceRow`,
  `print_rows`, `check_stood` and `StoodHouse` are gone.
- Tests, in `buildings_stage.rs`: `a_village_of_30_is_two_rows_and_yards`, `a_shed_stands_behind_its_house`,
  `a_shed_without_a_standing_house_is_dropped`, `a_shed_never_stands_before_the_front_line`,
  `a_church_of_a_later_group_keeps_its_ground`, `a_landmark_moves_with_its_road`,
  `a_house_without_a_street_stands_in_the_yard`,
  `at_1_to_1_and_1_to_3_the_same_code_places_a_town_without_overlap`, `a_car_park_in_town_keeps_its_surface`,
  `farms_and_singles_stand_as_before` (the values of the code before it), `the_order_of_the_sites_counts_for_nothing`
  (property). In `naves-export/tests/buildings.rs`: `a_town_builds_twice_the_same` (1 and 8 threads) and
  `every_placed_outline_is_free`, on a test map that now has a town of 62 buildings.
- Manual `buildings.md`: the row of villages and towns, a section of rows, yards and outbuildings, and why a town keeps a
  smaller share of its houses than a village. `BUILDINGS_ENABLED` stays off; no changelog line, as the switch is off.

### Task 21a: Placing the buildings in 20 seconds or less — as built

**Files:** `buildings/place.rs`, `spread.rs`, `stage.rs`; test `naves-core/tests/buildings_place.rs`. No rule and no
constant changes, so design 6.7 is as it was; `BUILDINGS_ENABLED` stays off.

What for: Task 21's Step 1 asks for the stage in 20 s or less, and `stage::place` took 42 to 51 s on the example.

- **Ask nothing twice.** `find_place` asks every place of a building once for its own side of the roads
  (`Cross::NoRoad`) and then once more across them (`Cross::SmallRoads`), and nothing is taken between the two, so a
  place the ground refused the first time is refused the second time too. `Asked` (a `BTreeMap` under a `Mutex`) keeps
  what the ground said of a place and whether it keeps the half-plane of an outbuilding; `round` keeps its answers for
  one round the same way, instead of in the `RefCell` it had.
- **Ask side by side.** `spread::first_of` is the first of a list of places, in their order, where the question is
  answered yes, asked with `rayon`'s `find_map_first` ("the sequentially first, the attempts to the right of it are
  stopped"); `settle`, `again`, `pull_back` and `nearest` use it, and `nearest` asks its wish first, as the place that
  stands most often. The buildings themselves stay one after the other, no pool of its own, the caller's is used; the
  answer does not depend on how many threads ask, which `the_places_do_not_depend_on_the_threads` (a pool of one
  against a pool of eight) holds. `stands` is `&(dyn Fn(usize, Point) -> bool + Sync)` in `spread` and `nearest`; the
  two tests that counted their calls in a `Cell` count in an `AtomicUsize` now, their assertions unchanged; the cliff
  asks in a pool of one thread, as the number of places asked after the first good one depends on the threads.
- **Cheap questions first.** In `find_place` the half-plane of an outbuilding is asked before the ground, which is the
  dear question. No early refusal in `Ground::seat` beyond `sealed_range` was found that does not change the answer: a
  refusal only the pads can see cannot be known earlier without a necessary condition on the zero, and the two bounds a
  cheap pass gives are supersets of what the pads then intersect.
- **The nearest road in a tree.** `stage::RoadNear` holds the pieces of all road runs once, in the order of
  the map, with an `rstar` tree over their boxes, and `place` builds it once and hands it to `wished_at`,
  `group_plan`, `outbuilding_item` and `as_standing`: 9 376 questions of 250 µs became 0.1 s in all. The pieces that
  may be the nearest one are walked in the order of the map with the same strict `<`, so the answer is the same to the
  bit. It replaces `way_to_road`.
- The result is unchanged field by field: a dump of every placed building (id, slot, model, position, yaw, zero,
  moved, gap, step, height, outline, fronts), of every dropped one with its reason, of `saved` and of a hash of the
  heights, 27 848 lines, is byte for byte equal after each step and between one and eight threads.

As built: `place` 50.6 s → **16.1 s** on four cores (the points of interest 0.26, the singles and farms 6.50, the
sides 4.59, the yards 0.19, the outbuildings 0.17, the last resort 4.27), 18.6 s with eight threads, 54.2 s with one.
Task 21's Step 1 may now judge the time.

### Task 21: The town of Berchtesgaden

- [x] **Step 1:** `building-check judge <project>` prints the figures of section 8 of the spec: overlaps; farms and hamlets kept (≥ 80 %); landmarks placed (at least 65 % of the landmarks read: the study counted 116, the reader 162, as it also knows hotels and huts by `tourism` and named huts); towns with 14 to 17 % covered ground (≥ half); main buildings within 25 m of a small street in villages and towns square to it within 10° (≥ 80 %) and not with their back to it (≥ 90 %); and the time of the stage (≤ 20 s).
- [ ] **Step 2:** Build at 1:2 and 2048, run it. A figure that misses is worked on in the rule it comes from, with a test. Also run 1:1 and 1:3 (plan and place only): no overlap, no finding `building_check`.
  Run; the misses are reported in `docs/research/2026-12-29-buildings-towns.md` and wait for the maintainer, as a rule
  is not changed to make a figure look better.
- [x] **Step 3:** Pictures from above of the town, Schönau, Bischofswiesen and two villages: streets, houses with their entrances, dropped ones as outlines by reason. Show the maintainer. Note `docs/research/<date>-buildings-towns.md`; commit `docs: the first towns`.

As built (Task 21b, `building-check judge`): the tool builds the map once without the buildings, plans and places as
`place` does, and prints one table of figure, value, goal and `ok`/`MISSES`, one line for every town and every village
with its name, buildings read, chosen, standing and the share of its built-up ground that the chosen and the standing
outlines cover, the split of every figure that misses (dropped by reason, moved by median and 90 %, standing by the part
that placed it, and for the houses beside a street also the distance bands and the street of their own foot), the
pictures from above in SVG and PNG (`--pictures <dir>`): the roads, water, rail and lots as built with their width, the
houses filled by the part that placed them with a mark across every entrance, the buildings the choice left out as
outlines in the colour of the reason and those it never took light and thin, Okabe and Ito's colours, a legend, a scale
bar and north. No rule, no constant and no library behaviour changed.

At 1:2 on the example: no fault, no overlap, no finding `building_check`; farms and hamlets 87 % (goal 80),
landmarks 82 % (65), not with the back to the street 94 % (90), `place` 15.2 s (16.2 and 16.7 s in two other runs; the
brief allows 20). It misses on the towns' ground
(3 of 19 within 14 to 17 %, because half of what the choice keeps does not stand) and on the houses square to a small
street (52 % against 80 %: the nearest small street is not always the house's own, and the houses the rows do not place
keep their real direction — square to the stretch of their own foot it is 62 %). 1:1 and 1:3: no fault, no overlap, no
finding `building_check` at either scale; the squares miss at 1:1 too (77 %). The 1:3 run needed an OpenStreetMap copy
of its own, as the example's covers only the 1:2 area. Bischofswiesen is 100 m outside the example's northern edge and
has no picture. See `docs/research/2026-12-29-buildings-towns.md`.

### Task 21c: fewer streets in a village or a town at a scale under 1:1 — as built

- [x] **Step 1:** rule 6 of design 6.6, in `buildings/network/apart.rs` and the pass of rule 5 in `narrow.rs` it reuses with its own width: the streets too close
  (`STREET_APART_M`), the landmark that keeps its street only while no other street is near (`LANDMARK_REACH_M`), the dead ends no chosen building needs
  (`dead_ends`) and the paths beside a road or another path (`apart_paths`, `PATH_APART_M` and `PATH_SHARE`). Only under 1:1; `BUILDINGS_ENABLED` and
  `SMALL_STREETS_ENABLED` stay false.
- [x] **Step 2:** `building-check judge` prints, for every village and town, the metres of street and of path per hectare of its built-up ground three times: as
  the map has them, as the rules of 6.6 leave them, and as reality has them (real metres of the real network per real hectare). The value of `STREET_APART_M`
  comes from that comparison: 30 m, see `docs/research/2026-12-29-buildings-towns.md`.
- [x] **Step 3:** the tests of rule 6 in `crates/naves-core/tests/buildings_roads.rs`, red first against the rules switched off, and a property test over random
  towns at 1:2: the connected parts of the network never grow, the order of the ways does not matter, and a second run of rule 6 changes nothing.

As built: the pass of rule 5 is `narrow::take_closer`, with the width, the rule's name and the faces that act as parameters, so rule 6.1 is rule 5 with 30 m and
every block acting; the landmark's protection became a set of stretches the caller tells it, which rule 5 fills with all of them and rule 6 with the lonely ones.
`StreetClass::Path` is new: it is the class of a footpath, so that rule 6.4 tells a footpath of OpenStreetMap from a way the user holds, which `street_classes`
gives no class. The changes carry three names of their own in the report: `street_apart`, `dead_end` and `path_apart` — rule 6.2 is no change of its own, it is
the street of rule 6.1 the landmark no longer keeps.

What the three widths of step 2 measured, `docs/research/2026-12-29-buildings-towns.md` section 7: at 24 and 30 map metres rule 6 takes 2.9 % of the street metres
of the towns and 4.9 % of the villages', and 14.8 % and 17.2 % of the path metres; at 40 m the towns do not change and Berchtesgaden loses 0.4 % more of its
streets for two standing houses fewer. 30 m is committed — it takes as much as 24 and 40 within a metre per hectare and loses no house that 24 keeps. What the
brief wanted, a town at about reality's figure, is not reached by any of the three: rule 6.1 is rule 5 with a wider block, the lots and the blocks wider than
40 m keep the rest, and reaching reality at 1:2 means halving the street length, which is another rule than "remove what is too close".

Rule 6.1 (`street_apart`) is replaced by Task 21f; the dead ends and the paths beside something stay.

### Task 21f: the streets and the houses of a scaled town are one decision — as built

- [x] **Step 1:** why streets hung loose, houses lay on streets and places were uneven in Task 21e: `docs/research/2026-12-30-town-street-net.md`, section 6. The tool measured a plan on a map built with every
  road; it builds the map with the plan's roads now (`generate_changed`), and checks the roads **as built** for loose streets and for buildings over a road.
- [x] **Step 2:** design 6.4 and 6.6 rule 6, only under 1:1, `BUILDINGS_ENABLED` and `SMALL_STREETS_ENABLED` stay false. `buildings/network/net.rs`: `street_net(&NetInput, &mut RoadChanges) -> StreetNet`, the net
  of every village and town (`RoadRule::StreetNet`, in the report `street_net`); `apart.rs`: `few_paths`; `plan.rs`: the net first, `narrow_blocks` on the roads it leaves, the sides of the streets that stay
  (`feet_within`), no candidate without one, `BuildingPlan::reserve` and `streets`; `stage.rs`: the reserve fills the ground of houses that found no place.
- [x] **Step 3:** tests red first: `tests/buildings_street_net.rs` (two property tests over torn towns: what stays leads to the main road, the order of the input does not matter; five shapes of a place at
  1:3, 1:2, 1:1.5 and 1:1.25), `tests/buildings_plan.rs`, `tests/buildings_roads.rs`, `tests/buildings_stage.rs`.
- [x] **Step 4:** `judge` prints the spread of the street metres over all places, what alone is too much in a place over 1.25 times, loose streets and buildings over a road as built, ordinary houses in a yard, and
  the reserve; `--place <name>` names the places to draw.

- [x] **Step 5:** general, not the example's: no names, places or ids in the code; the shapes of step 3; plans of a second region (the foreland at Traunstein, 357 places) and of the example at 1:3, 1:1.5
  and 1:1, where nothing changes; every tried constant a quarter smaller and larger on both regions. Found that way and repaired: an isolated track or aisle at the edge of a place (`Town::nowhere`), a
  bridge whose only street went (`Net::drop_empty_decks`), and four constants without an effect, which are out.

Open, for the maintainer: 59 of the example's 89 villages get no street for their houses, because at 1:2 their through road alone is more than 1.15 times reality (note, section 6.3).

Replaced and gone: `apart_streets` (`STREET_APART_M`) with the landmark's second reach, the widened `take_closer`, and the study of Task 21e (`grown.rs`, `building-check street-net`).

---

## Part F: switched on

### Task 22: Game check and the switch

- [ ] **Step 1:** Full build with buildings and small streets on, navmesh, server, headless client. Sites: a town street with row houses, the church, the main road through the town, a village street on a slope, a farm, a steep site, a mountain hut, a school. Per site: along the street, a front door, inside, the back.
- [ ] **Step 2:** Drive through the town with a truck, main road and two small streets: no wall touched. Walk into ten houses.
- [ ] **Step 3:** Frame rate and server frame time in the middle of the town against Zielona Góra or Topolin on Livonia, on a quiet machine. Under two thirds of it: tell the maintainer before switching on.
- [ ] **Step 4:** Results note with the figures of Task 21. The maintainer decides, together with what else waits. If yes: both constants `true`, goldens renewed in the same commit, `CHANGELOG.md`, manual without "switched off"; commit `feat: buildings on the map`.

## Spec coverage

| Spec | Tasks |
|---|---|
| 6.1 steps and switches | 7, 14 |
| 6.2 catalogue | 3 to 6; export of addons and loot 1 |
| 6.3 reading, groups, roles, sides | 8, 17 |
| 6.4 who stays | 17 |
| 6.5 models | 9 |
| 6.6 roads | 7 (rule 1), 10 (2 to 4, lots), 18 (5) |
| 6.7 placing, facing | 12, 19, 20 |
| 6.8 ground | 11, 14 |
| 6.9 other parts | 1, 13, 14, 15 |
| 6.10 settings, report, manual | 8, 14, 20 |
| 7 order; 8 testing and judging | 2, 15, 16, 21, 22 |
