<!--
SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
SPDX-License-Identifier: AGPL-3.0-or-later
-->

# Room for Roads, Railways and Water Side by Side Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Railways are switched on, and roads (and later water) are moved sideways with earthwork so that a railway
keeps its room to the roads beside it almost everywhere, with junctions, crossings and bridges working.

**Architecture:** A new module `naves_core::corridor` models roads, rails and waterways as members with a
cross-section, measures where two of them lack room, and solves one quadratic program per group of neighbours
(`naves_core::qp`, clarabel) for the sideways offsets of their lines and the displacement of their nodes. It runs in
`naves-export` after the road smoothing and before the bridge fit, so every later stage sees a network that was
always there. Rails are held in a first pass and moved as a whole with one refit in a second; bank ties in the height
solve and slope strips make the earthwork between members. Water is measured from the start and joins the solve when
the water stage exists.

**Tech Stack:** Rust 1.99; `naves-core` (`qp`, `roadnet`, `roadfit`, `railclear`, `railwiden`, `smooth`, `profile`,
`gridsolve`, `netclean`, `validate`), `naves-export` (`generate`, example `road-analysis`), `proptest`,
`cargo fuzz`; `tools/ingame-check` for the last task.

**Spec:** `docs/superpowers/specs/2026-12-13-rail-road-corridor-design.md` (read it first; section numbers below are
its). Background: `docs/research/2026-12-12-railways-results.md`,
`docs/superpowers/specs/2026-11-28-rail-and-water-design.md`, `docs/superpowers/plans/2026-12-05-naves-water.md`.

**Where:** branch `railways` (draft PR #60), in the worktree `/var/tmp/naves-railways` or a new one under
`.worktrees/` (AGENTS.md). Every task is committed on `railways`.

**Order with the water plan** (`docs/superpowers/plans/2026-12-05-naves-water.md`), decided by the maintainer on
2026-12-14:

1. The open pull requests are finished (railways #60, overlay ends #59).
2. This plan, Tasks 1 to 16 (performance, railways on, the corridor for roads and rails), and the first run of
   Task 21 (game check).
3. The water plan, Tasks 1 to 8. Its Task 2 uses `corridor::WaterClass` and `corridor::Channel` of this plan's
   Task 6; its Tasks 3 to 5 and 7 are written for lines that the corridor step moves.
4. This plan, Tasks 17 to 20 (water in the corridor).
5. The water plan's Task 9 (measure, game) together with the second run of this plan's Task 21.

## Global Constraints

- AGENTS.md in full: test first (red, then green), no panics on input, checked casts, `BTreeMap` for anything that
  reaches output, rustdoc on public items, SPDX header on new files, manual and `CHANGELOG.md` in the same commit as
  a behaviour change, `make fastcheck` before every commit. Never `make check` locally.
- Read and follow `~/.claude/skills/linux-basics/SKILL.md`. Every build, test (`cargo test` and `make` too) and map
  run: `CARGO_BUILD_JOBS=4`, under `nice -n 19 ionice -c3`, inside
  `systemd-run --user --scope -p CPUQuota=400% -p MemoryMax=24G -p MemorySwapMax=1G`. `cargo test` starts one test
  thread per core; the scope is what keeps it to 4 cores. One map run at a time.
- No game data in the repo. Tests use synthetic lines and pieces, write only under `tempfile::TempDir`.
- Sizes are map metres at game size, never scaled. Exact values (spec 4.1 to 4.3, 5.2, 5.3, 5.5, 6):
  - margins: road `1.5`, rail `2.0`, water `1.0`; rail half bed `RAIL_BED_SINGLE_M / 2` = 2.5, double 4.75;
    rail to road edge on level ground stays `RAIL_ROAD_CLEARANCE_M` = 6.0;
  - channels: river bed 15, depth 2.0, bank 1/1.5; stream bed 3, depth 0.6, bank 1.0; creek (stream marked
    intermittent, ditch, drain) bed 1.5, depth 0.4, bank 1.0; an OSM `width` replaces the bed width;
  - slope room cap `SLOPE_ROOM_MAX_M` 6.0; sample step `STEP_M` 4.0; neighbour reach `room + 20.0`; free part of a
    member: its group plus `TAPER_M` 60.0 each side;
  - weights: road `width / 6.0`, creek 1.0, stream 2.0, river 8.0, rail 16.0; `EARTH` 20.0 for water, `ROAD_EARTH` 1.0 for roads, rails and extras (Task 10 ruling, spec 4.4); slack cost `1e4`;
  - furthest move: road 20.0, rail 8.0 (`railclear::MAX_PUSH_M`), stream and creek 10.0, river 6.0;
  - holds: 25.0 m at bridges and tunnels (`reroute::PLAN_BRIDGE_HOLD_M`), 10.0 m at crossings
    (`reroute::PLAN_CROSSING_END_M`);
  - second pass: only above 20.0 m² left; rail offset changes at most 1 m in 25 m, on retry 1 m in 50 m and 1.5 × the
    tightest arc;
  - dropping **(maintainer)**: only paths, tracks and service roads, runs of `netclean::SIDEPATH_MIN_RUN_M` 30 m. A
    stretch is droppable when it is a `Mud` or `Grav` track, or a `highway=service` road (a new `service` flag on
    the feature and the stretch, Task 15), or not drivable, and never when its surface is asphalt. Paths
    (`FeatureKind::Path`) are no stretches of the road graph: the path painting keeps them off the bed by reading
    the moved graph (spec, the paragraph on paths). Asphalt is moved, never dropped; the road limit is 20 m;
  - lakes and rivers drawn as areas never move; only line waterways do **(maintainer)**;
  - `corridor_earthwork_large` above 6.0 m.
- New rule ids, each added by the task that first emits it to `validate::Rule` (the enum, `Rule::ALL` and `Rule::id`;
  no text or test states how many entries `Rule::ALL` has, the number is read from the code), to
  `Rule::is_build_only` and to `docs/manual/src/troubleshooting.md`:
  `corridor_road_dropped`, `corridor_earthwork_large`, `corridor_exception`, `road_water_conflict`,
  `rail_water_conflict`. They come from the build's rail and corridor stages, like `road_rail_conflict`, so they are
  build-only: the MCP tool `validation_list` rejects them and its description and `mcp.md` do not list them
  (`crates/naves/tests/mcp.rs` `every_rule_is_documented_where_rules_are_listed` checks this). The water plan's rules
  (`waterway_uphill` and the others) come from a build stage too and follow the same rule: each of its tasks that adds
  a rule adds it to `Rule::is_build_only` and `troubleshooting.md`.
- **Acceptance (maintainer):** on Berchtesgaden 2048, 0 m of track short of the 6 m to a road, 0
  `road_rail_conflict`, 0 track on a road, road findings not worse. A place that cannot meet it is a
  `corridor_exception` finding with its cause from a fixed list (Task 15); nothing is missed silently.
  **Ruling (preflight):** the road-rule targets are "not worse than `c00`" (the maintainer's later decision in the
  ledger; spec section 9's absolute road numbers are read that way); the corridor targets (0 m short of the 6 m
  clearance, 0 `road_rail_conflict`, 0 track on a road) stay absolute. The results note says so.
- **Threads:** every parallel part runs in the build's own `rayon` pool (`--threads N`, `NAVES_THREADS`; Task 3),
  collects in input order and gives the same bytes for any thread count. Map runs of this plan use
  `NAVES_THREADS=4`. The pool is made inside `generate_from` from `Stages::threads`, so the GUI and the MCP build are
  capped too. No rayon float reduction (`par_iter().sum()`, `reduce` on `f64`): collect in order, then sum
  sequentially. A tracing subscriber set with `with_default` sees the spans of pool work (Task 3).
- **Caches** never change output: the same bytes with the cache cold, warm or off (`NAVES_CACHE=off`). A cache file
  is untrusted input: a file that does not parse is a miss.
- There is no wall-time limit. Times are measured and recorded (Tasks 1 and 4), not enforced.
- **Baseline.** The runs `b12d9` were made before PR #59 (overlay ends, end caps entered at `le`/`pe`, turning loops
  collapsed, overlay joints that depend on the ground). Road counts and road pieces changed with it, and with them the
  rail lines that read the roads. Task 1's run `c00` (joints) and `c00-grid` are the baseline of this plan; every
  later comparison is against them. The maintainer's absolute targets (spec section 9) stay as they are.
- A build with no two members side by side is byte-for-byte what it was before the corridor step.
- **Rails are on from Task 5** (`RAIL_ENABLED = true`); no later task sets it back. The rail-off identity is checked
  with `Stages { rail: false, .. }`. (`common.md` rule 8 is changed by the controller for this plan.)
- **Test helpers:** the rail fixture (`setup`, `project(proj, with_rail)`) lives in
  `crates/naves-export/tests/common/mod.rs`, created by Task 1; Task 5 adds `golden_text` and `assert_golden` there.
  Every test file that needs them has `mod common;`. Nothing is copied between test files.
- **Golden:** every task that changes the output of the rail fixture (Tasks 11 to 15, 17, 18, 19) runs
  `the_rail_fixture_builds_the_golden`; if it fails because of the change, bless `rail_on_golden.txt` with
  `NAVES_BLESS=1`, read the diff and explain it in the commit message.
- **Locate by name:** line numbers of `generate.rs` in the tasks below are from before Tasks 1 to 4 and will have moved;
  find code by function name.
- New dependencies only after the review AGENTS.md asks for, with the result in the commit message; `make deny` after.
- Commit trailer: `Co-Authored-By:` as the session's attribution says. One logical change per commit.

## Review Focus

1. **A road between a railway and a river with no room on either side:** expected the road stays between them at
   its limit, nothing swaps sides, the finding names all three ids, the build goes on. Task 8 test
   `a_road_squeezed_from_both_sides_stays_between_and_is_reported`.
2. **A road that crosses a track twice within 100 m:** expected both crossings stay, no third appears, the part
   between them is held or moves without touching the track. Task 8 test
   `a_road_crossing_twice_keeps_both_crossings`.
3. **A four-arm junction 3 m from a track:** expected the node moves with its roads, all four arms still end in it,
   a junction piece is still placed. Task 9 test `a_junction_beside_a_track_moves_with_all_its_arms` and Task 11 test
   `a_moved_junction_still_gets_its_piece`.
4. **A road tagged `naves:keep=yes`, or a bridge, lying on the track:** expected it does not move; the rail moves in
   the second pass or the run is reported as a `corridor_exception`. Task 12 test `a_kept_road_on_the_track_moves_the_rail_or_is_reported`.
5. **Object overrides on a stretch that was moved:** expected the build does not fail and warns once for the
   stretch. Task 11 test `overrides_on_a_moved_stretch_warn_once`.
6. **A side road that ends overlaid under a road the step moves:** expected its end is placed anew under the moved
   road and stays hidden (no new `overlay_end_shows`, no `road_gap`); the depth is decided again against the moved road
   (a fit is reused only for the same line, start, goal, pieces and rules: the fit does not read the road above).
   Task 11 test `a_road_ending_under_a_moved_road_stays_hidden`, Task 2 test
   `a_shared_memo_never_changes_a_placement`.

---

## File Structure

| File | Responsibility |
|---|---|
| `crates/naves-export/src/timing.rs` | span times per stage and function (Task 1) |
| `crates/naves-core/src/roadfit.rs` | the memo of fits within a build and its key (Task 2), the pruning (Task 2b), the store interface (Task 4) |
| `crates/naves-export/src/threads.rs` | the build's thread pool and its cap (Task 3) |
| `crates/naves-export/src/fitcache.rs` | fits on disk between builds, keyed by a hash of their inputs (Task 4) |
| `docs/research/2026-12-14-build-performance.md` | the measured times, before and after each performance task |
| `crates/naves-core/src/corridor.rs` | members, channels, room, public API, constants |
| `crates/naves-core/src/corridor/measure.rs` | neighbours, crossing zones, conflict runs |
| `crates/naves-core/src/corridor/solve.rs` | groups, the quadratic program, nodes, moved lines |
| `crates/naves-core/src/corridor/bank.rs` | bank ties for the height solves, slope strips between members |
| `crates/naves-core/src/corridor/drop.rs` | cutting a minor road out of a bed |
| `crates/naves-core/tests/corridor.rs` | integration and property tests |
| `crates/naves-export/src/corridor_stage.rs` | members from the graph, rails and water; the two passes; the report (not in `generate.rs`, which has 8900 lines) |
| `crates/naves-export/tests/corridor.rs` | builds of fixtures with the step |
| `crates/naves-export/tests/data/rail_on_golden.txt` | the rail-on golden |

---

## Phase 0: speed, then railways on

A build of the example with rails takes about 1230 s (840 s without). Tasks 1 to 4 come first so that the many map
runs of the later tasks are not that slow. Tasks 2 to 4 were planned again from Task 1's measurements (see
"Measured before Tasks 2 to 4" below); expected: a cold build about 150 s, a second build of the same map about 45 s.

### Task 1: Measure what is slow

**Files:** Create `crates/naves-export/src/timing.rs`, `crates/naves-export/tests/common/mod.rs` (the rail fixture),
`docs/research/2026-12-14-build-performance.md`; Modify `crates/naves-export/tests/generate.rs` (`setup` and
`project` move to `common`; it gets `mod common;`), `crates/naves-export/src/lib.rs`, `crates/naves-export/src/generate.rs` and `crates/naves-core/src/{roadfit,railwiden,
reroute,smooth,roadplace,junctions,profile,gridsolve,conform,surface,bridgekind}.rs` (spans only),
`crates/naves-export/examples/road-analysis.rs`,
`crates/naves/src/cli.rs` (`naves build --timings`), `docs/manual/src/cli.md`, `CHANGELOG.md`,
`docs/research/2026-12-12-railways-results.md` (the baseline after PR #59); Test `crates/naves-export/tests/timing.rs`

**Interfaces:**
- Produces: `tracing` spans at level `DEBUG` named `stage.<name>` around each stage the build already times and
  `fn.<module>.<function>` around: `fit_line_with`, `Lattice::new`, `place_widened_rails_with` and one span per
  stretch in it, the road placement (`place_network`; `place_with_shifts`, which runs up to three times; one span per
  chain in `Placer::place_chain`), the depth search of an end under another road (one span `fn.roadplace.end_depth`
  per end, with the number of depths tried: `overlay_end::candidate_depths`, a `fit_part` per depth at a free end,
  stopped after `STALL_TRIES` without gain), `find_junctions` and `held_links` (made again by
  `hold_levelled_crossings` and `add_lot_entries`; each calls `chain_holds` per chain), `profile::chain_of` (its
  overlay joints are found by bisection against the ground), `reroute_graph`, `smooth_graph`,
  `fit_bridges_with_rails`, `solve_clearing_tied`, the grid solve, `conform_held`, the surface painting, the rail
  placing loop.
  `pub struct SpanTimes` (a `tracing_subscriber::Layer`): per span name the calls, the summed busy time and the
  longest call, in a `BTreeMap`; `SpanTimes::table(&self) -> String`, one line `TIME <name> calls <n> total <s> max <s>`
  sorted by total. Times never reach `build/` or `report.json`. `SpanTimes::with_clock(clock: Arc<dyn Fn() -> Instant +
  Send + Sync>) -> SpanTimes` takes the clock a test injects (`new()` uses `Instant::now`). **Ruling (preflight):** the
  layer must also count spans that run on the build's pool threads; Task 3 copies the dispatcher into the pool and
  tests it (`spans_from_pool_threads_are_counted`).

- [ ] **Step 1: crate check.** `tracing-subscriber` for the layer (use it if the binary already depends on it, else
  review it); for the profiler run `samply` or `perf` as tools outside the repo (no dependency). Result in the
  commit message.
- [ ] **Step 2: failing tests.** First move `setup` and `project(proj, with_rail)` out of `tests/generate.rs` into
  `tests/common/mod.rs` (`tests/generate.rs` then has `mod common;` and still passes): `tests/timing.rs` and the later
  test files need the rail fixture and may not copy it. Tests: `span_times_sum_calls_and_time` (the clock is injected
  with `SpanTimes::with_clock`: two spans of one name, 2 s and 3 s → calls 2, total 5, max 3); `the_table_is_sorted_by_total`;
  `a_build_with_timings_writes_the_same_files` (the rail fixture from `common` with and without the layer: equal `build/`).
- [ ] **Step 3–4:** FAIL → implement → PASS.
- [ ] **Step 5: measure.** One joints run of the example at 2048 with the `TIME` table (rails on through
  `NAVES_RAIL=on`), output `c00-joints.out`, and one grid run, `c00-grid.out`: the baseline of this plan (see Global
  Constraints). The spans change no output, so these are also the counts after PR #59; put their rows beside `b12d9`
  in `docs/research/2026-12-12-railways-results.md` (new section "After the overlay ends"). And one profiler run of
  the same (`samply record` or `perf record -g` on the release example
  with `CARGO_PROFILE_RELEASE_DEBUG=line-tables-only`). Into the research note: the stage table, the 20 spans with
  the largest total, the 20 hottest functions of the profile, and for each of the top five one sentence on why (how
  often it runs, on what). **Deviation (controller ruling):** neither `perf` nor `samply` is installed on the host and no profiler will be installed, so `fn.roadfit.<part>` sub-spans measured on the `tests/timing.rs` rail fixture replace the profiler's 20 hottest functions.
- [ ] **Step 6:** `make fastcheck`; commit `feat: naves build --timings shows where a build spends its time`.


### Measured before Tasks 2 to 4 (re-plan of 2026-12-14)

Task 1's run `c00-joints` and one run with a temporary counter (a key over every input of `fit_line_with`, not
committed; `.superpowers/sdd/2026-12-13-rail-road-corridor/phase0-replan.md`) give:

- The build takes 1230 s; `fit_line_with` takes 1188 s of it in 10 922 calls. `Lattice::new` takes 1.5 s: the old
  Task 2 (a shared table of straight lengths) would save 0.1 % and is dropped.
- **7 599 of the 10 922 fits (70 %, 806 s of 1203 s) are repeats** of a fit with the same inputs earlier in the same
  build. Only 3 323 fits are new.
  - Roads: `place_network` places the network three times (no shifts, 27 shifts, 26 shifts). The second round has new
    inputs in 56 of 1 264 chains (169 of 2 940 fits), the third in none. Rounds two and three are 96 % and 100 %
    repeats (596 s).
  - Rails: 2 055 fits, of which 173 are new (83 s of 293 s). Every round of `place_widened_rails_with`, every
    `place_rail_lines_strict` inside it and the second `place_rails` (trackbed in water) fit every stretch again.
  - The depth search of an end under another road: 1 314 ends, 5 104 fits (3.9 per end; 881 ends take 4: the first
    depth and three without gain). Its fits are 56 % of a road round.
- Inside `fit_line_with` (sub-spans, release): the beam steps are 99.6 %; making the candidates (`expand`, two
  `Line::nearest` per candidate) 65 %, pruning them (sort, `seen`, `per_bucket`) 35 %. A step makes 7 315 candidates;
  434 of them (6 %) are within `COST_MARGIN` of the best of their bucket, 317 are kept. The 94 % that cannot be kept
  are still sorted and put into `seen`.
- The rounds of `place_network` do not need an incremental placement: `Placer::analyse` does not read the shifts, so
  the chains, their order and every fit before a shifted junction are the same; a memo of the fit gives the same
  saving with no change to the placer's logic. A chain that reads a moved junction misses by itself.

Order by gain and risk: Task 2 (memo: 67 % of the fit time, no change to any algorithm), Task 2b (pruning: about a
third of what is left), Task 3 (four cores), Task 4 (the memo on disk: a second build of the same map fits nothing).

### Task 2: A fit with the same inputs is made once per build

**Files:** Modify `crates/naves-core/src/roadfit.rs` (`FitKey`, `fit_key`, `FitMemo`; `FitError` gets `Clone` and
`PartialEq`), `crates/naves-core/src/catalog.rs` (the memo travels with the catalog), `crates/naves-core/src/roadplace.rs`
(every `fit_line` / `fit_line_with` call goes through the catalog's memo), `crates/naves-export/src/generate.rs`
(nothing but the counts in the timing table, see Step 5), `crates/naves-export/examples/road-analysis.rs` (prints
`FITMEMO asked <n> made <n>`), `docs/research/2026-12-14-build-performance.md`, `CHANGELOG.md`; Test
`crates/naves-core/tests/roadfit.rs`, `crates/naves-core/tests/roadplace.rs`, `crates/naves-core/tests/rail.rs`

**Interfaces:**
- Produces:

```rust
/// The key of one fit: SHA-256 (`sha2`, already a dependency) over every input of `fit_line_with` in a fixed byte
/// form: a tag `naves-fit-1`; the path (count, then each point's `f64::to_bits`, little endian); the start pose; the
/// goal (a byte for `Free`, `Fixed`, `Point`, then its numbers); every field of every piece (model as length and
/// UTF-8 bytes, family and kind by name, width, both ports); every field of the rules. Every list and string is
/// length-prefixed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct FitKey(pub [u8; 32]);
pub fn fit_key(path: &[(f64, f64)], start: Pose, goal: EndGoal, pieces: &[RoadPiece], rules: &FitRules) -> FitKey;

/// The fits of one build, by key. Thread-safe; the lock is not held while a fit is made (Task 3).
pub struct FitMemo { /* Mutex<BTreeMap<FitKey, Result<StretchFit, FitError>>>, two AtomicU64 counts */ }
impl FitMemo {
    pub fn new() -> FitMemo;
    /// `fit_line_with`'s result: the remembered one, or made, remembered and returned.
    pub fn fit(&self, path: &[(f64, f64)], start: Pose, goal: EndGoal, pieces: &[RoadPiece], rules: &FitRules)
        -> Result<StretchFit, FitError>;
    /// (asked, made).
    pub fn counts(&self) -> (u64, u64);
}
```

  `PieceCatalog` gets a field `fits: FitMemoHandle` (`#[serde(skip)]`, a new memo after reading or building a
  catalog; `Clone` shares it, `PartialEq` ignores it, `Debug` prints `FitMemo`) and `pub fn fits(&self) -> &FitMemo`.
  The placer (`Placer::fit_part`, `place_bridge`, `repair_port`) and the rail fit (`rail_stretch`) call
  `catalog.fits().fit(..)` instead of `fit_line` / `fit_line_with`. `fit_line` and `fit_line_with` stay as they are
  (the memo calls `fit_line_with`). Considered and not taken: a `&FitMemo` argument on `place_network`,
  `place_rail_lines_strict`, `place_widened_rails_with`, `place_rails`, `place_once`, `place_once_with`,
  `place_once_rails` and their callers (14 public signatures and about 60 test calls for one value that already
  travels with every one of them as the catalog). A build reads the catalog once, so the memo lives for one build; the
  GUI and the MCP server read it per build as well. Errors are remembered too (they are the same for the same input).

- [ ] **Step 1: failing tests** in `tests/roadfit.rs`:
  `a_memo_fit_is_the_fit` (a straight of 300 m, an S curve, a circle; goals `Free`, `Fixed`, `Point`; road rules and
  the rail rules of `synthetic_catalog()`: `memo.fit(..) == fit_line_with(..)`, asked twice: `counts() == (2, 1)` per
  input);
  `the_key_changes_with_every_input` (one point moved by one ulp (`f64::from_bits(bits + 1)`), the start heading, `Free`
  against `Point` at the same place, one piece's model name, `rules.slack_m`, two points `[(1,2)]+[(3,4)]` against
  one list split the other way: every key differs from the first; the same inputs give the same key);
  `errors_are_remembered` (one point: `Err(TooFewPoints)` twice, `counts() == (2, 1)`; a NaN point: `NotFinite`).
  In `tests/roadplace.rs`:
  `the_shift_rounds_fit_only_what_the_shifts_touch` (`offset_ladder(40.0, 6.0)`, whose junctions move: the network
  equals the one placed with a catalog whose memo is new (`PlacedNetwork: PartialEq`), `made < asked`, and
  `asked - made >= 3` — road 1's two fits and side road 3's fit are reused in round 2; `made < asked / 2` cannot
  hold on this fixture because round 1 alone makes 7 of the 12);
  `a_shared_memo_never_changes_a_placement` (`ladder_with_an_angled_side()` placed with a catalog, then the same
  features with the angled road moved 1 m with **the same** catalog, then again with a fresh catalog: the second and
  third placements are equal; this is also the case of a side road whose top road moved, Review Focus 6).
  In `tests/rail.rs` (`mod rail_fit`): `the_rail_rounds_fit_each_line_once` (`place_widened_rails` twice on the same
  stretches with one catalog: equal results, the second call makes no fit).
- [ ] **Step 2:** `cargo test -p naves-core --test roadfit memo --locked` and the two others (in the scope of Global
  Constraints) → FAIL (`FitMemo` not found).
- [ ] **Step 3:** implement. No algorithm changes: `fit_line_with` is untouched.
- [ ] **Step 4:** the new tests and `cargo test -p naves-core --test rail road_fits_are_unchanged` → PASS; the whole
  `naves-core` and `naves-export` tests pass unchanged (they must: the output is the same).
- [ ] **Step 5: measure.** `NAVES_RAIL=on NAVES_HEIGHT_SOLVE=joints` run of the release example at 2048 (wrapper as
  in `/var/tmp/naves-railways-runs/run-rail4.sh`, without `NAVES_RAIL_ONLY`), output `c01-joints.out`. Proof:
  `diff <(grep -vE '^TIM(E|ING) |^BUILD .* wall |^FITMEMO |^HEIGHTSOLVE |^COST ' c00-joints.out) <(grep -vE '^TIM(E|ING) |^BUILD .* wall |^FITMEMO |^HEIGHTSOLVE |^COST ' c01-joints.out)`
  is empty (every `RAIL`, finding, `BUILD objects` and analysis line equal). `fn.roadfit.fit_line_with` calls
  10 922 → about 3 323, total 1188 s → about 400 s; build wall 1230 s → about 430 s (expected; the measured numbers go
  into the performance note and the commit message). `FITMEMO asked 10922 made 3323` is printed to stdout.
- [ ] **Step 6:** `make fastcheck`; commit `perf: a fit with the same inputs is made once per build` with a
  `CHANGELOG.md` line (builds with roads or railways are about three times faster).

### Task 2b: The beam step does not sort what it cannot keep

**Files:** Modify `crates/naves-core/src/roadfit.rs` (`search`, `expand`), `docs/research/2026-12-14-build-performance.md`,
`CHANGELOG.md`; Test `crates/naves-core/tests/roadfit.rs`, `crates/naves-core/src/roadfit.rs` (`#[cfg(test)]`: the
old prune kept as a test oracle)

**Interfaces:**
- Produces: no public change. In `search`, before the sort, one pass finds the cheapest cost of each bucket (by
  `total_cmp`, as the sort orders them) and drops every candidate whose cost is above that plus `COST_MARGIN`
  (the same comparison the loop makes: `cost > best + COST_MARGIN`). Such a candidate is never kept today: it is
  rejected by the bucket check, and a later candidate with its key has the same bucket and a cost at least as high,
  so it is rejected too; dropping it from `seen` changes nothing. A step with a `NaN` cost (none on the example) keeps
  the old path: `NaN > x` is false, so such a candidate is not rejected by the margin and could be blocked in `seen` by
  a dropped one with its key. The sort then orders about 434 candidates instead of
  7 315. In `expand`, the second `nearest` (`mid`) is made after the progress check, not before it (a candidate that
  makes no progress is skipped without it). The candidate order (cost, parent, variant) is total, so
  `sort_unstable_by` with the same comparison gives the same order.
**Profile (perf, after Task 2, `/var/tmp/naves-railways-runs/perf/c01-top.txt`):** of all samples, `Line::nearest` 24 %, the `BTreeSet<(i64, i64, i64, i64)>` insert of `seen` 14 %, the candidate sort 10 %, `search` itself 9 %, `hypot` 6 %, `BTreeSet<String>::is_disjoint` (junctions, not the fit) 6.6 %. Pruning before the sort also shrinks `seen` to the kept candidates, so this task should remove most of the 14 % and the 10 %. Step 5 adds this table and one after the task (`perf record -F 99 -g` on a release build with `-C force-frame-pointers=yes` and `CARGO_PROFILE_RELEASE_DEBUG=line-tables-only` in its own target folder under `/var/tmp`, started from the worktree; `perf_event_paranoid` is 1) to the performance note.

- [ ] **Step 1: failing tests**: `the_pruned_step_keeps_what_the_old_one_kept` (a unit test next to `search`: the
  old prune moved into `#[cfg(test)] fn prune_reference`, the new one `fn prune`; 2 000 random candidate lists, fixed
  seed, costs with ties, equal keys, one bucket and many, a few `NaN` and `-0.0` costs: the kept states and the arena
  are equal; `-0.0` and `NaN` lists included on purpose); `fits_are_bitwise_unchanged` (`tests/roadfit.rs`: 200 random lines (fixed seed, 50 m to 3 km, road and
  rail rules, all three goals): the pieces of today's fit, written to `tests/data/fit_golden.txt` with `f64::to_bits`
  before this task, are equal after it). The golden file is written in Step 1 from the code before the change, so the
  test passes before and must still pass after; the reference test fails first (`prune` not found).
- [ ] **Step 2–4:** FAIL → implement → PASS; `cargo test -p naves-core --test rail road_fits_are_unchanged` passes.
- [ ] **Step 5: measure.** Run as in Task 2, output `c02-joints.out`; the same empty `diff` against `c00-joints.out`.
  Expected: `fn.roadfit.beam_prune` from 35 % of the beam time to under 5 %, `fit_line_with` about 400 s → about
  280 s, build about 430 s → about 310 s.
- [ ] **Step 6:** `make fastcheck`; commit `perf: the fit's beam step prunes before it sorts` with a `CHANGELOG.md` line.

### Task 2c: The nearest point on a line and the ring of a junction are found without scanning

**Files:** Modify `crates/naves-core/src/roadfit.rs` (`Line::nearest`, `expand`), `crates/naves-core/src/junctions.rs`
(the ring of a junction, the overlay line of a junction), `docs/research/2026-12-14-build-performance.md`,
`CHANGELOG.md`; Test `crates/naves-core/tests/roadfit.rs`, `crates/naves-core/tests/junctions.rs`

**Interfaces:**
- Produces: no public change, no change of output (bit for bit).
- `Line::nearest` is the largest item of the profile after Task 2b (24 % of all samples after Task 2). First find out
  with `perf annotate` and counts where its time goes (the window `lo..hi` per call, the segments probed, the block
  boxes). Then make it cheaper without changing a result: e.g. a narrower window from the parent candidate's station
  (a child is within the piece's chord of its parent), the seed block taken from the parent's segment, `hypot`
  replaced by a squared distance where only the order is compared (the returned distance is still `hypot` of the
  same numbers). Every shortcut must return the same `Near` (distance, `s`, tangent, ties broken as today).
- The rings of `junctions.rs` are looked up from a map of stretch id to ring (built once per call of the function that
  has the rings), not by `is_disjoint` over every ring (6.6 % of all samples); the first ring in the old order wins,
  as `find` does today. The same for the overlay line of a junction where it scans lines with `is_disjoint`.
- [ ] **Step 1: failing tests**: `nearest_is_the_scan` (`tests/roadfit.rs` through the public fit, or a unit test
  next to `Line`: 5 000 random points and windows on random lines of 2 to 2 000 points, fixed seed, `-0.0`, a window of
  one segment, a point on a joint, equal distances to two segments: the new `nearest` equals the plain scan of every
  segment (kept as `#[cfg(test)] fn nearest_reference`), bit for bit); `the_ring_of_a_junction_is_the_first_that_shares_a_stretch`
  (`tests/junctions.rs`: two rings that share a stretch with one junction; the one first in the old order is taken).
  `fits_are_bitwise_unchanged` of Task 2b must still pass.
- [ ] **Step 2–4:** FAIL → implement → PASS.
- [ ] **Step 5: measure.** Run as in Task 2, output `c02c-joints.out`; the same empty `diff` against `c00-joints.out`; a
  `perf` profile as in Task 2b, before and after, into the performance note.
- [ ] **Step 6:** `make fastcheck`; commit `perf: nearest points and junction rings without scanning` with a
  `CHANGELOG.md` line (together with Task 2b's if the two land in one release).

### Task 3: Independent work runs on several cores, under a cap

**Files:** Create `crates/naves-export/src/threads.rs`; Modify `crates/naves-export/src/generate.rs` (`Stages::threads`;
`generate_from` makes the pool and runs the build in it), `crates/naves-export/src/lib.rs` (`mod threads`),
`crates/naves/src/gui/worker.rs` and `crates/naves/src/gui/edit/e2e.rs` (only where they build `Stages` by literal: they
get `..Stages::DEFAULT`), `crates/naves-core/src/roadfit.rs` (`search`, `FitMemo::prefetch`),
`crates/naves-core/src/roadplace.rs` (the depth search of an end), `crates/naves/src/cli.rs` (`naves build --threads N`),
`crates/naves-export/examples/road-analysis.rs`, `docs/manual/src/cli.md`, `CHANGELOG.md`,
`docs/research/2026-12-14-build-performance.md`; Test `crates/naves-export/tests/threads.rs`,
`crates/naves-core/tests/roadfit.rs`, `crates/naves-core/tests/roadplace.rs`, `crates/naves-core/tests/rail.rs`

**Interfaces:**
- Produces: `pub fn threads(asked: Option<usize>, env: &dyn Fn(&str) -> Option<OsString>) -> Result<usize, BuildError>`
  (`--threads`, else `NAVES_THREADS`, else half the cores, at least 1; 0 and a value that is no number are an
  error); `pub fn in_pool<T: Send>(threads: usize, work: impl FnOnce() -> T + Send) -> Result<T, BuildError>` (a
  `rayon::ThreadPool` of its own, `install`; no global pool is configured). The pool is built with
  `spawn_handler`/`start_handler` so that each worker takes over the caller's tracing dispatcher
  (`tracing::dispatcher::get_default`, then `dispatcher::set_default` in the worker, guard kept for the thread's life):
  a subscriber set with `with_default` (thread-local, as tests and `--timings` set it) then sees the spans of pool
  work. `Stages` gets `threads: Option<usize>` (default `None`); `generate_from` resolves it with `threads()` and
  runs the whole build in `in_pool`, so every caller of `generate_from` (CLI, GUI worker, MCP) is capped, not only
  the CLI and the example. The `par_iter`s the build already has (`heightmap`, `smooth`, `render`, `reroute`,
  `surface`) ran in rayon's global pool on every core; in the build's pool they are capped too. Tests pass the count in
  `Stages::threads` instead of wrapping the call in `in_pool`. No parallel float reduction anywhere (collect, then sum
  sequentially). Parallel, each collected in input order:
  - **inside a fit** (all 3 323 fits, roads and rails): in `search`, the frontier's states are expanded with
    `par_iter` when the step has at least `PAR_MIN_STATES` (8) states, each into its own `Vec`, concatenated in
    frontier order: the candidate list is the one `expand` makes today. This is the 65 % of the beam time that
    `candidates` takes; the prune (Task 2b) stays sequential.
  - **the depth search of an end under another road:** `pub fn FitMemo::prefetch(&self, asks: &[(Vec<(f64, f64)>,
    Pose, EndGoal)], pieces: &[RoadPiece], rules: &FitRules)` fits the asks that are not remembered yet, in parallel,
    and remembers them. Before its loop, the depth search prefetches the trial lines of the first
    `min(STALL_TRIES + 1, threads)` depths (all depths of `candidate_depths` start at the same pose); the loop itself is
    unchanged and takes its fits from the memo, so it stops where it stops today. 881 of 1 314 ends take exactly four
    depths; a fit made for an end that stops at the first depth (199 ends) is wasted work on an idle core, not a change.
  - Not parallel, with the reason in the performance note: the road chains (the placer collects `fixed`, `found`,
    `through_gaps`, `gaps` and `ends_showing` as it goes and `overlay_at` changes the trims of other chains; with the memo
    the rounds two and three cost about 20 s, round one runs its fits on all cores already); the rail lines
    (`place_rail_lines_strict` decides the turnouts of a switch in one line and reads them in the next; 83 s of new
    fits, which run on all cores inside the fit).
  Nothing parallel writes to shared state except the memo, whose value for a key is the same whoever makes it first.

**Ruling (Task 2 review):** with parallel callers two threads can miss on one key at once. `FitMemo` then counts `made` only when its insert adds the entry (the second finds it there and does not count), so `made` is the number of distinct keys and `FITMEMO` stays the same for any thread count; a test asks one key from four threads at once and expects `made == 1`.

- [ ] **Step 1: failing tests**: `the_cap_comes_from_the_option_then_the_variable_then_half_the_cores`;
  `a_build_is_the_same_bytes_with_one_and_with_four_threads` (the rail fixture of `tests/common/mod.rs` and one road
  fixture, built with `Stages { threads: Some(1), .. }` and `Some(4)`: equal objects, findings and warnings, equal
  heightmap and surface bytes, equal `build/` files); `a_fit_is_the_same_on_one_and_on_four_threads` (core,
  `tests/roadfit.rs`: the 200 lines of Task 2b's golden fitted inside `rayon::ThreadPoolBuilder` pools of 1 and 4
  threads: equal to the golden); `the_depth_search_takes_the_same_depth_with_prefetch` (core, `tests/roadplace.rs`:
  the features of `a_track_ends_covered_under_a_bending_street` placed in pools of 1,
  2 and 3 threads: equal networks, same `ends_showing`); `rail_fits_are_unchanged_by_the_thread_count` (core: 1, 2
  and 3 threads on the synthetic rail network); `spans_from_pool_threads_are_counted` (a `SpanTimes` set with
  `with_default`; 30 spans opened inside `in_pool(3, ..)` from a `par_iter`: the table says 30 calls);
  `the_build_uses_no_more_threads_than_asked` (`rayon::current_num_threads()` read inside the pool).
- [ ] **Step 2–4:** FAIL → implement → PASS.
- [ ] **Step 5: measure.** Run as in Task 2 with `NAVES_THREADS=1` (`c03-joints-t1.out`) and `NAVES_THREADS=4`
  (`c03-joints.out`): both give the same empty `diff` against `c00-joints.out`. Expected with four threads:
  `fit_line_with` (summed over threads, so read the build wall) about 280 s of work in about 110 s of wall time; build
  about 310 s → about 150 s. The `TIME` tables of both runs into the performance note.
- [ ] **Step 6:** `make fastcheck`; commit `perf: fits use several cores, capped by --threads` with a `CHANGELOG.md`
  line.

### Task 4: Fits are kept between builds

**Files:** Create `crates/naves-export/src/fitcache.rs`, `fuzz/fuzz_targets/fit_cache_read.rs`,
`fuzz/corpus/fit_cache_read/`; Modify `crates/naves-core/src/roadfit.rs` (`serde` on `StretchFit` and `FitPiece`;
`FitStore`; `FitMemo::with_store`), `crates/naves-core/src/catalog.rs` (`PieceCatalog::with_fit_store`),
`crates/naves-export/src/generate.rs` (the build's catalog gets the store), `crates/naves-export/src/lib.rs`
(`mod fitcache`), `crates/naves/src/cli.rs` (`naves build --no-cache`), `crates/naves-export/examples/road-analysis.rs`
(its own placement after the build reads the same store), `docs/manual/src/cli.md`,
`docs/manual/src/troubleshooting.md`, `CHANGELOG.md`, `docs/research/2026-12-14-build-performance.md`; Test
`crates/naves-export/tests/fitcache.rs`, `crates/naves-core/tests/roadfit.rs`

**Interfaces:**
- Produces:

```rust
// naves-core, roadfit.rs
/// Bumped by every change to `fit_line_with` (and what it calls) that changes a result.
pub const FIT_EPOCH: u32 = 1;
/// Where fits are kept beyond one build. `get` returns only a fit that `check_fit` accepts.
pub trait FitStore: Send + Sync {
    fn get(&self, key: &FitKey) -> Option<StretchFit>;
    fn put(&self, key: &FitKey, fit: &StretchFit);
}
impl FitMemo { pub fn with_store(store: Arc<dyn FitStore>) -> FitMemo; }  // memo first, then the store, then the fit
/// A fit read from a store is untrusted: every model must be one of `pieces`, every number finite, at most
/// `MAX_STORED_PIECES` (100 000) pieces.
pub fn check_fit(fit: &StretchFit, pieces: &[RoadPiece]) -> bool;

// naves-export, fitcache.rs
/// A cache file larger than this is a miss; `get` checks the size before it reads.
pub const MAX_ENTRY_BYTES: u64 = 16 * 1024 * 1024;
/// The folder is trimmed to this size after a build, oldest files first.
pub const MAX_CACHE_BYTES: u64 = 2 * 1024 * 1024 * 1024;
pub struct FitCache { /* the folder <cache_dir>/fit/<FIT_EPOCH>/ */ }
impl FitCache {
    pub fn open(cache_dir: &Path) -> FitCache;                 // removes folders of other epochs
    pub fn trim(&self);                                        // to MAX_CACHE_BYTES, by modification time
}
impl FitStore for FitCache { /* one file per key, <hex[0..2]>/<hex>.json, holding the key's hex and the fit */ }
```

  The key is Task 2's `FitKey` with `FIT_EPOCH` and the crate version put in front of the hashed bytes. It holds every
  input of the fit, so a change of the line, a start, a goal, the pieces as read (a change in how the catalog reads a
  piece, as the end caps of PR #59) or the rules misses by itself; only a change of the fit's code needs the epoch.
  A hit sets the file's modification time (so `trim` removes the least used). `put` writes a temp file in the same
  folder and renames it; an error is logged, never fatal. Values are `serde_json` with `float_roundtrip` (the feature
  the crates already have), so a fit read back is bit for bit the fit written. `NAVES_CACHE=off` and `--no-cache`
  build without the store (the memo of Task 2 stays). Tests and CI build with the cache in a `TempDir`. Considered and
  not taken: a key per chain or per stretch with the DEM window and the road lines near it (the old Task 4): the fit
  reads neither, and a key per fit reuses everything a chain key would and more (the parts before a moved junction).

- [ ] **Step 1: crate check** against AGENTS.md "Dependencies": `cacache` (content-addressed folder), `cached`,
  `moka` (memory only) for the store; `postcard` and `bincode` for the encoding. Expected outcome: the store is
  about 80 lines over `sha2`, `serde_json` and `tempfile`, all in the tree; a crate is taken only if its review
  passes and it does more than that. The commit message has the result per crate.
- [ ] **Step 2: failing tests**: `a_warm_build_is_the_same_bytes_as_a_cold_one_and_as_one_without` (the rail
  fixture three ways: equal objects, findings, heightmap, `build/`); `a_second_build_fits_nothing_again` (the cold
  build's `TIME` calls of `fn.roadfit.fit_line_with` are above 0 and the warm build's are 0; the spans reach the
  test's subscriber from the build's pool, Task 3); `moving_one_road_fits_only_what_reads_it` (one way of the road
  fixture moved by 3 m: the warm build's fits are fewer than a tenth of the cold build's, and the build equals a cold
  build of the moved fixture); `the_fit_epoch_is_bumped_when_fits_change` (core, `tests/roadfit.rs`: the SHA-256 over
  Task 2b's golden fits equals a constant written next to `FIT_EPOCH`; the failure message says to bump `FIT_EPOCH`
  and the constant together); `a_stored_fit_with_a_foreign_model_is_a_miss` (a cache file whose fit names a model
  that is not in the pieces, or holds a NaN: the fit is made, the build is unchanged); `a_damaged_cache_file_is_a_miss`
  (truncated, empty, other JSON, another key's hex inside; a file over `MAX_ENTRY_BYTES` is not read);
  `another_epoch_s_folder_is_removed`; `the_cache_is_trimmed_oldest_first`;
  `two_builds_at_once_do_not_break_each_other` (two threads `put` and `get` the same key).
- [ ] **Step 3–4:** FAIL → implement → PASS. The fuzz target feeds bytes to `get` for a fixed key; its seeds run in
  `make test`.
- [ ] **Step 5: measure.** With `NAVES_THREADS=4` and an empty cache folder: a cold run (`c04-cold.out`), a warm run
  (`c04-warm.out`), and a warm run after moving one road in a copy of the example (`c04-moved.out`). `c04-cold` and
  `c04-warm` give the same empty `diff` against `c00-joints.out`; `c04-moved` against a cold run of the moved copy.
  Expected: warm, `fit_line_with` 0 calls and the build about 150 s → about 45 s (what is not fitting: 42 s in `c00`);
  the example's own placement after the build (about 980 s of its 2205 s wall in `c00`) hits as well. Three `TIME`
  tables and one table of the build times of `c00` to `c04` into the performance note.
- [ ] **Step 6:** manual: where the cache is, `--no-cache`, `NAVES_CACHE=off`, that deleting it is safe, its size
  limit. `make fastcheck`; commit `perf: fits are kept between builds and reused where their input did not change`.

### Task 5: Railways are on

**Files:** Modify `crates/naves-core/src/rail.rs:23`, `crates/naves-export/tests/generate.rs:575-640`,
`crates/naves-export/tests/common/mod.rs` (Task 1 made it),
`crates/naves-export/examples/road-analysis.rs` (rails on unless `NAVES_RAIL=off`),
`docs/manual/src/getting-started.md` (lines 206, 814, 842), `docs/manual/src/troubleshooting.md` (lines 121, 668),
`CHANGELOG.md`, `docs/research/2026-12-12-railways-results.md` (a line at the top: on since this commit),
`docs/superpowers/specs/2026-11-28-rail-and-water-design.md` (5.9: rails on by the maintainer's decision of
2026-12-13); Create `crates/naves-export/tests/data/rail_on_golden.txt`

**Interfaces:**
- Produces: `RAIL_ENABLED = true` (from here on it stays true; the rail-off identity is checked with
  `Stages { rail: false, .. }`); test helper `golden_text(out: &Generated) -> String` in
  `crates/naves-export/tests/common/mod.rs` (not in `tests/generate.rs`: the test files of Tasks 11 and later need it;
  `tests/generate.rs` has `mod common;`): one line per object (`id model x y z yaw pitch scale`, positions to the
  millimetre, angles to 0.001 degree), then one per finding (`rule id message`), then the warnings, sorted by id;
  and `assert_golden(file: &str, text: &str)`, new as well (it compares with `tests/data/<file>`; `NAVES_BLESS=1`
  rewrites the file). `naves-core/tests/rail.rs` has a `golden_text` of its own; it is not this one.

- [ ] **Step 1: failing tests**: change `the_default_follows_the_constant` to expect `"true"`; keep
  `with_rail_off_the_build_is_unchanged` as it is (it passes `stages(false)`); add

```rust
#[test]
fn the_rail_fixture_builds_the_golden() {
    let (_dir, env, proj) = setup();
    let p = project(&proj, true);
    let out = generate_with(&proj, &p, &env.tools(), Stages::DEFAULT, &quiet).unwrap();
    assert!(out.features.iter().any(|f| matches!(f.kind, FeatureKind::Rail { .. })));
    assert_golden("rail_on_golden.txt", &golden_text(&out));
}
```

- [ ] **Step 2:** run → FAIL (`"false"`, no golden file).
- [ ] **Step 3:** set the constant; write the golden with `NAVES_BLESS=1`; read the file once (it must contain
  `rail/` objects).
- [ ] **Step 4:** manual: railways are built; a section "Known limits" in `troubleshooting.md#railways` with the open
  items of spec section 10 (no turnouts at 1:2, narrow-gauge fallback, grid crossing steps, rail bridges in the grid
  solve, track still on roads until the corridor step). `make docs`.
- [ ] **Step 5:** run the whole workspace tests (`cargo test --workspace --all-targets --locked`): tests that relied
  on rails being off by default get `Stages { rail: false, ..Stages::DEFAULT }` only where they test road-only
  behaviour; list them in the commit message.
- [ ] **Step 6:** `make fastcheck`; commit `feat: railways are built (the rail stage is on)`.

---

## Phase A: the model and the measure

### Task 6: Members, channels and the room between them

**Files:** Create `crates/naves-core/src/corridor.rs`; Modify `crates/naves-core/src/lib.rs`; Test
`crates/naves-core/tests/corridor.rs`

**Interfaces:**
- Produces:

```rust
pub type Pt = (f64, f64);
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Kind { Road, Rail, Water }
/// `Ord` and `Hash` (and `Serialize`/`Deserialize` if `FeatureKind` derives them): the water plan keeps it in
/// `FeatureKind::Waterway` and keys a `BTreeMap` by it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum WaterClass { River, Stream, Creek }
/// The cross-section of a waterway.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Channel { pub bed_m: f64, pub depth_m: f64, pub bank_slope: f64 }
impl Channel {
    pub fn of(class: WaterClass, width_m: Option<f64>) -> Channel;
    pub fn top_m(&self) -> f64;
}
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Side { Left, Right }
/// More half width on one side over a part of the line (a platform).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Extra { pub from_m: f64, pub to_m: f64, pub side: Side, pub half_m: f64 }
/// Why a part of a line does not move, or why a run lacks room.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Cause { Bridge, Tunnel, Crossing, KeptByTag, Lot, Roundabout, MapEdge, BetweenTwo, AtLimit, WouldSplitNetwork, OnlyAccess, RailFitBreaks, Platform }
/// A part along a line that does not move, in metres from its start, with its cause and the id of what holds it.
#[derive(Debug, Clone, PartialEq)]
pub struct Hold { pub from_m: f64, pub to_m: f64, pub cause: Cause, pub by: String }
#[derive(Debug, Clone, PartialEq)]
pub struct Member {
    pub id: String,
    pub kind: Kind,
    pub line: Vec<Pt>,
    pub nodes: [i64; 2],              // roadnet::NO_NODE where there is none
    pub half_m: f64,
    pub extras: Vec<Extra>,
    pub margin_m: f64,
    pub cut_slope: Option<f64>,       // rise over run of its cut, towards a neighbour that lies higher; None: the neighbour's
    pub fill_slope: Option<f64>,      // rise over run of its fill, towards a neighbour that lies lower; None: the neighbour's
    pub weight: f64,
    pub max_move_m: f64,
    pub min_radius_m: f64,
    pub holds: Vec<Hold>,             // parts along the line that do not move (Task 11 fills them)
    pub free: bool,                   // false: measured only, never moved
    pub droppable: bool,
}
impl Member {
    pub fn road(id: &str, line: Vec<Pt>, nodes: [i64; 2], width_m: f64, min_radius_m: f64) -> Member;
    pub fn rail(id: &str, line: Vec<Pt>, nodes: [i64; 2], bed_m: f64, min_radius_m: f64) -> Member;
    pub fn water(id: &str, line: Vec<Pt>, nodes: [i64; 2], channel: Channel, class: WaterClass) -> Member;
    pub fn half_at(&self, along_m: f64, side: Side) -> f64;
}
/// The least distance between the centre lines of `a` (at `along_a`) and `b` (at `along_b`) that run side by side;
/// `b_is_left_of_a` picks the sides; `dz = z(a) − z(b)` is the height difference of their surfaces (0 on level
/// ground). Where `a` is higher, the slope between them is `a`'s `fill_slope`; where `a` is lower, it is `a`'s
/// `cut_slope`; a `None` takes the other member's (`b`'s `cut_slope` when `a` is higher, `b`'s `fill_slope` when lower).
pub fn room(a: &Member, along_a: f64, b: &Member, along_b: f64, b_is_left_of_a: bool, dz: f64) -> f64;
/// Something with an outline that never moves and that members keep `margin_m` from: a lake, a pond, a river's area.
#[derive(Debug, Clone, PartialEq)]
pub struct Obstacle { pub id: String, pub outline: Vec<Pt>, pub margin_m: f64 }
pub const SLOPE_ROOM_MAX_M: f64 = 6.0;
pub const STEP_M: f64 = 4.0;
```

- [ ] **Step 1: failing tests** (`tests/corridor.rs`):

```rust
#[test]
fn a_track_needs_six_metres_to_the_edge_of_a_road() {
    let rail = Member::rail("r", line(), NONE, 5.0, 115.0);
    let road = Member::road("a", line(), NONE, 6.0, 12.0);
    assert_close(room(&rail, 0.0, &road, 0.0, true, 0.0), 6.0 + 3.0);
    assert_close(room(&rail, 0.0, &road, 0.0, true, 0.0) - road.half_m, railclear::RAIL_ROAD_CLEARANCE_M);
}
#[test]
fn channels_have_the_design_s_top_widths() {
    assert_close(Channel::of(WaterClass::River, None).top_m(), 21.0);
    assert_close(Channel::of(WaterClass::Stream, None).top_m(), 4.2);
    assert_close(Channel::of(WaterClass::Creek, None).top_m(), 2.3);
    assert_close(Channel::of(WaterClass::Stream, Some(5.0)).top_m(), 6.2);
}
#[test]
fn odd_widths_fall_back_to_the_class() { /* Some(0.0), Some(-1.0), Some(f64::NAN), Some(1e9) → the class bed; a width above 200 m is not believed */ }
#[test]
fn a_stream_needs_four_point_six_metres_to_a_road_s_edge_and_seven_point_six_to_a_track() { /* 4.6, 7.6; river 13.0, 16.0; creek 3.65, 6.65 */ }
#[test]
fn a_height_difference_adds_the_slope_s_width_up_to_six_metres() {
    // rail (fill 0.5) 2 m above a road, dz = +2.0: +4.0; 5 m above, dz = +5.0: +6.0 (cap);
    // the rail (cut 1:1.5) 2 m below the road, dz = −2.0: +3.0, its cut slope
}
#[test]
fn a_platform_widens_its_side_only_over_its_length() { /* Extra from 20 to 80 on the left: half_at(50, Left) > half_at(50, Right) == half_at(10, Left) */ }
```

- [ ] **Step 2–4:** FAIL (`corridor` not found) → implement (weights, limits and margins as constants with the
  Global Constraints' values, each with a doc comment naming spec 4.1; `WaterClass`, `Kind` with the derives above;
  `Cause` and `Hold` as above, Tasks 11, 12 and 15 fill and use them) → PASS.
- [ ] **Step 5:** `make fastcheck`; commit `feat: the corridor model: roads, rails and channels with their room`
  (no changelog line: nothing visible yet).

### Task 7: Measuring where room is short, for all three kinds

**Files:** Create `crates/naves-core/src/corridor/measure.rs`; Modify `crates/naves-core/src/corridor.rs`
(`mod measure`), `crates/naves-core/src/railclear.rs`
(`zone_reach`, `densify`, `nearest` become `pub(crate)` and are used, not copied),
`crates/naves-core/src/features.rs` (`WaterLine` gets the way id and `intermittent`),
`crates/naves-export/src/lib.rs` (`mod corridor_stage`), `crates/naves-export/examples/road-analysis.rs`,
`docs/research/2026-12-12-railways-results.md`; Create `crates/naves-export/src/corridor_stage.rs` (members only);
Test `crates/naves-core/tests/corridor.rs`

**Interfaces:**
- Consumes: Task 6.
- Produces:

```rust
/// A run where two members are closer than their room.
#[derive(Debug, Clone, PartialEq)]
pub struct Run {
    pub a: usize, pub b: usize,          // indices into the members, a < b
    pub at: Pt,                          // the worst sample, on a
    pub length_m: f64,
    pub gap_m: f64,                      // edge to edge at the worst sample; below 0: they overlap
    pub short_m: f64,                    // the worst shortfall
    pub summed_m2: f64,                  // shortfall × length, summed sequentially in sample order
}
pub struct Ground<'a>(pub &'a (dyn Fn(Pt) -> f64 + Sync));   // surface height at a point; Sync: groups are solved in parallel (Task 11)
/// `b` of a run against an obstacle is `members.len() + its index`.
pub fn conflicts(members: &[Member], obstacles: &[Obstacle], ground: Option<&Ground<'_>>) -> Vec<Run>;
/// The pairs of samples that are neighbours (for the solve): member, sample, member, sample.
pub fn neighbours(members: &[Member]) -> Vec<(usize, usize, usize, usize)>;
/// How often the lines of two members cross, for every pair that does.
pub fn crossings(members: &[Member]) -> BTreeMap<(usize, usize), usize>;
```
  `naves_export::corridor_stage::members(graph: &RoadGraph, rails: &Rails, water: &[WaterLine], catalog: &PieceCatalog,
  tracks: &dyn Fn(&Stretch) -> u8, water_free: bool) -> Vec<Member>`: roads free, rails free, water `free:
  water_free` (false until Task 17; spec 8); river and canal → `River`, stream → `Stream` (an intermittent stream →
  `Creek`), ditch and drain → `Creek`; rail trackbeds, rail tunnels and non-rail families are left out; road tunnels
  are members and are held whole (Task 11). `features::WaterLine` gets the way id and `intermittent`; a water member's
  channel is `Channel::of(class, width_m)` with the raw `Option<f64>` width, never `WaterLine::width()` (its 2, 6 and
  10 m defaults are not the channel's). `CorridorReport::ids` (Task 11) lists the members in order, then the
  obstacles, so the `a` and `b` of a run name either.

- [ ] **Step 1: crate review** for the neighbour search: `rstar` (candidate), against AGENTS.md "Dependencies". If it
  passes: `cargo add rstar -p naves-core`, `make deny`. If not: a grid of buckets of 32 m over the samples in
  `measure.rs`. The commit message has the result either way.
- [ ] **Step 2: failing tests**: `a_road_four_metres_from_a_track_is_one_run_two_metres_short` (straight 200 m pair:
  one `Run`, `short_m` 2.0, `length_m` within 8 m of 200); `a_crossing_is_not_a_run` (road crossing at 60 degrees:
  none); `a_road_that_crosses_and_then_runs_along_is_a_run_after_the_zone`; `a_stream_beside_a_road_is_measured`
  (stream 2 m from a 6 m road's edge: `short_m` 2.6); `lines_far_apart_have_no_run`;
  `crossings_counts_each_pair` ; proptest `conflicts_never_panics_and_is_finite` (random lines incl. doubled points,
  two-point lines, lines shorter than the step; fixed seed, regression file in the repo).
- [ ] **Step 3–4:** FAIL → implement → PASS.
- [ ] **Step 5:** `road-analysis` prints, when rails are on: `CORRIDOR before <kindA> <idA> <kindB> <idB> at (x, y)
  gap <m> short <m> over <m>` per run and `CORRIDOR short_m road_rail <m> road_water <m> rail_water <m>` and
  `CORRIDOR crossings road_rail <n> road_water <n> rail_water <n>`. The existing `RAIL clearance_*` lines stay.
- [ ] **Step 6: baseline run** (`c04-joints.out`): record the three `CORRIDOR short_m` sums and crossing counts in
  `docs/research/2026-12-12-railways-results.md` (new section "Corridor: before"), with the metres of
  `RAIL clearance_after` of the same run (1606 m in `b12d9`, before PR #59) beside the `road_rail` sum and one
  sentence on why they differ (the slope term's cap).
- [ ] **Step 7:** `make fastcheck`; commit `feat: road-analysis measures the room between roads, rails and water`.

---

## Phase B: making room between roads and rails

### Task 8: The solve for one group

**Files:** Create `crates/naves-core/src/corridor/solve.rs`; Test `crates/naves-core/tests/corridor.rs`

**Interfaces:**
- Consumes: Tasks 6, 7; `qp::{Problem, Row, solve}`; `smooth::{resample, simplify_line, radius_at}`.
- Produces:

```rust
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Params { pub rails_free: bool, pub rail_slope_per_m: f64, pub rail_radius_factor: f64 }
impl Params { pub const FIRST: Params; /* rails held */ pub const SECOND: Params; /* 1/25, 1.0 */ pub const RETRY: Params; /* 1/50, 1.5 */ }
#[derive(Debug, Clone, PartialEq)]
pub struct Solution {
    pub lines: Vec<Vec<Pt>>,             // per member; the member's own line where it did not move
    pub nodes: BTreeMap<i64, Pt>,        // new position of every node that moved
    pub moved_m: Vec<f64>,               // per member, the furthest any sample moved
    pub left: Vec<Run>,                  // conflicts of the moved lines
}
#[derive(Debug, thiserror::Error)]
pub enum CorridorError { #[error("the corridor solve failed for the group at ({0:.0}, {1:.0}): {2}")] Solve(f64, f64, String) }
pub fn solve(members: &[Member], obstacles: &[Obstacle], ground: Option<&Ground<'_>>, params: Params) -> Result<Solution, CorridorError>;
pub const TAPER_M: f64 = 60.0;
/// The solve asks for `room + ROOM_SLACK_M`: linearised room rows and the 0.05 m simplification leave centimetres,
/// and Task 16 requires 0 m short (measured as `railclear` does, `SHORT_TOLERANCE_M`).
pub const ROOM_SLACK_M: f64 = 0.1;
```
  Unknowns, cost and rows exactly as spec 5.3: offsets along each sample's left normal; room rows from `neighbours`
  linearised with the unit vector between the two samples and asking for `room + ROOM_SLACK_M`; `0 ≤ slack ≤ room`; bend rows only where the line is within
  its tightest bend before; bounds `±max_move_m`; holds and everything outside group + `TAPER_M` at 0. A group whose
  solve fails keeps its lines and is returned in `left` (the error is for input that cannot be posed at all). A moved
  line is its samples simplified to 0.05 m. A member that did not move returns the identical `Vec`.

- [ ] **Step 1: failing tests**:

```rust
#[test]
fn a_road_on_a_track_moves_until_the_track_has_its_room() {
    // rail straight along x, 400 m; 6 m road along it 2 m to the north, 300 m, both ends 50 m inside;
    // the road's ends are `NONE` nodes: free samples (Task 9 keeps that)
    let s = solve(&[rail(), road()], &[], None, Params::FIRST).unwrap();
    assert_eq!(s.lines[0], rail().line);
    assert!(s.left.is_empty());
    assert!(min_distance(&s.lines[1][..], &rail().line) >= 9.0);           // 6.0 to the edge + half the road (the rows ask for 9.0 + ROOM_SLACK_M)
    assert!(s.lines[1].iter().all(|p| p.1 > 0.0));                          // still north of the track
    assert!(tightest_radius(&s.lines[1]) >= 12.0);
}
#[test] fn the_ends_of_a_moved_line_stay_where_they_were_when_held() {}
#[test] fn a_member_far_from_any_neighbour_is_the_same_vec() {}
#[test] fn a_road_squeezed_from_both_sides_stays_between_and_is_reported() { /* rails 10 m apart, road between: left has two runs, road strictly between */ }
#[test] fn a_road_crossing_twice_keeps_both_crossings() { /* crossings() equal before and after */ }
#[test] fn a_road_beside_an_obstacle_moves_and_the_obstacle_s_room_is_kept() { /* a square outline, margin 1.0, road 1 m from it */ }
#[test] fn a_move_stops_at_the_member_s_limit() { /* room needs 30 m: moved_m[road] <= 20.0 + 1e-6, left not empty */ }
#[test] fn with_rails_free_the_rail_takes_a_sixteenth_of_a_six_metre_road_s_move() { /* Params::SECOND, level ground, both free: ratio within 20 % of 1:16 */ }
#[test] fn the_same_input_gives_the_same_bits() {}
proptest! { fn members_never_swap_sides_and_stay_finite(..) }   // fixed seed; crossings() equal before and after
```

- [ ] **Step 2–4:** FAIL → implement → PASS.
- [ ] **Step 5:** `make fastcheck`; commit `feat: the corridor solve moves lines apart`.

### Task 9: Nodes move with their roads

**Files:** Modify `crates/naves-core/src/corridor/solve.rs`; Test `crates/naves-core/tests/corridor.rs`

**Interfaces:**
- Produces (in `solve`): a node shared by members of one group has one displacement `(dx, dy)`; for each arm ending
  there, `d · n_arm = offset of the arm's end sample` (the end may slide along the arm). A node with a held arm and a node
  shared by members of different kinds (road and rail, road and water, rail and water: a level crossing, a ford or a
  culvert at a common OSM node) are fixed. `NO_NODE` and the degree-1 ends of a line are not nodes: their end
  sample is free like any other sample unless a hold covers it ("fixed" is about node displacement only; Task 8's
  test moves such ends). A turning loop's `min_radius_m` is `max(its family's tightest arc,
  roadnet::ROUNDABOUT_KEEP_M)` and the bend rows apply along the whole loop. The first `reroute::PLAN_JUNCTION_STRAIGHT_M`
  (6.25 m) of an arm get a soft row (weight 10) on the second difference of the offset. `Solution::nodes` has the
  moved nodes; each arm's line ends exactly at its node's new position.

- [ ] **Step 1: failing tests**: `a_junction_beside_a_track_moves_with_all_its_arms` (four arms meeting 3 m from a
  track: all four lines end at `nodes[&id]`, which is ≥ 9 m from the track; arm angles change by less than 5
  degrees); `a_t_junction_s_side_road_just_gets_shorter_or_longer`; `a_node_shared_by_a_road_and_a_stream_does_not_move`;
  `a_node_with_a_held_arm_does_not_move`; `two_stretches_joined_at_a_degree_two_node_move_as_one_line` (no kink at
  the node: heading change there equals the one before the move within 1 degree);
  `a_turning_loop_keeps_its_node_and_its_radius` (one stretch that starts and ends at one node, radius 15 m, 4 m from
  a track: both its ends at the node's new position, its radius not below `roadnet::ROUNDABOUT_KEEP_M` nor the
  tightest arc of its family, the terms on which it was kept; `collapse_small_rings` runs before the step, so a
  loop made tighter here would not be collapsed).
- [ ] **Step 2–4:** FAIL → implement → PASS.
- [ ] **Step 5:** `make fastcheck`; commit `feat: junctions move with the roads the corridor step moves`.

### Task 10: The cost of a move: weights and the ground

**Files:** Modify `crates/naves-core/src/corridor/solve.rs`; Test `crates/naves-core/tests/corridor.rs`

**Interfaces:**
- Produces (in `solve`): with `ground`, the cost term `EARTH(m) × width × (g_i × o)²`, `g_i` from the ground 4 m left
  and right of the sample; `EARTH` (20.0, water) and `ROAD_EARTH` (1.0, roads, rails, extras) in `corridor.rs`. Water members with `free: true` take part (they are built
  free only from Task 17 on; here by hand in tests).

- [ ] **Step 1: failing tests**: `on_level_ground_a_stream_moves_half_as_far_as_a_six_metre_road` (ratio within
  20 % of 1:2); `a_river_moves_an_eighth`; `a_ditch_and_a_road_share_the_move`;
  `a_stream_that_would_climb_stays_and_the_road_moves` (ground rising 30 % on the stream's far side: the stream's
  move is under a tenth of the road's); `a_road_is_not_pushed_up_a_rock_face_when_the_other_member_can_move`.
- [ ] **Step 2–4:** FAIL → implement → PASS.
- [ ] **Step 5:** `make fastcheck`; commit `feat: who gives way in a corridor is decided by the cost of the move`.

### Task 11: The step in the build (roads give way, rails held)

**Files:** Modify `crates/naves-export/src/corridor_stage.rs`, `crates/naves-export/src/generate.rs`
(`Stages`, `FittedGraph`, `fitted_graph_switched`, the consumers of road feature lines after the graph is made; by
name), `crates/naves-core/src/corridor.rs` (`CORRIDOR_ENABLED`, `Dropped`), `crates/naves-export/src/lib.rs`, `docs/manual/src/getting-started.md`, `CHANGELOG.md`; Test
`crates/naves-export/tests/corridor.rs`

**Interfaces:**
- Consumes: Tasks 7 to 10.
- Produces: `naves_core::corridor::CORRIDOR_ENABLED: bool = true`; `Stages::corridor` (default: the constant;
  without `rail` it has nothing to do);
  `corridor_stage::run(built: &RoadGraph, rails: &Rails, water: &[WaterLine], catalog, base: &Heightmap, held: &Holds<'_>, tracks: &dyn Fn(&Stretch) -> u8) -> (RoadGraph, Rails, CorridorReport, CorridorCarry)`
  (`Holds` is new, in `corridor_stage`: what the holds below need that the graph does not carry, the lots' groups
  and the map's extent; no type of that name exists yet) called in `fitted_graph_switched` after the smoothing and
  before `fit_bridges_with_rails`. `Holds` also has `water_free: bool` (false until Task 17), passed on to `members`.
  `pub struct CorridorCarry { pub rail_fit: Option<RailFit>, pub water_lines: Vec<WaterLine> }` is what later stages
  read and what is **not** serialised (empty until Tasks 12 and 18); only `CorridorReport` reaches `report.json`.
  `pub struct CorridorReport { pub before: Vec<Run>, pub after: Vec<Run>, pub moved: Vec<Moved>, pub dropped: Vec<Dropped>, pub ids: Vec<(Kind, String)> /* members in order, then the obstacles */ }`,
  `pub struct Moved { pub kind: Kind, pub id: String, pub furthest_m: f64, pub length_m: f64 }`; `Dropped` is declared here in
  `naves_core::corridor` with all of Task 15's fields (`id`, `beside`, `from`, `to`, `length_m`) and stays empty until
  then;
  `FittedGraph::corridor: Option<CorridorReport>`; `report.json` gets the section `corridor` only when at least one group exists
  (`skip_serializing_if`): a build with no neighbours has the `report.json` it had before.
  Holds (spec 5.2) are set on the members here: bridge and tunnel stretches ± 25 m, crossings of members ± 10 m,
  roundabouts (`roadnet::rings`; a turning loop of an ordinary road is no ring and may move, Task 9), `Stretch::held`
  without `plan`, stretches inside a lot's group, ends at the map's edge. Each hold is a `Hold` (Task 6) with its `Cause` (`Bridge`,
  `Tunnel`, `Crossing`, `KeptByTag`, `Lot`, `Roundabout`, `MapEdge`) and `by`, the id of what holds it; road tunnels
  are held whole. Groups are solved with `par_iter` over the ordered list of groups and collected in that order
  (`Ground` is `dyn Fn(Pt) -> f64 + Sync`). **Until Task 12 the rail members are the OSM rail lines**; the plain fit
  with widened curves can leave them by the widening margins, against roads that have moved. So this task's tests use
  straight track (no widening), and Task 12, which makes the plain fit first, runs them again.
  The moved positions go into `Stretch::points` (ids unchanged) and, for nodes, into every stretch that ends there.
  The road placement (`place_network`) runs after the step on the moved graph: the overlay rule, the depth of each
  end under another road (`overlay_end`), end caps and the junction-angle rule are worked out anew there, from the
  moved lines (spec 5.3). Nothing of a placement is carried over from before the move, so no step re-runs them; the
  tests below check that a move does not make them worse.

- [ ] **Step 1: list the readers.** `rg -n 'FeatureKind::Road' crates/naves-export/src crates/naves-core/src` after
  the call site: for each reader of a road's `points` that runs after the graph is made (known: `road_lines` in
  `place_rails`), decide in the commit message: reads the graph now, or reads what was drawn on purpose. Paths
  (`FeatureKind::Path`) are no graph stretches: say in the commit message that their painting reads the moved graph.
- [ ] **Step 2: failing tests** (fixture: the rail fixture of `tests/common/mod.rs` plus a road 2 m beside the track
  for 200 m, with a T junction on it and a level crossing at one end):
  `a_road_beside_the_track_is_built_clear_of_it` (every road piece's centre ≥ 9.0 m minus the fit tolerance of the road's `FitRules` (read
  from the rules, not a literal) from the rail's line outside the crossing zone; `road_rail_conflict` count 0; `rail_piece_on_road` 0);
  `a_moved_junction_still_gets_its_piece` (the junction object exists, its three roads end at it, no `road_gap`);
  `the_level_crossing_keeps_its_block_and_barriers` (the same object ids as without the step);
  `a_build_without_neighbours_is_unchanged` (the road fixtures of `tests/generate.rs` with
  `Stages { corridor: false, .. }` and with it on: equal `golden_text`, equal `build/` files and equal `report.json`);
  `a_road_ending_under_a_moved_road_stays_hidden` (a track road that ends overlaid, with no junction piece for the
  pair, on the road beside the track: after the move its end lies under the moved road, no `overlay_end_shows` and
  no `road_gap` on it that the build with `Stages { corridor: false, .. }` does not have);
  `overrides_on_a_moved_stretch_warn_once`; `the_report_lists_the_moved_road`.
- [ ] **Step 3–4:** FAIL → implement → PASS. Bless `rail_on_golden.txt` if the fixture has a road beside its track,
  and say in the commit message what changed in it.
- [ ] **Step 5:** `road-analysis` prints `CORRIDOR after …` (as `before`), `CORRIDOR moved <kind> <id> furthest <m>
  over <m>` and the sums again.
- [ ] **Step 6:** manual: a section "Roads beside railways" (what moves, how far, `naves:keep=yes` to hold a road,
  where the report lists it). `make fastcheck`; commit `feat: roads move aside for a railway beside them`.

### Task 12: Rails move as a whole where roads cannot; the push is removed

**Files:** Modify `crates/naves-export/src/corridor_stage.rs`, `crates/naves-export/src/generate.rs`
(`broken_by_pushes`, `RailRoads`, `place_rails`; by name), `crates/naves-core/src/railclear.rs` (delete
`push_from_roads`,
`push_from_roads_with`, `needed_push`, `spread_field` and their tests; keep `Surroundings`, `Targets`, `shortfalls*`,
`platform_shortfall*`, `earthwork_between`), `crates/naves-core/tests/railclear.rs`, `CHANGELOG.md`,
`docs/manual/src/getting-started.md`; Test `crates/naves-export/tests/corridor.rs`

**Interfaces:**
- Consumes: Task 11; `railwiden::place_widened_rails_with`.
- Produces: `corridor_stage::run` first fits the rails plainly (the fit that chooses the widened curves, R18); the
  rail members' lines are the chosen lines. Platforms are `Extra`s on their track (far edge + `PLATFORM_CLEAR_M`),
  over the platform's length, on its side. After pass 1, each group with a rail member and more than 20.0 m² left is
  solved with `Params::SECOND`, the rails of the group are fitted again, and the move is kept when
  `broken_by_pushes` (unchanged test, now given the group's stretches) finds nothing and the group's `summed_m2` is
  lower; else `Params::RETRY` once; else pass 1 stands.
  `pub struct RailFit` (the stretches, lines and widening report of the last fit) is returned in
  `CorridorCarry::rail_fit` (Task 11; not in `CorridorReport`, which is serialised) and `place_rails` takes it instead of
  fitting again. The second pass's refit goes through the build's fit memo (Task 2): a stretch whose line did not move is not
  fitted again; the moved road lines change the candidate lines (`without_new_crossings`), and each fit is keyed by
  its own line (Task 4). `run` collects
  `refused: Vec<(usize /* run index */, Cause, String /* id */)>`: a move not used because `broken_by_pushes` found a
  break gives `Cause::RailFitBreaks`, a platform that needs the loop track's room `Cause::Platform`; Task 15's
  `exceptions` takes them. From here the rail members are the plain fit's lines; Task 11's tests are run again. `RailTrack::clearance_before/after` are measured as today
  (targets on the OSM lines).

- [ ] **Step 1: failing tests**: `a_kept_road_on_the_track_moves_the_rail_or_is_reported` (road `naves:keep=yes`
  3 m beside a 600 m straight track: the rail's pieces are ≥ 9.0 m minus the fit tolerance (read from the `FitRules`) from the road over the middle 300
  m, no `rail_gap`, no `rail_kink`; with the road on both sides instead: `road_rail_conflict` with both ids and
  "held", until Task 15 makes it a `corridor_exception` with cause `KeptByTag` and updates this assertion);
  `a_rail_move_that_breaks_the_track_is_not_used` (a 90 m stretch between two bridges with a kept road beside it:
  pieces equal the plain fit's, finding present); `a_platform_gets_its_room_from_the_loop_track` (the two-track
  station fixture of the railway work: same platforms made as before this task);
  `the_track_is_fitted_once_when_no_rail_moves` (a `SpanTimes` test subscriber set with `with_default`, which sees the build's pool
  threads (Task 3): `fn.railwiden.place_widened_rails_with` is called exactly once).
- [ ] **Step 2–4:** FAIL → implement → PASS; bless the golden, explain the diff.
- [ ] **Step 5:** `make fastcheck`; commit `feat: a railway moves as a whole line where the roads cannot make room`.

### Task 13: Crossings, shared nodes and rail points follow the moved lines

**Files:** Modify `crates/naves-export/src/corridor_stage.rs`, `crates/naves-core/src/roadnet.rs` (`Rails::shared`,
`false_rail_crossings`), `crates/naves-core/src/railgraph.rs`; Test `crates/naves-export/tests/corridor.rs`,
`crates/naves-core/tests/rail.rs`

**Interfaces:**
- Produces: after the step, `Rails::shared` holds each shared node at the crossing of the moved lines (searched
  within 12 m of the old position along both lines); `Rails::osm_lines` keeps the OSM line of every rail stretch the
  step moved, so `false_rail_crossings` and `rail_points_moved` work as for widened curves.
  `corridor::crossings` before and after the step are equal, checked in `run` for every group: a group that would
  change a crossing is reverted and a warning is given once ("the corridor step changed a crossing at …"), in every
  build profile. There is no `debug_assert!`: input-driven state never panics, and debug and release give the same
  output.

- [ ] **Step 1: failing tests**: `a_tagged_level_crossing_is_still_one_after_its_road_moved` (crossing 30 m from the
  end of a moved run: `RailCrossing::Level` with block);
  `a_signal_on_a_moved_track_is_made` ; `a_group_that_would_change_a_crossing_is_reverted` (a synthetic group whose
  solve would cross another line: the warning is there once, the group's lines are the input's, and the test runs in a
  debug build without a panic).
- [ ] **Step 2–4:** FAIL → implement → PASS.
- [ ] **Step 4a (golden):** run `the_rail_fixture_builds_the_golden`; if it fails because of this change, bless
  `rail_on_golden.txt` with `NAVES_BLESS=1`, read the diff and explain it in the commit message.
- [ ] **Step 5:** `make fastcheck`; commit `feat: level crossings and rail points follow lines the corridor step moved`
  (Task 11's changelog entry covers it).

### Task 14: Earthwork between members: bank ties and slopes

**Files:** Create `crates/naves-core/src/corridor/bank.rs`; Modify `crates/naves-core/src/profile.rs`
(`solve_tied_with` and the public wrappers), `crates/naves-core/src/gridsolve/rules.rs`,
`crates/naves-core/src/railclear.rs` (`earthwork_between` moves to `bank.rs` as `slope_strips`, a thin wrapper stays),
`crates/naves-core/src/corridor.rs` (`mod bank`), `crates/naves-export/src/generate.rs` (the two solve calls and the
strips' code; by name), `CHANGELOG.md`; Test
`crates/naves-core/tests/corridor.rs`, `crates/naves-core/tests/heightsolve.rs`, `crates/naves-core/tests/gridsolve.rs`

**Interfaces:**
- Produces:

```rust
/// What a tie holds its second end to: another member's height, or a constant (a bank top, Task 19).
#[derive(Debug, Clone, PartialEq)]
pub enum TieEnd { Member(String), Fixed(f64) }
/// Two members side by side whose heights may differ by no more than the slope between them allows:
/// `−below_m ≤ z_a − z_b ≤ above_m`.
#[derive(Debug, Clone, PartialEq)]
pub struct BankTie { pub at_a: Pt, pub a: String, pub at_b: Pt, pub b: TieEnd, pub below_m: f64, pub above_m: f64 }
/// The ties of the placed lines: one per neighbour pair every 8 m. `a` is the rail of a rail–road pair, else the
/// member with the lower index. `above_m` = the fill slope of the higher side × (edge gap − margins), `below_m` = the
/// cut slope of the lower side × the same; both at least 0. A rail–road pair uses the rail's fill and cut slopes.
pub fn bank_ties(members: &[Member]) -> Vec<BankTie>;
/// The ground between two members as strips (ruling R52, for any pair).
pub fn slope_strips(a: &[(f64, f64, f64)], a_half: f64, b_lines: &[Neighbour], b_height: &dyn Fn(usize, Pt) -> Option<f64>) -> Vec<RoadStrip>;
```
  `profile::solve_clearing_tied` and the grid solve take `banks: &[BankTie]`: two inequality rows per tie
  (`z_a − z_b ≤ above_m` and `z_a − z_b ≥ −below_m`; for `TieEnd::Fixed(h)` the `z_b` is the constant `h`), each with a slack of cost equal to the level ties', after every line's own grade
  rows. A tie's two ends sit on joints the strips already have (the nearest joint of each, as the solve's chains
  list them); a tie adds no joint. Since PR #59 the joints of a chain depend on the ground the solve is given
  (`profile::chain_of` adds an overlaid road's band-exit joint only where it costs at most a metre), so the ties are
  made from the same strips and the same ground as the rows they join, in both solves. A tie whose slack is above
  `rail::LEVEL_STEP_TOLERANCE_M` (0.1 m) makes the `road_rail_conflict` of that run
  say "the road cannot come to the track's height". Such a finding is a defect that Task 16 fixes (a hold, a limit, a
  cause that is not detected), not a reason to stop.

- [ ] **Step 1: failing tests**: `a_tie_allows_three_metres_over_six_of_fill` (rail and road edges 9.5 m apart:
  `above_m` = 0.5 × (9.5 − 3.5) = 3.0 and `below_m` = (1/1.5) × 6.0 = 4.0); `members_with_no_room_are_tied_level`
  (`above_m` = `below_m` = 0);
  joints and grid: `a_road_beside_a_track_on_a_hillside_comes_to_the_track_s_bench` (ground falling 40 % across,
  track and road 9 m apart: `|z_road − z_rail|` ≤ the tie + 0.1 at every tie, the rail's grade unchanged from the
  solve without the road within 1 cm); `a_tie_never_breaks_a_road_s_own_grade_limit` (steep road: slack used, finding
  text); `the_ground_between_is_one_slope_within_the_limits` (after the conform: no cell between the two edges
  steeper than the rail's cut or fill slope + 5 %).
- [ ] **Step 2–4:** FAIL → implement → PASS.
- [ ] **Step 4a (golden):** run `the_rail_fixture_builds_the_golden`; if it fails because of this change, bless
  `rail_on_golden.txt` with `NAVES_BLESS=1`, read the diff and explain it in the commit message.
- [ ] **Step 5:** `make fastcheck`; commit `feat: a road beside a railway is brought to its height where the slope has no room`.

### Task 15: Minor roads in a bed are dropped; the findings

**Files:** Create `crates/naves-core/src/corridor/drop.rs`; Modify `crates/naves-core/src/corridor.rs` (`mod drop`),
`crates/naves-core/src/features.rs` and `crates/naves-core/src/roadnet.rs` (the `service` flag on `FeatureKind::Road`
and `Stretch`; the OSM store's cache version is bumped because the stored features change),
`crates/naves-core/src/validate.rs`, `crates/naves-export/src/corridor_stage.rs`, `crates/naves-export/src/generate.rs` (the findings of
`road_rail_conflict`), `docs/manual/src/troubleshooting.md`, `CHANGELOG.md` (the three rules are build-only, see
Global Constraints: `crates/naves/src` and `mcp.md` do not change);
Test `crates/naves-core/tests/corridor.rs`, `crates/naves-export/tests/corridor.rs`

**Interfaces:**
- Produces:

```rust
#[derive(Debug, Clone, PartialEq)]
pub struct Dropped { pub id: String, pub beside: String, pub from: Pt, pub to: Pt, pub length_m: f64 }   // declared in Task 11
#[derive(Debug, Clone, PartialEq)]
pub struct KeptInBed { pub id: String, pub beside: String, pub at: Pt, pub why: Cause }  // Cause::WouldSplitNetwork | Cause::OnlyAccess
/// Cuts every droppable stretch out where its surface lies in the bed or channel of a rail or water member over
/// 30 m or more (the half width of a road member does not count: an asphalt road under a track is no bed).
/// `cap_len_m` gives the length of a family's end cap, from the catalog.
pub fn drop_in_beds(graph: &RoadGraph, members: &[Member], left: &[Run], cap_len_m: &dyn Fn(Family) -> f64) -> (RoadGraph, Vec<Dropped>, Vec<KeptInBed>);
```
  A stretch is droppable by the rule in Global Constraints (a `Mud` or `Grav` track, a `highway=service` road, or not
  drivable; never with an asphalt surface). This task adds `service: bool` to `FeatureKind::Road` and `Stretch` (set
  from `highway=service`) and bumps the OSM store's cache version; `Member::droppable` is set from them in
  `corridor_stage::members`. The pieces left of a cut stretch get ids with the suffix the clean-up uses for cut stretches. Each cut end is a
  dead end and gets an end cap, which reaches beyond the end of the line by the cap's length (the road enters it at
  `le`/`pe` since PR #59, and it fades out towards the track): the cut is made so far back that the cap, too, keeps
  the room. Not dropped when
  `netclean::components` grows or the stretch is the only one at a node that only it and a building entry reach.
  `Rule::CorridorRoadDropped` (`corridor_road_dropped`), `Rule::CorridorEarthworkLarge`
  (`corridor_earthwork_large`: a moved road stretch whose profile is more than 6.0 m from the original ground).
  `Rule::CorridorException` (`corridor_exception`): a run that still lacks room and whose cause the step knows:

  `Cause` is declared in Task 6 (`Bridge, Tunnel, Crossing, KeptByTag, Lot, Roundabout, MapEdge, BetweenTwo, AtLimit,
  WouldSplitNetwork, OnlyAccess, RailFitBreaks, Platform`; Task 17 adds `WaterArea`). The causes come from the members'
  `Hold`s, from `kept` and from `refused`:

```rust
pub struct Exception { pub run: Run, pub cause: Cause, pub held_by: String }   // the id of what holds it
/// `refused`: (run index, cause, id) from `corridor_stage::run` for the causes only the export stage knows
/// (`RailFitBreaks`, `Platform`; Task 12).
pub fn exceptions(members: &[Member], left: &[Run], kept: &[KeptInBed], refused: &[(usize, Cause, String)]) -> (Vec<Exception>, Vec<Run>);  // the second: no cause found
```
  The message names both members, the place, the length, the shortfall, the cause in words and what to do about it.
  A run with a cause is **not** also a `road_rail_conflict` or a `rail_piece_on_road`; a run without one stays a
  `road_rail_conflict` (acceptance: none).

- [ ] **Step 1: failing tests**: `a_track_road_lying_in_the_bed_is_cut_out` (a `Mud` stretch on the rail for 80 m
  with a way round: `Dropped.length_m` within 8 m of 80, both remaining parts end as dead ends, and the road edge at
  the far end of each part's end cap is at least `RAIL_ROAD_CLEARANCE_M` from the track's centre);
  `a_service_road_in_the_bed_is_cut_out`; `an_asphalt_road_is_never_dropped` (also an asphalt-surfaced `track`);
  `a_road_whose_loss_splits_the_network_stays` (`KeptInBed` with `why:
  Cause::WouldSplitNetwork`; the finding is a `corridor_exception` with that cause, not a `road_rail_conflict`); `a_run_under_thirty_metres_stays`; export: `the_dropped_road_is_a_finding_and_in_the_report`;
  `a_moved_road_with_a_deep_cut_is_reported` (ground rising 50 % beside the track);
  `every_cause_has_its_exception` (one synthetic run per `Cause`: the right cause and `held_by`; for `BetweenTwo` the
  message has both members' ids and `held_by`, so the finding names all three ids, Review Focus 1);
  `a_run_with_a_cause_is_an_exception_and_not_a_conflict`; `a_run_without_a_cause_stays_a_conflict`. Task 12's test `a_kept_road_on_the_track_moves_the_rail_or_is_reported` is
  updated here: with the road on both sides it expects a `corridor_exception` with cause `KeptByTag` and no
  `road_rail_conflict`.
- [ ] **Step 2–4:** FAIL → implement → PASS; manual entries for the three rules (what it means, what to do:
  `naves:keep=yes`, or move the road in the editor).
- [ ] **Step 4a (golden):** run `the_rail_fixture_builds_the_golden`; if it fails because of this change, bless
  `rail_on_golden.txt` with `NAVES_BLESS=1`, read the diff and explain it in the commit message.
- [ ] **Step 5:** `make fastcheck`; commit `feat: a path lying in a railway's bed is cut out, and corridor findings`.

### Task 16: Measure on the example, tune, accept (rail and road)

**Files:** Modify `crates/naves-core/src/corridor.rs` (constants only), `docs/research/2026-12-12-railways-results.md`,
`fuzz/fuzz_targets/rail_input.rs` (run `corridor::solve` on the fuzzed lines), `fuzz/corpus/rail_input/`

- [ ] **Step 1:** joints run of the example at 2048 (`c16-joints.out`). Table against Task 1's `c00-joints.out`
  (the baseline after PR #59; spec section 9 names `b12d9`, which is from before it): every row of spec section 9.
  **Ruling (preflight):** the road-rule targets are "not worse than `c00`"; the corridor targets (below) stay absolute;
  the results note says so. If `c00` itself misses one of the rail numbers (track ≥ 2.938 km, `rail_gap` ≤ 10,
  `rail_kink` ≤ 2), stop for the maintainer before tuning; a road rule that is high in `c00` is only the baseline.
- [ ] **Step 2: tune**, one constant at a time, at most these runs: rail weight 8 / 16 / 32; second-pass threshold
  10 / 20 / 40 m². The road limit is **not** tuned: it stays 20 m (maintainer), and the 12 m and 28 m runs are not
  made. If a run shows that a zero needs a larger limit, report the sites and the shortfall and stop for the
  maintainer; do not change it. Keep the value with the lowest `RAIL clearance_after` sum whose road rules stay within
  the limits of Step 3. Runs use the warm cache and `NAVES_THREADS=4`; each run's total time goes into the
  performance note. Each run's row goes into the results note.
- [ ] **Step 3: accept (maintainer's targets).** Required: **0 m** of track short of its room to a road in
  `RAIL clearance_after` (measured as today, with `SHORT_TOLERANCE_M`; the solve's `ROOM_SLACK_M` of Task 8 keeps
  the centimetres out); **0** `road_rail_conflict`; **0** `rail_piece_on_road` and 0 m of track on a road;
  `rail_gap` ≤ 10, `rail_kink` ≤ 2; track ≥ 2.938 km; `road_not_drivable` not above `c00`; every other road rule ≤
  `c00` + max(2, 2 %), among them `road_gap` (also the ends that stop short of the road they end under),
  `overlay_end_shows` and `road_loop_collapsed` of PR #59; the components of the road network equal to `c00`'s
  except for `corridor_road_dropped`; the pieces left out not more than in `c00`; member crossings equal. The only
  thing that may stand against a zero is a `corridor_exception`: the shortfall table and the two counts are printed
  twice, in all and without the runs that are exceptions, and the second must be zero. Every exception goes into the
  results note with its id, place, length, cause and a sentence on whether the cause is right. A run that is short
  and has no exception is a defect of this plan: fix it (a missing hold, a limit, a cause that is not detected), do
  not report it away. That includes every `road_rail_conflict` that says "the road cannot come to the track's
  height" (Task 14): it is a defect to fix here, not a stop. If a zero cannot be reached after that, stop for the
  maintainer with the list.
- [ ] **Step 4:** grid run once (`c16-grid.out`): the same table, against `c00-grid.out`; grid-only regressions are
  listed, not fixed here.
- [ ] **Step 5:** fuzz the extended target for 10 minutes, in the scope of Global Constraints
  (`CARGO_BUILD_JOBS=4 systemd-run --user --scope -p CPUQuota=400% -p MemoryMax=24G nice -n 19 ionice -c3 cargo +nightly fuzz run rail_input -- -max_total_time=600 -jobs=1`);
  new crashes become tests.
- [ ] **Step 6:** results note: section "Corridor: after" with the tables, every dropped road with a sentence, the
  ten worst remaining runs. `make fastcheck`; commit `docs: the corridor step measured on the example`.

---

## Phase C: water in the corridor

Tasks 17 to 20 run **after the water plan's Tasks 1 to 8** (see "Order with the water plan" at the top). The water
plan is written for this: its reaches carry `corridor::Channel`, its network takes moved lines back
(`FlowNetwork::with_lines`), its levels are solved after the corridor step and its beds are always dug. Until then
water is measured only (Task 7).

### Task 17: Water members take part in the solve

**Files:** Modify `crates/naves-export/src/corridor_stage.rs`, `crates/naves-core/src/corridor.rs`,
`crates/naves-core/src/validate.rs`,
`docs/superpowers/specs/2026-11-28-rail-and-water-design.md` (5.1: a level is fixed, a line may move),
`docs/manual/src/getting-started.md`, `docs/manual/src/troubleshooting.md`, `CHANGELOG.md`; Test
`crates/naves-core/tests/corridor.rs`, `crates/naves-export/tests/corridor.rs`

**Interfaces:**
- Consumes (water plan Tasks 3 to 5): `water::FlowNetwork { reaches, lakes, confluences }`,
  `water::Reach { id, class, points, channel, .. }`, `FlowNetwork::with_lines`, `water::Levels::bank_top`.
- Produces: `corridor_stage::members` builds water members from the reaches (called with `water_free: Stages::water`, Task 7),
  nodes at confluences (a confluence moves like a junction: Task 9), holds at lakes' shores (a reach's 10 m at a lake
  do not move), at waterfalls, weirs and fords. The obstacles are `FlowNetwork::obstacles()` of the water plan's Task 3 (lakes, ponds and river areas, margin 1.0): there
  is no second function that makes them. A river reach inside a river area (`Reach::in_area`) is held.
  `corridor::Cause` gets `WaterArea` (a run whose other side is a lake or a river area; `corridor.rs`).
  The build calls `FlowNetwork::with_lines` with the step's result before the levels are solved (the water plan's Task
  5 wired network → corridor step → `with_lines` → levels → carve and gave `with_lines` nothing; this task gives it
  the step's lines and nodes). `Rule::RoadWaterConflict`, `Rule::RailWaterConflict` from `CorridorReport::after`,
  both added to `Rule::is_build_only` and to `troubleshooting.md`.

- [ ] **Step 1: failing tests**: `a_stream_and_a_road_on_a_valley_floor_both_move` (export fixture: flat floor, road
  1 m from a stream for 150 m: road edge ≥ 4.6 m from the stream's line, the stream moved less than the road, no
  `road_water_conflict`); `a_road_on_a_lake_shore_moves_and_the_lake_does_not`;
  `a_river_with_an_area_stays`; `a_confluence_moves_with_its_streams`; `the_levels_are_solved_on_the_moved_reach`
  (the surface never rises downstream along the moved line); `a_road_between_a_stream_and_a_rock_face_is_reported`
  (`road_water_conflict` with both ids); `with_water_off_the_step_only_measures` (equal `golden_text`);
  `a_run_beside_a_lake_is_an_exception_with_cause_water_area`.
- [ ] **Step 2–4:** FAIL → implement → PASS.
- [ ] **Step 4a (golden):** run `the_rail_fixture_builds_the_golden`; if it fails because of this change, bless
  `rail_on_golden.txt` with `NAVES_BLESS=1`, read the diff and explain it in the commit message.
- [ ] **Step 5:** `make fastcheck`; commit `feat: streams and roads share the room of a corridor by cost`.

### Task 18: Bridges and culverts over moved water

**Files:** Modify `crates/naves-export/src/corridor_stage.rs`, `crates/naves-export/src/generate.rs` (the
`bridge_water` and `water` lines given to `fit_bridges_with_rails`, the dips, the planning and `culvert`),
`crates/naves-core/src/water/crossings.rs` (the water plan's Task 7 has made it by now); Test
`crates/naves-export/tests/corridor.rs`, `crates/naves-export/tests/low_bridge.rs`

**Interfaces:**
- Produces: `CorridorCarry::water_lines: Vec<WaterLine>` (Task 11; every line, moved or not, in the input's order; not in
  `CorridorReport`, so it does not reach `report.json`);
  everything after the step that read `read.bridge_water` / `read.water` reads these. A crossing of a water member
  with a bridge stretch or a plain road or track holds both ± 10 m (25 m under a bridge was tried and dropped: the
  water then gave the roads beside it less room, and no crossing gained by it).

- [ ] **Step 1: failing tests**: `a_culvert_s_pipes_lie_where_the_moved_stream_crosses` (stream moved 4 m along a
  road before it crosses under it: the `culvert/…` objects are within 0.5 m of the moved line, their count as
  before); `a_bridge_over_a_stream_holds_the_stream_under_it` (the bridge's objects equal the build without the
  step); `the_number_of_water_crossings_is_unchanged` (road × water and rail × water, `corridor::crossings`).
- [ ] **Step 2–4:** FAIL → implement → PASS.
- [ ] **Step 4a (golden):** run `the_rail_fixture_builds_the_golden`; if it fails because of this change, bless
  `rail_on_golden.txt` with `NAVES_BLESS=1`, read the diff and explain it in the commit message.
- [ ] **Step 5:** `make fastcheck`; commit `fix: culverts and bridges follow a stream the corridor step moved`.

### Task 19: Banks next to a road or a track

**Files:** Modify `crates/naves-core/src/corridor/bank.rs`, `crates/naves-core/src/water/beds.rs`,
`crates/naves-core/src/profile.rs` (and the grid solve's `water` rule), `crates/naves-export/src/corridor_stage.rs`,
`crates/naves-export/src/generate.rs`; Test `crates/naves-core/tests/corridor.rs`, `crates/naves-core/tests/water.rs`

**Rulings (2026-12-23, after implementation and review; they replace the interfaces below where they differ):**
- Roads only. A track is never tied to water (track heights are constants); where one stands under or far above the
  bank it is told.
- No `slope_strips` between a road's verge and the bank top: measured on Berchtesgaden 2048 as strips they added about
  200 road conflicts and 300 misses of the terrain and made no road more drivable (they are narrower than the 4 m
  terrain cell).
- The joint height solve only. The grid solve takes no soft tie; it would need own-place rows and weights of its own.
- The pair ties are soft (10 a metre under the band, 25 over), and the water's own floor ties stay, firm.

**Interfaces:**
- Produces: `bank_ties` for a water member ties the neighbour to the **bank top**, which is `Levels::bank_top(reach,
  along)` of the water plan (the surface + `BANK_FREEBOARD_M` 0.3, defined once in `water.rs`; for a creek the bed +
  its depth + 0.3). The tie is `BankTie { a: the road or rail, b: TieEnd::Fixed(bank_top), below_m: 0.0, above_m:
  slope × (gap − margins) }` (Task 14): the neighbour may stand at most that far above the bank top and never below
  it (a road or bed below the bank top would flood). The bank top is a constant of the row, not an unknown. These
  ties replace the water plan's Task 5 lower bounds in `profile.rs` (and the grid solve's `water` rule) for every road
  or track that has a neighbour pair with a water member; those bounds stay only where no neighbour pair exists.
  `slope_strips` between a road's verge edge (or a rail bed's edge) and the bank top. The channel itself (bed, banks
  below the bank top) stays the water plan's `beds`. `corridor_earthwork_large` also covers a moved channel: where
  `Carved` shows a cut of more than 6.0 m along a reach that the step moved, the rule is emitted with the reach's id.

- [ ] **Step 1: failing tests**: `a_road_beside_a_stream_never_stands_below_the_bank` (joints and grid);
  `the_ground_from_the_verge_to_the_bank_is_one_slope` (no cell steeper than 1:1.5 + 5 %);
  `a_moved_channel_with_a_deep_cut_is_reported`; `a_tie_to_water_never_moves_the_level`. (The channel's own slope is
  the water plan's test `the_channel_s_figures_are_the_corridor_s`; it is not repeated here, only the strip from the
  verge to the bank top is tested.)
- [ ] **Step 2–4:** FAIL → implement → PASS.
- [ ] **Step 4a (golden):** run `the_rail_fixture_builds_the_golden`; if it fails because of this change, bless
  `rail_on_golden.txt` with `NAVES_BLESS=1`, read the diff and explain it in the commit message.
- [ ] **Step 5:** `make fastcheck`; commit `feat: the ground between a road and a channel is one bank`.

### Task 20: Measure water on the example

**Files:** Modify `docs/research/2026-12-12-railways-results.md` (or the water plan's results note if it exists),
`crates/naves-export/examples/road-analysis.rs`

- [ ] **Step 1:** joints run at 2048 with the water stage on. Table against Task 7's "before": metres of road and of
  track short of a channel's room by class; `road_water_conflict`, `rail_water_conflict`; water moved (count, metres,
  furthest); the cut volume of moved channels (`CORRIDOR water_cut_m3`); `road_in_water`, `road_over_water`;
  crossings road × water and rail × water.
- [ ] **Step 2: accept.** Required: 0 m of road and of track short of a channel's room, 0 `road_water_conflict`,
  0 `rail_water_conflict`, each outside `corridor_exception` (causes as in Task 15, plus `Cause::WaterArea` of Task 17); crossings equal;
  `road_in_water` and `road_over_water` not above the run without the step; the rail and road rows of Task 16 still
  hold. A failing row: the sites, and stop for the maintainer.
- [ ] **Step 3:** commit `docs: water in the corridor measured on the example`.

---

### Task 21: Game check of the worst sites (manual)

Run after Task 16 (rail and road) and again after Task 20 (with water, together with the water plan's Task 9). Nothing is committed from the game.

**Rules that hold for every step:**
- **Never stop a DayZ client this task did not start.** First `pgrep -x DayZ_x64.exe` and `pgrep -x DayZDiag_x64.ex`
  (the kernel cuts a process name to 15 characters, so the diag client is `DayZDiag_x64.ex`; the full name never
  matches): if either prints a PID, a client is running that is not ours. Do not start anything; stop the task and tell the
  maintainer. Remember the PIDs of the server and the client this task starts and stop only those
  (`dayz-client-headless.sh stop`, `kill <own pid>`). No `pkill`, no `killall`, no sweep by name.
- Wine and Proton only in a headless sway of their own, stopped by its PID and socket. Game sound into a null sink.
- Server under `systemd-run --user --scope -p MemoryMax=8G`, client `-p MemoryMax=14G`. One game at a time. The
  server on ports that are not the defaults. The user's DayZ profile and settings are not touched.
- The mod is linked into the install as `@naves_<world>` and the link is removed at the end, also after a failure.

- [ ] **Step 1:** build the example at 2048, joints solve, into a temp folder (`mktemp -d /var/tmp/naves-corridor.XXXXXX`).
- [ ] **Step 2: site list** (`sites.json` for `tools/ingame-check`), from the run's own output, plus the fixed sites
  of today's worst runs:

  | Site | Where | What must be seen |
  |---|---|---|
  | road 46911144 along the main line | (6038, 7041), 400 m | road beside the track, a strip of ground between, no ballast on asphalt |
  | roads 73987756 and 257338874 | (5683, 7124), (5716, 7102) | the same; both roads still reach their junctions |
  | road 716032830 | (5551, 7115) | the same |
  | road 96036829 | (5097, 8066), 257 m | the same, on the slope: one even bank between |
  | the station | (6194, 7112) | platforms beside their tracks, roads clear |
  | level crossings A and B | as in the results note, (5145.7, 7451.9) | block flush, barriers, the road drives over |
  | the junction that moved furthest | from `CORRIDOR moved` and the report | a junction piece, all arms joined |
  | every dropped road | from `corridor_road_dropped` | the two ends, nothing left in the bed |
  | the largest `corridor_earthwork_large` | from the findings | the cut or fill can be driven |
  | every `corridor_exception` | from the findings | what the finding says is what is there |
  | with water: the two worst `CORRIDOR before` road × water runs and one culvert on a moved stream | from the run | water in a channel, the road on its bank, pipes under the road |

- [ ] **Step 3:** server tree, patched `init.c` (noon, clear weather, fixed position), `run.sh` with the site list;
  photographs with `RES=3840x2160`. A control run against vanilla Livonia first if the client does not connect.
- [ ] **Step 4:** drive road 46911144 end to end with `drive.py` (the moved road must be drivable).
- [ ] **Step 5:** stop the own server and client, remove the symlink, check that `pgrep -x DayZ_x64.exe` and `pgrep -x
  DayZDiag_x64.ex` show nothing of ours (detection by name only; never a kill by name). Contact sheet and a table (site, met or defect, coordinates) into the results note, section "Corridor: in the
  game". Commit `docs: the corridor step checked in the game`. Defects become fix tasks; the maintainer decides on
  merging.
