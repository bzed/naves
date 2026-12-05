<!--
SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
SPDX-License-Identifier: AGPL-3.0-or-later
-->

# Grid Height Solve Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** A height solve whose unknowns are the terrain grid vertices around the roads, so that what it returns is
the terrain the game gets, built beside today's per-joint solve and chosen by a project setting.

**Architecture:** A new module `naves_core::gridsolve` builds one sparse quadratic program on `naves_core::qp`
(clarabel, one thread): unknowns are the heights of the corridor vertices (road footprint plus a margin per side
slope) and one height per bridge deck; every road rule is a row with a costly slack; the slacks are the findings. The
build calls it instead of `solve_clearing` + `conform_held` when `[roads] height_solve = "grid"`; the `road-analysis`
example runs both and prints the same measures for each. Nothing is removed in this plan.

**Tech Stack:** Rust 1.99, `naves-core` (`qp`, `heightmap`, `limits`, `profile`, `conform`, `junctions`,
`bridgeground`), `naves-export` (`generate`, examples), clarabel 0.11 (already a dependency).

**Spec:** `docs/superpowers/specs/2026-11-18-grid-height-solve-design.md`

## Global Constraints

- AGENTS.md in full: test first, no panics on input, checked casts, `BTreeMap`/sorted output, `#[expect]` with reason,
  coverage ≥ 85 %, docs and CHANGELOG in the same commit.
- The limits are the existing constants, used unchanged: `limits::grade_ceiling(family)`,
  `limits::min_vertical_radius(family)`, `limits::CROSS_FALL_LIMIT` (0.20), `limits::GRADE_BREAK_MAX` (0.10, in ramp
  zones of `limits::RAMP_ZONE_M` = 25 m), `limits::GRADE_BREAK_HARD` (0.20), `conform::CUT_SLOPE` (1.0) and
  `conform::FILL_SLOPE` (0.667) for banks, `profile::BRIDGE_CLEARANCE_M` (4.5), `conform::BRIDGE_AIR_M` (1.0).
- New constants live in one place (`gridsolve/constants.rs`): `MARGIN_MIN_CELLS` = 3, `MARGIN_MAX_M` (capped margin,
  start 40 m), `W_GROUND`, `W_GRADE_AIM`, `W_LEAN_AIM`, `W_SMOOTH`, `SLACK_COST`, `FLAT_TOLERANCE_M` (start 0.05),
  `EQUAL_TOLERANCE_M` (start 0.01). Every start value is a measured choice recorded in Task 8's report.
- Deterministic: unknowns numbered in sorted (row, column) order of the grid, rows added in sorted road id order,
  solver single-threaded (as `qp::solve` is). Two runs give byte-identical heightmaps (test).
- **Edits win** (maintainer): a held vertex (`held: &[bool]`, as `conform_held` takes it) is fixed, not an unknown.
  **The bridge wins over the terrain** (maintainer).
- Memory cap for every run at 2048: `systemd-run --user --scope -p MemoryMax=12G`; half the cores
  (`CARGO_BUILD_JOBS=12`); data under `/var/tmp`.
- Default stays `"joints"` (today's solve). The setting is documented as experimental in the manual.

## Review Focus

1. **A corridor with no road vertex inside the map** (a road along the map edge, margin cut off by the border):
   expected the corridor is clipped to the grid and the edge rule holds on the clipped border. Task 3 test
   `a_road_on_the_map_edge_clips_its_corridor`.
2. **Two roads whose corridors overlap at different heights** (the 75 % case of today's misses): expected one shared
   vertex set, a bank row between them, no duplicate unknowns. Task 3 test `overlapping_corridors_share_vertices` and
   Task 4 test `two_parallel_roads_at_different_heights_get_a_bank`.
3. **An impossible site** (a road on a 40 % slope with a 10 % grade ceiling): expected a solution with the grade slack
   used and a `road_grade` finding at that place, never `NotSolved`. Task 4 test
   `an_impossible_grade_is_a_finding_not_a_failure`.
4. **A held vertex inside a road footprint at a height the road cannot meet**: expected the vertex keeps its height and
   the road's rule slacks next to it are findings. Task 5 test `a_held_vertex_wins_and_the_slack_is_reported`.
5. **NaN or no-data in the base heightmap under a corridor**: expected `GridSolveError::Invalid` naming the vertex,
   no solve. Task 3 test `nan_ground_in_a_corridor_is_an_error`.

---

## File Structure

| File | Responsibility |
|---|---|
| `docs/formats/terrain-cell.md` | Task 1 findings: how the game interpolates a cell, how a piece drapes |
| `crates/naves-core/src/heightmap.rs` | `Heightmap::sample_game` (the game's cell rule) |
| `crates/naves-core/src/gridsolve.rs` | module root, public API (`solve_grid`, `GridSolved`, `GridSolveError`) |
| `crates/naves-core/src/gridsolve/constants.rs` | weights, slack cost, margins, tolerances |
| `crates/naves-core/src/gridsolve/corridor.rs` | which vertices are unknowns; vertex ↔ unknown map |
| `crates/naves-core/src/gridsolve/rules.rs` | the rows: grade, break, lean, flat, bank, edge |
| `crates/naves-core/src/gridsolve/structures.rs` | junction planes, decks, clearance, water, edits |
| `crates/naves-core/src/gridsolve/findings.rs` | slacks → findings |
| `crates/naves-core/tests/gridsolve.rs` | integration tests on synthetic networks |
| `crates/naves-core/src/project.rs` | `[roads] height_solve` setting |
| `crates/naves-export/src/generate.rs` | choosing the solve in `place_roads` |
| `crates/naves-export/examples/road-analysis.rs` | both solves side by side |
| `crates/naves-core/src/validate.rs` | new rule `BankTooSteep` (`bank_too_steep`) |

---

### Task 1: Measure the game's cell rule and piece draping (manual, gates Task 2)

**Files:**
- Create: `docs/formats/terrain-cell.md`
- Create: `tools/ingame-check/sites/terrain-cell.toml` (site list, no game data)

**Interfaces:**
- Produces: the constant `CellSplit::{SouthWestNorthEast, NorthWestSouthEast, Bilinear}` value Task 2 implements,
  and the draping answer (piece follows the grid along its length, or only at its ends) Task 4 uses for where it
  samples.

- [ ] **Step 1:** Build a synthetic test project (flat 1 km map, `terrain_size` 256, 4 m cells) whose heightmap has
  one cell raised as a saddle: corners (0, 2, 0, 2) m — the bilinear centre is 1.0 m, the two triangle splits give 0.0
  or 2.0 m. Next to it a 40 m straight road over a crest of two cells (grade change 20 %).
- [ ] **Step 2:** Run `tools/ingame-check/run.sh` with the site list: a player standing at the saddle centre (read
  the position height from the server's `.ADM` log, `GetPosition`), screenshots of the road from the side.
- [ ] **Step 3:** Record in `docs/formats/terrain-cell.md`: the measured centre height and so the split (with which
  diagonal), and whether the road piece bends at the crest cell edge or bridges it. Commit:
  `docs: how the game interpolates a terrain cell and drapes a road piece`.

If the run cannot be done (no game available), stop and ask the maintainer; Task 2 must not guess.

### Task 2: `Heightmap::sample_game`

**Files:**
- Modify: `crates/naves-core/src/heightmap.rs` (beside `Heightmap::sample`)
- Test: `crates/naves-core/tests/heightmap.rs`

**Interfaces:**
- Produces: `pub fn sample_game(&self, x: f64, y: f64) -> f64` and
  `pub fn game_weights(&self, x: f64, y: f64) -> Vec<(usize, f64)>` (vertex index into `h`, weight; weights sum to 1;
  3 terms for a triangle split, 4 if the game turns out to be bilinear). The solve uses
  `game_weights` to write a sample height as a linear expression of vertex unknowns.

- [ ] **Step 1: failing tests** `sample_game_follows_the_measured_split` (the saddle of Task 1: centre height equals
  the measured value), `game_weights_sum_to_one_and_reproduce_sample_game` (random seeded points on a 16×16 random
  grid, `Σ w·h == sample_game` within 1e-9), `sample_game_clamps_outside_the_grid` (as `sample`).
- [ ] **Step 2:** Run `cargo test -p naves-core --test heightmap sample_game` → FAIL (no such method).
- [ ] **Step 3:** Implement both from the Task 1 rule; `sample_game` calls `game_weights`.
- [ ] **Step 4:** Run the tests → PASS.
- [ ] **Step 5:** Commit `feat: sample the terrain the way the game interpolates a cell`.

### Task 3: The corridor

**Files:**
- Create: `crates/naves-core/src/gridsolve.rs`, `gridsolve/constants.rs`, `gridsolve/corridor.rs`
- Modify: `crates/naves-core/src/lib.rs` (`pub mod gridsolve;`)
- Test: `crates/naves-core/tests/gridsolve.rs`

**Interfaces:**
- Consumes: `profile::RoadStrip` (joints, half_width, side_slope, bridge), `Heightmap`, `limits::earthwork_allowance_m`.
- Produces:
  ```rust
  pub struct Corridor {
      pub vertices: Vec<usize>,            // indices into Heightmap::h, sorted ascending; unknown k is vertices[k]
      pub unknown_of: BTreeMap<usize, usize>,
      pub edge: Vec<usize>,                // unknowns on the corridor's outer border (held to the ground)
      pub fixed: Vec<usize>,               // held vertices inside the corridor (edits), not unknowns
  }
  pub fn corridor(base: &Heightmap, strips: &[RoadStrip], held: &[bool]) -> Result<Corridor, GridSolveError>;
  pub enum GridSolveError { Invalid { what: String }, NotSolved(#[from] qp::QpError), TooLarge { unknowns: usize, limit: usize } }
  ```
  Margin per strip segment: `max(MARGIN_MIN_CELLS · cell, earthwork_allowance_m(side_slope))`, capped at `MARGIN_MAX_M`.
  Bridge segments add no footprint (the ground under a span is handled in Task 5). `TooLarge` when unknowns exceed
  `MAX_UNKNOWNS` = 4 000 000 (protects the memory cap; Task 8 measures the real size).

- [ ] **Step 1: failing tests**: `a_straight_road_covers_its_footprint_and_margin` (40 m road, half width 3 m, flat:
  every vertex within 3 m + 12 m of the centre line is an unknown, none beyond 12 m + one cell), the Review Focus tests
  `a_road_on_the_map_edge_clips_its_corridor`, `overlapping_corridors_share_vertices` (two roads 10 m apart: the union,
  no duplicates, `unknown_of` is a bijection), `nan_ground_in_a_corridor_is_an_error`, and
  `a_held_vertex_is_fixed_not_unknown`.
- [ ] **Step 2:** Run `cargo test -p naves-core --test gridsolve corridor` → FAIL.
- [ ] **Step 3:** Implement: rasterise each segment's capsule (half width + margin) onto the grid, union, sort.
- [ ] **Step 4:** Tests → PASS.
- [ ] **Step 5:** Commit `feat: the corridor of the grid height solve`.

### Task 4: The road rules

**Files:**
- Create: `crates/naves-core/src/gridsolve/rules.rs`
- Modify: `crates/naves-core/src/gridsolve.rs`
- Test: `crates/naves-core/tests/gridsolve.rs`

**Interfaces:**
- Consumes: `Corridor`, `Heightmap::game_weights`, the limits of Global Constraints, `PlacedNetwork` (for each strip's
  family through `slots` → road).
- Produces:
  ```rust
  pub struct Slack { pub unknown: usize, pub rule: SlackRule, pub at: (f64, f64), pub road: Option<usize> }
  pub enum SlackRule { Grade, GradeBreak, Lean, FlatAcross, Bank, Clearance, DeckEnd, Water }
  pub(crate) struct Builder { pub problem: qp::Problem, pub slacks: Vec<Slack>, /* … */ }
  ```
  Samples along each strip every half cell (2 m at 4 m cells) at centre, left edge and right edge; each sample height
  is `Σ w·x` from `game_weights` (fixed vertices enter as constants). Rows: grade between consecutive centre samples
  `≤ grade_ceiling + s`; grade break `≤ GRADE_BREAK_MAX` inside `RAMP_ZONE_M` of a junction, else from
  `min_vertical_radius`, and `≤ GRADE_BREAK_HARD` everywhere; lean `|left − right| / width ≤ CROSS_FALL_LIMIT + s`;
  flat `|centre − (left + right)/2| ≤ FLAT_TOLERANCE_M + s`; bank between 4-neighbour unknowns outside every footprint
  `|x_i − x_j| ≤ CUT_SLOPE·cell + s` where both vertices are cut below the ground, `≤ FILL_SLOPE·cell + s` where
  both are filled (the cut limit where they differ), as `conform` uses them today; edge
  unknowns `= ground ± EQUAL_TOLERANCE_M`. Each slack is a non-negative unknown with cost `SLACK_COST` (linear).
  Objective: `W_GROUND·(x − ground)²` per unknown, `W_GRADE_AIM` toward today's grade aim per family, `W_LEAN_AIM`
  toward level across the road, `W_SMOOTH` on second differences along and across.
  If Task 1 found that pieces bend only at their ends, the grade rows are taken between piece joints instead of every
  half cell; write that choice in the module doc.

- [ ] **Step 1: failing tests**: `a_road_on_gentle_ground_stays_on_the_ground` (5 % slope, 10 % ceiling: max
  |terrain − original| under 0.05 m, no slack), `a_road_on_a_steep_slope_cuts_and_fills_within_the_bank_limits`
  (18 % slope, family ceiling 10 %: no slack, banks ≤ limits, grade ≤ ceiling + 1e-6),
  `an_impossible_grade_is_a_finding_not_a_failure`, `two_parallel_roads_at_different_heights_get_a_bank` (two roads 12
  m apart, 8 m height difference in the original ground: solved, the bank between them is within `CUT_SLOPE`/
  `FILL_SLOPE` or a `Bank` slack is set), `the_lean_across_holds_on_a_side_slope` (30 % side slope: |left − right| /
  width ≤ 0.20).
- [ ] **Step 2:** Run `cargo test -p naves-core --test gridsolve rules` → FAIL.
- [ ] **Step 3:** Implement.
- [ ] **Step 4:** Tests → PASS.
- [ ] **Step 5:** Commit `feat: road rules of the grid height solve`.

### Task 5: Junctions, decks, clearance, water, edits

**Files:**
- Create: `crates/naves-core/src/gridsolve/structures.rs`
- Test: `crates/naves-core/tests/gridsolve.rs`

**Interfaces:**
- Consumes: `junctions::Junctions` (points, rings, lots), `bridgeground::BridgeSpan`, `profile::Clearance` inputs
  (the `thickness` closure as `solve_clearing` takes it), the water test `validate::water_test` result as a per-vertex
  water level `Option<f64>`, `held`.
- Produces: one extra unknown per deck (level, as today) and per junction plane (3 unknowns: a, b, c of
  `z = a + b·x + c·y`); rows: junction vertices on their plane `± EQUAL_TOLERANCE_M`; terrain at each deck end equals
  the deck height; vertices under a span `≤ underside − BRIDGE_AIR_M`; over a road below, deck − road surface
  `≥ BRIDGE_CLEARANCE_M − s`; vertices of a road beside water `≥ water level`; held vertices are constants.
  Ring planes and lot surfaces from `Junctions` are planes of their own (lots: the `LotSurface` plane, fixed).

- [ ] **Step 1: failing tests**: `a_t_junction_patch_is_planar`, `a_deck_end_meets_the_terrain`,
  `a_bridge_over_a_road_keeps_its_clearance` (road below at ground, deck crossing: deck − road ≥ 4.5 − 1e-6),
  `a_road_beside_water_stays_above_it`, `a_held_vertex_wins_and_the_slack_is_reported`.
- [ ] **Step 2:** Run → FAIL.
- [ ] **Step 3:** Implement.
- [ ] **Step 4:** Run → PASS.
- [ ] **Step 5:** Commit `feat: junctions, decks and edits in the grid height solve`.

### Task 6: Solve, write the terrain, report the slacks

**Files:**
- Create: `crates/naves-core/src/gridsolve/findings.rs`
- Modify: `crates/naves-core/src/gridsolve.rs`, `crates/naves-core/src/validate.rs` (rule `BankTooSteep`, id
  `bank_too_steep`)
- Test: `crates/naves-core/tests/gridsolve.rs`

**Interfaces:**
- Produces the public entry point:
  ```rust
  pub struct GridInput<'a> {
      pub base: &'a Heightmap, pub net: &'a PlacedNetwork, pub strips: &'a [RoadStrip],
      pub junctions: &'a Junctions, pub spans: &'a [BridgeSpan], pub held: &'a [bool],
      pub water_level: &'a dyn Fn(f64, f64) -> Option<f64>,
      pub thickness: &'a dyn Fn(&BridgeOverRoad) -> Option<f64>,
  }
  pub struct GridSolved {
      pub heightmap: Heightmap,          // base with the solved vertices written
      pub decks: BTreeMap<String, f64>,  // stretch id → deck level
      pub profiles: Profiles,            // strips re-sampled from the solved terrain, for the placement and report
      pub findings: Vec<GridFinding>,    // one per used slack above 1e-3, merged per 50 m square and rule
      pub size: SolveSize,               // unknowns, rows, nonzeros, solve time (measurement only)
  }
  pub struct GridFinding { pub rule: Rule, pub at: (f64, f64), pub amount: f64, pub road: Option<String> }
  pub fn solve_grid(input: &GridInput<'_>) -> Result<GridSolved, GridSolveError>;
  pub fn solve_grid_with(input: &GridInput<'_>, solver: &dyn Fn(&qp::Problem) -> Result<Vec<f64>, qp::QpError>) -> …;
  ```
  Slack → rule: Grade/GradeBreak → `Rule::RoadGrade`, Lean/FlatAcross → `Rule::RoadNotDrivable`, Clearance →
  the bridge clearance rule, Bank → `Rule::BankTooSteep`, DeckEnd/Water → the existing bridge-end and road-in-water
  rules. `Profiles.strips` keeps the joints' x, y and takes z from `sample_game` on the solved terrain, so that object
  placement does not change shape.

- [ ] **Step 1: failing tests**: `solve_grid_is_byte_identical_across_runs` (two calls, compare `heightmap.h` bits),
  `vertices_outside_the_corridor_keep_the_ground`, `profiles_follow_the_solved_terrain`,
  `slacks_are_merged_per_square_and_rule`, `a_solver_failure_is_not_solved_error` (via `solve_grid_with` and a solver
  that returns `QpError::NotSolved`).
- [ ] **Step 2:** Run → FAIL.
- [ ] **Step 3:** Implement; document `bank_too_steep` in `docs/manual/` (the validation rules page) and CHANGELOG
  `Added` line (experimental grid solve, rule id).
- [ ] **Step 4:** Run → PASS; `make lint`.
- [ ] **Step 5:** Commit `feat: solve the terrain grid around the roads in one problem`.

### Task 7: The setting and the build

**Files:**
- Modify: `crates/naves-core/src/project.rs` (`Roads { height_solve: HeightSolve }` with
  `#[serde(default)]`; `enum HeightSolve { Joints, Grid }`, default `Joints`, TOML `"joints"`/`"grid"`)
- Modify: `crates/naves-export/src/generate.rs` (`place_roads`: with `Grid`, call `solve_grid` after
  `plan_roads_with` instead of `conform_held`; the lots' `AreaPatch` become fixed planes as in Task 5)
- Modify: `docs/manual/src/project-files.md` (the setting), `CHANGELOG.md`
- Test: `crates/naves-export/tests/generate.rs`, `crates/naves-core/tests/project.rs`

**Interfaces:**
- Consumes: `solve_grid` (Task 6).
- Produces: `Project::roads.height_solve`; a build report key `report.json` → `"height_solve": "grid" | "joints"`.

- [ ] **Step 1: failing tests**: `an_old_project_file_reads_as_joints`, `height_solve_grid_round_trips`,
  `a_grid_build_writes_the_solved_terrain` (synthetic project with one road on a slope: built heightmap equals
  `solve_grid`'s), `the_default_build_is_unchanged` (same synthetic project, setting absent: byte-identical to main).
- [ ] **Step 2:** Run → FAIL.
- [ ] **Step 3:** Implement; manual + changelog.
- [ ] **Step 4:** Run → PASS; `make check`.
- [ ] **Step 5:** Commit `feat: a project setting chooses the grid height solve`.

### Task 8: Measure at 2048 and compare (gates any default change)

**Files:**
- Modify: `crates/naves-export/examples/road-analysis.rs` (env `NAVES_HEIGHT_SOLVE=joints|grid|both`; for `both`,
  the measures of the spec's "How it is judged" printed per solve)
- Create: `docs/research/2026-12-xx-grid-height-solve-results.md` (the numbers)

- [ ] **Step 1:** Run on Berchtesgaden 2048 under the 12 G cap:
  `NAVES_HEIGHT_SOLVE=both systemd-run --user --scope -p MemoryMax=12G cargo run --release -p naves-export --example road-analysis -- examples/berchtesgaden`.
  Expected: both finish; print unknowns, rows, time, peak memory (`/usr/bin/time -v`).
- [ ] **Step 2:** If the grid solve exceeds 12 G: implement the region split of the spec (cut the corridor graph at
  plain road stretches longer than 200 m into overlapping regions, solved in sorted order, overlaps fixed from the
  earlier region) as `gridsolve::regions`, with test `regions_cover_every_unknown_once_and_overlap`, then rerun.
- [ ] **Step 3:** Record per rule: slack counts and sizes, worst ten sites, distance roads ↔ original ground, cut/fill
  volume, grade and lean distributions, the seven named bridge sites, time, memory, byte-identity of two runs; tune
  the start constants and record the final values.
- [ ] **Step 4:** Commit `docs: grid height solve measured against the joint solve`.

### Task 9: Game check (manual; the maintainer decides the default)

- [ ] **Step 1:** Build the example with `height_solve = "grid"`; site list: the ten sites where the two solves
  differ most (from Task 8), the seven bridge sites, three hairpins, three junction clusters.
- [ ] **Step 2:** `tools/ingame-check/run.sh` with both builds; drive a car over at least five sites.
- [ ] **Step 3:** Add the findings and photos' paths to the results doc; hand the default decision to the maintainer.
  Removing the old solve and the rules it alone needs is a later plan, one release after a default change.
