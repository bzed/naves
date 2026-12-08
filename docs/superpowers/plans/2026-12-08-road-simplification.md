<!--
SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
SPDX-License-Identifier: AGPL-3.0-or-later
-->

# Road Simplification Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Road splits that only exist in OpenStreetMap's drawing (traffic islands, slip ways, split carriageways,
staggered junctions, flat joins) become one road and one junction that the piece set can build.

**Architecture:** New steps of the existing network clean-up (`naves_core::netclean`), each a pure function from a
`RoadGraph` to a `RoadGraph` and a list of what it did, wired into `netclean::clean_with` (and one into
`generate::fitted_graph_from`), reported through `CleanReport` and `validate::clean_violations`. Every step ships
switched off and is switched on in its own commit after its measurement and game check.

**Tech Stack:** Rust 1.99, edition 2024; `naves-core`, `naves-export`; `proptest` (already a dev-dependency). No new
dependency.

**Spec:** `docs/superpowers/specs/2026-12-08-road-simplification-design.md`. Read it first; this plan argues from it.
Also read `docs/superpowers/specs/2026-11-18-network-cleanup-design.md` and `AGENTS.md`.

## Global Constraints

- The maintainer decided the spec's open questions on 2026-12-08 (spec, *Decisions*): nothing is left to ask
  before a task starts, except the game runs of Task 13.
- Constants, exactly: `CARRIAGEWAY_MAX_M = 20.0`, `CARRIAGEWAY_MIN_RUN_M = 30.0`, `CARRIAGEWAY_HEADING_DEG = 25.0`,
  `TWIN_BRIDGE_MAX_M = 16.0`, `TWIN_BRIDGE_HEADING_DEG = 15.0`, `TWIN_BRIDGE_OVERLAP = 0.8`,
  `ISLAND_FREE_M = 0.0`, `ISLAND_MAX_PERIMETER_M = 400.0`, `ISLAND_MOVE_MAX_M = 20.0`, `ISLAND_ROUNDS = 3`,
  `TWIN_LENGTH_RATIO = 1.25`, `STAGGER_MAX_M = 12.5`, `STAGGER_BEND_MAX_DEG = 30.0`, `T_ARM_MIN_DEG = 70.0`,
  `T_ARM_MAX_DEG = 110.0`, `SQUARE_THROUGH_MAX_DEG = 15.0`, `SQUARE_SHIFT_MAX_M = 30.0`.
- Switches `ISLANDS_ENABLED`, `CARRIAGEWAYS_ENABLED`, `STAGGER_ENABLED`, `SQUARE_ENABLED`: all `false` until
  Task 13. The public step functions always do their step; only `clean_with` and `fitted_graph_from` read the
  switches (the pattern of `STUBS_ENABLED` and `stubs_and_specks_if`).
- Same input, same output: only `BTreeMap`/`BTreeSet` or sorted vectors; new node ids from `first_free_node` in
  sorted order; a cut or new stretch is named `<id>/<step word><n>` (`pair`, `island`, `square`).
- No `unwrap`, `expect`, `panic!`, indexing or truncating casts in library code; no `==` on floats; `total_cmp` for
  sorting. A place a step cannot handle stays as it was and is reported.
- Nothing is dropped, merged or moved without an entry in the report, and nothing held (`Stretch::held`), no bridge
  or tunnel end, no kept roundabout is moved or dropped.
- Tests: integration tests in `crates/naves-core/tests/`, synthetic graphs from `Feature`s (copy the `road` helper of
  `crates/naves-core/tests/netclean.rs` into a `mod common` of the new test files, with parameters for family,
  one-way, bridge and held). No game data, no OSM extract, no sleeps.
- Every behaviour commit updates `docs/manual/src/troubleshooting.md` (the list of clean-up findings),
  `docs/manual/src/mcp.md` and the rule list in `crates/naves/src/mcp/mod.rs` when it adds a rule, and adds a line to
  `CHANGELOG.md` under `## [Unreleased]`. One logical change per commit, `make check` passing.
- Commands run capped, never on all cores:
  `CARGO_BUILD_JOBS=12 systemd-run --user --scope -p MemoryMax=24G -p CPUQuota=1200% cargo test -p naves-core --locked --test <name>`.
  Below this is written `T <name>` (and `T <name> <filter>`). Build and temp folders only under `/var/tmp` or the
  repository's `target/`.
- Crate check (AGENTS.md): the spec's table lists what was looked at on 2026-12-08. A task that writes a new
  algorithm (Tasks 2, 3, 8, 11) repeats `cargo search` for it first and puts the result in the commit message.

## Review Focus

- A face with a degenerate boundary (a stretch of two equal points, a loop stretch that starts and ends at one node,
  NaN in a point): the face is skipped or kept with a reason, nothing panics, the graph is unchanged there.
  (Task 2 and Task 5 tests.)
- An island whose gate would have to move onto a bridge deck or within `APPROACH_M` of its end: kept with
  `deck_end`, the bridge stretch untouched. (Task 6.)
- Two bridges that are near each other but no pair of one divided road (18 m apart, at an angle, one behind the
  other, on different layers): never one bridge; the pair is kept with `bridges_apart`. (Task 9.)
- An OSM copy without `oneway`: no carriageway is merged, the build works, the log line appears once. (Task 9.)
- A graph cut at the map's edge (negative node ids) through an island or a pair: the cut ends stay at the edge: no island moves a node with a negative id, and a pair with one cut end keeps it;
  the two cut ends of a pair (spec: *ends in one node*) meet at their middle, so one of them moves there. (Tasks 6 and 9.)
- Running the clean-up twice: the second run reports nothing new from these steps. (Task 12.)

## File structure

| File | Responsibility |
|---|---|
| `crates/naves-core/src/features.rs` | `Oneway`, `FeatureKind::Road::oneway` (modify) |
| `crates/naves-core/src/osm.rs` | `WAY_TAGS` with `oneway` (modify) |
| `crates/naves-core/src/roadnet.rs` | `Stretch::oneway`, `Attrs::oneway`, `T_ARM_MIN_DEG`, `T_ARM_MAX_DEG` (modify) |
| `crates/naves-core/src/netclean/face.rs` | faces of the graph and the free radius (create) |
| `crates/naves-core/src/netclean/island.rs` | step 2: the spine, the collapse, the rounds (create) |
| `crates/naves-core/src/netclean/carriageway.rs` | step 1: pairs and their merge (create) |
| `crates/naves-core/src/netclean/square.rs` | step 5: the fillet and the step (create) |
| `crates/naves-core/src/netclean.rs` | the staggered pass of `merge_junctions`, `CleanReport`, `clean_with` (modify) |
| `crates/naves-core/src/validate.rs` | six rules and their findings (modify) |
| `crates/naves-export/src/generate.rs` | `square_joins` after `clean_with`; `roads.simplify` in the report (modify) |
| `crates/naves-export/src/sites.rs`, `examples/road-analysis.rs` | site categories, `CLEAN` lines (modify) |
| `crates/naves-core/tests/netclean_faces.rs`, `netclean_islands.rs`, `netclean_carriageways.rs`, `netclean_square.rs`, `netclean_simplify_props.rs` | tests (create) |

`netclean/sidepath.rs` has private helpers this work needs (`segment_distance`, `rewire`, `tangent_at`,
`node_components`), and `netclean.rs` has `reaimed`, `moved_stretch`, `crosses_more`. Make the ones a task uses
`pub(super)` in that task; do not copy them.

---

### Task 1: the `oneway` tag on features and stretches

**Files:** modify `crates/naves-core/src/osm.rs` (`WAY_TAGS`, now 15), `features.rs`, `roadnet.rs`; tests in
`crates/naves-core/tests/features.rs` and `tests/roadnet.rs`. Every `FeatureKind::Road { .. }` and `Stretch { .. }`
literal in the workspace gets the new field (about 35 files; the compiler lists them): `oneway: Oneway::No`.

**Interfaces:**
- Produces: `pub enum Oneway { No, Forward, Backward }` in `naves_core::features` (`Debug, Clone, Copy, PartialEq,
  Eq, Default` with `No` the default), `Oneway::reversed(self) -> Oneway`; `FeatureKind::Road { oneway: Oneway, .. }`;
  `Stretch::oneway: Oneway` (relative to `Stretch::points`).

- [ ] **Step 1: failing tests** in `tests/features.rs`: `oneway_values_are_read` (tags `highway=primary` plus
  `oneway` = `yes`, `true`, `1` → `Forward`; `-1`, `reverse` → `Backward`; `no`, `false`, `0`, `reversible`,
  `alternating`, `banana` → `No`), `a_roundabout_and_a_motorway_are_one_way_without_the_tag`
  (`junction=roundabout` → `Forward`; `highway=motorway` → `Forward`; `highway=motorway` with `oneway=no` → `No`;
  `highway=primary` → `No`). In `tests/roadnet.rs`: `a_stretch_stored_against_its_way_turns_its_direction` (a way
  with nodes `[9, 5]`, `Forward`: the stretch has `start == 5`, `end == 9`, `oneway == Backward`) and
  `the_direction_cuts_a_stretch` (way 1 nodes `[1, 2]` `Forward`, way 2 nodes `[2, 3]` `No`, same family: two
  stretches).
- [ ] **Step 2:** `T features oneway` and `T roadnet direction`: fail to compile (no `Oneway`).
- [ ] **Step 3:** implement: the tag in `WAY_TAGS`; the parse in `features.rs` next to `use_sidepath`; `oneway` in
  `Attrs` and `Stretch`; `canonical` turns it when it reverses the points. A stretch built by a clean-up step from
  another keeps that stretch's value.
- [ ] **Step 4:** `T features`, `T roadnet`, then the workspace build to find the literals:
  `... cargo build --workspace --all-targets --locked`. All pass.
- [ ] **Step 5:** changelog ("`oneway` is read from OpenStreetMap; refresh the OSM copy of a project to get it"),
  `docs/manual/src/project-file.md` or wherever the kept way tags are listed (search the manual for `foot`). Commit
  `feat: roads know their one-way direction`.

### Task 2: the faces of the road graph

**Files:** create `crates/naves-core/src/netclean/face.rs` (declare `pub mod face;` in `netclean.rs`), test
`crates/naves-core/tests/netclean_faces.rs`.

**Interfaces:**
- Produces:
  ```rust
  /// One bounded face: its boundary in walking order (stretch index, true if walked from start to end).
  pub struct Face { pub boundary: Vec<(usize, bool)>, pub spurs: Vec<usize>, pub area_m2: f64, pub perimeter_m: f64 }
  impl Face { pub fn polygon(&self, graph: &RoadGraph) -> Vec<(f64, f64)>; pub fn middle(&self, graph: &RoadGraph) -> (f64, f64) }
  pub fn faces(graph: &RoadGraph) -> Vec<Face>
  ```
  `faces` returns the bounded faces only, sorted by the lowest stretch id on the boundary, then by area
  (`total_cmp`). Bridge and tunnel stretches (`Stretch::bridge`, `Stretch::tunnel`) take no part in the walk. A
  stretch walked in both directions by one face goes to `spurs`, not `boundary`. A face whose polygon has a
  non-finite point or fewer than three distinct points is left out.

- [ ] **Step 1: failing tests**
  - `a_square_block_is_one_face`: four roads around (0,0), (30,0), (30,30), (0,30): one face, `area_m2` 900 ± 1e-6,
    `perimeter_m` 120 ± 1e-6, four boundary entries.
  - `a_t_with_a_triangle_has_one_small_face`: the fixture `triangle_t()` (through road way 1 Asf1 nodes 1 (0,-50),
    2 (0,-5), 3 (0,5), 4 (0,50); side road way 2 Asf2 nodes 5 (-60,0), 6 (-12,0); slips way 3 nodes 6, 2 and way 4
    nodes 6, 3, Asf2): exactly one face, area 60 ± 1e-6, three boundary entries.
  - `a_spur_inside_a_block_is_not_on_the_boundary`: the square with a dead end from (0,0) to (10,10): one face,
    `spurs.len() == 1`, four boundary entries, area 900.
  - `a_bridge_across_a_block_does_not_split_it`: the square with a `bridge: true` road from (0,15) to (30,15) through
    nodes on both sides: one face of 900.
  - `the_order_of_the_features_does_not_change_the_faces`: `faces` of `triangle_t()` and of its features reversed are
    equal (`PartialEq` on `Face`).
  - `a_degenerate_stretch_makes_no_face`: a loop stretch of the two points (5,5), (5,5) added to the square: still
    one face, no panic; a point with `f64::NAN` in a boundary stretch: that face is absent.
- [ ] **Step 2:** `T netclean_faces`: fails to compile.
- [ ] **Step 3:** implement. At each node sort the arms by `f64::atan2` of the first segment of the arm that is
  longer than `EPS_M` (ties: stretch index, then start before end); the half-edge after arriving at a node by arm `k`
  is the arm before `k` in that order; walk until the first half-edge returns; area by the shoelace formula over the
  stretches' points; keep the walks of positive area.
- [ ] **Step 4:** `T netclean_faces`: pass.
- [ ] **Step 5:** commit `feat: the faces of the road graph` (commit message: crates considered, see the spec:
  `dcel`, `geo`, `petgraph`).

### Task 3: the free radius of a face

**Files:** modify `netclean/face.rs`; tests in `tests/netclean_faces.rs`.

**Interfaces:**
- Produces: `pub fn free_radius(graph: &RoadGraph, face: &Face, widths: &dyn Fn(Family) -> f64) -> f64`: the maximum
  over grid points inside the face's polygon of `min over the boundary segments (distance - widths(family) / 2)`;
  `f64::NEG_INFINITY` if no grid point is inside. Grid: the face's box divided into 64 steps each way, a step not
  smaller than 0.25 m.

- [ ] **Step 1: failing tests**
  - `a_block_of_30_m_keeps_10_m_free`: the square of Task 2 with `Family::City` (10 m): 10.0 ± 0.5.
  - `a_strip_3_m_wide_has_no_free_ground`: two Asf2 roads (9 m) from (0,0) to (100,0), one through (50,1.5), one
    through (50,-1.5) (the fixture `lens()` of Task 5): below -2.5.
  - `the_triangle_of_a_t_has_no_free_ground`: `triangle_t()`: below 0.
- [ ] **Step 2:** `T netclean_faces free`: fail to compile.
- [ ] **Step 3:** implement with `sidepath::segment_distance` (make it `pub(super)`) and an even-odd point-in-polygon
  test on `Face::polygon`.
- [ ] **Step 4:** `T netclean_faces`: pass.
- [ ] **Step 5:** commit `feat: how much free ground a face of the road graph keeps` (`polylabel` considered:
  cannot weight by road width).

### Task 4: collapse an island onto a through road

**Files:** create `crates/naves-core/src/netclean/island.rs`, test `crates/naves-core/tests/netclean_islands.rs`.

**Interfaces:**
- Consumes: `face::faces`, `face::free_radius`, `roadnet::chains_with`, `roadnet::rings`, `roadnet::overlay_rank`,
  `netclean::reaimed`/`moved_stretch`/`crosses_more`, `sidepath::rewire`, `roadnet::first_free_node`.
- Produces:
  ```rust
  pub const ISLAND_FREE_M: f64 = 0.0; pub const ISLAND_MAX_PERIMETER_M: f64 = 400.0;
  pub const ISLAND_MOVE_MAX_M: f64 = 20.0; pub const ISLAND_ROUNDS: usize = 3; pub const TWIN_LENGTH_RATIO: f64 = 1.25;
  pub struct MovedNode { pub node: i64, pub onto: i64, pub by_m: f64 }   // onto == node when it kept its id
  pub struct CollapsedIsland { pub dropped: Vec<String>, pub spine: Vec<String>, pub moved: Vec<MovedNode>,
      pub midline: bool, pub area_m2: f64, pub arms: usize, pub at: (f64, f64) }
  pub struct KeptIsland { pub stretches: Vec<String>, pub reason: &'static str, pub at: (f64, f64) }
  pub fn collapse_islands(graph: &RoadGraph, widths: &dyn Fn(Family) -> f64)
      -> (RoadGraph, Vec<CollapsedIsland>, Vec<KeptIsland>)
  ```
  All id lists sorted. `arms` is the largest number of arms of a node the collapse made or moved.

- [ ] **Step 1: failing tests** (this task: one island, spine on a through road, one round)
  - `a_triangle_at_a_t_becomes_one_junction`: `triangle_t()`. After `collapse_islands(&g, &widths)`: one
    `CollapsedIsland` with `dropped.len() == 2` (ids of ways 3 and 4), `midline == false`, `area_m2` 60 ± 1e-6,
    `moved == [MovedNode { node: 6, onto: 6, by_m: 12.0 ± 1e-6 }]`, `arms == 3`; no stretch of ways 3 or 4 in the
    graph; the crossing of node 6 is at (0, 0) ± 1e-6 with three stretches; `components` is 1; every point of every
    stretch of way 1 has x == 0 within 1e-9 (the main road did not move); the stretch of way 2 keeps its id and ends
    at (0, 0).
  - `the_side_road_arrives_along_its_own_line`: the same with the side road's node 5 at (-60, -12) (the road rises
    to node 6 at (-12, 0)): node 6 ends at (0, 3) ± 1e-6, the point where its line meets the main road.
  - `a_block_with_free_ground_is_left_alone`: the 30 m square of Task 2: graph unchanged, both lists empty.
  - `an_island_larger_than_the_limit_is_not_tested`: a strip 250 m long and 3 m wide (perimeter over 400): graph
    unchanged, both lists empty.
- [ ] **Step 2:** `T netclean_islands`: fails to compile.
- [ ] **Step 3:** implement the spec's step 2 for this case: island test (perimeter, not the inside of a ring,
  `free_radius < ISLAND_FREE_M`); candidates = the maximal runs of the boundary that lie in one chain of
  `chains_with(graph, &rings(graph))`; order by (goes on beyond the island at both ends, family rank, not link and
  not one-way, `overlay_rank`, lowest stretch id); drop the rest of the boundary; move each gate as the spec says
  (heading from `sidepath::tangent_at` at the node, meeting point within `ISLAND_MOVE_MAX_M`, else the nearest
  point, snap to a spine node with three or more remaining arms within `JUNCTION_SPACING_M`, else cut the spine and
  name the pieces `<id>/island<n>`); re-aim over `max(JUNCTION_MERGE_M, 2 * by_m)`.
- [ ] **Step 4:** `T netclean_islands`: pass.
- [ ] **Step 5:** commit `feat: a traffic island at a junction is collapsed onto the through road`.

### Task 5: a lens becomes its middle line

**Files:** modify `netclean/island.rs`; tests in `tests/netclean_islands.rs`.

**Interfaces:** Consumes Task 4. Produces nothing new (`CollapsedIsland::midline == true`).

- [ ] **Step 1: failing tests**
  - `a_road_drawn_around_an_island_is_one_road`: `lens()`: way 1 Asf2 nodes 0 (-50,0), 1 (0,0); way 2 Asf2
    `Forward` nodes 1, 10 (50,1.5), 2 (100,0); way 3 Asf2 `Forward` nodes 2, 11 (50,-1.5), 1; way 4 Asf2 nodes 2,
    3 (150,0). After the collapse: one `CollapsedIsland` with `midline == true`, `dropped.len() == 2`,
    `spine == ["2/island1"]`; the stretch `2/island1` runs from node 1 to node 2, all its points have |y| < 1e-6,
    its `oneway` is `No`; `components` is 1; no node moved (`moved.is_empty()`).
  - `two_roads_of_different_rank_are_no_twins`: the same with way 3 as `Family::Grav`: `midline == false`, the Asf2
    side stays with its points unchanged, the Grav side is dropped.
  - `a_degenerate_island_is_kept`: a lens whose two sides are the same two points: no panic; either nothing is
    reported (no face) or one `KeptIsland`; the graph is unchanged.
- [ ] **Step 2:** `T netclean_islands lens` (and the others): fail.
- [ ] **Step 3:** implement the twin rule of the spec (two paths between the same two nodes, same family, lengths
  within `TWIN_LENGTH_RATIO`, neither goes on as a through road where the other does not); the middle line is, for
  every 1 m along the first path, the midpoint to the nearest point of the second, then `without_specks`; the new
  stretch takes the paved and unpaved metres of the two as their mean share.
- [ ] **Step 4:** `T netclean_islands`: pass.
- [ ] **Step 5:** commit `feat: a road drawn around an island is one road`.

### Task 6: what an island collapse must not touch

**Files:** modify `netclean/island.rs`; tests in `tests/netclean_islands.rs`.

- [ ] **Step 1: failing tests**, each asserting the graph is unchanged at the island and one `KeptIsland` with the
  reason, unless said otherwise:
  - `a_held_side_is_fixed`: `triangle_t()` with way 3 `held: true`: reason `"fixed_roads"` (the spine is the main
    road and the held slip is not on it).
  - `a_bridge_end_is_not_moved`: `triangle_t()` with way 2 a bridge ending at node 6: `"deck_end"`.
  - `a_gate_too_far_away_stays`: a triangle with node 6 at (-30, 0), slips to (0,-3) and (0,3) (free radius below 0
    for 12 m roads, move 30 m): `"too_far"`.
  - `a_road_that_ends_inside_is_reported`: `lens()` widened to 9 m between the sides, with a 3 m dead end inside from
    node 10: `"spur_inside"`.
  - `a_move_that_would_cross_another_road_is_refused`: `triangle_t()` with one more road from (-6,-40) to (-6,40)
    that shares no node with the others (it lies across the island): the moved end of the side road would cross it:
    `"would_cross"`.
  - `the_splitter_island_of_a_roundabout_goes_onto_the_ring`: a ring of radius 15 m (four roundabout stretches), an
    approach road that splits 20 m out into two one-way legs ending at two ring nodes: one `CollapsedIsland`; all
    ring stretches have unchanged points; the approach ends at one ring node; `components` is 1.
  - `an_island_at_the_map_edge_keeps_the_cut_ends`: `triangle_t()` with node 5 replaced by a negative id (a cut
    end): the collapse happens, the node with the negative id has its old place.
- [ ] **Step 2:** `T netclean_islands`: the new tests fail.
- [ ] **Step 3:** implement the fixed stretches (roundabout and held: never dropped or moved; an island with one
  that is not on the spine is kept), the refusals in the spec's order, and the check with `netclean::components` before and after (reason
  `"would_split"`). A refusal leaves the island exactly as it was.
- [ ] **Step 4:** `T netclean_islands`: pass.
- [ ] **Step 5:** commit `feat: islands with a bridge, a held road or a roundabout are handled or left`.

### Task 7: rounds, the clean-up, the findings

**Files:** modify `netclean/island.rs`, `netclean.rs` (`ISLANDS_ENABLED`, `CleanReport`, `clean_with`),
`validate.rs`, `crates/naves-export/src/generate.rs` (report), `examples/road-analysis.rs`, manual, changelog; tests
in `tests/netclean_islands.rs`, `tests/netclean.rs`, `tests/validate.rs`.

**Interfaces:**
- Produces: `pub const ISLANDS_ENABLED: bool = false;` in `netclean`; `CleanReport::islands: Vec<CollapsedIsland>`,
  `CleanReport::islands_kept: Vec<KeptIsland>`; `Rule::RoadIslandCollapsed` (`"road_island_collapsed"`),
  `Rule::RoadIslandKept` (`"road_island_kept"`), both information; `roads.simplify.islands_collapsed` and
  `.islands_kept` in `build/report.json`; `fn clean_steps(graph, widths, cell_m, groups, islands: bool, …)` as the
  private variant that `clean_with` calls with the constants (tests of the wiring call `clean_with` only where the
  constant allows; the switched-on path is tested in the `#[cfg(test)]` module of `netclean.rs`, as
  `stubs_and_specks_if` is).

- [ ] **Step 1: failing tests**
  - `two_islands_side_by_side_go_in_two_rounds` (`netclean_islands.rs`): a through road with a side road that
    splits into three legs (two triangles sharing the middle leg): afterwards one junction, `components` 1, two
    `CollapsedIsland`s.
  - `what_is_left_after_the_last_round_is_reported`: a chain of five triangles that share legs: every island is
    either collapsed or kept with `"rounds"`; no panic.
  - `the_rules_have_their_ids` (`validate.rs`): the two ids above.
  - `an_island_is_a_finding` (`validate.rs`): a `CleanReport` with one `CollapsedIsland` gives one violation of the
    rule at `at`, whose message contains the dropped ids and `"12.0 m"`.
  - in `netclean.rs` `mod tests`: `the_island_step_runs_between_the_stubs_and_the_merge` (with the step on,
    `components_by_step` has one more entry and `islands.len() == 1` for `triangle_t()` built as `Stretch`es).
- [ ] **Step 2:** run them: fail.
- [ ] **Step 3:** implement the rounds (order: free radius, then lowest boundary id; an island sharing a stretch
  with one collapsed in the round waits; at most `ISLAND_ROUNDS`), the wiring after `stubs_and_specks_if` and before
  `merge_junctions`, the violations in `clean_violations`, the report fields, `CLEAN island …` lines in
  `road-analysis`.
- [ ] **Step 4:** `T netclean_islands`, `T netclean`, `T validate`, `... cargo test -p naves-core --lib netclean`,
  then `make check` (capped as AGENTS.md says).
- [ ] **Step 5:** manual (`troubleshooting.md`: what the two findings mean and that `naves:keep=yes` keeps a place
  as drawn; `mcp.md` and `mcp/mod.rs` rule lists), changelog. Commit
  `feat: traffic islands are collapsed in the clean-up (switched off)`.

### Task 8: find carriageway pairs

**Files:** create `crates/naves-core/src/netclean/carriageway.rs`, test
`crates/naves-core/tests/netclean_carriageways.rs`.

**Interfaces:**
- Consumes: `Stretch::oneway` (Task 1), `roadnet::samples`, `roadnet::nearest_hit_within`, `roadnet::chains`.
- Produces:
  ```rust
  pub const CARRIAGEWAY_MAX_M: f64 = 20.0; pub const CARRIAGEWAY_MIN_RUN_M: f64 = 30.0;
  pub const CARRIAGEWAY_HEADING_DEG: f64 = 25.0;
  /// `a` holds the lower stretch id. Both in driving order of `a`.
  pub struct CarriagewayPair { pub a: Vec<String>, pub b: Vec<String>, pub run_m: f64, pub max_apart_m: f64, pub disturbs: bool }
  pub fn carriageway_pairs(graph: &RoadGraph, widths: &dyn Fn(Family) -> f64, cell_m: f64) -> Vec<CarriagewayPair>
  ```

- [ ] **Step 1: failing tests** (`dual(apart)`: two Asf1 one-way roads of 200 m along x, `Forward` at y = apart/2
  from x = 0 to 200 and `Forward` at y = -apart/2 from x = 200 to 0; each made of two ways with a node at x = 100)
  - `two_roads_against_each_other_are_a_pair`: `dual(6.0)`, cell 4: one pair, `run_m` 200 ± 2, `max_apart_m` 6 ± 0.1,
    `disturbs == true`, `a.len() == 2`, `b.len() == 2`.
  - `a_wide_median_does_not_disturb`: `dual(18.0)`: one pair, `disturbs == false` (18 ≥ 12 + 4).
  - `too_far_apart_is_no_pair`: `dual(30.0)`: none.
  - `the_same_direction_is_no_pair`: both `Forward` from x = 0 to 200: none.
  - `roads_without_a_direction_are_no_pair`: `dual(6.0)` with `Oneway::No`: none.
  - `a_short_split_is_no_pair`: both 20 m long: none.
  - `different_families_and_layers_are_no_pair`: one side `Family::Asf2`; then one side `layer: 1`: none each.
- [ ] **Step 2:** `T netclean_carriageways`: fails to compile.
- [ ] **Step 3:** implement with the sidepath step's sampling (1 m). A run counts where the nearest point of the
  other is within `CARRIAGEWAY_MAX_M`, the headings are opposite within `CARRIAGEWAY_HEADING_DEG`, the driving
  directions are opposite and the side does not change. Runs of consecutive stretches of one chain are one pair.
  `disturbs`: anywhere on the run the distance is below `widths(family) + cell_m`.
- [ ] **Step 4:** `T netclean_carriageways`: pass.
- [ ] **Step 5:** commit `feat: find the two carriageways of one road`.

### Task 9: merge carriageway pairs

**Files:** modify `netclean/carriageway.rs`, `netclean.rs`, `validate.rs`, `generate.rs`, `road-analysis.rs`,
manual, changelog; tests in `tests/netclean_carriageways.rs`, `tests/validate.rs`.

**Interfaces:**
- Produces:
  ```rust
  pub struct MergedCarriageways { pub a: Vec<String>, pub b: Vec<String>, pub into: Vec<String>, pub run_m: f64, pub moved_m: f64, pub at: (f64, f64) }
  pub struct KeptCarriageways { pub a: Vec<String>, pub b: Vec<String>, pub reason: &'static str, pub at: (f64, f64) }
  pub fn merge_carriageways(graph: &RoadGraph, widths: &dyn Fn(Family) -> f64, cell_m: f64)
      -> (RoadGraph, Vec<MergedCarriageways>, Vec<KeptCarriageways>)
  ```
  `pub const TWIN_BRIDGE_MAX_M: f64 = 16.0; pub const TWIN_BRIDGE_HEADING_DEG: f64 = 15.0;
  pub const TWIN_BRIDGE_OVERLAP: f64 = 0.8;`
  `pub fn twin_decks(a: &Stretch, b: &Stretch) -> bool` (both bridges or both tunnels, the same `layer`, and the
  spec's three measures deck against deck at 1 m samples).
  `pub const CARRIAGEWAYS_ENABLED: bool = false;`, `CleanReport::carriageways`, `CleanReport::carriageways_kept`,
  `Rule::RoadCarriagewaysMerged` (`"road_carriageways_merged"`), `Rule::RoadCarriagewaysKept`
  (`"road_carriageways_kept"`), `roads.simplify.carriageways_merged`.

- [ ] **Step 1: failing tests**
  - `a_pair_becomes_one_road_in_the_middle`: `dual(6.0)` whose ends meet in nodes at (-20,0) and (220,0), with a
    road going on from each: one `MergedCarriageways`, `moved_m` 3 ± 0.1; every point of the stretches in `into`
    with 10 < x < 190 has |y| < 0.05; their `oneway` is `No`; no stretch of the old ids is left; `components` 1.
  - `side_roads_from_both_sides_meet_in_one_crossing`: add a road from (100, 40) to the node at (100, 3) and one
    from (100, -40) to (100, -3): afterwards one node at (100, 0) ± 0.1 with four stretches.
  - `the_piece_of_a_cross_road_between_the_carriageways_goes`: a road through (100, 40), (100, 3), (100, -3),
    (100, -40) with nodes on both carriageways: afterwards one node with four arms and no stretch shorter than 7 m.
  - `a_pair_that_keeps_its_distance_stays`: `dual(18.0)`: graph unchanged, both lists empty.
  - `a_bridge_on_one_side_keeps_the_pair`: one carriageway `bridge: true`: unchanged, `KeptCarriageways` with
    `"mixed_bridge"`.
  - `twin_bridges_become_one`: `dual(8.0)` where the part from x = 60 to 140 of both carriageways is a way of its
    own with `bridge: true`, `layer: 1`: the merged stretch between x = 60 and 140 (± 1) is a bridge, the rest is
    not; `twin_decks` of the two bridge stretches is `true`.
  - `bridges_18_m_apart_are_never_one_bridge`: `dual(18.0)` with the same two bridges, and a side road that brings
    the carriageways to 6 m apart outside the bridges (so that the pair disturbs): the graph is unchanged,
    `KeptCarriageways` with `"bridges_apart"`; `twin_decks` is `false`. The same at 16.5 m.
  - `bridges_at_an_angle_are_no_twins`: two bridge stretches 8 m apart at their middles, at 20 degrees to each
    other: `twin_decks` is `false`.
  - `a_bridge_behind_the_other_is_no_twin`: one bridge from x = 60 to 100, the other from x = 100 to 140, 8 m
    apart: `twin_decks` is `false` (no overlap); from x = 60 to 140 and x = 90 to 140: `false` (62 % of the longer
    deck); from x = 60 to 140 and x = 70 to 140: `true` (87 %).
  - `bridges_on_different_layers_are_no_twins`: `layer` 1 and 2: `false`.
  - `twin_tunnels_follow_the_same_rule`: both `tunnel: true`, 8 m apart: `true`; 18 m: `false`.
  - `a_pair_cut_at_the_map_edge_ends_between_the_cuts`: both carriageways end in negative node ids at x = 200: the
    merged road ends at (200, 0) ± 0.1 in a node with a negative id.
  - `a_pair_that_ends_on_a_third_road_ends_in_one_node`: the carriageways end at (200, 3) and (200, -3) on a road
    along x = 200: the merged road ends at one of those two nodes; the road along x = 200 has unchanged points.
  - `a_held_carriageway_keeps_the_pair`: `"held"`.
  - `without_directions_nothing_is_merged` (the old OSM copy): `dual(6.0)` with `Oneway::No`: unchanged, both lists
    empty.
  - `validate.rs`: the two rule ids; one violation per `MergedCarriageways` whose message has the run and the move.
- [ ] **Step 2:** run: fail.
- [ ] **Step 3:** implement the spec's merge (middle line by 1 m samples and `without_specks`; nodes projected; node
  pairs within `JUNCTION_MERGE_M` joined, lower id stays; other stretches rewired and re-aimed over
  `max(JUNCTION_MERGE_M, 2 * move)`; a stretch whose ends are now one node and that is shorter than
  `CARRIAGEWAY_MAX_M` dropped; the ends of the run as the spec lists; names `<lowest way id>/pair<n>`), the
  twin test (`twin_decks`; the merged bridge covers what both decks cover; a pair with two bridges or tunnels that
  are no twins is kept whole), the refusals, the wiring in `clean_steps` before `drop_sidepaths`, the findings and report fields. In
  `fitted_graph_from`, when the graph has roads and no stretch has a direction, one
  `tracing::info!("no one-way roads in the OSM copy: refresh the import to merge split carriageways")`.
- [ ] **Step 4:** `T netclean_carriageways`, `T validate`, `T netclean`, then `make check`.
- [ ] **Step 5:** manual, changelog. Commit `feat: split carriageways are merged in the clean-up (switched off)`.

### Task 10: staggered junctions

**Files:** modify `netclean.rs`; tests in `tests/netclean.rs`.

**Interfaces:**
- Produces: `pub const STAGGER_MAX_M: f64 = 12.5; pub const STAGGER_BEND_MAX_DEG: f64 = 30.0;
  pub const STAGGER_ENABLED: bool = false;`
  `pub fn merge_staggered(graph: &RoadGraph) -> (RoadGraph, Vec<MergedJunction>, Vec<NotMerged>)`.

- [ ] **Step 1: failing tests**
  - `two_side_roads_10_m_apart_become_one_crossing`: an Asf1 road along x from (-100,0) to (100,0) with nodes at
    (-5,0) and (5,0); a City road from (-5,0) to (-5,60) and one from (5,0) to (5,-60): one `MergedJunction`; one
    node with four stretches; every point of the Asf1 road has y == 0.
  - `a_merge_that_bends_an_arm_too_much_is_refused`: the same with side roads only 8 m long (re-aimed over 20 m is
    not possible, the bend exceeds 30 degrees): unchanged, `NotMerged` with reason `"bend"`.
  - `five_arms_are_refused`: a third road at the first node: `NotMerged` with `"arms"`.
  - `three_junctions_in_a_row_are_left`: nodes at -10, 0, 10: unchanged, `"cluster"`.
  - `junctions_13_m_apart_are_left`: no report at all.
- [ ] **Step 2:** `T netclean staggered` etc.: fail.
- [ ] **Step 3:** implement on `clusters_of`/`judge`/`moved_stretch` with the limit as a parameter; the pass runs
  after `merge_junctions` in `clean_steps` when `STAGGER_ENABLED`; its reports are appended to
  `CleanReport::merged` and `not_merged`.
- [ ] **Step 4:** `T netclean`, `make check`.
- [ ] **Step 5:** manual (the paragraph on `road_junctions_merged`), changelog. Commit
  `feat: junctions closer than a junction piece are merged (switched off)`.

### Task 11: square joins

Start only when the T rule (70 to 110 degrees, through road nearly straight) is on `main` (maintainer, spec
decision 6). If the T rule does not come in that form, this task is dropped: change the sidepath step's shallow
merge to end at a right angle instead, with a plan of its own. If the T rule has brought its own constants, use them and do not add
`T_ARM_MIN_DEG`/`T_ARM_MAX_DEG`.

**Files:** create `crates/naves-core/src/netclean/square.rs`, test `crates/naves-core/tests/netclean_square.rs`;
modify `roadnet.rs` (the two constants), `netclean.rs` (`CleanReport`), `validate.rs`,
`crates/naves-export/src/generate.rs`, manual, changelog.

**Interfaces:**
- Produces:
  ```rust
  pub const SQUARE_THROUGH_MAX_DEG: f64 = 15.0; pub const SQUARE_SHIFT_MAX_M: f64 = 30.0; pub const SQUARE_ENABLED: bool = false;
  /// `x`: where the two lines cross; `through`: unit direction of the through road towards the side the arm comes
  /// from; `arm`: unit direction from `x` out along the side road.
  pub struct Fillet { pub node: (f64, f64), pub leaves_at: (f64, f64), pub arc: Vec<(f64, f64)>, pub shift_m: f64 }
  pub fn fillet(x: (f64, f64), through: (f64, f64), arm: (f64, f64), radius: f64) -> Option<Fillet>
  pub struct SquaredJoin { pub stretch: String, pub onto: String, pub angle_deg: f64, pub shift_m: f64, pub at: (f64, f64) }
  pub struct NotSquared { pub stretch: String, pub angle_deg: f64, pub reason: &'static str, pub at: (f64, f64) }
  pub fn square_joins(graph: &RoadGraph, radius: &dyn Fn(Family) -> Option<f64>)
      -> (RoadGraph, Vec<SquaredJoin>, Vec<NotSquared>)
  ```
  `CleanReport::squared`, `CleanReport::not_squared`; `Rule::RoadJoinSquared` (`"road_join_squared"`),
  `Rule::RoadJoinNotSquared` (`"road_join_not_squared"`); `roads.simplify.joins_squared`.

- [ ] **Step 1: failing tests**
  - `the_fillet_at_30_degrees`: `fillet((0,0), (1,0), (cos 30°, sin 30°), 10.0)`: `node` (10, 0) ± 1e-6,
    `leaves_at` (15.0, 8.660) ± 1e-3, `shift_m` 10 ± 1e-6, `arc` starts at `leaves_at`, ends at `node`, every point is
    10 ± 1e-6 from (20, 0), consecutive points at most 1 m apart.
  - `no_fillet_for_parallel_lines_or_bad_input`: `arm == through`, radius 0, NaN: `None`.
  - `a_side_road_at_30_degrees_meets_square`: an Asf1 road along x from (-100,0) to (100,0) with a node at (0,0) and
    a City road from there to (86.6, 50.0); radius 10 for every family: one `SquaredJoin` with `angle_deg` 30 ± 0.5
    and `shift_m` 10 ± 0.1; the City stretch keeps its id and ends at (10, 0) ± 0.1, its last segment within 1
    degree of the y axis; every point of the Asf1 road has y == 0; `components` 1.
  - `80_degrees_is_left_alone`: no report.
  - `10_degrees_is_too_far`: `NotSquared` with `"too_far"` (the shift would be 47.6 m).
  - `a_side_road_shorter_than_the_bend_stays`: the 30 degree road only 12 m long: `"too_short"`.
  - `a_join_next_to_another_junction_stays`: another junction on the through road at (15, 0): `"junction_near"`.
  - `a_bent_through_road_stays`: the through road turns by 20 degrees at the node: `"through_not_straight"`.
  - `held_bridge_and_roundabout_stretches_stay`: each: `"fixed_roads"`.
  - `a_family_without_an_arc_stays`: `radius` returns `None`: `"no_arc"`.
  - `validate.rs`: the two ids and one violation each.
- [ ] **Step 2:** `T netclean_square`: fails to compile.
- [ ] **Step 3:** implement. `fillet`: with `θ` the angle between `through` and `arm`, the centre is
  `x + through * (radius / sin θ)`, `node = x + through * (radius / sin θ - radius)`,
  `leaves_at = x + arm * (radius / tan θ)`, the arc from `leaves_at` to `node` around the centre sampled at 1 m.
  `square_joins`: nodes with three arms, the through pair from `roadnet::continuation`, the angle from the arms'
  tangents; checks in the spec's order; the through stretch is cut at the new node (`<id>/square<n>`) unless the
  node only slides along one stretch; the side stretch keeps its id. In `fitted_graph_from`: after `clean_with`,
  when `SQUARE_ENABLED`, `square_joins(&built, &|f| catalog.tightest_arc(f))` (adapt to the catalogue's real
  signature) and put the two lists into `clean`.
- [ ] **Step 4:** `T netclean_square`, `T validate`, `make check`.
- [ ] **Step 5:** manual, changelog. Commit `feat: a side road that meets a road at a flat angle is bent to meet it square (switched off)`.

### Task 12: the invariants as property tests

**Files:** create `crates/naves-core/tests/netclean_simplify_props.rs` and its
`netclean_simplify_props.proptest-regressions` (commit it, also when empty after the first failing case is fixed).

- [ ] **Step 1: the tests.** Generator: a grid of 3 to 5 by 3 to 5 nodes 60 m apart, each grid edge present with
  probability 0.8 and a random family; at up to four random junctions an island is planted (a triangle with legs of
  5 to 15 m, or a lens of 20 to 60 m and 2 to 6 m); up to two grid lines are doubled into a one-way pair 4 to 10 m
  apart; the features are shuffled. `ProptestConfig { cases: 64, .. }` and a fixed RNG seed
  (`TestRng::deterministic_rng`). For each of `collapse_islands`, `merge_carriageways`, `merge_staggered`,
  `square_joins` and all four in the clean-up's order:
  - `components` after ≤ before;
  - every node that had an arm outside every island and pair is still a node of the graph or is named in a report
    as merged or moved onto another;
  - every stretch id that is gone is in a report (`dropped`, `a`, `b`) or continues as `<id>/<word><n>`;
  - Dijkstra over stretch lengths between ten sampled pairs of surviving nodes: after ≤ before + 20 m × (number of
    reports);
  - no coordinate is NaN or infinite; no stretch has fewer than two points;
  - the same features in another order give an equal graph and equal reports;
  - running the step on its own output reports nothing collapsed, merged or squared.
- [ ] **Step 2:** `T netclean_simplify_props`: run. A failure here is a bug in Tasks 4 to 11: fix it in the step's
  own module with a plain test that pins the case, keep the regression file.
- [ ] **Step 3:** `make check` (coverage stays at or above 85 %).
- [ ] **Step 4:** commit `test: the road simplification keeps reach, ids and order`.

### Task 13: sites, measurement, game check, switches

**Files:** modify `crates/naves-export/src/sites.rs`, `crates/naves-export/tests/` (one build test),
`tools/ingame-check/README.md`, `netclean.rs` and `netclean/*.rs` (the switches), manual, changelog.

- [ ] **Step 1: failing tests.** In the sites tests: a report with two `road_island_collapsed`, one
  `road_carriageways_merged` and one `road_join_squared` finding gives sites of the categories `island`,
  `carriageway`, `squared-join`; the Berchtesgaden fixed sites contain (6802, 7685), (6810.5, 7806.3), (6293, 7202),
  (6165, 7056), (5474, 7388), (2807, 6014), (5308, 6768). In `crates/naves-export/tests/` (new file
  `simplify.rs`): `fitted_graph_with` on the features of `triangle_t()` with a synthetic catalogue as the other
  build tests make it, the island step on (through the test-only variant): the report has the finding and the
  placement puts a T junction piece at (0, 0).
- [ ] **Step 2:** run, fail; implement; pass. Commit `feat: the in-game check photographs simplified junctions`.
- [ ] **Step 3: baseline.** On `main`'s build of the Berchtesgaden example (terrain size 2048), run
  `road-analysis` and keep the output; make `sites.json` with `road-sites` once and keep it; run
  `tools/ingame-check/run.sh` for the seven fixed sites ("before"). The game is started only by the controller, one
  game at a time, within the memory limits; ask the maintainer before the first run.
- [ ] **Step 4: one step at a time,** in the order islands, carriageways, staggered, square: set the switch to
  `true`, rebuild the example, run `road-analysis`, compare with the run before as the spec's *How it is judged*
  lists (components, drivable length, junction pieces, overlays, the seven findings, the named sites, run time), run
  the game check with the same `sites.json`. Write the numbers into the pull request.
- [ ] **Step 5:** a step whose numbers and shots are better stays on: commit
  `feat: <step> is switched on` with the changelog line and the manual's sentence that it is active. A step that
  makes a count worse without a reason that can be named stays off; report it to the maintainer with the sites.

## Self-review notes

- Spec coverage: step 0 → Task 1; step 2 → Tasks 2 to 7; step 1 → Tasks 8 and 9; step 3 → Task 10; step 5 →
  Task 11; invariants → Task 12 and the per-task tests; findings and report → Tasks 7, 9, 10, 11; judging and the
  game → Task 13. The spec's step 4 changes nothing.
- The order builds islands first because both screenshots are islands or their neighbours and they need no tag.
  Tasks 8 to 11 do not depend on Tasks 4 to 7 except through `CleanReport` and `clean_steps` (Task 7).
