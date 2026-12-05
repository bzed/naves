<!--
SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
SPDX-License-Identifier: AGPL-3.0-or-later
-->

# Railways Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Every OSM railway on the map gets track pieces that join without gaps on terrain shaped to carry them,
with level crossings, bridges, signals, buffer stops and platforms, behind a switch `RAIL_ENABLED` that stays off
until a game check.

**Architecture:** Railways become two more `Family` values (`Rail`, `RailSmall`) of the one road graph (design 4.1 A):
the graph, the fit, the joint height solve, bridges and the earthwork are shared with roads, with rail limits and a
catalog-driven fit that closes exactly. Rail-only parts (points, platforms, turnouts) are their own module
`naves_core::rail`. This plan also runs the catalog spike for rails **and** water; the water plan
(`2026-12-05-naves-water.md`) builds on its findings and on Task 2's catalog kinds.

**Tech Stack:** Rust 1.99; `naves-core` (`catalog`, `features`, `osmkind`, `roadnet`, `roadfit`, `roadplace`,
`profile`, `conform`, `bridgekind`, `validate`), `naves-export` (`catalog_read`, `generate`), `dayzmake-core` 0.6.3
(`odol`, `pbo`).

**Spec:** `docs/superpowers/specs/2026-11-28-rail-and-water-design.md` (sections 1–5.3, 5.6–5.10 for rails)

**Before starting:** the road-gap investigation on the in-game map (memory `road-gaps-on-ingame-map`) was agreed to
come first; check with the maintainer that it is done or waived.

## Global Constraints

- AGENTS.md in full (tests first, no panics, checked casts, determinism, coverage ≥ 85 %, docs + CHANGELOG per
  commit, `make check` per commit). No game data in tests: synthetic pieces; real catalogs only in
  `#[ignore = "needs DayZ"]` tests.
- **Units:** every size is map metres at game size unless "real" (design section 3). Bed widths, clearances, platform
  lengths are not scaled; positions, lengths along a line and real altitudes are.
- `RAIL_ENABLED: bool = false` in `naves-core/src/rail.rs`, read through `Stages` like `LOTS_ENABLED`; a test pins that
  a build with the switch off is byte-identical to `main`.
- Rail limits (design 5.2, all **[my call]** values exactly): grade ≤ `RAIL_MAX_GRADE` 0.04 (project setting
  `[rail] max_grade`), grade change per piece ≤ `RAIL_GRADE_CHANGE` 0.005, cross fall 0, earthwork over
  `RAIL_EARTHWORK_REPORT_M` 10 m reported; bed `RAIL_BED_SINGLE_M` 6.0 / `RAIL_BED_DOUBLE_M` 10.5; cut slope 1:1.5
  (`RAIL_CUT_SLOPE` = 1/1.5), fill 1:2 (`RAIL_FILL_SLOPE` = 0.5); level crossing when height difference ≤
  `LEVEL_CROSSING_MAX_M` 1.5; road bridge over rail clearance `RAIL_CLEARANCE_M` 5.5; rail over road uses
  `profile::BRIDGE_CLEARANCE_M` 4.5; platform 60 m real when OSM has no length; barriers at roads of class tertiary
  and above.
- Rails get only the join step and the map-edge cut of the network clean-up; no sidepath/stub/merge/planning/smoothing.
- Rail straights close **exactly without overlap**; lateral tolerance and closure are measured (Task 5).
- Stable ids `rail/<stretch>/<slot>`; random choices seeded with the project seed, feature id and slot.
- Each task adds to `validate::Rule` the ids it emits (with their manual entry); Task 10 adds the rest.
- New validation rules (stable ids): `rail_grade`, `rail_grade_change`, `rail_gap`, `rail_kink`, `rail_in_water`,
  `rail_earthwork_large`, `rail_tunnel_omitted`, `rail_bridge_not_built`, `rail_clearance`, `road_rail_conflict`.

## Review Focus

1. **A railway that leaves and re-enters the map** (two parts with negative end node ids): expected two stretches, each
   fitted, no piece outside the map. Task 4 test `a_rail_cut_by_the_map_edge_is_two_stretches`.
2. **A narrow-gauge line whose curve is too tight even for the small set**: expected the normal set is tried, and
   failing that the stretch is left out with `rail_gap` and the build goes on. Task 5 test
   `a_curve_too_tight_for_every_set_is_reported_not_fatal`.
3. **A level crossing on a road that is a bridge or a junction piece**: expected no crossing block inside a bridge or
   junction; a road bridge there becomes grade-separated. Task 8 test
   `a_level_crossing_tag_on_a_road_bridge_is_grade_separated`.
4. **A rail and a road side by side in a narrow valley**: expected the rail keeps its grade, the road stays drivable
   or `road_rail_conflict` is reported with both ids. Task 7 test `side_by_side_rail_and_road_conflict_is_reported`.
5. **OSM railway tags with odd values** (`railway=rail` + `usage=tourism` + `gauge=600`, `railway:signal:position=bridge`):
   expected a sensible default (narrow gauge from `gauge` < 1435 → small set; unknown signal side → right). Task 3 test
   `odd_rail_tags_fall_back_to_defaults` and Task 9 test `an_unknown_signal_side_goes_right`.

---

## File Structure

| File | Responsibility |
|---|---|
| `docs/formats/rail-water-objects.md` | Task 1 findings (memory points, `_lc`, radii, grades, water pieces) |
| `crates/naves-core/src/catalog.rs` | `Family::Rail`, `Family::RailSmall`, rail pieces in `PieceCatalog` |
| `crates/naves-core/src/catalog/rail.rs` | rail piece classification by name, end fallback from bbox |
| `crates/naves-export/src/catalog_read.rs` | read `structures_rail.pbo`, `structures_rail_bliss.pbo` |
| `crates/naves-core/src/features.rs` | `FeatureKind::Rail` |
| `crates/naves-core/src/rail.rs` | switch, limits, rail points (signals, buffers, platforms, crossings, turnouts) |
| `crates/naves-core/src/roadnet.rs` | rail stretches in the graph, road–rail crossings |
| `crates/naves-core/src/roadfit.rs` | `FitRules` per family (straights from the catalog, overlap, tolerance) |
| `crates/naves-core/src/profile.rs`, `limits.rs` | rail limits in the joint solve |
| `crates/naves-core/src/conform.rs` | rail bed and slopes, rank against roads |
| `crates/naves-core/src/bridgekind.rs` | rail bridges |
| `crates/naves-core/src/validate.rs` | the rail rules |
| `crates/naves-export/src/generate.rs` | stages, report measures |
| `crates/naves-core/tests/rail.rs` | integration tests |

---

### Task 1: Catalog spike for rails and water (gates Tasks 2 and the water plan)

**Files:**
- Create: `crates/naves-export/tests/catalog_rail_water_real.rs` (`#[ignore = "needs DayZ"]`, prints a table)
- Create: `docs/formats/rail-water-objects.md`

- [ ] **Step 1:** Write the ignored test: open `addons/structures_rail.pbo`, `addons/structures_rail_bliss.pbo`,
  `addons/water.pbo`, `addons/water_bliss.pbo` of the install (find them with `tools.dayz_server` as `road_catalog`
  does), read every `.p3d` with `dayzmake_core::odol::Odol::read`, print per model: memory points, bbox, Roadway LOD
  present, proxies.
- [ ] **Step 2:** Run `cargo test -p naves-export --test catalog_rail_water_real -- --ignored --nocapture`.
- [ ] **Step 3:** Write the doc with, for each `[verify]` of the design: which rail models carry `lb/pb/le/pe` (or
  other end points); `Rail_TrackE_*` vs `Rail_Track_*` completeness; what `_lc`/`_nolc` mean (look at the models: a
  difference in a selection or proxy); curve radii of `L30_20`, `L25_10`, `L25_5` from the end points; grades of
  `Up_25/40`, `Down_25/40`; the crossing pieces (`Rail_Track_SP`, `Rail_Crossing_Block_*`); turnout geometry;
  `Rail_Bridge_*` ends; river/stream/streambed end points or the bbox fallback; what the streambed `_water` proxies
  name; lake/pond plane sizes. Model names only, no copied geometry beyond numbers we measured.
- [ ] **Step 4:** Commit `docs: rail and water models of the game, measured`.

### Task 2: Rail pieces in the catalog

**Files:**
- Modify: `crates/naves-core/src/catalog.rs`; Create: `crates/naves-core/src/catalog/rail.rs`
- Modify: `crates/naves-export/src/catalog_read.rs` (the two rail PBOs, cache stamps include them)
- Test: `crates/naves-core/tests/catalog.rs`, `crates/naves-export/tests/catalog_read.rs`

**Interfaces:**
- Produces: `Family::Rail`, `Family::RailSmall` (every `match` on `Family` gets its arm: width 4.5 m track /
  bed per Global Constraints, `grade_ceiling` = `RAIL_MAX_GRADE`); `enum RailPart { Straight, Arc, Up, Down, TurnoutL,
  TurnoutR, CrossingBlock, Barrier, Signal, BufferStop, PlatformStart, PlatformSegment, Bridge, BridgeEnd, LineBreak }`;
  `pub struct RailPiece { pub model: String, pub part: RailPart, pub length_m: f64, pub angle_deg: f64, pub grade: f64,
  pub ports: Vec<Pose> }`; `PieceCatalog::rail(&self, family: Family) -> &[RailPiece]` and
  `PieceCatalog::straights(&self, family: Family) -> Vec<f64>` (sorted, used by Task 5);
  `catalog::rail::classify(model: &str) -> Option<RailPart>`; ends from memory points, else from bbox + name length
  (documented fallback). The cache format version is bumped.

- [ ] **Step 1: failing tests**: `rail_names_classify_as_the_spike_found` (a table of names from the Task 1 doc → part),
  `a_rail_piece_without_end_points_takes_its_ends_from_the_box`, `straights_of_rail_are_2_4_8_25_40` (synthetic catalog
  with those five), `the_catalog_reads_the_rail_archives` (synthetic PBOs built with `naves_export::testing`'s PBO
  helper), `a_missing_rail_archive_is_a_warning_not_an_error` (roads still read).
- [ ] **Step 2:** Run `cargo test -p naves-core --test catalog rail` and `-p naves-export --test catalog_read rail` → FAIL.
- [ ] **Step 3:** Implement.
- [ ] **Step 4:** → PASS.
- [ ] **Step 5:** Commit `feat: rail pieces in the catalog`.

### Task 3: Rail features and the switch

**Files:**
- Modify: `crates/naves-core/src/features.rs`, `crates/naves-core/src/osm.rs` (read `railway` tags for `Kind::Railway`)
- Create: `crates/naves-core/src/rail.rs` (`RAIL_ENABLED`, the constants of Global Constraints)
- Modify: `crates/naves-export/src/generate.rs` (`Stages { rail: bool, .. }`, default `RAIL_ENABLED`)
- Test: `crates/naves-core/tests/features.rs`, `crates/naves-export/tests/generate.rs`

**Interfaces:**
- Produces: `FeatureKind::Rail { set: Family /* Rail | RailSmall */, trackbed_only: bool, bridge: bool, tunnel: bool,
  service: Option<String>, layer: i8, tracks: u8 }`; small set for `narrow_gauge`, for `gauge` < 1435 and (later
  decided in Task 5) `service=spur`/`usage=industrial` with tight curves; `abandoned|disused|razed` →
  `trackbed_only = true` plus a `FeatureKind::Path { width_m: 3.0 }` on the same line.
  `Stages::rail`.

- [ ] **Step 1: failing tests**: `rail_tags_make_rail_features` (rail, light_rail, narrow_gauge, abandoned, razed,
  bridge, tunnel, `tracks=2`), `odd_rail_tags_fall_back_to_defaults`, `an_abandoned_line_is_a_trackbed_and_a_path`,
  `with_rail_off_the_build_is_unchanged` (synthetic project with a railway: byte-identical outputs to the same
  project without the railway).
- [ ] **Step 2:** → FAIL. **Step 3:** Implement. **Step 4:** → PASS.
- [ ] **Step 5:** Commit `feat: railway features behind a switch`.

### Task 4: Rails in the graph

**Files:**
- Modify: `crates/naves-core/src/roadnet.rs` (`build_graph` takes `FeatureKind::Rail`; `Crossing` gets
  `kinds: (LineKind, LineKind)`), `crates/naves-core/src/netclean.rs` (skip rail stretches except join/edge)
- Test: `crates/naves-core/tests/rail.rs`

**Interfaces:**
- Produces: `pub enum LineKind { Road, Rail }` with `Family::line_kind(self) -> LineKind`; rail stretches with
  `family: Family::Rail|RailSmall`; road–rail crossings in `RoadGraph::crossings` with the shared node or the computed
  intersection; `roadnet::rail_points(graph, features) -> Vec<RailPointAt>` (switch, level_crossing, signal, stop,
  station, halt, buffer_stop nodes found on rail stretches, by node id).

- [ ] **Step 1: failing tests**: `rail_ways_join_into_stretches_between_switches`,
  `a_rail_cut_by_the_map_edge_is_two_stretches`, `the_clean_up_leaves_rails_alone` (a rail beside a road is not
  dropped as a sidepath), `a_road_rail_crossing_is_found_with_and_without_a_shared_node`.
- [ ] **Step 2–4:** FAIL → implement → PASS.
- [ ] **Step 5:** Commit `feat: railways in the road graph`.

### Task 5: Catalog-driven fit that closes exactly

**Files:**
- Modify: `crates/naves-core/src/roadfit.rs`, `crates/naves-core/src/roadplace.rs`
- Test: `crates/naves-core/tests/rail.rs`, existing `roadfit` tests stay green unchanged

**Interfaces:**
- Produces: `pub struct FitRules { pub straights: Vec<f64>, pub max_overlap_m: f64, pub lateral_tolerance_m: f64,
  pub end_closure_m: f64 }`; `FitRules::for_family(catalog, family)`: roads reproduce today's values (25, 12.5,
  6.25 m, overlap 6.25 m) so road output is unchanged; rails take `catalog.straights(family)`, overlap 0, a smaller
  lateral tolerance and closure (start 1.0 m / 0.02 m; measured on the example and recorded in the Task 12 report).
  `fit_line` takes `&FitRules`. Small set chosen for standard gauge spurs/industrial only where the normal set fails
  the tolerance.

- [ ] **Step 1: failing tests**: `a_100_m_rail_straight_closes_without_overlap` (sum of chosen straights = 100 m ±
  closure, no two straights overlap), `rail_curves_use_the_catalog_radii`, `road_fits_are_unchanged` (golden: a
  synthetic road network's pieces equal the stored result from `main`),
  `a_curve_too_tight_for_every_set_is_reported_not_fatal`.
- [ ] **Step 2–4:** FAIL → implement → PASS.
- [ ] **Step 5:** Commit `feat: rail pieces fitted from the catalog, closing exactly`.

### Task 6: Rail limits in the joint height solve

**Files:**
- Modify: `crates/naves-core/src/limits.rs` (rail arms), `crates/naves-core/src/profile.rs`, `crates/naves-core/src/project.rs`
  (`[rail] max_grade`), `docs/manual/src/project-files.md`
- Test: `crates/naves-core/tests/rail.rs`

**Interfaces:**
- Consumes: `solve_clearing` (unchanged signature).
- Produces: for rail chains: grade ≤ `max_grade`, grade change between consecutive pieces ≤ `RAIL_GRADE_CHANGE`
  (a row per joint), cross fall 0; `Profiles::grade_excess` entries for rails map to `rail_grade` and
  `rail_grade_change`. `Project.rail.max_grade: f64` (default 0.04, serde default, validated 0.005..=0.10).
  If the grid height solve has landed, the same rows go into `gridsolve::rules` (write both or note the skip).

- [ ] **Step 1: failing tests**: `a_rail_over_a_hill_keeps_its_grade` (synthetic 2 km line over a 60 m hill at 1:1
  scale: grade ≤ 0.04 + 1e-6 everywhere), `grade_changes_are_gentle`, `max_grade_setting_round_trips_and_is_validated`.
- [ ] **Step 2–4:** FAIL → implement → PASS.
- [ ] **Step 5:** Commit `feat: rail grade limits in the height solve`.

### Task 7: Rail bed earthwork

**Files:**
- Modify: `crates/naves-core/src/conform.rs` (strip half width = bed / 2, the rail slopes), `crates/naves-export/src/generate.rs`
  (`earthwork_strips`, painting the bed with the gravel surface — soil until a gravel layer exists, design 5.2)
- Test: `crates/naves-core/tests/rail.rs`

**Interfaces:**
- Produces: `RoadStrip.rank` for rails above every road family; a road that becomes undrivable through the rail's
  claim yields `Rule::RoadRailConflict` with both stretch ids; `rail_earthwork_large` where cut or fill > 10 m.

- [ ] **Step 1: failing tests**: `the_bed_is_level_across_and_slopes_1_5_and_2`, `double_track_bed_is_10_5_m`,
  `side_by_side_rail_and_road_conflict_is_reported`, `a_deep_cut_is_reported_large`.
- [ ] **Step 2–4:** FAIL → implement → PASS.
- [ ] **Step 5:** Commit `feat: earthwork for the rail bed`.

### Task 8: Crossings with roads and rail bridges

**Files:**
- Modify: `crates/naves-core/src/rail.rs` (crossing classification), `crates/naves-core/src/bridgekind.rs`
  (rail bridge chain), `crates/naves-core/src/bridgefit.rs` (`Below` for any line kind), `crates/naves-core/src/profile.rs`
  (level crossing tie: one height for both lines at the crossing)
- Test: `crates/naves-core/tests/rail.rs`

**Interfaces:**
- Produces: `pub enum RailCrossing { Level { road: usize, rail: usize, barrier: bool }, RoadOver { .. }, RailOver { .. } }`
  and `rail::classify_crossings(graph, base) -> Vec<RailCrossing>`: OSM `level_crossing`/`crossing` node or untagged
  with |Δh| ≤ 1.5 m → level; tagged bridge or larger Δh → grade-separated (untagged ones become bridges, existing
  rule). Rail bridges: chain of `Rail_Bridge_40` / `Rail_Bridge_15` with `Rail_Bridge_15_End` ends covering the OSM
  bridge length, as `bridgekind` chains road bridges. Clearance: road over rail 5.5 m, rail over road 4.5 m.
  An abandoned trackbed at a bridge gap ends at the gap and reports `rail_bridge_not_built`.

- [ ] **Step 1: failing tests**: `a_tagged_level_crossing_puts_road_and_rail_at_one_height`,
  `an_untagged_close_crossing_is_level`, `an_untagged_high_crossing_becomes_a_bridge`,
  `a_level_crossing_tag_on_a_road_bridge_is_grade_separated`, `a_road_bridge_over_a_rail_keeps_5_5_m`,
  `a_rail_bridge_chains_40_and_15_with_ends`, `a_trackbed_stops_at_a_bridge_gap`,
  `barriers_only_on_tertiary_and_above`.
- [ ] **Step 2–4:** FAIL → implement → PASS.
- [ ] **Step 5:** Commit `feat: level crossings and rail bridges`.

### Task 9: Signals, buffer stops, platforms

**Files:**
- Modify: `crates/naves-core/src/rail.rs`; `crates/naves-export/src/generate.rs` (objects into the world list)
- Test: `crates/naves-core/tests/rail.rs`

**Interfaces:**
- Produces: `rail::point_objects(net, points, catalog, seed) -> Vec<PlacedObject>`: `Rail_Signals` beside the track on
  `railway:signal:position` side else right in travel direction (way direction); `Rail_LineBreak_Concrete` at
  `buffer_stop`; platforms `Rail_Platform_Start` + `_Segment`s + mirrored `Start` along the OSM platform way, else
  60 m real scaled, on the platform's side, else both sides (station) / one side (halt, the right). Ids
  `rail/<stretch>/<slot>`.

- [ ] **Step 1: failing tests**: `a_signal_stands_on_its_tagged_side`, `an_unknown_signal_side_goes_right`,
  `a_buffer_stop_ends_the_track`, `a_station_without_platform_way_gets_two_60_m_platforms_at_scale`,
  `point_objects_are_seeded_and_stable`.
- [ ] **Step 2–4:** FAIL → implement → PASS.
- [ ] **Step 5:** Commit `feat: signals, buffer stops and platforms`.

### Task 10: Checks, report, docs

**Files:**
- Modify: `crates/naves-core/src/validate.rs` (the ten rule ids), `crates/naves-export/src/generate.rs` (report:
  rails km, pieces/km, max grade, max grade change, cut/fill volumes), `docs/manual/src/` (validation rules page,
  a "Railways" section saying the stage is off by default), `CHANGELOG.md`
- Test: `crates/naves-core/tests/validate.rs`, `crates/naves-export/tests/generate.rs`

- [ ] **Step 1: failing tests**: one test per rule id with a synthetic site that triggers it
  (`rail_gap`, `rail_kink`, `rail_in_water`, `rail_tunnel_omitted`, …), and `the_report_has_rail_measures`.
- [ ] **Step 2–4:** FAIL → implement → PASS; `make check`.
- [ ] **Step 5:** Commit `feat: rail checks and measures`.

### Task 11: Turnouts at switches (design call 6: a later step of this plan)

**Files:** Modify `crates/naves-core/src/rail.rs`, `crates/naves-core/src/roadfit.rs`; Test `crates/naves-core/tests/rail.rs`

**Interfaces:** `Rail_TrackE_TurnOutL/R` at a `railway=switch` node, side from the angle of the leaving ways; the fit
starts both leaving stretches at the turnout's ports; `Rail_Track_Passing_*` where two switches form a passing loop
of the length the Task 1 doc measured.

- [ ] **Step 1: failing tests**: `a_switch_gets_a_turnout_on_the_diverging_side`, `both_tracks_start_at_the_turnout_ports`,
  `a_passing_loop_uses_the_passing_piece_when_it_fits`.
- [ ] **Step 2–4:** FAIL → implement → PASS.
- [ ] **Step 5:** Commit `feat: turnouts at railway switches`.

### Task 12: Measure and check in game (manual; the maintainer turns the switch on)

- [ ] **Step 1:** Build Berchtesgaden 2048 with `Stages { rail: true, .. }` via `road-analysis` (add env
  `NAVES_RAIL=on`): record rails km, pieces, max grade/change, earthwork, all rail findings, fit tolerances chosen.
- [ ] **Step 2:** `tools/ingame-check` site list: the two rail bridges, a level crossing, a rail cutting, an
  abandoned trackbed, a station; **check whether track pieces drape** (design 5.2) and set
  `rail::PITCH_PIECES` from it (the placement supports both).
- [ ] **Step 3:** Write `docs/research/2026-12-xx-railways-results.md`; commit
  `docs: railways measured and checked in game`. The maintainer decides on `RAIL_ENABLED = true`.
