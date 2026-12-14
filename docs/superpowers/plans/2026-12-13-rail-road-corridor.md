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

**Where:** branch `corridor` from `railways` (draft PR #60), in the worktree `/var/tmp/naves-railways` or a new one
under `.worktrees/` (AGENTS.md).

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
- Read and follow `~/.claude/skills/linux-basics/SKILL.md`. Every build, test and map run: `CARGO_BUILD_JOBS=4`,
  under `nice -n 19 ionice -c3`, map runs inside
  `systemd-run --user --scope -p CPUQuota=400% -p MemoryMax=24G -p MemorySwapMax=1G`. One map run at a time.
- No game data in the repo. Tests use synthetic lines and pieces, write only under `tempfile::TempDir`.
- Sizes are map metres at game size, never scaled. Exact values (spec 4.1 to 4.3, 5.2, 5.3, 5.5, 6):
  - margins: road `1.5`, rail `2.0`, water `1.0`; rail half bed `RAIL_BED_SINGLE_M / 2` = 2.5, double 4.75;
    rail to road edge on level ground stays `RAIL_ROAD_CLEARANCE_M` = 6.0;
  - channels: river bed 15, depth 2.0, bank 1/1.5; stream bed 3, depth 0.6, bank 1.0; creek (stream marked
    intermittent, ditch, drain) bed 1.5, depth 0.4, bank 1.0; an OSM `width` replaces the bed width;
  - slope room cap `SLOPE_ROOM_MAX_M` 6.0; sample step `STEP_M` 4.0; neighbour reach `room + 20.0`; free part of a
    member: its group plus `TAPER_M` 60.0 each side;
  - weights: road `width / 6.0`, creek 1.0, stream 2.0, river 8.0, rail 16.0; `EARTH` 1.0; slack cost `1e4`;
  - furthest move: road 20.0, rail 8.0 (`railclear::MAX_PUSH_M`), stream and creek 10.0, river 6.0;
  - holds: 25.0 m at bridges and tunnels (`reroute::PLAN_BRIDGE_HOLD_M`), 10.0 m at crossings
    (`reroute::PLAN_CROSSING_END_M`);
  - second pass: only above 20.0 m² left; rail offset changes at most 1 m in 25 m, on retry 1 m in 50 m and 1.5 × the
    tightest arc;
  - dropping **(maintainer)**: only paths, tracks and service roads (families `Mud` and `Grav` and not-drivable
    stretches), runs of `netclean::SIDEPATH_MIN_RUN_M` 30 m; asphalt is moved, never dropped; the road limit is 20 m;
  - lakes and rivers drawn as areas never move; only line waterways do **(maintainer)**;
  - `corridor_earthwork_large` above 6.0 m.
- New rule ids, each added by the task that first emits it to `validate::Rule` (the enum, `Rule::ALL`, which has 72
  entries since PR #59, and `Rule::id`), to `Rule::is_build_only` and to `docs/manual/src/troubleshooting.md`:
  `corridor_road_dropped`, `corridor_earthwork_large`, `corridor_exception`, `road_water_conflict`,
  `rail_water_conflict`. They come from the build's rail and corridor stages, like `road_rail_conflict`, so they are
  build-only: the MCP tool `validation_list` rejects them and its description and `mcp.md` do not list them
  (`crates/naves/tests/mcp.rs` `every_rule_is_documented_where_rules_are_listed` checks this).
- **Acceptance (maintainer):** on Berchtesgaden 2048, 0 m of track short of the 6 m to a road, 0
  `road_rail_conflict`, 0 track on a road, road findings not worse. A place that cannot meet it is a
  `corridor_exception` finding with its cause from a fixed list (Task 15); nothing is missed silently.
- **Threads:** every parallel part runs in the build's own `rayon` pool (`--threads N`, `NAVES_THREADS`; Task 3),
  collects in input order and gives the same bytes for any thread count. Map runs of this plan use
  `NAVES_THREADS=4`.
- **Caches** never change output: the same bytes with the cache cold, warm or off (`NAVES_CACHE=off`). A cache file
  is untrusted input: a file that does not parse is a miss.
- There is no wall-time limit. Times are measured and recorded (Tasks 1 and 4), not enforced.
- **Baseline.** The runs `b12d9` were made before PR #59 (overlay ends, end caps entered at `le`/`pe`, turning loops
  collapsed, overlay joints that depend on the ground). Road counts and road pieces changed with it, and with them the
  rail lines that read the roads. Task 1's run `c00` (joints) and `c00-grid` are the baseline of this plan; every
  later comparison is against them. The maintainer's absolute targets (spec section 9) stay as they are.
- A build with no two members side by side is byte-for-byte what it was before the corridor step.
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
   the second pass or the run is reported. Task 12 test `a_kept_road_on_the_track_moves_the_rail_or_is_reported`.
5. **Object overrides on a stretch that was moved:** expected the build does not fail and warns once for the
   stretch. Task 11 test `overrides_on_a_moved_stretch_warn_once`.
6. **A side road that ends overlaid under a road the step moves:** expected its end is placed anew under the moved
   road and stays hidden (no new `overlay_end_shows`, no `road_gap`), and a cached fit of it is not reused. Task 11
   test `a_road_ending_under_a_moved_road_stays_hidden`, Task 4 test
   `a_moved_top_road_misses_the_chain_that_ends_under_it`.

---

## File Structure

| File | Responsibility |
|---|---|
| `crates/naves-export/src/timing.rs` | span times per stage and function (Task 1) |
| `crates/naves-core/src/roadfit.rs` | the straight-length table shared between fits (Task 2) |
| `crates/naves-export/src/threads.rs` | the build's thread pool and its cap (Task 3) |
| `crates/naves-export/src/fitcache.rs` | results per stretch on disk, keyed by a hash of their inputs (Task 4) |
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

A build of the example with rails takes about 1225 s (840 s without). Tasks 1 to 4 come first so that the many map
runs of the later tasks are not that slow.

### Task 1: Measure what is slow

**Files:** Create `crates/naves-export/src/timing.rs`, `docs/research/2026-12-14-build-performance.md`; Modify
`crates/naves-export/src/lib.rs`, `crates/naves-export/src/generate.rs` and `crates/naves-core/src/{roadfit,railwiden,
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
  sorted by total. Times never reach `build/` or `report.json`.

- [ ] **Step 1: crate check.** `tracing-subscriber` for the layer (use it if the binary already depends on it, else
  review it); for the profiler run `samply` or `perf` as tools outside the repo (no dependency). Result in the
  commit message.
- [ ] **Step 2: failing tests**: `span_times_sum_calls_and_time` (a clock is injected: two spans of one name, 2 s
  and 3 s → calls 2, total 5, max 3); `the_table_is_sorted_by_total`;
  `a_build_with_timings_writes_the_same_files` (the rail fixture with and without the layer: equal `build/`).
- [ ] **Step 3–4:** FAIL → implement → PASS.
- [ ] **Step 5: measure.** One joints run of the example at 2048 with the `TIME` table (rails on through
  `NAVES_RAIL=on`), output `c00-joints.out`, and one grid run, `c00-grid.out`: the baseline of this plan (see Global
  Constraints). The spans change no output, so these are also the counts after PR #59; put their rows beside `b12d9`
  in `docs/research/2026-12-12-railways-results.md` (new section "After the overlay ends"). And one profiler run of
  the same (`samply record` or `perf record -g` on the release example
  with `CARGO_PROFILE_RELEASE_DEBUG=line-tables-only`). Into the research note: the stage table, the 20 spans with
  the largest total, the 20 hottest functions of the profile, and for each of the top five one sentence on why (how
  often it runs, on what).
- [ ] **Step 6:** `make fastcheck`; commit `feat: naves build --timings shows where a build spends its time`.


### Task 2: The fit's table of straight lengths is built once

**Files:** Modify `crates/naves-core/src/roadfit.rs:69-140,985-1130,1181-1260`, `crates/naves-core/src/railwiden.rs`,
`crates/naves-export/src/generate.rs` (callers of `FitRules::for_family`); Test `crates/naves-core/tests/roadfit.rs`

**Interfaces:**
- Produces: `pub struct FitTable` (opaque; holds the lengths in millimetres and the fewest-pieces table up to
  `LATTICE_CAP_M`), `FitTable::new(catalog: &PieceCatalog, family: Family) -> Option<Arc<FitTable>>`,
  `FitRules::with_table(self, table: Arc<FitTable>) -> FitRules`. `fit_line_with` uses `rules`' table when it has one
  and its straight set is the table's, reading it only up to the reach it would have built
  (`line.length() * 1.2 + 100.0`); else it builds its own as today.

- [ ] **Step 1: failing tests** in `tests/roadfit.rs`:

```rust
#[test]
fn a_fit_with_a_shared_table_is_the_fit_without() {
    // the synthetic rail catalog of tests/common; three lines: 73.5 m straight, a 300 m S curve, a 2 km line
    for line in rail_lines() {
        let rules = FitRules::for_family(&catalog(), Family::Rail);
        let shared = rules.clone().with_table(FitTable::new(&catalog(), Family::Rail).unwrap());
        assert_eq!(
            fit_line_with(&line, start(&line), EndGoal::Free, &pieces(), &rules).unwrap(),
            fit_line_with(&line, start(&line), EndGoal::Free, &pieces(), &shared).unwrap(),
        );
    }
}

#[test]
fn a_table_of_another_straight_set_is_not_used() {
    // rules of the small set with the standard set's table: the result equals the small set's own fit
}
```

- [ ] **Step 2:** `nice -n 19 ionice -c3 cargo test -p naves-core --test roadfit shared_table --locked` → FAIL
  (`FitTable` not found).
- [ ] **Step 3:** implement; the build makes one table per rail family where it makes the rules and passes it on.
- [ ] **Step 4:** the two tests and `cargo test -p naves-core --test rail road_fits_are_unchanged` → PASS.
- [ ] **Step 5:** time it: `NAVES_RAIL=on NAVES_RAIL_ONLY=1 NAVES_HEIGHT_SOLVE=joints` run of
  `cargo run --release -p naves-export --example road-analysis 2048` (wrapper as in
  `/var/tmp/naves-railways-runs/run-rail4.sh`), output to a new `c01-joints.out`. Expected: every `RAIL` line equal
  to Task 1's `c00-joints.out` (`diff` of the `RAIL` and finding lines is empty; not `b12d9`, which is from before
  PR #59); the `TIME` rows of `Lattice::new` and
  `fit_line_with` before and after go into the performance note and the commit message.
- [ ] **Step 6:** `make fastcheck`; commit `perf: the exact fit's table of straight lengths is built once per set`
  with a `CHANGELOG.md` line.

### Task 3: Independent work runs on several cores, under a cap

**Files:** Create `crates/naves-export/src/threads.rs`; Modify `crates/naves-export/src/generate.rs` (the build
entry points run inside the pool), `crates/naves-core/src/railwiden.rs`, the per-chain road fit (where Task 1's
table shows it), `crates/naves/src/cli.rs` (`naves build --threads N`),
`crates/naves-export/examples/road-analysis.rs`, `docs/manual/src/cli.md`, `CHANGELOG.md`,
`docs/research/2026-12-14-build-performance.md`; Test `crates/naves-export/tests/threads.rs`,
`crates/naves-core/tests/rail.rs`

**Interfaces:**
- Produces: `pub fn threads(asked: Option<usize>, env: &dyn Fn(&str) -> Option<OsString>) -> Result<usize, BuildError>`
  (`--threads`, else `NAVES_THREADS`, else half the cores, at least 1; 0 and a value that is no number are an
  error); `pub fn in_pool<T: Send>(threads: usize, work: impl FnOnce() -> T + Send) -> Result<T, BuildError>` (a
  `rayon::ThreadPool` of its own, `install`; no global pool is configured). Parallel, each with `par_iter` over an
  ordered `Vec` and `collect` in that order:
  - the rail fit: chains of stretches joined forward (R9) are independent of each other; within a stretch, the
    widening candidates (`RAIL_WIDEN_MARGINS`) are fitted in parallel and the first that passes **in the list's
    order** is taken, as today;
  - the road fit per chain. The chains of `roadplace` are not independent: `Placer::place_chain` places the chains a
    chain `needs` first (their junction ports fix its start), and the placer collects `fixed` poses, `found` shifts,
    `through_gaps`, `gaps` and `ends_showing` as it goes. Parallel only in waves (a chain runs when all it needs are
    placed), each chain's output gathered on its own and merged in chain order; `ends_showing` is sorted and
    deduplicated afterwards as today. The depth search of an end under another road stays sequential (it takes the
    first depth that hides the end, or stops after `STALL_TRIES` without gain);
  - the three largest remaining independent loops of Task 1's table (named in the commit message with their share).
  Nothing parallel writes to shared state; findings and reports are gathered per item and concatenated in order.

- [ ] **Step 1: failing tests**: `the_cap_comes_from_the_option_then_the_variable_then_half_the_cores`;
  `a_build_is_the_same_bytes_with_one_and_with_four_threads` (the rail fixture and one road fixture, built with
  `in_pool(1, ..)` and `in_pool(4, ..)`: equal objects, findings and warnings, equal heightmap and surface bytes,
  equal `build/` files); `rail_fits_are_unchanged_by_the_thread_count` (core: 1, 2 and 7 threads on the synthetic
  rail network); `the_build_uses_no_more_threads_than_asked` (`rayon::current_num_threads()` read inside the pool).
- [ ] **Step 2–4:** FAIL → implement → PASS.
- [ ] **Step 5:** run the example with `NAVES_THREADS=1` and `=4`: `diff` of the whole output without the `TIME`
  lines is empty; both `TIME` tables into the performance note.
- [ ] **Step 6:** `make fastcheck`; commit `perf: fits of independent lines run in parallel, capped by --threads`.

### Task 4: Results per stretch are kept between builds

**Files:** Create `crates/naves-export/src/fitcache.rs`, `fuzz/fuzz_targets/fit_cache_read.rs`,
`fuzz/corpus/fit_cache_read/`; Modify `crates/naves-export/src/generate.rs`, `crates/naves-core/src/roadfit.rs`
(`serde` on the fit's result types), `crates/naves/src/cli.rs` (`naves build --no-cache`),
`docs/manual/src/cli.md`, `docs/manual/src/troubleshooting.md`, `CHANGELOG.md`,
`docs/research/2026-12-14-build-performance.md`; Test `crates/naves-export/tests/fitcache.rs`

**Interfaces:**
- Produces:

```rust
/// Bumped by every change to an algorithm whose result is cached.
pub const CACHE_EPOCH: u32 = 1;
pub struct Key([u8; 32]);
/// The key of one result: SHA-256 over the epoch, the crate version, `what`, and each part in order (length-prefixed).
pub fn key(what: &str, parts: &[&[u8]]) -> Key;
pub struct FitCache { /* the folder <cache_dir>/fit/<epoch>/, or off */ }
impl FitCache {
    pub fn open(cache_dir: &Path, on: bool) -> FitCache;      // removes folders of other epochs
    pub fn get<T: DeserializeOwned>(&self, key: &Key) -> Option<T>;   // a missing, unreadable or unparsable file is None
    pub fn put<T: Serialize>(&self, key: &Key, value: &T);    // temp file in the same folder, then rename; an error is logged, never fatal
}
pub fn bytes_of_line(line: &[(f64, f64)]) -> Vec<u8>;       // f64::to_bits, little endian
pub fn bytes_of_window(hm: &Heightmap, around: &[(f64, f64)], reach_m: f64) -> Vec<u8>;   // the cells a result can read
```
  Cached, each keyed by **everything** its function reads: the fit of one rail stretch (line, start pose, goal,
  rules, the piece set's hash, the alternatives, the road lines within the widening's reach); the fit of one road
  chain (lines, junction poses, the junction shifts of the placement it is part of, whether a far end is fitted to a
  fixed port, piece set, rules, and for every end under another road its `overlay_end::EndUnder`: that road's centre
  line within `roadplace`'s private `TOP_REACH_M` (20 m) of the node and its half width, because the depth search
  reads them); and the next most expensive per-item result of Task 1's table
  that is a pure function of a line and a DEM window (planning zones if on, else the bridge fit per bridge).
  `NAVES_CACHE=off` and `--no-cache` switch it off. Values are `serde_json` with exact floats (the feature the
  crate already has). Tests and CI build with the cache in a `TempDir`. The piece set's hash is over the pieces as
  read (`RoadPiece` with its gates), not over the archive list: a change in how the catalog reads a piece (as the end
  caps turned to `le`/`pe` in PR #59, the catalog's own `CACHE_FORMAT` in `catalog_read.rs`) misses without a bump
  here. A change to `overlay_end` (its constants or the search) bumps `CACHE_EPOCH`.

- [ ] **Step 1: crate check** against AGENTS.md "Dependencies": `cacache` (content-addressed folder), `cached`,
  `moka` (memory only) for the store; `postcard` and `bincode` for the encoding. Expected outcome: the store is
  about 60 lines over `sha2`, `serde_json` and `tempfile`, all in the tree; a crate is taken only if its review
  passes and it does more than that. The commit message has the result per crate.
- [ ] **Step 2: failing tests**: `a_warm_build_is_the_same_bytes_as_a_cold_one_and_as_one_without` (the rail
  fixture three ways: equal objects, findings, heightmap, `build/`); `a_second_build_fits_nothing_again` (the
  `TIME` calls of `fit_line_with` are 0 in the warm build); `moving_one_road_fits_only_what_reads_it` (one way
  moved by 3 m: the fits counted are those of its chain, of the chains that end under it within 20 m of their node,
  and of the rail stretches within reach, fewer than a tenth of the cold build's);
  `a_moved_top_road_misses_the_chain_that_ends_under_it` (a side road ending overlaid under a road that moves 1 m:
  the side road's chain is fitted again, its end still hidden); `a_changed_rule_or_piece_set_misses` (`key` differs
  when any part differs, also when two
  parts are joined differently: `["ab","c"]` and `["a","bc"]`); `a_damaged_cache_file_is_a_miss` (truncated,
  empty, other JSON; a file over 16 MB is not read); `another_epoch_s_folder_is_removed`;
  `two_builds_at_once_do_not_break_each_other` (two threads `put` and `get` the same key).
- [ ] **Step 3–4:** FAIL → implement → PASS. The fuzz target feeds bytes to `get` for each cached type; its seeds
  run in `make test`.
- [ ] **Step 5: measure.** Cold, warm, and warm after moving one road in a copy of the example
  (`NAVES_THREADS=4`): three `TIME` tables into the performance note, with the total times of Tasks 1 to 4 in one
  table. The outputs of the three runs are equal where the input is.
- [ ] **Step 6:** manual: where the cache is, `--no-cache`, that deleting it is safe. `make fastcheck`; commit
  `perf: fits are kept between builds and reused where their input did not change`.

### Task 5: Railways are on

**Files:** Modify `crates/naves-core/src/rail.rs:23`, `crates/naves-export/tests/generate.rs:575-640`,
`crates/naves-export/examples/road-analysis.rs` (rails on unless `NAVES_RAIL=off`),
`docs/manual/src/getting-started.md` (lines 206, 814, 842), `docs/manual/src/troubleshooting.md` (lines 121, 668),
`CHANGELOG.md`, `docs/research/2026-12-12-railways-results.md` (a line at the top: on since this commit),
`docs/superpowers/specs/2026-11-28-rail-and-water-design.md` (5.9: rails on by the maintainer's decision of
2026-12-13); Create `crates/naves-export/tests/data/rail_on_golden.txt`

**Interfaces:**
- Produces: `RAIL_ENABLED = true`; test helper `golden_text(out: &Generated) -> String` in
  `crates/naves-export/tests/generate.rs`: one line per object (`id model x y z yaw pitch scale`, positions to the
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
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Kind { Road, Rail, Water }
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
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
#[derive(Debug, Clone, PartialEq)]
pub struct Member {
    pub id: String,
    pub kind: Kind,
    pub line: Vec<Pt>,
    pub nodes: [i64; 2],              // roadnet::NO_NODE where there is none
    pub half_m: f64,
    pub extras: Vec<Extra>,
    pub margin_m: f64,
    pub slope: Option<f64>,           // rise over run it sets towards a neighbour; None: the neighbour's
    pub weight: f64,
    pub max_move_m: f64,
    pub min_radius_m: f64,
    pub holds: Vec<(f64, f64)>,       // parts along the line that do not move, in metres from its start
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
/// `b_is_left_of_a` picks the sides; `dz` is the height difference of their surfaces (0 on level ground).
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
    // rail (fill 0.5) 2 m above a road: +4.0; 5 m above: +6.0 (cap)
}
#[test]
fn a_platform_widens_its_side_only_over_its_length() { /* Extra from 20 to 80 on the left: half_at(50, Left) > half_at(50, Right) == half_at(10, Left) */ }
```

- [ ] **Step 2–4:** FAIL (`corridor` not found) → implement (weights, limits and margins as constants with the
  Global Constraints' values, each with a doc comment naming spec 4.1) → PASS.
- [ ] **Step 5:** `make fastcheck`; commit `feat: the corridor model: roads, rails and channels with their room`
  (no changelog line: nothing visible yet).

### Task 7: Measuring where room is short, for all three kinds

**Files:** Create `crates/naves-core/src/corridor/measure.rs`; Modify `crates/naves-core/src/railclear.rs`
(`zone_reach`, `densify`, `nearest` become `pub(crate)` and are used, not copied),
`crates/naves-export/examples/road-analysis.rs`; Create `crates/naves-export/src/corridor_stage.rs` (members only);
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
    pub summed_m2: f64,                  // shortfall × length, summed
}
pub struct Ground<'a>(pub &'a dyn Fn(Pt) -> f64);   // surface height at a point
/// `b` of a run against an obstacle is `members.len() + its index`.
pub fn conflicts(members: &[Member], obstacles: &[Obstacle], ground: Option<&Ground<'_>>) -> Vec<Run>;
/// The pairs of samples that are neighbours (for the solve): member, sample, member, sample.
pub fn neighbours(members: &[Member]) -> Vec<(usize, usize, usize, usize)>;
/// How often the lines of two members cross, for every pair that does.
pub fn crossings(members: &[Member]) -> BTreeMap<(usize, usize), usize>;
```
  `naves_export::corridor_stage::members(graph: &RoadGraph, rails: &Rails, water: &[WaterLine], catalog: &PieceCatalog,
  tracks: &dyn Fn(&Stretch) -> u8) -> Vec<Member>`: roads free, rails free, water `free: false` (spec 8); river and
  canal → `River`, stream → `Stream`, ditch and drain → `Creek`; trackbeds, tunnels and non-rail families are left out.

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
```
  Unknowns, cost and rows exactly as spec 5.3: offsets along each sample's left normal; room rows from `neighbours`
  linearised with the unit vector between the two samples; `0 ≤ slack ≤ room`; bend rows only where the line is within
  its tightest bend before; bounds `±max_move_m`; holds and everything outside group + `TAPER_M` at 0. A group whose
  solve fails keeps its lines and is returned in `left` (the error is for input that cannot be posed at all). A moved
  line is its samples simplified to 0.05 m. A member that did not move returns the identical `Vec`.

- [ ] **Step 1: failing tests**:

```rust
#[test]
fn a_road_on_a_track_moves_until_the_track_has_its_room() {
    // rail straight along x, 400 m; 6 m road along it 2 m to the north, 300 m, both ends 50 m inside
    let s = solve(&[rail(), road()], &[], None, Params::FIRST).unwrap();
    assert_eq!(s.lines[0], rail().line);
    assert!(s.left.is_empty());
    assert!(min_distance(&s.lines[1][..], &rail().line) >= 9.0 - 0.05);   // 6.0 to the edge + half the road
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
  there, `d · n_arm = offset of the arm's end sample` (the end may slide along the arm). A node with a held arm, a
  node of `NO_NODE`, and a node shared by a road and a rail are fixed. The first `reroute::PLAN_JUNCTION_STRAIGHT_M`
  (6.25 m) of an arm get a soft row (weight 10) on the second difference of the offset. `Solution::nodes` has the
  moved nodes; each arm's line ends exactly at its node's new position.

- [ ] **Step 1: failing tests**: `a_junction_beside_a_track_moves_with_all_its_arms` (four arms meeting 3 m from a
  track: all four lines end at `nodes[&id]`, which is ≥ 9 m from the track; arm angles change by less than 5
  degrees); `a_t_junction_s_side_road_just_gets_shorter_or_longer`;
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
- Produces (in `solve`): with `ground`, the cost term `EARTH × width × (g_i × o)²`, `g_i` from the ground 4 m left
  and right of the sample; `pub const EARTH: f64 = 1.0`. Water members with `free: true` take part (they are built
  free only from Task 17 on; here by hand in tests).

- [ ] **Step 1: failing tests**: `on_level_ground_a_stream_moves_half_as_far_as_a_six_metre_road` (ratio within
  20 % of 1:2); `a_river_moves_an_eighth`; `a_ditch_and_a_road_share_the_move`;
  `a_stream_that_would_climb_stays_and_the_road_moves` (ground rising 30 % on the stream's far side: the stream's
  move is under a tenth of the road's); `a_road_is_not_pushed_up_a_rock_face_when_the_other_member_can_move`.
- [ ] **Step 2–4:** FAIL → implement → PASS.
- [ ] **Step 5:** `make fastcheck`; commit `feat: who gives way in a corridor is decided by the cost of the move`.

### Task 11: The step in the build (roads give way, rails held)

**Files:** Modify `crates/naves-export/src/corridor_stage.rs`, `crates/naves-export/src/generate.rs`
(`Stages`, `FittedGraph`, `fitted_graph_switched:1177-1304`, the consumers of road feature lines after the graph is
made), `crates/naves-export/src/lib.rs`, `docs/manual/src/getting-started.md`, `CHANGELOG.md`; Test
`crates/naves-export/tests/corridor.rs`

**Interfaces:**
- Consumes: Tasks 7 to 10.
- Produces: `naves_core::corridor::CORRIDOR_ENABLED: bool = true`; `Stages::corridor` (default: the constant;
  without `rail` it has nothing to do);
  `corridor_stage::run(built: &RoadGraph, rails: &Rails, water: &[WaterLine], catalog, base: &Heightmap, held: &Holds<'_>) -> (RoadGraph, Rails, CorridorReport)`
  (`Holds` is new, in `corridor_stage`: what the holds below need that the graph does not carry, the lots' groups
  and the map's extent; no type of that name exists yet) called in `fitted_graph_switched` after the smoothing and
  before `fit_bridges_with_rails`;
  `pub struct CorridorReport { pub before: Vec<Run>, pub after: Vec<Run>, pub moved: Vec<Moved>, pub dropped: Vec<Dropped>, pub ids: Vec<(Kind, String)> }`,
  `pub struct Moved { pub kind: Kind, pub id: String, pub furthest_m: f64, pub length_m: f64 }`; `Dropped` is Task 15's
  struct, declared here in `naves_core::corridor` and empty until then;
  `FittedGraph::corridor: Option<CorridorReport>`; `report.json` gets the section `corridor`.
  Holds (spec 5.2) are set on the members here: bridge and tunnel stretches ± 25 m, crossings of members ± 10 m,
  roundabouts (`roadnet::rings`; a turning loop of an ordinary road is no ring and may move, Task 9), `Stretch::held`
  without `plan`, stretches inside a lot's group, ends at the map's edge.
  The moved positions go into `Stretch::points` (ids unchanged) and, for nodes, into every stretch that ends there.
  The road placement (`place_network`) runs after the step on the moved graph: the overlay rule, the depth of each
  end under another road (`overlay_end`), end caps and the junction-angle rule are worked out anew there, from the
  moved lines (spec 5.3). Nothing of a placement is carried over from before the move, so no step re-runs them; the
  tests below check that a move does not make them worse.

- [ ] **Step 1: list the readers.** `rg -n 'FeatureKind::Road' crates/naves-export/src crates/naves-core/src` after
  the call site: for each reader of a road's `points` that runs after the graph is made (known: `road_lines` in
  `place_rails`), decide in the commit message: reads the graph now, or reads what was drawn on purpose.
- [ ] **Step 2: failing tests** (fixture: the rail fixture of `tests/generate.rs` plus a road 2 m beside the track
  for 200 m, with a T junction on it and a level crossing at one end):
  `a_road_beside_the_track_is_built_clear_of_it` (every road piece's centre ≥ 8.5 m from the rail's line outside the
  crossing zone; `road_rail_conflict` count 0; `rail_piece_on_road` 0);
  `a_moved_junction_still_gets_its_piece` (the junction object exists, its three roads end at it, no `road_gap`);
  `the_level_crossing_keeps_its_block_and_barriers` (the same object ids as without the step);
  `a_build_without_neighbours_is_unchanged` (the road fixtures of `tests/generate.rs` with
  `Stages { corridor: false, .. }` and with it on: equal `golden_text`);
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

**Files:** Modify `crates/naves-export/src/corridor_stage.rs`, `crates/naves-export/src/generate.rs:3943-4683`
(`broken_by_pushes` at 3943, `RailRoads`, `place_rails`), `crates/naves-core/src/railclear.rs` (delete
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
  `pub struct RailFit` (the stretches, lines and widening report of the last fit) is returned in `CorridorReport`
  and `place_rails` takes it instead of fitting again. `RailTrack::clearance_before/after` are measured as today
  (targets on the OSM lines).

- [ ] **Step 1: failing tests**: `a_kept_road_on_the_track_moves_the_rail_or_is_reported` (road `naves:keep=yes`
  3 m beside a 600 m straight track: the rail's pieces are ≥ 8.5 m from the road over the middle 300 m, no
  `rail_gap`, no `rail_kink`; with the road on both sides instead: `road_rail_conflict` with both ids and "held");
  `a_rail_move_that_breaks_the_track_is_not_used` (a 90 m stretch between two bridges with a kept road beside it:
  pieces equal the plain fit's, finding present); `a_platform_gets_its_room_from_the_loop_track` (the two-track
  station fixture of the railway work: same platforms made as before this task);
  `the_track_is_fitted_once_when_no_rail_moves` (count through a `tracing` test subscriber: one call of
  `place_widened_rails_with`).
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
  `corridor::crossings` before and after the step are equal, checked in `run` with `debug_assert!` and reported as a
  warning in release builds ("the corridor step changed a crossing at …", the group is then reverted).

- [ ] **Step 1: failing tests**: `a_tagged_level_crossing_is_still_one_after_its_road_moved` (crossing 30 m from the
  end of a moved run: `RailCrossing::Level` with block);
  `a_signal_on_a_moved_track_is_made` ; `a_group_that_would_change_a_crossing_is_reverted`.
- [ ] **Step 2–4:** FAIL → implement → PASS.
- [ ] **Step 5:** `make fastcheck`; commit `fix: level crossings and rail points follow lines the corridor step moved`.

### Task 14: Earthwork between members: bank ties and slopes

**Files:** Create `crates/naves-core/src/corridor/bank.rs`; Modify `crates/naves-core/src/profile.rs`
(`solve_tied_with` and the public wrappers), `crates/naves-core/src/gridsolve/rules.rs`,
`crates/naves-core/src/railclear.rs` (`earthwork_between` moves to `bank.rs` as `slope_strips`, a thin wrapper stays),
`crates/naves-export/src/generate.rs` (the two solve calls, the strips at 3029-3099), `CHANGELOG.md`; Test
`crates/naves-core/tests/corridor.rs`, `crates/naves-core/tests/heightsolve.rs`, `crates/naves-core/tests/gridsolve.rs`

**Interfaces:**
- Produces:

```rust
/// Two members side by side whose heights may differ by no more than the slope between them allows.
#[derive(Debug, Clone, PartialEq)]
pub struct BankTie { pub at_a: Pt, pub a: String, pub at_b: Pt, pub b: String, pub max_diff_m: f64 }
/// The ties of the placed lines: one per neighbour pair every 8 m; max_diff = slope × (edge gap − margins), at least 0.
pub fn bank_ties(members: &[Member]) -> Vec<BankTie>;
/// The ground between two members as strips (ruling R52, for any pair).
pub fn slope_strips(a: &[(f64, f64, f64)], a_half: f64, b_lines: &[Neighbour], b_height: &dyn Fn(usize, Pt) -> Option<f64>) -> Vec<RoadStrip>;
```
  `profile::solve_clearing_tied` and the grid solve take `banks: &[BankTie]`: two inequality rows per tie
  (`z_a − z_b ≤ max` and `≥ −max`), each with a slack of cost equal to the level ties', after every line's own grade
  rows. A tie's two ends sit on joints the strips already have (the nearest joint of each, as the solve's chains
  list them); a tie adds no joint. Since PR #59 the joints of a chain depend on the ground the solve is given
  (`profile::chain_of` adds an overlaid road's band-exit joint only where it costs at most a metre), so the ties are
  made from the same strips and the same ground as the rows they join, in both solves. A tie whose slack is above
  `rail::LEVEL_STEP_TOLERANCE_M` (0.1 m) makes the `road_rail_conflict` of that run
  say "the road cannot come to the track's height".

- [ ] **Step 1: failing tests**: `a_tie_allows_three_metres_over_six_of_fill` (rail and road edges 9.5 m apart:
  `max_diff_m` = 0.5 × (9.5 − 3.5) = 3.0); `members_with_no_room_are_tied_level` (max 0);
  joints and grid: `a_road_beside_a_track_on_a_hillside_comes_to_the_track_s_bench` (ground falling 40 % across,
  track and road 9 m apart: `|z_road − z_rail|` ≤ the tie + 0.1 at every tie, the rail's grade unchanged from the
  solve without the road within 1 cm); `a_tie_never_breaks_a_road_s_own_grade_limit` (steep road: slack used, finding
  text); `the_ground_between_is_one_slope_within_the_limits` (after the conform: no cell between the two edges
  steeper than the rail's cut or fill slope + 5 %).
- [ ] **Step 2–4:** FAIL → implement → PASS.
- [ ] **Step 5:** `make fastcheck`; commit `feat: a road beside a railway is brought to its height where the slope has no room`.

### Task 15: Minor roads in a bed are dropped; the findings

**Files:** Create `crates/naves-core/src/corridor/drop.rs`; Modify `crates/naves-core/src/validate.rs`,
`crates/naves-export/src/corridor_stage.rs`, `crates/naves-export/src/generate.rs` (the findings of
`road_rail_conflict`), `docs/manual/src/troubleshooting.md`, `CHANGELOG.md` (the three rules are build-only, see
Global Constraints: `crates/naves/src` and `mcp.md` do not change);
Test `crates/naves-core/tests/corridor.rs`, `crates/naves-export/tests/corridor.rs`

**Interfaces:**
- Produces:

```rust
#[derive(Debug, Clone, PartialEq)]
pub struct Dropped { pub id: String, pub beside: String, pub from: Pt, pub to: Pt, pub length_m: f64 }   // declared in Task 11
#[derive(Debug, Clone, PartialEq)]
pub struct KeptInBed { pub id: String, pub beside: String, pub at: Pt, pub why: &'static str }  // "would split the network" | "only access"
/// Cuts every droppable stretch out where its surface lies in another member's half width over 30 m or more.
pub fn drop_in_beds(graph: &RoadGraph, members: &[Member], left: &[Run]) -> (RoadGraph, Vec<Dropped>, Vec<KeptInBed>);
```
  The pieces left of a cut stretch get ids with the suffix the clean-up uses for cut stretches. Each cut end is a
  dead end and gets an end cap, which reaches beyond the end of the line by the cap's length (the road enters it at
  `le`/`pe` since PR #59, and it fades out towards the track): the cut is made so far back that the cap, too, keeps
  the room. Not dropped when
  `netclean::components` grows or the stretch is the only one at a node that only it and a building entry reach.
  `Rule::CorridorRoadDropped` (`corridor_road_dropped`), `Rule::CorridorEarthworkLarge`
  (`corridor_earthwork_large`: a moved road stretch whose profile is more than 6.0 m from the original ground).
  `Rule::CorridorException` (`corridor_exception`): a run that still lacks room and whose cause the step knows:

```rust
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Cause { Bridge, Tunnel, Crossing, KeptByTag, Lot, Roundabout, MapEdge, BetweenTwo, AtLimit, WouldSplitNetwork, OnlyAccess, RailFitBreaks, Platform }
pub struct Exception { pub run: Run, pub cause: Cause, pub held_by: String }   // the id of what holds it
pub fn exceptions(members: &[Member], left: &[Run], kept: &[KeptInBed]) -> (Vec<Exception>, Vec<Run>);  // the second: no cause found
```
  The message names both members, the place, the length, the shortfall, the cause in words and what to do about it.
  A run with a cause is **not** also a `road_rail_conflict` or a `rail_piece_on_road`; a run without one stays a
  `road_rail_conflict` (acceptance: none).

- [ ] **Step 1: failing tests**: `a_track_road_lying_in_the_bed_is_cut_out` (a `Mud` stretch on the rail for 80 m
  with a way round: `Dropped.length_m` within 8 m of 80, both remaining parts end as dead ends 6 m and more from the
  track, measured to the far end of each part's end cap); `an_asphalt_road_is_never_dropped`;
  `a_road_whose_loss_splits_the_network_stays` (`KeptInBed`, finding
  `road_rail_conflict`); `a_run_under_thirty_metres_stays`; export: `the_dropped_road_is_a_finding_and_in_the_report`;
  `a_moved_road_with_a_deep_cut_is_reported` (ground rising 50 % beside the track);
  `every_cause_has_its_exception` (one synthetic run per `Cause`: the right cause and `held_by`);
  `a_run_with_a_cause_is_an_exception_and_not_a_conflict`; `a_run_without_a_cause_stays_a_conflict`.
- [ ] **Step 2–4:** FAIL → implement → PASS; manual entries for the three rules (what it means, what to do:
  `naves:keep=yes`, or move the road in the editor).
- [ ] **Step 5:** `make fastcheck`; commit `feat: a path lying in a railway's bed is cut out, and corridor findings`.

### Task 16: Measure on the example, tune, accept (rail and road)

**Files:** Modify `crates/naves-core/src/corridor.rs` (constants only), `docs/research/2026-12-12-railways-results.md`,
`fuzz/fuzz_targets/rail_input.rs` (run `corridor::solve` on the fuzzed lines), `fuzz/corpus/rail_input/`

- [ ] **Step 1:** joints run of the example at 2048 (`c13a-joints.out`). Table against Task 1's `c00-joints.out`
  (the baseline after PR #59; spec section 9 names `b12d9`, which is from before it): every row of spec section 9.
  If `c00` itself already misses one of the maintainer's absolute numbers (`road_not_drivable` ≤ 185, track ≥
  2.938 km, `rail_gap` ≤ 10, `rail_kink` ≤ 2), stop for the maintainer before tuning.
- [ ] **Step 2: tune**, one constant at a time, at most these runs: road limit 12 / 20 / 28 m; rail weight 8 / 16 /
  32; second-pass threshold 10 / 20 / 40 m². The road limit stays 20 m (maintainer) unless a run shows that the
  zero needs more; then that is a question for the maintainer, not a change. Keep the value with the lowest
  `RAIL clearance_after` sum whose road rules stay within the limits of spec section 9. Runs use the warm cache and
  `NAVES_THREADS=4`; each run's total time goes into the performance note. Each run's row goes into the results note.
- [ ] **Step 3: accept (maintainer's targets).** Required: **0 m** of track short of its room to a road in
  `RAIL clearance_after`; **0** `road_rail_conflict`; **0** `rail_piece_on_road` and 0 m of track on a road;
  `rail_gap` ≤ 10, `rail_kink` ≤ 2; track ≥ 2.938 km; `road_not_drivable` ≤ 185; every other road rule ≤ `c00` +
  max(2, 2 %), among them `road_gap` (also the ends that stop short of the road they end under), `overlay_end_shows`
  and `road_loop_collapsed` of PR #59; member crossings equal. The only thing that may stand against a zero is a
  `corridor_exception`: the
  shortfall table and the two counts are printed twice, in all and without the runs that are exceptions, and the
  second must be zero. Every exception goes into the results note with its id, place, length, cause and a sentence on
  whether the cause is right. A run that is short and has no exception is a defect of this plan: fix it (a missing
  hold, a limit, a cause that is not detected), do not report it away. If a zero cannot be reached, stop for the
  maintainer with the list.
- [ ] **Step 4:** grid run once (`c13-grid.out`): the same table, against `c00-grid.out`; grid-only regressions are
  listed, not fixed here.
- [ ] **Step 5:** fuzz the extended target for 10 minutes
  (`nice -n 19 cargo +nightly fuzz run rail_input -- -max_total_time=600 -jobs=1`); new crashes become tests.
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
- Produces: `corridor_stage::members` builds water members from the reaches (`free: true` when `Stages::water`),
  nodes at confluences (a confluence moves like a junction: Task 9), holds at lakes' shores (a reach's 10 m at a lake
  do not move), at waterfalls, weirs and fords. `corridor_stage::obstacles(lakes, river_areas) -> Vec<Obstacle>`:
  a lake, a pond and a river area are obstacles (Task 6; margin 1.0); a river reach inside a river area is held.
  The build calls `FlowNetwork::with_lines` with the step's result before the levels are solved.
  `Rule::RoadWaterConflict`, `Rule::RailWaterConflict` from `CorridorReport::after`.

- [ ] **Step 1: failing tests**: `a_stream_and_a_road_on_a_valley_floor_both_move` (export fixture: flat floor, road
  1 m from a stream for 150 m: road edge ≥ 4.5 m from the stream's line, the stream moved less than the road, no
  `road_water_conflict`); `a_road_on_a_lake_shore_moves_and_the_lake_does_not`;
  `a_river_with_an_area_stays`; `a_confluence_moves_with_its_streams`; `the_levels_are_solved_on_the_moved_reach`
  (the surface never rises downstream along the moved line); `a_road_between_a_stream_and_a_rock_face_is_reported`
  (`road_water_conflict` with both ids); `with_water_off_the_step_only_measures` (equal `golden_text`).
- [ ] **Step 2–4:** FAIL → implement → PASS.
- [ ] **Step 5:** `make fastcheck`; commit `feat: streams and roads share the room of a corridor by cost`.

### Task 18: Bridges and culverts over moved water

**Files:** Modify `crates/naves-export/src/corridor_stage.rs`, `crates/naves-export/src/generate.rs` (the
`bridge_water` and `water` lines given to `fit_bridges_with_rails`, the dips, the planning and `culvert`),
`crates/naves-core/src/water/crossings.rs` if the water plan's Task 7 exists; Test
`crates/naves-export/tests/corridor.rs`, `crates/naves-export/tests/low_bridge.rs`

**Interfaces:**
- Produces: `CorridorReport::water_lines: Vec<WaterLine>` (every line, moved or not, in the input's order);
  everything after the step that read `read.bridge_water` / `read.water` reads these. A crossing of a water member
  with a bridge stretch holds both ± 25 m; with a plain road or track both ± 10 m.

- [ ] **Step 1: failing tests**: `a_culvert_s_pipes_lie_where_the_moved_stream_crosses` (stream moved 4 m along a
  road before it crosses under it: the `culvert/…` objects are within 0.5 m of the moved line, their count as
  before); `a_bridge_over_a_stream_holds_the_stream_under_it` (the bridge's objects equal the build without the
  step); `the_number_of_water_crossings_is_unchanged` (road × water and rail × water, `corridor::crossings`).
- [ ] **Step 2–4:** FAIL → implement → PASS.
- [ ] **Step 5:** `make fastcheck`; commit `fix: culverts and bridges follow a stream the corridor step moved`.

### Task 19: Banks next to a road or a track

**Files:** Modify `crates/naves-core/src/corridor/bank.rs`, `crates/naves-core/src/water/beds.rs`,
`crates/naves-export/src/generate.rs`; Test `crates/naves-core/tests/corridor.rs`, `crates/naves-core/tests/water.rs`

**Interfaces:**
- Produces: `bank_ties` for a water member ties the neighbour to the **bank top** (the reach's water level at the
  sample + `BANK_FREEBOARD_M` 0.3): the neighbour may stand at most `slope × (gap − margins)` above it and never
  below it (a road or bed below the bank top would flood: `max_diff` below is 0). The water level is a constant of
  the row, not an unknown. `slope_strips` between a road's verge edge (or a rail bed's edge) and the bank top. The
  channel itself (bed, banks below the bank top) stays the water plan's `beds`.

- [ ] **Step 1: failing tests**: `a_road_beside_a_stream_never_stands_below_the_bank` (joints and grid);
  `the_ground_from_the_verge_to_the_bank_is_one_slope` (no cell steeper than 1:1.5 + 5 %);
  `the_bank_s_own_slope_is_the_class_s` (river 1:1.5, stream 1:1, measured on the conformed ground);
  `a_tie_to_water_never_moves_the_level`.
- [ ] **Step 2–4:** FAIL → implement → PASS.
- [ ] **Step 5:** `make fastcheck`; commit `feat: the ground between a road and a channel is one bank`.

### Task 20: Measure water on the example

**Files:** Modify `docs/research/2026-12-12-railways-results.md` (or the water plan's results note if it exists),
`crates/naves-export/examples/road-analysis.rs`

- [ ] **Step 1:** joints run at 2048 with the water stage on. Table against Task 7's "before": metres of road and of
  track short of a channel's room by class; `road_water_conflict`, `rail_water_conflict`; water moved (count, metres,
  furthest); the cut volume of moved channels (`CORRIDOR water_cut_m3`); `road_in_water`, `road_over_water`;
  crossings road × water and rail × water.
- [ ] **Step 2: accept.** Required: 0 m of road and of track short of a channel's room, 0 `road_water_conflict`,
  0 `rail_water_conflict`, each outside `corridor_exception` (causes as in Task 15, plus a lake or a river area on the
  other side); crossings equal;
  `road_in_water` and `road_over_water` not above the run without the step; the rail and road rows of Task 16 still
  hold. A failing row: the sites, and stop for the maintainer.
- [ ] **Step 3:** commit `docs: water in the corridor measured on the example`.

---

### Task 21: Game check of the worst sites (manual)

Run after Task 16 (rail and road) and again after Task 20 (with water, together with the water plan's Task 9). Nothing is committed from the game.

**Rules that hold for every step:**
- **Never stop a DayZ client this task did not start.** First `pgrep -x DayZ_x64.exe` and `pgrep -x DayZDiag_x64.exe`:
  if either prints a PID, a client is running that is not ours. Do not start anything; stop the task and tell the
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
- [ ] **Step 5:** stop the own server and client, remove the symlink, check `pgrep -x DayZ_x64.exe` shows nothing of
  ours. Contact sheet and a table (site, met or defect, coordinates) into the results note, section "Corridor: in the
  game". Commit `docs: the corridor step checked in the game`. Defects become fix tasks; the maintainer decides on
  merging.
