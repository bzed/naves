<!--
SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
SPDX-License-Identifier: AGPL-3.0-or-later
-->

# Rivers, Streams and Lakes Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Rivers and streams get carved beds whose water surface never rises downstream, with vanilla water pieces
laid the way Chernarus' west river is built; lakes get flat water over a swim-deep bed that does not leak; roads and
rails cross water on bridges, culverts or fords. All behind `WATER_ENABLED`, off until a game check.

**Architecture:** Water does not enter the road graph's height solve as unknowns: a new module
`naves_core::water` builds a directed flow network from the OSM waterways and water areas, solves the water levels
first (isotonic fit per tree, steps at OSM waterfalls/weirs) and hands them to the road/rail solve as fixed
constraints (design 5.1). **Changed 2026-12-14 for the corridor design:** a waterway drawn as a line is a member of
the corridor step and may be moved sideways by it, so the flow network is built **before** the corridor step and
takes the moved lines back, and the levels, beds and pieces are made on the moved lines. A level is fixed in the
height solve; a line is not fixed before its level is solved. Every channel is dug: its bed is lowered into the
terrain with banks, or built with banks where the level stands above the ground; water is never draped on the
ground. Lakes and rivers drawn as areas do not move. Water pieces are fitted with the road beam search using `FitRules` from the railway plan.
Outputs (bed, surface profile, width) stay in a form a later generated-mesh writer (W2) can take.

**Tech Stack:** Rust 1.99; `naves-core` (`features`, `osmkind`, `osm::LandPolygon`, `roadfit::FitRules`, `conform`,
`profile`, `bridgekind`, `dips`, `validate`), `naves-export` (`catalog_read`, `generate`), `proptest`.

**Spec:** `docs/superpowers/specs/2026-11-28-rail-and-water-design.md` (sections 4.2, 5.1, 5.4–5.10) and
`docs/superpowers/specs/2026-12-13-rail-road-corridor-design.md` (sections 4.1, 4.3, 4.4, 6, 7, 8); where the two
disagree, the corridor design wins.

**Depends on:** the railway plan (done, branch `railways`, PR #60) and the corridor plan
(`docs/superpowers/plans/2026-12-13-rail-road-corridor.md`). **Order, decided by the maintainer on 2026-12-14:**

1. The open pull requests are finished (railways #60, overlay ends #59).
2. The corridor plan's Tasks 1 to 16 (performance, railways on, the corridor for roads and rails).
3. **This plan, Tasks 1 to 8.** Task 2 needs the corridor plan's Task 6 (`corridor::WaterClass`, `corridor::Channel`,
   `corridor::Obstacle`); Tasks 3 to 5 and 7 need its Task 11 (the corridor step in the build, which moves lines).
4. The corridor plan's Tasks 17 to 20 (water members in the solve, culverts and bridges on moved water, banks beside
   roads and tracks, the measure). They consume this plan's `FlowNetwork`, `FlowNetwork::with_lines`, `Levels` and
   `Levels::bank_top`.
5. This plan's Task 9 together with the corridor plan's Task 21 (one game check for both).

What this plan does **not** do, because the corridor plan does: decide who gives way, move a line, keep a road or a
track off a bank (`road_water_conflict`, `rail_water_conflict`, `corridor_exception`), and the slope between a bank
and a road or a track.

## Global Constraints

- AGENTS.md in full; synthetic water pieces only; real catalogs in `#[ignore = "needs DayZ"]` tests. `make fastcheck`
  before every commit, never `make check` locally. Builds and map runs with `NAVES_THREADS=4`; every cargo, make and map
  command under the scope of the corridor plan's Global Constraints (`CARGO_BUILD_JOBS=4`, `nice -n 19 ionice -c3`,
  `systemd-run --user --scope -p CPUQuota=400% …`); parallel work only in
  the build's pool, with the same bytes for any thread count; results that are cached per reach are keyed by
  everything they read (corridor plan Tasks 3 and 4).
- **One model, not two.** `WaterClass` is `corridor::WaterClass` and a reach's cross-section is `corridor::Channel`
  (`Channel::of(class, width)`: river bed 15 m or its `width`, depth 2.0, bank 1:1.5; stream 3 m, 0.6, 1:1; creek
  1.5 m, 0.4, 1:1). This plan defines no second class enum and no widths, depths or bank slopes of its own. A lake, a
  pond and a river area become `corridor::Obstacle`s.
- **Lines can move.** Nothing in this plan keeps the position of a line waterway from OpenStreetMap beyond the flow
  network: levels, beds, pieces and crossings take a reach's points from the network they are given.
- **Channels are always dug.** Along its whole length a reach's terrain is shaped to its channel: bed at
  `surface − depth` across the bed width, banks at the class's slope up to the bank top (`surface + 0.3 m`), and from
  there to the ground as it is. Where the level stands above the ground the banks are built up; where it stands
  below, the channel is cut. No reach is left as pieces laid on unshaped ground.
- Units: map metres at game size for widths, depths, clearances; real metres only where marked.
- `WATER_ENABLED: bool = false` in `naves-core/src/water.rs`, through `Stages::water`; a build with the switch off is
  byte-identical to the build before this plan's code, on this branch where rails and the corridor step are on (test
  `with_water_off_the_build_is_unchanged`), not to `main`.
- Classes exactly as design 5.4; the figures are `corridor::Channel`'s (above; the river's depth 2.0 is
  `SWIM_DEPTH_M` 1.5 + 0.5; a river with an area takes its width from the area and does not move). Max pitch per piece: `river_24` 1.5°, `stream_14` 2.2°. Creek `_water`
  pieces only where bed grade < 2 % over > 20 m. Lake level = median DEM along the outline; shores 1:5 for the first
  5 m; a plane that would move ground > 1 m outside the outline is split into smaller planes. Culvert gap 2 m from the
  road edge; ford bed raised to 0.5 m depth under the road width; clearance above the water surface 2 m.
- Livonia's per-map water models (`enoch_river_*`, `enoch_<lake>_*`) are not used; every generic water model of the
  install is (`DZ\water` and the DLC water PBOs).
- Stable ids `water/<feature>/<slot>`; seeded choices (streambed variants, stones).
- Each task adds to `validate::Rule` the ids it emits (with their manual entry in `troubleshooting.md`) **and to
  `Rule::is_build_only`**: the water rules come from a build stage, and `crates/naves/tests/mcp.rs` rejects a rule
  that is neither listed for the MCP tool nor marked build-only. The number of `Rule::ALL` entries is read from the
  code, not from a text. Task 8 adds the rest.
- New rules: `waterway_uphill`, `waterway_reversed`, `waterway_tunnel_omitted`, `river_wider_than_pieces`,
  `water_leak`, `lake_too_shallow`, `water_clearance`; `road_over_water` and `road_in_water` now judged against the
  carved beds and lakes.

## Review Focus

1. **An OSM waterway loop or a braided river** (two branches that split and rejoin): expected the flow network stays a
   DAG by cutting at the branch whose direction fights the terrain, and levels are still monotone on both branches.
   Task 3 test `a_braided_river_gets_monotone_levels_on_both_branches`.
2. **A waterway that starts and ends in the same lake** (a mill race) or flows out of a lake whose outline is cut by
   the map edge: expected the lake level holds at both ends, no panic on the clipped outline. Task 4 test
   `a_mill_race_from_and_to_one_lake_keeps_the_lake_level` and `a_lake_cut_by_the_map_edge_has_a_level`.
3. **A lake whose outline has a hole (an island)**: expected planes cover the water only; the island stays dry and is
   not reported as a leak. Task 6 test `an_island_stays_dry`.
4. **A stream with `width=0.5` or `width=abc`**: expected the class default; a width under the scale limit of
   `stream_14` gets streambeds. Task 2 test `odd_widths_fall_back_to_the_class_default`.
5. **A road along a river bank whose ground the bed takes**: expected the corridor step has moved the road or the
   stream so that the bed takes no road; with the corridor step off or the road held, the road keeps its ground or
   `road_in_water` is reported, never a silent road in water. Task 5 test
   `a_road_on_the_bank_keeps_its_ground_or_is_reported`.

---

## File Structure

| File | Responsibility |
|---|---|
| `crates/naves-core/src/catalog/water.rs` | water piece classification (rivers, streams, streambeds, stones, planes) |
| `crates/naves-export/src/catalog_read.rs` | read `water.pbo`, `water_bliss.pbo` and the DLC water PBOs |
| `crates/naves-core/src/water.rs` | switch, constants, public API |
| `crates/naves-core/src/water/network.rs` | flow graph from waterways and water areas |
| `crates/naves-core/src/water/levels.rs` | isotonic water levels, steps, joins, lake levels |
| `crates/naves-core/src/water/beds.rs` | carved beds, banks, lake beds, shores |
| `crates/naves-core/src/water/pieces.rs` | surface pieces, streambeds, stones, lake planes |
| `crates/naves-core/src/water/crossings.rs` | bridges, culverts, fords against roads and rails |
| `crates/naves-core/tests/water.rs` | integration and property tests |

---

### Task 1: In-game spike for water pieces (manual, gates Tasks 5 and 6)

- [ ] **Step 1:** Synthetic test project (2 km, flat with a carved 2 m trench): a `river_24_24` and a `stream_14_24`
  pitched 1.5°; `stream_14` scaled across to 0.63, 0.5 and 0.4; a streambed `_water` variant; four `lake_50x50`
  planes, one rotated 30°, one scaled 0.5, two overlapping by 10 m.
- [ ] **Step 2:** `tools/ingame-check` photos; a player walking into the river and the lake (swims at which depth?),
  into the stream (wades?).
- [ ] **Step 3:** Add to `docs/formats/rail-water-objects.md`: swim depth, lowest working stream scale, what `_water`
  shows, whether planes rotate/scale and overlaps render. Commit `docs: water pieces checked in game`.

### Task 2: Water pieces and waterway features

**Files:**
- Create `crates/naves-core/src/catalog/water.rs`; Modify `crates/naves-core/src/catalog.rs`,
  `crates/naves-export/src/catalog_read.rs`, `crates/naves-core/src/features.rs`, `crates/naves-core/src/osm.rs`
- Create `crates/naves-core/src/water.rs` (switch, constants); Modify `crates/naves-export/src/generate.rs` (`Stages::water`)
- Test: `crates/naves-core/tests/water.rs`, `crates/naves-export/tests/catalog_read.rs`

**Interfaces:**
- Consumes: `corridor::{WaterClass, Channel, Obstacle}` (corridor plan Task 6). `WaterClass` derives `Ord` and `Hash`
  there (and serde if `FeatureKind` has it): `FeatureKind::Waterway` keeps it and Task 5's `narrow` map is keyed by it.
  `features::WaterLine` carries the way id and `intermittent` (corridor plan Task 7); its `width_m` stays the raw
  `Option<f64>`, never `width()`'s defaults.
- Produces: `enum WaterPart { River, Stream, Streambed { ground: BedGround, shape: BedShape, water: bool }, Stones,
  Plane { size_m: f64 } }`, `pub struct WaterPiece { pub model: String, pub part: WaterPart, pub length_m: f64,
  pub angle_deg: f64, pub width_m: f64, pub ports: Vec<Pose> }`, `PieceCatalog::water(&self) -> &[WaterPiece]`.
  `FeatureKind::Waterway { class: corridor::WaterClass, width_m: Option<f64>, culvert: bool,
  tunnel: bool, intermittent: bool }`; `FeatureKind::WaterPoint { kind: WaterStep /* Waterfall | Weir | Dam |
  LockGate | Ford */, height_m: Option<f64> }`; water areas keep `osm::LandPolygon` with `intermittent` and
  `river_area: bool` (`water=river`).

- [ ] **Step 1: failing tests**: `waterway_tags_make_classes` (river, canal → River; stream → Stream; stream +
  intermittent / seasonal, ditch, drain → Creek; any waterway inside a `water=river` area → River),
  `odd_widths_fall_back_to_the_class_default`, `water_names_classify` (table from the spike doc, Livonia `enoch_*`
  ignored), `with_water_off_the_build_is_unchanged`.
- [ ] **Step 2–4:** FAIL → implement → PASS.
- [ ] **Step 5:** Commit `feat: water pieces and waterway features behind a switch`.

### Task 3: The flow network

**Files:** Create `crates/naves-core/src/water/network.rs`; Test `crates/naves-core/tests/water.rs`

**Interfaces:**
- Produces: `pub struct FlowNetwork { pub reaches: Vec<Reach>, pub lakes: Vec<Lake>, pub confluences: Vec<Confluence> }`,
  `pub struct Reach { pub id: String, pub class: corridor::WaterClass, pub points: Vec<(f64, f64)>,
  pub channel: corridor::Channel, pub nodes: [i64; 2], pub in_area: bool /* inside a river area: it does not move */,
  pub downstream: Option<NodeRef>, pub steps: Vec<(f64 /* along */, WaterStep, Option<f64>)>,
  pub culverts: Vec<(f64, f64)> }`, `pub fn flow_network(features: &[Feature], areas: &[LandPolygon], base: &Heightmap)
  -> (FlowNetwork, Vec<Violation>)`. OSM way direction = flow; a reach whose whole length rises in the terrain by more
  than its fall is reversed with `waterway_reversed`; a cycle is cut at the reach that fights the terrain most;
  `tunnel` other than culvert is left out with `waterway_tunnel_omitted`.
  **For the corridor step:** `impl FlowNetwork { pub fn with_lines(self, lines: &BTreeMap<String, Vec<(f64, f64)>>,
  nodes: &BTreeMap<i64, (f64, f64)>) -> FlowNetwork }` replaces the points of the named reaches (and the position of
  moved confluences); `steps` and `culverts` are stored as a share of the reach's length, so they stay on a moved
  line; `pub fn obstacles(&self) -> Vec<corridor::Obstacle>` gives the lakes and river areas (margin 1.0 m); it is the only
  function that makes them (the corridor plan's Task 17 calls it; there is no `corridor_stage::obstacles`). The
  build makes the network before the corridor step and calls `with_lines` after it (wired in Task 5); with the corridor step off or
  nothing moved, `with_lines` is given nothing and the network is unchanged.

- [ ] **Step 1: failing tests**: `ways_join_at_confluences_in_flow_direction`, `a_reversed_way_is_turned_and_reported`,
  `a_braided_river_gets_monotone_levels_on_both_branches` (here: the DAG part), `a_waterway_ending_in_a_lake_flows_into_it`,
  `a_tunnel_is_omitted_a_culvert_is_kept`,
  `a_moved_reach_keeps_its_id_its_steps_and_its_confluence` (`with_lines` with a line 5 m aside: the same id and
  `downstream`, the waterfall at the same share of the length, the tributary still ends on the main reach),
  `with_lines_given_nothing_changes_nothing`, `lakes_and_river_areas_are_obstacles_and_their_reaches_do_not_move`.
- [ ] **Step 2–4:** FAIL → implement → PASS.
- [ ] **Step 5:** Commit `feat: the flow network of rivers, streams and lakes`.

### Task 4: Water levels

**Files:** Create `crates/naves-core/src/water/levels.rs`; Modify `crates/naves-core/src/water.rs` (`BANK_FREEBOARD_M`); Test `crates/naves-core/tests/water.rs` (+ proptest regressions file)

**Interfaces:**
- Produces: `pub struct Levels { pub reach_surface: BTreeMap<String, Vec<(f64 /* along */, f64 /* z */)>>,
  pub lake_level: BTreeMap<String, f64>, pub bed_cut: Vec<(String, f64)> }`,
  `pub fn water_levels(net: &FlowNetwork, base: &Heightmap) -> Levels`. Algorithm: lake levels first (median DEM
  along the clipped outline); then per tree from the mouths upwards, sample the terrain every 2 m along the reach,
  subtract depth, run pool-adjacent-violators for a non-increasing profile downstream; allow drops at steps only;
  elsewhere split steeper stretches into piece-joint steps within the class's max pitch; at a confluence the
  tributary's mouth level = the main reach's level there; at a lake = the lake level; where that needs uphill flow the
  tributary's bed is cut (recorded in `bed_cut`). Creeks: same fit, depth 0.4, no surface.
  **Solved after the corridor step**, on the network `with_lines` returned: the terrain is sampled along the moved
  line, so a reach moved up a slope gets a deeper cut, not a higher level than its upstream end.
  `impl Levels { pub fn bank_top(&self, reach: &str, along_m: f64) -> Option<f64> }` (the surface there + 0.3 m; for a
  creek the bed + its depth + 0.3 m) is what the corridor plan's bank ties hold roads and tracks to. `pub const BANK_FREEBOARD_M: f64 = 0.3` is defined once,
  in `water.rs`, and used by `bank_top`, by `carve` (Task 5) and by the corridor plan's Task 19.

- [ ] **Step 1: failing tests**: proptest `the_surface_never_rises_downstream` (random seeded terrains and trees,
  fixed seed, regressions file committed), `a_waterfall_is_the_only_big_drop`, `a_tributary_meets_the_main_level`,
  `a_tributary_that_would_flow_uphill_gets_its_bed_cut`, `a_river_into_a_lake_meets_the_lake_level`,
  `a_mill_race_from_and_to_one_lake_keeps_the_lake_level`, `a_lake_cut_by_the_map_edge_has_a_level`,
  `a_reach_moved_uphill_is_cut_deeper_and_still_never_rises`, `the_bank_top_is_thirty_centimetres_above_the_surface`.
- [ ] **Step 2–4:** FAIL → implement → PASS.
- [ ] **Step 5:** Commit `feat: water levels that never rise downstream`.

### Task 5: Channels dug along every reach, lake beds — and levels as fixed constraints

**Files:** Create `crates/naves-core/src/water/beds.rs`; Modify `crates/naves-export/src/generate.rs` (the wiring below),
`crates/naves-core/src/conform.rs` (order: water beds
first, then rails, then roads, each holding what earlier ones set except under a bridge span),
`crates/naves-core/src/profile.rs` (roads/rails near water: fixed water levels as lower bounds, design 5.1; if the grid
solve has landed, its `water` rule takes the same levels). The corridor plan's Task 19 replaces these bounds by bank
ties for every road or track that has a neighbour pair with a water member; these rows stay only where no neighbour
pair exists; Test `crates/naves-core/tests/water.rs`

**Interfaces:**
- Produces: `pub fn carve(base: &Heightmap, net: &FlowNetwork, levels: &Levels) -> Carved` with `Carved { heightmap,
  held: Vec<bool> /* vertices the beds set */, narrow: BTreeMap<WaterClass, usize> /* beds under two cells */,
  cut_m3: f64, fill_m3: f64, strips: Vec<RoadStrip> /* the channels as strips, for the corridor plan's slopes */ }`.
  **Every reach is dug over its whole length** (the moved line where it was moved): bed, banks and bank top from the
  reach's `corridor::Channel`; banks built up where the level stands above the ground. A bed
  narrower than two cells is a one-cell V at bed depth (design 5.4); lake bed lowered to `lake_level − depth` (project
  setting `[water] lake_depth_m`, default 3.0), shore 1:5 for 5 m. **Wiring (first task that needs it in a build):**
  `generate.rs` makes `flow_network` before the corridor step, passes the step's lines and nodes to `with_lines` (it
  gets nothing until the corridor plan's Task 17), then solves the levels and calls `carve`; `WaterClass` as a
  `BTreeMap` key needs the `Ord` the corridor plan's Task 6 derives. The bank top uses `BANK_FREEBOARD_M` of
  `water.rs`.

- [ ] **Step 1: failing tests**: `a_river_bed_is_surface_minus_depth_with_1_5_banks`, `a_narrow_stream_is_a_one_cell_v`,
  `no_reach_is_left_undug` (every sample of every reach: the ground at the centre is at or below `surface − depth`
  + 5 cm), `a_level_above_the_ground_gets_built_banks` (the ground at the bank top's place is at the bank top),
  `a_moved_reach_is_dug_where_it_was_moved_to_and_not_where_it_was_drawn`, `the_channel_s_figures_are_the_corridor_s`
  (the top width measured on the carved ground of a stream is 4.2 m within a cell),
  `a_lake_bed_is_deep_enough_to_swim`, `the_shore_slopes_1_to_5`, `a_road_on_the_bank_keeps_its_ground_or_is_reported`,
  `roads_near_water_stay_above_its_level`.
- [ ] **Step 2–4:** FAIL → implement → PASS.
- [ ] **Step 5:** Commit `feat: carved river beds and lake beds`.

### Task 6: Water surfaces

**Files:** Create `crates/naves-core/src/water/pieces.rs`; Modify `crates/naves-export/src/generate.rs` (objects);
Test `crates/naves-core/tests/water.rs`

**Interfaces:**
- Consumes: `roadfit::fit_line_with` with `FitRules::water(catalog, class)` (`fit_line` takes no rules) (overlap allowed as for roads, design call 5),
  on the reaches' points as the network has them (moved lines included). The fit per reach runs in the build's pool
  and its result is cached per reach (key: the points, the surface profile, the class, the width, the piece set).
- Produces: `pub fn surface_objects(net, levels, carved, catalog, seed) -> (Vec<PlacedObject>, Vec<Violation>)`:
  rivers `river_24_*` pitched to the surface (second row where the river area is wider than 24 m if the spike showed
  overlaps render, else `river_wider_than_pieces`); streams `stream_14_*` scaled across to width (down to the spike's
  limit), below that streambeds; creeks streambeds by ground (sand valley, moss forest, leaf broadleaved), `_water`
  only by the grade/length rule, stones seeded along; lakes covered by `lake_50x50` planes (scaled/rotated as the
  spike allows), terrain inside a plane but outside the outline raised above the water, more and smaller planes where
  that moves ground > 1 m; `water_leak` where it still shows. Intermittent lakes and wetlands: no plane.

- [ ] **Step 1: failing tests**: `river_pieces_follow_the_surface_pitch`, `a_9_m_stream_scales_stream_14_to_0_63`,
  `a_3_m_stream_gets_streambeds`, `creek_water_pieces_only_on_flat_long_stretches`, proptest
  `terrain_outside_a_lake_inside_its_planes_stays_above_water`, `an_island_stays_dry`, `stones_are_seeded_and_stable`.
- [ ] **Step 2–4:** FAIL → implement → PASS.
- [ ] **Step 5:** Commit `feat: water surfaces from vanilla pieces`.

### Task 7: Crossings with roads and rails

**Files:** Create `crates/naves-core/src/water/crossings.rs`; Modify `crates/naves-core/src/bridgekind.rs` (added
bridges over rivers), `crates/naves-core/src/bridgefit.rs` (`Below` with a fixed water level and 2 m clearance above
the surface), `crates/naves-core/src/dips.rs` (a crossing the table decided is not a dip); Test `crates/naves-core/tests/water.rs`

**Interfaces:**
- Produces: `pub enum WaterCrossing { Bridge { line: usize, reach: String, added: bool }, Culvert { .. }, Ford { .. } }`,
  `pub fn classify(graph: &RoadGraph, net: &FlowNetwork, features: &[Feature]) -> Vec<WaterCrossing>`, on the graph
  and the network **after the corridor step**: a crossing is where the moved lines cross (the step keeps their number,
  corridor design 5.3), and a tag from OpenStreetMap (`ford`, a culvert, a bridge) is matched to the crossing of its
  two ways, not to a position. The pipes of a culvert are the ones that exist (`bridgekind::BridgeKind::Culvert`,
  `naves_core::culvert`), for OpenStreetMap bridges only; an untagged stream or creek crossing is a span left out of the
  bed and the water pieces, with the road on its own ground and no pipe (pre-flight F11). Per the table of design 5.6: river → OSM bridge or added bridge (length = bed width + banks), ford if tagged; stream → OSM bridge, ford
  if tagged, else culvert (pieces and bed stop 2 m from the road edge); creek → culvert; under an OSM bridge the deck
  spans the bed. Rails: river → rail bridge; stream → rail bridge if OSM, else culvert.

- [ ] **Step 1: failing tests**: `an_untagged_road_over_a_river_gets_a_bridge`, `an_untagged_road_over_a_stream_is_a_culvert`,
  `a_ford_raises_the_bed_to_wading_depth_and_the_road_stays_drivable`, `a_bridge_keeps_2_m_above_the_surface`,
  `a_rail_over_a_river_gets_a_rail_bridge`, `the_deck_spans_the_bed_under_an_osm_bridge`,
  `a_ford_tag_follows_its_crossing_when_the_stream_was_moved`, `a_culvert_uses_the_existing_pipes`.
- [ ] **Step 2–4:** FAIL → implement → PASS.
- [ ] **Step 5:** Commit `feat: bridges, culverts and fords over water`.

### Task 8: Checks, report, docs

**Files:** Modify `crates/naves-core/src/validate.rs`, `crates/naves-export/src/generate.rs` (measures: rivers km with
surface pieces, share of streams with water / streambed / culvert, cut volume per kind), `docs/manual/src/` (water
section, off by default; `[water] lake_depth_m`), `CHANGELOG.md`; Test `crates/naves-core/tests/validate.rs`

- [ ] **Step 1: failing tests**: one per new rule id (each is also in `Rule::is_build_only` and has its
  `troubleshooting.md` entry; `mcp.rs`'s rule test passes), plus `road_in_water_uses_the_carved_beds`.
- [ ] **Step 2–4:** FAIL → implement → PASS; `make fastcheck`.
- [ ] **Step 5:** Commit `feat: water checks and measures`.

### Task 9: Measure and check in game (manual; the maintainer turns the switch on)

Runs after the corridor plan's Tasks 17 to 20, together with its Task 21 (one build, one game session, that task's
rules: never stop a DayZ client this work did not start).

- [ ] **Step 1:** Berchtesgaden 2048 with water on (`NAVES_WATER=on` in `road-analysis`): record all findings and
  measures, with the corridor plan's water rows (Task 20): 0 m of road or track short of a channel outside named
  exceptions, crossings unchanged, water moved, the cut and fill of the channels.
- [ ] **Step 2:** `tools/ingame-check` sites: the Ache in town, a ford, a culvert, the Königssee shore, a dry creek;
  swim test in the river and the lake, wade test in a stream.
- [ ] **Step 3:** `docs/research/2026-12-xx-water-results.md`; commit. The maintainer decides on `WATER_ENABLED = true`.
