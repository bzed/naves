<!--
SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>

SPDX-License-Identifier: AGPL-3.0-or-later
-->

# Build performance baseline (`c00`)

First baseline measurement for the corridor plan (`docs/superpowers/plans/2026-12-13-rail-road-corridor.md`), taken on Berchtesgaden at `terrain_size = 2048` after PR #59.

## 1. Measurement setup

- Command: `cargo run --release -p naves-export --example road-analysis 2048` under `systemd-run --user --scope -p CPUQuota=400% -p MemoryMax=16G -p MemorySwapMax=1G nice -n 19 ionice -c3`.
- Environment: `NAVES_RAIL=on` (without `NAVES_RAIL_ONLY=1`, so roads and rails both run), `NAVES_HEIGHT_SOLVE=joints` (`c00-joints`) and `NAVES_HEIGHT_SOLVE=grid` (`c00-grid`), `RUST_BACKTRACE=1`.
- Instrumentation: `naves_export::timing::SpanTimes` (`tracing_subscriber::Layer`) collecting `DEBUG` spans `stage.*` and `fn.*` inside `rail_measure` (`with_timings` around `generate_with`), formatted as `TIME <name> calls <n> total <s> max <s>`.
- Wall times: `c00-joints` finished `rail_measure` in `1230.7 s`; `c00-grid` finished `rail_measure` in `1341.1 s` (grid QP: `42` iterations on `2 724 477` unknowns).

## 2. Stage table

Stages below are nested inside `stage.place_roads` where noted (`place_roads` wraps `fitted_graph`, `place_rails`, the second trackbed-in-water `place_rails`, `place_once`, `dips`; `conform` wraps `grid_solve` on grid builds; `fitted_graph` wraps `lots`, `clean`, `bridges`, etc.). Percentages are share of `BUILD` wall time (`1230.7 s` joints, `1341.1 s` grid). All 18 stages in the table come from `generate_from` and appear in the `road-analysis` example runs; the CLI-only build stages (`stage.load_project`, `stage.load_imagery`, `stage.build_layers`, `stage.stage_world`, `stage.binarize`, `stage.write_mission`, `stage.pack_mod`) run in `naves build` and do not run inside `road-analysis`. `stage.reroute` and `stage.smooth` did not run (`off`), and `stage.place_twice` had no dip triggers. (Fix round 1 later split the `stage.lots` span into `stage.lots_assess`, `stage.lots_groups` and `stage.lots_surfaces`, labelled the second trackbed-in-water `place_rails` call `stage.place_rails_water`, and split `fn.generate.rail_collect` into `clip_to_map`, `troubled_joins` and `rail_collect`, plus `fn.roadplace.end_depth_try` per `fit_part` trial.)

| Stage span | `c00-joints` calls | `c00-joints` total (s) | `c00-joints` max (s) | `c00-joints` wall % | `c00-grid` calls | `c00-grid` total (s) | `c00-grid` max (s) | `c00-grid` wall % |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| `stage.place_roads` | 1 | 1228.868 | 1228.868 | 99.85 % | 1 | 1226.746 | 1226.746 | 91.47 % |
| `stage.place_once` (in `place_roads`) | 1 | 912.837 | 912.837 | 74.17 % | 1 | 910.828 | 910.828 | 67.92 % |
| `stage.place_rails` (in `place_roads`) | 1 | 190.710 | 190.710 | 15.50 % | 1 | 190.414 | 190.414 | 14.20 % |
| 2nd `place_rails` (trackbed in water, in `place_roads`)\* | 1 | 123.755 | 123.755 | 10.06 % | 1 | 123.940 | 123.940 | 9.24 % |
| `stage.conform` | 1 | 0.672 | 0.672 | 0.05 % | 1 | 113.208 | 113.208 | 8.44 % |
| `stage.grid_solve` (in `conform`) | — | — | — | — | 1 | 112.505 | 112.505 | 8.39 % |
| `stage.fitted_graph` (in `place_roads`) | 1 | 1.394 | 1.394 | 0.11 % | 1 | 1.390 | 1.390 | 0.10 % |
| `stage.clean` (in `fitted_graph`) | 1 | 1.124 | 1.124 | 0.09 % | 1 | 1.125 | 1.125 | 0.08 % |
| `stage.decide_ground` | 1 | 0.261 | 0.261 | 0.02 % | 1 | 0.269 | 0.269 | 0.02 % |
| `stage.dem_open` | 1 | 0.163 | 0.163 | 0.01 % | 1 | 0.155 | 0.155 | 0.01 % |
| `stage.heightmap` | 1 | 0.156 | 0.156 | 0.01 % | 1 | 0.157 | 0.157 | 0.01 % |
| `stage.osm_read` | 1 | 0.141 | 0.141 | 0.01 % | 1 | 0.135 | 0.135 | 0.01 % |
| `stage.check_roads` | 1 | 0.133 | 0.133 | 0.01 % | 1 | 0.116 | 0.116 | 0.01 % |
| `stage.paint_surfaces` | 1 | 0.130 | 0.130 | 0.01 % | 1 | 0.130 | 0.130 | 0.01 % |
| `stage.lots` | 3 | 0.110 | 0.067 | 0.01 % | 3 | 0.108 | 0.067 | 0.01 % |
| `stage.bridges` (in `fitted_graph`) | 1 | 0.072 | 0.072 | 0.01 % | 1 | 0.070 | 0.070 | 0.01 % |
| `stage.dips` (in `place_roads`) | 1 | 0.028 | 0.028 | 0.00 % | 1 | 0.028 | 0.028 | 0.00 % |
| `stage.road_catalog` | 1 | 0.021 | 0.021 | 0.00 % | 1 | 0.000 | 0.000 | 0.00 % |

\* `fn.generate.place_rails` minus `stage.place_rails` in `c00` (the second `place_rails` call triggered in `plan_roads_from` when `trackbed_cuts` finds an abandoned trackbed standing in water; now spans as `stage.place_rails_water`).

## 3. No profiler

Neither `perf` nor `samply` is installed on the host (`command -v perf` and `command -v samply` both returned empty), and by controller ruling no profiler will be installed. Instead of hardware sampling profiles, below are the top 20 `SpanTimes` spans from the 2048 runs (`c00-joints` and `c00-grid`) and a sub-span breakdown inside `roadfit::fit_line_with` measured on a short fixture build.

### Top 20 spans in `c00-joints` (wall `1230.7 s`, 47 spans recorded)

| Rank | Span | Calls | Total (s) | Max (s) | Wall % |
|---:|---|---:|---:|---:|---:|
| 1 | `stage.place_roads` | 1 | 1228.868 | 1228.868 | 99.85 % |
| 2 | `fn.roadfit.fit_line_with` | 10922 | 1187.909 | 22.060 | 96.52 % |
| 3 | `stage.place_once` | 1 | 912.837 | 912.837 | 74.17 % |
| 4 | `fn.roadplace.place_network` | 1 | 897.946 | 897.946 | 72.96 % |
| 5 | `fn.roadplace.place_with_shifts` | 3 | 897.942 | 299.596 | 72.96 % |
| 6 | `fn.roadplace.place_chain` | 3831 | 897.919 | 22.061 | 72.96 % |
| 7 | `fn.roadplace.end_depth` | 1314 | 500.028 | 13.900 | 40.63 % |
| 8 | `fn.generate.place_rails` | 2 | 314.420 | 190.665 | 25.55 % |
| 9 | `fn.generate.rail_fit_round` | 10 | 313.368 | 65.172 | 25.46 % |
| 10 | `fn.railwiden.place_widened_rails_with` | 10 | 313.367 | 65.172 | 25.46 % |
| 11 | `fn.roadplace.place_rail_lines_strict` | 14 | 290.349 | 62.126 | 23.59 % |
| 12 | `fn.roadplace.rail_stretch` | 280 | 290.348 | 51.256 | 23.59 % |
| 13 | `stage.place_rails` | 1 | 190.710 | 190.710 | 15.50 % |
| 14 | `fn.railwiden.widen_stretch` | 310 | 23.018 | 4.223 | 1.87 % |
| 15 | `fn.junctions.held_links` | 3 | 10.123 | 3.421 | 0.82 % |
| 16 | `fn.profile_holds.chain_holds` | 3918 | 10.120 | 0.214 | 0.82 % |
| 17 | `fn.profile.chain_of` | 5244 | 7.388 | 0.163 | 0.60 % |
| 18 | `fn.profile.solve_clearing_tied` | 1 | 4.725 | 4.725 | 0.38 % |
| 19 | `fn.profile_holds.ramp_joints` | 5244 | 3.692 | 0.052 | 0.30 % |
| 20 | `fn.junctions.add_lot_entries` | 1 | 3.423 | 3.423 | 0.28 % |

### Top 20 spans in `c00-grid` (wall `1341.1 s`, 50 spans recorded)

| Rank | Span | Calls | Total (s) | Max (s) | Wall % |
|---:|---|---:|---:|---:|---:|
| 1 | `stage.place_roads` | 1 | 1226.746 | 1226.746 | 91.47 % |
| 2 | `fn.roadfit.fit_line_with` | 10922 | 1186.056 | 22.071 | 88.44 % |
| 3 | `stage.place_once` | 1 | 910.828 | 910.828 | 67.92 % |
| 4 | `fn.roadplace.place_network` | 1 | 896.126 | 896.126 | 66.82 % |
| 5 | `fn.roadplace.place_with_shifts` | 3 | 896.122 | 298.959 | 66.82 % |
| 6 | `fn.roadplace.place_chain` | 3831 | 896.099 | 22.072 | 66.82 % |
| 7 | `fn.roadplace.end_depth` | 1314 | 498.901 | 13.867 | 37.20 % |
| 8 | `fn.generate.place_rails` | 2 | 314.306 | 190.366 | 23.44 % |
| 9 | `fn.generate.rail_fit_round` | 10 | 313.256 | 65.231 | 23.36 % |
| 10 | `fn.railwiden.place_widened_rails_with` | 10 | 313.256 | 65.231 | 23.36 % |
| 11 | `fn.roadplace.place_rail_lines_strict` | 14 | 290.318 | 62.220 | 21.65 % |
| 12 | `fn.roadplace.rail_stretch` | 280 | 290.317 | 51.355 | 21.65 % |
| 13 | `stage.place_rails` | 1 | 190.414 | 190.414 | 14.20 % |
| 14 | `stage.conform` | 1 | 113.208 | 113.208 | 8.44 % |
| 15 | `stage.grid_solve` | 1 | 112.505 | 112.505 | 8.39 % |
| 16 | `fn.gridsolve.solve_grid` | 1 | 112.236 | 112.236 | 8.37 % |
| 17 | `fn.gridsolve.qp_solve` | 1 | 108.339 | 108.339 | 8.08 % |
| 18 | `fn.railwiden.widen_stretch` | 310 | 22.938 | 4.200 | 1.71 % |
| 19 | `fn.junctions.held_links` | 3 | 9.985 | 3.341 | 0.74 % |
| 20 | `fn.profile_holds.chain_holds` | 3918 | 9.982 | 0.214 | 0.74 % |

Other notable spans in `c00`: `fn.roadfit.lattice_new` ran `2055` times for `1.531 s` total (`max 0.005 s`) on `c00-joints` (`1.535 s` on `c00-grid`), `fn.profile.qp_solve` took `1.002 s` (`0.993 s` on `c00-grid`), and `fn.profile_holds.overlay_joints` took `0.270 s` across `5220` calls (`0.267 s` on `c00-grid`).

### Breakdown inside `roadfit::fit_line_with` (rail fixture)

`road-analysis 1024` only halves `grid.terrain_size` and leaves `map_size_m()` (`project.rs:464`) and all 2725 Berchtesgaden road stretches unchanged, so it still takes ~20 min in `fit_line_with`. To break down `fit_line_with` quickly, we measured the rail fixture build in `crates/naves-export/tests/timing.rs` (one-off printed run of `unix_build::a_build_with_timings_writes_the_same_files`, debug build, `stages(true)`):

| Sub-span | Calls | Total (s) | Max (s) | Share of `fit_line_with` | What it covers |
|---|---:|---:|---:|---:|---|
| `fn.roadfit.fit_line_with` | 3 | 0.676 | 0.444 | 100.0 % | whole fit call |
| `fn.roadfit.beam_search` | 3 | 0.670 | 0.441 | 99.1 % | `search` across all beam steps |
| `fn.roadfit.beam_step` (per step) | 727 | 0.670 | 0.005 | 99.1 % | one step of `for _ in 0..guard` |
| `fn.roadfit.beam_prune` (in `beam_step`) | 727 | 0.346 | 0.003 | 51.2 % | `candidates.sort_by`, `seen: BTreeSet`, `per_bucket: BTreeMap` |
| `fn.roadfit.candidates` (in `beam_step`) | 727 | 0.323 | 0.002 | 47.8 % | `expand` across `frontier` (`line.nearest` + candidate cost) |
| `fn.roadfit.lattice_new` | 2 | 0.004 | 0.003 | 0.6 % | `Lattice::new` millimetre straight-sum table |
| `fn.roadfit.closure_loop` | 3 | 0.001 | 0.000 | 0.1 % | loop over `CLOSURE_CANDIDATES` |
| `fn.roadfit.closure` (in `closure_loop`) | 900 | 0.001 | 0.000 | 0.1 % | `elements`, `close`, `snap_runs` |
| `fn.roadfit.score` (in `closure_loop`) | 900 | 0.000 | 0.000 | 0.0 % | `walk`, `miss`, final `score` |
| `fn.roadfit.assemble` | 3 | 0.000 | 0.000 | 0.0 % | `assemble` + `deviations` |

On the unoptimized debug fixture build, nearly all of `fit_line_with` (`99.1 %`) sits inside `beam_search`, split roughly evenly between `beam_prune` (`51.2 %`: sorting candidates, deduplicating `seen`, and bucket selection) and `candidates` (`47.8 %`: `expand` calling `line.nearest` and computing piece cost), while `closure_loop`, `lattice_new`, and `assemble` together take `0.7 %` (`5 ms`). Caveat: debug optimization omits inlining (`BTreeSet`/`BTreeMap` in `beam_prune` vs float/search math in `candidates`), so the release-build split on 2048 can shift slightly.

## 4. Why the top five spend their time

1. **`fn.roadfit.fit_line_with` (`1187.9 s` joints / `1186.1 s` grid, `10 922` calls, `max 22.07 s`):** measured — runs single-threaded on every road unit, overlay-end depth trial, and rail stretch or lead-in retry (`8 867` road fits plus `2 055` rail fits), with `fn.roadfit.lattice_new` taking only `1.531 s` across `2 055` calls (`docs/research/2026-12-12-railways-results.md` §5 item 10's lattice hypothesis is disproved). Inference on release 2048: by the debug fixture sub-span split (`beam_prune` `51.2 %`, `candidates` `47.8 %`, `closure` + `lattice_new` `< 1 %`), the time sits in `beam_step`'s candidate generation and sorting/pruning (`BEAM_WIDTH = 24`, `CLOSURE_CANDIDATES = 300`, `COST_MARGIN = 12.0`, `BUCKET_M = 5.0`), not in lattice construction or closure scoring.
2. **`fn.roadplace.place_with_shifts` / `place_chain` (`897.9 s` joints / `896.1 s` grid, `3` network passes, `3 831` chains):** measured — `place_network` calls `place_with_shifts` three times in succession (unshifted baseline plus two passes with junction shifts, ~`1 277` chains per pass). Inference: caching fits per stretch or re-placing only chains affected by changed shifts would avoid re-fitting the unaffected chains.
3. **`fn.roadplace.end_depth` (`500.0 s` joints / `498.9 s` grid, `1 314` calls, `max 13.90 s`):** measured — for each free road end stopping under another road (`438` ends per pass across `3` passes), tries `overlay_end::candidate_depths` in `0.5 m` steps until exposure `<= 0` or `STALL_TRIES = 3` (`roadplace.rs:1788-1809`), invoking one `fit_part` beam search per depth tried.
4. **`fn.generate.place_rails` -> `fn.roadplace.rail_stretch` (`314.4 s` joints / `314.3 s` grid, `2` `place_rails` calls, `10` `rail_fit_round` / `place_widened_rails_with` rounds, `14` `place_rail_lines_strict` calls, `280` `rail_stretch` calls):** measured — `place_rails` runs a second time (`123.8 s`) when `trackbed_cuts` cuts an abandoned trackbed in water (`plan_roads_from`), and each round refits all `20` active rail stretches across baseline + push rounds + `LEAD_IN_M` / `START_PROBES_M` / `slack` fallbacks, issuing `2 055` `fit_line_with` calls (`~7.3` fits per `rail_stretch`).
5. **`fn.gridsolve.solve_grid` / `qp_solve` (`112.2 s` / `108.3 s` QP solve on `c00-grid`, `1` call) and `fn.railwiden.widen_stretch` (`23.0 s`, `310` calls):** measured — on grid builds the height-field QP over `2 724 477` unknowns takes `42` iterations (`108.3 s`), and `widen_stretch` runs `310` times across the `10` `place_widened_rails_with` rounds (`23.0 s`). Inference: reusing widened stretch candidates across push rounds instead of recomputing them per round would save most of the `23.0 s`.

## 5. Task 2: per-build fit memo (`c01-joints`)

Measured on Berchtesgaden at `terrain_size = 2048` (`NAVES_RAIL=on`, `NAVES_HEIGHT_SOLVE=joints`, without `NAVES_RAIL_ONLY`) against the `c00-joints` Task 1 rerun (`1240.2 s` build wall, `1197.289 s` in `fn.roadfit.fit_line_with`, `2205.6 s` to end of analysis):

- `FITMEMO asked 10922 made 3323` (`7 599` repeated fits avoided, `69.6 %` hit rate).
- `fn.roadfit.fit_line_with`: `10 922` → `3 323` calls, `1197.289 s` → `391.705 s` (`max 22.030 s`).
- `BUILD rail=true solve=joints wall`: `1240.2 s` → `434.4 s` (`2.85×` faster).
- End-to-end `road-analysis 2048` wall (`timed.py`): `2205.7 s` → `811.4 s` (`2.72×` faster), `maxrss 845 MiB` (vs `837 MiB`).
- Equivalence proof: excluding `^TIM(E|ING) `, `^BUILD .* wall `, `^FITMEMO `, and the two post-build timing lines (`HEIGHTSOLVE` wall seconds and `COST` wall/VmHWM), `c01-joints.out` is byte-identical to `c00-joints.out`.

| Span | `c00-joints` (rerun) calls | `c00-joints` (rerun) total (s) | `c01-joints` calls | `c01-joints` total (s) | `c01-joints` max (s) |
|---|---:|---:|---:|---:|---:|
| `stage.place_roads` | 1 | 1238.414 | 1 | 432.545 | 432.545 |
| `fn.roadfit.fit_memo` | — | — | 10922 | 391.732 | 22.030 |
| `fn.roadfit.fit_line_with` | 10922 | 1197.289 | 3323 | 391.705 | 22.030 |
| `stage.place_once` | 1 | 920.324 | 1 | 324.288 | 324.288 |
| `fn.roadplace.place_network` | 1 | 905.529 | 1 | 309.655 | 309.655 |
| `fn.roadplace.place_with_shifts` | 3 | 905.525 | 3 | 309.652 | 299.536 |
| `fn.roadplace.end_depth` | 1314 | 503.470 | 1314 | 171.808 | 13.872 |
| `fn.generate.place_rails` | 2 | 316.488 | 2 | 106.661 | 64.021 |
| `stage.place_rails` | 1 | 191.838 | 1 | 64.067 | 64.067 |
| `stage.place_rails_water` | 1 | 124.791 | 1 | 42.736 | 42.736 |

## 6. Task 2b: beam pruning before sort (`c02-joints`)

Measured on Berchtesgaden at `terrain_size = 2048` (`NAVES_RAIL=on`, `NAVES_HEIGHT_SOLVE=joints`, without `NAVES_RAIL_ONLY`) against `c01-joints`:

- `fn.roadfit.beam_prune`: `141.111 s` (`36.12 %` of `beam_search`) → `13.033 s` (`4.99 %` of `beam_search`, `10.8×` faster).
- `fn.roadfit.fit_line_with`: `391.705 s` → `262.258 s` (`1.49×` faster, `max 13.988 s`).
- `BUILD rail=true solve=joints wall`: `434.4 s` → `304.8 s` (`1.43×` faster; `4.07×` faster than `c00-joints`).
- End-to-end `road-analysis 2048` wall (`timed.py`): `811.4 s` → `553.7 s` (`1.47×` faster; `3.98×` faster than `c00-joints`), `maxrss 845 MiB`.
- Equivalence proof: excluding `^TIM(E|ING) `, `^BUILD .* wall `, `^FITMEMO `, `^HEIGHTSOLVE `, and `^COST `, `c02-joints.out` is byte-identical to both `c00-joints.out` and `c01-joints.out`.

| Span | `c01-joints` calls | `c01-joints` total (s) | `c02-joints` calls | `c02-joints` total (s) | `c02-joints` max (s) |
|---|---:|---:|---:|---:|---:|
| `stage.place_roads` | 1 | 432.545 | 1 | 302.969 | 302.969 |
| `fn.roadfit.fit_memo` | 10922 | 391.732 | 10922 | 262.283 | 13.988 |
| `fn.roadfit.fit_line_with` | 3323 | 391.705 | 3323 | 262.258 | 13.988 |
| `fn.roadfit.beam_search` | 3323 | 390.628 | 3323 | 261.172 | 13.986 |
| `fn.roadfit.beam_step` | 142836 | 390.471 | 142836 | 261.029 | 0.042 |
| `fn.roadfit.candidates` | 142836 | 249.250 | 142836 | 247.901 | 0.040 |
| `fn.roadfit.beam_prune` | 142836 | 141.111 | 142836 | 13.033 | 0.004 |
| `stage.place_once` | 1 | 324.288 | 1 | 206.189 | 206.189 |
| `fn.roadplace.place_network` | 1 | 309.655 | 1 | 191.658 | 191.658 |
| `fn.roadplace.place_with_shifts` | 3 | 309.652 | 3 | 191.655 | 185.140 |
| `fn.roadplace.end_depth` | 1314 | 171.808 | 1314 | 106.695 | 8.598 |
| `fn.generate.place_rails` | 2 | 106.661 | 2 | 95.186 | 57.737 |
| `stage.place_rails` | 1 | 64.067 | 1 | 57.782 | 57.782 |
| `stage.place_rails_water` | 1 | 42.736 | 1 | 37.543 | 37.543 |

### Sampling profile (`perf record -F 99 -g`, `c01` vs `c02`, `>= 0.3 %`)

Recorded on `road-analysis 2048` (`RUSTFLAGS="-C force-frame-pointers=yes"`, `CARGO_PROFILE_RELEASE_DEBUG=line-tables-only`, `perf report --no-children --stdio --sort symbol --percent-limit 0.3 -g none`).

#### Before Task 2b (`c01`)

| Overhead | Symbol |
|---:|---|
| 24.39 % | `<naves_core::roadfit::Line>::nearest` |
| 12.47 % | `BTreeMap<(i64, i64, i64, i64), SetValZST>::insert` (`seen`) |
| 8.83 % | `naves_core::roadfit::search` |
| 7.71 % | `core::slice::sort::stable::quicksort::quicksort::<Candidate>` |
| 5.96 % | `hypot` |
| 4.48 % | `BTreeSet<String>::is_disjoint` |
| 2.23 % | `core::slice::sort::shared::smallsort::small_sort_general_with_scratch::<Candidate>` |
| 2.10 % | `BTreeMap<String, SetValZST>::Iter::next` |
| 1.78 % | `BTreeMap<(i64, i64, i64, i64), SetValZST>` node `Handle` |
| 1.49 % | `atan2f32x` |
| 1.32 % | `round` |
| 0.89 % | `clarabel::...::QDLDLDirectLDLSolver::solve` |
| 0.77 % | `compiler_builtins::math::libm_math::fmod::fmod` |
| 0.53 % | `clarabel::algebra::csc::matrix_math::_csc_symv_unsafe` |
| 0.45 % | `clarabel::qdldl::qdldl::_factor` |
| 0.40 % | `0x000000000008e7b3` |
| 0.39 % | `0x0000000000180a92` |
| 0.38 % | `clarabel::...::DirectLDLKKTSolver::solve` |
| 0.34 % | `0x000000000008e8bf` |
| 0.34 % | `0x000000000008e720` |
| 0.31 % | `BTreeMap<(i64, i64, i64, i64), SetValZST>::drop` |
| 0.31 % | `0x000000000008eab1` |
| 0.30 % | `0x000000000008ec20` |

#### After Task 2b (`c02`)

| Overhead | Symbol |
|---:|---|
| 33.48 % | `<naves_core::roadfit::Line>::nearest` |
| 9.68 % | `naves_core::roadfit::search` |
| 6.67 % | `BTreeSet<String>::is_disjoint` |
| 5.57 % | `hypot` |
| 2.95 % | `hypot` |
| 2.59 % | `BTreeMap<String, SetValZST>::Iter::next` |
| 1.40 % | `round` |
| 1.39 % | `atan2f32x` |
| 1.23 % | `clarabel::...::QDLDLFactorisation::solve` |
| 1.14 % | `BTreeMap<(i64, i64, i64, i64), SetValZST>::insert` (`seen`) |
| 1.11 % | `compiler_builtins::math::libm_math::fmod::fmod` |
| 0.80 % | `clarabel::algebra::csc::matrix_math::_csc_symv_unsafe` |
| 0.75 % | `atan2f32x` |
| 0.69 % | `core::slice::sort::unstable::quicksort::quicksort::<Candidate>` (`prune`) |
| 0.64 % | `clarabel::qdldl::qdldl::_factor` |
| 0.60 % | `0x000000000008e7b3` |
| 0.53 % | `clarabel::...::DirectLDLKKTSolver::solve` |
| 0.43 % | `floor` |
| 0.42 % | `0x000000000008ea82` |
| 0.40 % | `0x000000000008e720` |
| 0.39 % | `0x000000000008e8bf` |
| 0.39 % | `0x000000000008eab1` |
| 0.38 % | `0x000000000008ec20` |

## 7. Task 2c: nearest points, junction rings and junction height membership (`c02c2-joints`)

Measured on Berchtesgaden at `terrain_size = 2048` (`NAVES_RAIL=on`, `NAVES_HEIGHT_SOLVE=joints`, without `NAVES_RAIL_ONLY`) against `c02-joints`:

- Profiling `c02` (`perf annotate` and `-g` callgraphs on `c02.perf.data`, `55 268` samples) showed where the two targets spent their time:
  1. Inside `Line::nearest`, `40.12 %` of its samples were the two `partition_point` binary searches (`24.57 %` for `first`, `15.55 %` for `last`), while `hypot` (`8.52 %` of all samples) and `atan2` (`2.14 %` of all samples) ran on every improving segment and block box rather than only on the final winner. Hoisting `first` out of `expand`'s variant loop, reusing `(first, last)` for `mid` and consecutive equal-`reach` variants, galloping forward from `first` in `last_from`, comparing squared distances (`1e-200..=1e200`, `1e-8` tie band fallback to `hypot`), rejecting segments outside their bounding box before dividing, and deferring `hypot` and `atan2` to the winning segment leaves every `Near` bit-for-bit identical.
  2. The `BTreeSet<String>::is_disjoint` + `BTreeMap<String, SetValZST>::Iter::next` hotspot (`9.26 %` combined in `c02`, `13.71 %` in `c02c`) sat in `naves_core::profile::holds::junction_heights`, re-evaluating `member(*i)` per joint across all junctions; `junctions.rs` (`one_junction` ring lookup and `through_road` overlay arms) was `< 0.02 s`. `junctions::merged` builds a `BTreeMap<&str, usize>` of each stretch to its first ring index while preserving the first-in-`rings`-order winner. Precomputing junction membership (`is_member` + `members`) once per `junction_heights` call and guarding `overlay_joints`'s `is_disjoint` check behind cheap scalar checks cut `is_disjoint` to `0.46 %` in `c02c2`, dropping `fn.profile_holds.chain_holds` from `9.807 s` to `0.440 s`, `fn.junctions.held_links` from `9.810 s` to `0.442 s`, `fn.profile.chain_of` from `7.146 s` to `0.355 s`, and `fn.profile.solve_clearing_tied` from `4.609 s` to `1.468 s`.
- `fn.roadfit.candidates`: `247.901 s` → `139.262 s` (`1.78×` faster; `139.026 s` in `c02c`).
- `fn.roadfit.fit_line_with`: `262.258 s` → `153.725 s` (`1.71×` faster, `max 7.664 s`; `153.609 s` in `c02c`).
- `fn.profile_holds.chain_holds`: `9.807 s` (`c02c`) → `0.440 s` (`22.3×` faster).
- `BUILD rail=true solve=joints wall`: `304.8 s` → `195.8 s` (`c02c`) → `183.5 s` (`c02c2`, `1.66×` faster than `c02`; `6.71×` faster than `c00-joints` `1230.7 s`).
- End-to-end `road-analysis 2048` wall (`timed.py`): `553.7 s` → `370.1 s` (`c02c`) → `311.3 s` (`c02c2`, `1.78×` faster than `c02`; `7.09×` faster than `c00-joints` `2205.7 s`), `maxrss 851 MiB`.
- Equivalence proof: excluding `^TIM(E|ING) `, `^BUILD .* wall `, `^FITMEMO `, `^HEIGHTSOLVE `, and `^COST `, `c02c2-joints.out` is byte-identical to `c00-joints.out` and `c02c-joints.out`.

| Span | `c02-joints` total (s) | `c02c-joints` total (s) | `c02c2-joints` calls | `c02c2-joints` total (s) | `c02c2-joints` max (s) |
|---|---:|---:|---:|---:|---:|
| `stage.place_roads` | 302.969 | 193.976 | 1 | 181.780 | 181.780 |
| `fn.roadfit.fit_memo` | 262.283 | 153.634 | 10922 | 153.750 | 7.664 |
| `fn.roadfit.fit_line_with` | 262.258 | 153.609 | 3323 | 153.725 | 7.664 |
| `fn.roadfit.beam_search` | 261.172 | 152.549 | 3323 | 152.685 | 7.662 |
| `fn.roadfit.beam_step` | 261.029 | 152.409 | 142836 | 152.548 | 0.023 |
| `fn.roadfit.candidates` | 247.901 | 139.026 | 142836 | 139.262 | 0.021 |
| `fn.roadfit.beam_prune` | 13.033 | 13.290 | 142836 | 13.191 | 0.003 |
| `stage.place_once` | 206.189 | 132.077 | 1 | 119.511 | 119.511 |
| `fn.roadplace.place_network` | 191.658 | 117.616 | 1 | 117.561 | 117.561 |
| `fn.roadplace.place_with_shifts` | 191.655 | 117.613 | 3 | 117.558 | 113.492 |
| `fn.roadplace.end_depth` | 106.695 | 65.971 | 1314 | 65.929 | 5.185 |
| `fn.generate.place_rails` | 95.186 | 60.298 | 2 | 60.677 | 39.416 |
| `stage.place_rails` | 57.782 | 39.189 | 1 | 39.461 | 39.461 |
| `stage.place_rails_water` | 37.543 | 21.251 | 1 | 21.355 | 21.355 |
| `fn.profile.solve_clearing_tied` | — | 4.609 | 1 | 1.468 | 1.468 |
| `fn.junctions.held_links` | — | 9.810 | 3 | 0.442 | 0.149 |
| `fn.profile_holds.chain_holds` | — | 9.807 | 3918 | 0.440 | 0.001 |
| `fn.profile.chain_of` | — | 7.146 | 5244 | 0.355 | 0.001 |
| `fn.profile_holds.ramp_joints` | — | 3.561 | 5244 | 0.277 | 0.001 |
| `fn.profile_holds.overlay_joints` | — | 0.264 | 5220 | 0.193 | 0.000 |
| `fn.junctions.find_junctions` | 3.296 | 3.280 | 1 | 0.174 | 0.174 |

### Sampling profile after Task 2c (`perf record -F 99 -g`, `c02c2`, `31 142` samples, `>= 0.3 %`)

| Overhead | Symbol |
|---:|---|
| 43.93 % | `<naves_core::roadfit::Line>::nearest_in` |
| 17.28 % | `naves_core::roadfit::search` |
| 2.64 % | `hypot` |
| 2.27 % | `clarabel::...::QDLDLFactorisation::solve` |
| 1.96 % | `hypot` |
| 1.85 % | `BTreeMap<(i64, i64, i64, i64), SetValZST>::insert` (`seen`) |
| 1.75 % | `round` |
| 1.41 % | `compiler_builtins::math::libm_math::fmod::fmod` |
| 1.34 % | `clarabel::algebra::csc::matrix_math::_csc_symv_unsafe` |
| 1.11 % | `clarabel::qdldl::qdldl::_factor` |
| 1.10 % | `core::slice::sort::unstable::quicksort::quicksort::<Candidate>` (`prune`) |
| 0.93 % | `clarabel::...::DirectLDLKKTSolver::solve` |
| 0.70 % | `atan2f32x` |
| 0.63 % | `atan2f32x` |
| 0.49 % | `0x000000000008e7b3` |
| 0.48 % | `floor` |
| 0.46 % | `BTreeSet<String>::is_disjoint` |
| 0.44 % | `fmod` |
| 0.35 % | `core::slice::sort::shared::smallsort::insertion_sort_shift_left::<Candidate>` |
| 0.30 % | `0x000000000008e720` |

## 8. Task 3: parallel fits and depth prefetch under a thread cap (`c03b-joints-t1`, `c03b-joints`)

Measured on Berchtesgaden at `terrain_size = 2048` (`NAVES_RAIL=on`, `NAVES_HEIGHT_SOLVE=joints`, without `NAVES_RAIL_ONLY`) with `NAVES_THREADS=1` (`c03b-joints-t1`) and `NAVES_THREADS=4` (`c03b-joints`) against `c02c2-joints`:

- What runs in parallel under one pool (`in_pool_with_progress(threads, ..)` in `crates/naves-export/src/threads.rs`, covering both `build_with` and `generate_from`):
  1. **Inside a fit (`roadfit::search`):** whenever a beam step's frontier has at least `PAR_MIN_STATES` (8) states, `frontier.par_iter()` expands each state into its own `Vec<Candidate>`, then concatenates them in frontier order before the sequential `prune`. Every road and rail fit benefits (~2.8× faster solo fits; `max` `fn.roadfit.fit_line_with` drops from `7.983 s` on 1 thread to `2.867 s` on 4 threads).
  2. **Depth search of covered road ends (`roadplace::end_depth`):** when `min(STALL_TRIES + 1, rayon::current_num_threads()) > 1`, the first `min(STALL_TRIES + 1, threads)` trial lines (sharing the same start pose) are passed to `FitMemo::prefetch` in parallel before the sequential `for depth` loop. `fn.roadplace.end_depth` drops from `67.287 s` (`c03b-joints-t1`) to `19.885 s` (`c03b-joints`, `3.38×` faster). `FitMemo` marks each entry `claimed` only when `fit` first returns its key (never when `prefetch` stores it), so unused prefetched trial depths do not alter `FITMEMO`: both `c03b-joints-t1` (`NAVES_THREADS=1`) and `c03b-joints` (`NAVES_THREADS=4`) report `FITMEMO asked 10922 made 3323`.
  3. **Existing pool-capped `par_iter` stages:** `heightmap` (`0.591 s` → `0.152 s`), `decide_ground` / `build_surfaces` (`0.503 s` → `0.263 s`), `load_imagery` merge, `build_layers`, `stage_world`, smoothing, rendering, rerouting, and the post-build check (`TIMING placement with dips`: `123.3 s` → `42.5 s`) run inside the same pool, never exceeding the `--threads` / `NAVES_THREADS` cap.
- What stays sequential and why:
  - **Road chains (`place_network` / `place_chain`):** the placer threads mutable network state (`fixed`, `found`, `through_gaps`, `gaps`, `ends_showing`) across chains in order, and `overlay_at` trims neighbouring chains as each chain lands. Parallelizing across chains would alter trim inputs or tie-breaking order and break bit-identical geometry; with `FitMemo`, rounds 2 and 3 add little wall time anyway while round 1 gets intra-fit parallelism across all cores.
  - **Rail lines (`place_rail_lines_strict`):** each rail line determines switch/turnout placements read by subsequent lines. Its fits already parallelize internally inside `search` (`12.549 s` vs `36.893 s`, `2.94×` faster).
- Where the remaining wall time goes on 4 threads (`80.9 s` `BUILD`, `130.7 s` `COST`, `345.7 s` user / `130.7 s` wall = `2.64×` average CPU utilization):
  - **`fn.railwiden.widen_stretch`:** `22.551 s` across 310 calls (`22.486 s` on 1 thread) is completely unparallelized and accounts for **86.6 %** of `stage.place_rails` (`26.039 s`), **62.4 %** of `fn.generate.place_rails` (`36.154 s`), and **27.9 %** of total `BUILD` wall time (`80.9 s`).
  - **Sequential beam prune and small frontiers:** `fn.roadfit.beam_prune` (`14.129 s` across 148,706 steps) runs sequentially after each parallel expansion, and steps with `< 8` states stay sequential.
  - **Sequential chain/solver/post-build stages:** chain orchestration outside `fit_memo`/`end_depth`, `fn.profile.solve_clearing_tied` (`1.466 s`), `stage.fitted_graph` (`1.387 s`), `stage.clean` (`1.120 s`), `stage.conform` (`0.685 s`), and sequential steps of the post-build `COST` check (`conform 4.0 s`, `HEIGHTSOLVE 1.3 s`, `lots 0.1 s`).
- Summary metrics:
  - `BUILD rail=true solve=joints wall`: `187.0 s` (`c03b-joints-t1`, `183.5 s` in `c02c2-joints`) → `80.9 s` (`c03b-joints`, `2.31×` faster than 1 thread; `15.21×` faster than `c00-joints` `1230.7 s`).
  - End-to-end `road-analysis 2048` wall (`timed.py`): `318.2 s` (`user 317.6 s`, `sys 0.6 s`, `maxrss 834 MiB`) on 1 thread → `130.7 s` (`user 345.7 s`, `sys 2.1 s`, `maxrss 880 MiB`) on 4 threads (`2.43×` faster; `16.88×` faster than `c00-joints` `2205.7 s`).
  - `FITMEMO`: `asked 10922 made 3323` on both `c03b-joints-t1` and `c03b-joints`.
  - Equivalence proof: excluding `^TIM(E|ING) `, `^BUILD .* wall `, `^FITMEMO `, `^HEIGHTSOLVE `, and `^COST `, both `c03b-joints-t1.out` and `c03b-joints.out` produce an empty `diff` against `c00-joints.out` (identical `RoadStats`, all 44 `BUILD finding` lines, and `BUILD objects 23078`).

### `TIME` tables (`c03b-joints-t1` vs `c03b-joints`)

Span durations are wall time summed over calls from that span's caller (`fit_line_with` in parallel `prefetch` and `beam_search` across worker threads sums across concurrent fits; compare `BUILD` wall `80.9 s` and `stage.place_roads` `79.141 s` for wall-clock progress).

| Span | `c03b-joints-t1` calls | `c03b-joints-t1` total (s) | `c03b-joints-t1` max (s) | `c03b-joints` calls | `c03b-joints` total (s) | `c03b-joints` max (s) |
|---|---:|---:|---:|---:|---:|---:|
| `stage.place_roads` | 1 | 184.308 | 184.308 | 1 | 79.141 | 79.141 |
| `fn.roadfit.fit_memo` | 10922 | 156.864 | 7.983 | 10922 | 34.713 | 2.867 |
| `fn.roadfit.fit_line_with` | 3323 | 156.839 | 7.983 | 3524 | 101.572 | 2.867 |
| `fn.roadfit.beam_search` | 3323 | 155.793 | 7.981 | 3524 | 100.454 | 2.865 |
| `fn.roadfit.beam_step` | 142836 | 155.657 | 0.026 | 148706 | 100.315 | 0.015 |
| `fn.roadfit.candidates` | 142836 | 142.186 | 0.023 | 148706 | 86.080 | 0.012 |
| `fn.roadfit.beam_prune` | 142836 | 13.378 | 0.003 | 148706 | 14.129 | 0.004 |
| `stage.place_once` | 1 | 122.265 | 122.265 | 1 | 41.384 | 41.384 |
| `fn.roadplace.place_network` | 1 | 120.329 | 120.329 | 1 | 39.431 | 39.431 |
| `fn.roadplace.place_with_shifts` | 3 | 120.326 | 116.220 | 3 | 39.429 | 37.969 |
| `fn.roadplace.place_chain` | 3831 | 120.305 | 7.984 | 3831 | 39.407 | 2.869 |
| `fn.roadplace.end_depth` | 1314 | 67.287 | 5.359 | 1314 | 19.885 | 1.522 |
| `fn.roadplace.end_depth_try` | 5104 | 67.274 | 1.345 | 5104 | 2.963 | 0.120 |
| `fn.generate.place_rails` | 2 | 60.439 | 39.081 | 2 | 36.154 | 25.994 |
| `fn.generate.rail_fit_round` | 10 | 59.379 | 19.752 | 10 | 35.101 | 10.584 |
| `fn.railwiden.place_widened_rails_with` | 10 | 59.379 | 19.752 | 10 | 35.100 | 10.584 |
| `stage.place_rails` | 1 | 39.126 | 39.126 | 1 | 26.039 | 26.039 |
| `fn.roadplace.place_rail_lines_strict` | 14 | 36.893 | 16.775 | 14 | 12.549 | 5.627 |
| `fn.roadplace.rail_stretch` | 280 | 36.893 | 13.683 | 280 | 12.548 | 4.574 |
| `fn.railwiden.widen_stretch` | 310 | 22.486 | 4.121 | 310 | 22.551 | 4.132 |
| `stage.place_rails_water` | 1 | 21.454 | 21.454 | 1 | 10.254 | 10.254 |
| `fn.profile.solve_clearing_tied` | 1 | 1.450 | 1.450 | 1 | 1.466 | 1.466 |
| `stage.fitted_graph` | 1 | 1.386 | 1.386 | 1 | 1.387 | 1.387 |
| `stage.clean` | 1 | 1.122 | 1.122 | 1 | 1.120 | 1.120 |
| `fn.profile.qp_solve` | 1 | 0.956 | 0.956 | 1 | 0.966 | 0.966 |
| `fn.roadfit.closure_loop` | 3323 | 0.761 | 0.020 | 3524 | 0.824 | 0.020 |
| `stage.conform` | 1 | 0.682 | 0.682 | 1 | 0.685 | 0.685 |
| `fn.generate.rail_collect` | 2 | 0.652 | 0.326 | 2 | 0.652 | 0.328 |
| `stage.heightmap` | 1 | 0.591 | 0.591 | 1 | 0.152 | 0.152 |
| `stage.decide_ground` | 1 | 0.503 | 0.503 | 1 | 0.263 | 0.263 |
| `fn.surface.build_surfaces` | 1 | 0.503 | 0.503 | 1 | 0.263 | 0.263 |
| `fn.junctions.held_links` | 3 | 0.446 | 0.149 | 3 | 0.446 | 0.150 |
| `fn.profile_holds.chain_holds` | 3918 | 0.443 | 0.001 | 3918 | 0.444 | 0.001 |
| `fn.roadfit.closure` | 333563 | 0.428 | 0.000 | 346298 | 0.439 | 0.000 |
| `fn.conform.conform_held` | 1 | 0.372 | 0.372 | 1 | 0.375 | 0.375 |
| `fn.profile.chain_of` | 5244 | 0.356 | 0.001 | 5244 | 0.355 | 0.001 |
| `stage.dem_open` | 1 | 0.334 | 0.334 | 1 | 0.139 | 0.139 |
| `fn.profile_holds.ramp_joints` | 5244 | 0.278 | 0.001 | 5244 | 0.277 | 0.001 |
| `fn.roadfit.lattice_new` | 172 | 0.229 | 0.005 | 172 | 0.234 | 0.005 |
| `fn.profile_holds.overlay_joints` | 5220 | 0.194 | 0.000 | 5220 | 0.193 | 0.000 |
| `fn.junctions.find_junctions` | 1 | 0.174 | 0.174 | 1 | 0.173 | 0.173 |
| `fn.roadfit.score` | 333563 | 0.164 | 0.000 | 346298 | 0.178 | 0.000 |
| `stage.osm_read` | 1 | 0.161 | 0.161 | 1 | 0.140 | 0.140 |
| `fn.junctions.add_lot_entries` | 1 | 0.151 | 0.151 | 1 | 0.152 | 0.152 |
| `fn.junctions.hold_levelled_crossings` | 1 | 0.149 | 0.149 | 1 | 0.150 | 0.150 |
| `stage.check_roads` | 1 | 0.131 | 0.131 | 1 | 0.133 | 0.133 |
| `stage.paint_surfaces` | 1 | 0.130 | 0.130 | 1 | 0.130 | 0.130 |
| `stage.bridges` | 1 | 0.071 | 0.071 | 1 | 0.070 | 0.070 |
| `fn.bridgekind.fit_bridges_with_rails` | 1 | 0.071 | 0.071 | 1 | 0.070 | 0.070 |
| `fn.generate.paint_paths` | 1 | 0.070 | 0.070 | 1 | 0.070 | 0.070 |
| `stage.lots_surfaces` | 1 | 0.067 | 0.067 | 1 | 0.067 | 0.067 |
| `fn.generate.paint_roads` | 1 | 0.058 | 0.058 | 1 | 0.058 | 0.058 |
| `fn.roadfit.assemble` | 3323 | 0.042 | 0.000 | 3524 | 0.044 | 0.000 |
| `stage.lots_assess` | 1 | 0.038 | 0.038 | 1 | 0.042 | 0.042 |
| `fn.generate.rail_push_from_roads` | 2 | 0.032 | 0.022 | 2 | 0.032 | 0.022 |
| `stage.dips` | 1 | 0.027 | 0.027 | 1 | 0.027 | 0.027 |
| `fn.generate.paint_rails` | 1 | 0.002 | 0.002 | 1 | 0.002 | 0.002 |
| `stage.lots_groups` | 1 | 0.001 | 0.001 | 1 | 0.001 | 0.001 |
| `fn.generate.paint_lots` | 1 | 0.001 | 0.001 | 1 | 0.001 | 0.001 |
| `stage.road_catalog` | 1 | 0.000 | 0.000 | 1 | 0.000 | 0.000 |
| `fn.generate.troubled_joins` | 28 | 0.000 | 0.000 | 28 | 0.000 | 0.000 |
| `fn.generate.clip_to_map` | 2 | 0.000 | 0.000 | 2 | 0.000 | 0.000 |


## 9. Task 4: fits kept between builds (`c04-cold`, `c04-warm`, `c04-off`, `c04-moved*`)

Measured on Berchtesgaden at `terrain_size = 2048` (`NAVES_RAIL=on`, `NAVES_HEIGHT_SOLVE=joints`, `NAVES_THREADS=4`, without `NAVES_RAIL_ONLY`), the cache in a fresh `mktemp -d` folder per series (`XDG_CACHE_HOME`), one run after the other on a machine at load average 6–8.

### Build times (`c00` to `c04`)

| Run | What it is | `road-analysis` wall (s) | `BUILD … wall` (s) | `FITMEMO` asked / made / stored |
|---|---|---:|---:|---|
| `c00-joints` | before phase 0 (Task 1) | 2205.7 | 1240.2 | – (every call made its fit: 10922 calls) |
| `c03b-joints` | Task 3, fits parallel, no cache | 130.7 | 80.9 | 10922 / 3323 / – |
| `c04-cold` | empty cache folder | 99.7 | 87.7 | 10922 / 3323 / 0 |
| `c04-off` | `NAVES_CACHE=off`, empty folder | 141.3 | 86.5 | 10922 / 3323 / 0 |
| `c04-warm` | the same input again, after `c04-cold` | 43.7 | 32.0 | 10922 / 0 / 3323 |
| `c04-moved-cold` | the moved copy, empty cache folder | 104.8 | 91.4 | 10913 / 3320 / 0 |
| `c04-moved` | the moved copy, cache of the unmoved map (`c04-cold`) | 44.3 | 32.6 | 10913 / 5 / 3315 |
| `c04-moved-warm` | the moved copy again, its own folder | 44.2 | 32.4 | 10913 / 0 / 3320 |

What the numbers say:

- **A build that follows one with the same input makes no fit at all**: `fn.roadfit.fit_line_with` does not appear in `c04-warm`'s table (0 calls), `made 0`, `stored 3323`. `BUILD` wall `87.7 s` → `32.0 s` (`2.74×`), the whole run `99.7 s` → `43.7 s` (`2.28×`; `50.5×` faster than `c00`).
- **What is left in a warm build is what did not fit**: `stage.place_roads` `85.8 s` → `30.1 s`. `fn.generate.place_rails` `39.0 s` → `26.0 s` keeps its widen loop (`fn.railwiden.widen_stretch` `24.1 s` → `24.5 s`, which does not fit pieces) and loses its fits; the road placement (`stage.place_once` `45.2 s` → `2.4 s`, `fn.roadplace.end_depth` `21.6 s` → `0.05 s`) is the part that lives on the fits.
- **One road moved by 3 m costs 5 fits**: the moved copy on the unmoved map's folder makes `5` of `3320` fits (`0.15 %`) — `fn.roadfit.fit_line_with calls 5 total 1.823`, `BUILD` wall `32.6 s` against `91.4 s` for a cold build of the same moved map. The node edit (`edits/ways.toml`, node `253894670` of way `4078655` moved 3 m north) changes the number of asks (`10922` → `10913`), so the store is not the only thing that differs: the *fits* differ.
- **Keeping the fits costs 1.2 s on a cold build** (`87.7 s` against `86.5 s` with `NAVES_CACHE=off`, `+1.4 %`): ~3600 files of ~7 kB (25 MB) are written while the fits are made (each worker writes its own file); serialising them on the calling thread after the fits cost another 0.8 s before that change. The whole run is *faster* than `c04-off` (`99.7 s` against `141.3 s`) because the example's own placement after the build reads the same store and reuses what the build fitted — in `c00` that placement took 980 s of the 2205 s.
- **Equivalence** (`diff` excluding `^TIM(E|ING) `, `^BUILD .* wall `, `^FITMEMO `, `^HEIGHTSOLVE `, `^COST `): `c04-cold`, `c04-warm` and `c04-off` are empty `diff`s against `c00-joints.out`; `c04-moved` and `c04-moved-warm` are empty `diff`s against `c04-moved-cold.out`. The warm build, the uncached build and the build that reads another map's cache write the same objects, findings and heightmap.

### What the trim costs

Whatever a build does, it walks the cache once at its end (`FitCache::trim`) and removes the oldest files until the folder holds 2 GB again. The walk reads the names of the 256 two-hex folders and the entries in them, `symlink_metadata` for each one it may remove, so on the 3323 fits of a full Berchtesgaden build (~25 MB) it is a few thousand calls and does not show in the `BUILD` wall. The limit is what costs: at ~7 kB a fit, 2 GB is about 300 000 files, and a build that has to remove from that many entries pays a full walk and a sort of them, a few seconds on this machine. Every build pays the walk; only a build at the limit pays the removals. Two builds at once are harmless: a build's temp files (`.tmp*`, next to the fits) are its own, so the other build may remove one of them while the first is writing it, which makes that one `persist` fail and log that the fit is not kept — one fit made again by the next build, and no wrong byte anywhere.

### `TIME` tables (`c04-cold` vs `c04-warm` vs `c04-moved`)

| Span | `c04-cold` calls | `c04-cold` total (s) | `c04-warm` calls | `c04-warm` total (s) | `c04-moved` calls | `c04-moved` total (s) |
|---|---:|---:|---:|---:|---:|---:|
| `fn.roadfit.fit_line_with` | 3524 | 106.562 | 0 | – | 5 | 1.823 |
| `fn.roadfit.beam_search` | 3524 | 105.364 | 0 | – | 5 | 1.820 |
| `fn.roadfit.beam_step` | 148706 | 105.172 | 0 | – | 726 | 1.819 |
| `fn.roadfit.candidates` | 148706 | 90.336 | 0 | – | 726 | 1.623 |
| `fn.roadfit.fit_memo` | 10922 | 38.303 | 10922 | 0.050 | 10913 | 0.055 |
| `stage.place_roads` | 1 | 85.834 | 1 | 30.098 | 1 | 30.649 |
| `stage.place_once` | 1 | 45.153 | 1 | 2.372 | 1 | 2.862 |
| `fn.roadplace.place_network` | 1 | 43.105 | 1 | 0.159 | 1 | 0.634 |
| `fn.roadplace.place_with_shifts` | 3 | 43.102 | 3 | 0.155 | 3 | 0.629 |
| `fn.roadplace.place_chain` | 3831 | 43.078 | 3831 | 0.130 | 3831 | 0.600 |
| `fn.roadplace.end_depth` | 1314 | 21.558 | 1314 | 0.054 | 1311 | 0.516 |
| `fn.generate.place_rails` | 2 | 38.970 | 2 | 25.963 | 2 | 26.004 |
| `fn.generate.rail_fit_round` | 10 | 37.845 | 10 | 24.827 | 10 | 24.847 |
| `fn.railwiden.place_widened_rails_with` | 10 | 37.845 | 10 | 24.827 | 10 | 24.847 |
| `fn.railwiden.widen_stretch` | 310 | 24.092 | 310 | 24.533 | 310 | 24.554 |
| `stage.place_rails` | 1 | 28.115 | 1 | 21.063 | 1 | 21.143 |
| `stage.place_rails_water` | 1 | 11.003 | 1 | 5.048 | 1 | 5.013 |
| `stage.fitted_graph` | 1 | 1.481 | 1 | 1.525 | 1 | 1.540 |
| `fn.profile.solve_clearing_tied` | 1 | 1.530 | 1 | 1.652 | 1 | 1.648 |
| `stage.clean` | 1 | 1.191 | 1 | 1.231 | 1 | 1.239 |

What the table says about a warm build:

- The fit spans are gone (`0` calls), and with them the whole fitting cost: `fn.roadfit.fit_memo` falls from `38.303 s` to `0.050 s` — 10 922 memo requests answered from memory and from the folder in 50 ms, ~4.6 µs each (a file read, the JSON reader and the check of every model against the pieces).
- What stays is what does not fit pieces: `fn.railwiden.widen_stretch` (`24.092 s` → `24.533 s`, the widen loop of the rail stage, 310 calls) and `stage.place_rails_water` (`11.003 s` → `5.048 s`, the water lines for the rails; that is not a fit cost, the whole run's memo is `0.050 s`). So a warm build is `stage.place_roads 30.098 s` of which `25.963 s` is the rail stage, and the rest is the layers, the mission, the packing and the ground.
- The moved map on another map's folder pays only for the five fits that read the moved node (`fn.roadfit.fit_line_with 5 total 1.823`); its `place_once`/`end_depth` totals (`2.862 s` / `0.516 s`) are above the warm run's (`2.372 s` / `0.054 s`) by exactly those fits.

## 10. The corridor step and the stream spurs with water on (2026-12-25)

With the water stage on, the example at 2048 builds almost six times as long as with it off. This section says where the time goes and what was taken out of it **without changing a byte of the result**.

Measured with `road-analysis` (`NAVES_WATER=on|off NAVES_RAIL=on NAVES_RAIL_ONLY=1 NAVES_HEIGHT_SOLVE=joints`), a warm fit cache, at most two cores. The machine was busy with other work all the time (load 12 to 50), and the wall time of the *same* program went from 236 s to 304 s and more, so the count of instructions is the figure to trust.

### Where the time went (2048, water on, 2 threads, before)

| Part | Time | Why |
|---|---:|---|
| the solver (`clarabel`) in `stage.corridor` | about 110 of 159 s | one group holds 3098 lines, and eight rounds of it are eight different problems of 77,000 to 80,500 unknowns and up to 438,000 rows, about 100 iterations and 12 to 16 s each, on one thread |
| the rest of `stage.corridor` | about 49 s | the same 3098 lines were measured again for each of some 40 small solves (neighbours, conflicts, crossings: about 0.75 s each), on one thread |
| `stage.water_spurs` | 40 s | every candidate line walked from its start for every place, and the whole profile measured for lines that cheaper rules refuse |
| `stage.water_beside_roads` | 14 s | six rounds of laying the water pieces; not touched here |

### Before and after

| Build | Wall before | Wall after | CPU before | CPU after |
|---|---:|---:|---:|---:|
| 2048, water on | 236 s | 198 s | 274 s | 229 s |
| 2048, water on, both again one after the other | 304 s | 279 s | 332 s | 312 s |
| 2048, water off | 40.7 s | 40.4 s | 42.8 s | 43.8 s |
| 1024, water on | 259 s | 243 s | 286 s | 274 s |
| 1024, water off | 46.9 s | 40.4 s | 47.4 s | 42.5 s |
| 4096, water on | 274 s | 262 s | 332 s | 314 s |
| 4096, water off | 47.1 s (whole run) | 46.1 s (whole run) | 47.4 s | 48.1 s |

Instructions at 2048: water on 3,550 to 3,096 thousand million (13 % less), water off 694 to 629 (9 % less). In the first pair of runs `stage.corridor` went from 159 s to 134 s and `stage.water_spurs` from 40 s to 30 s.

The digests of the surfaces, tilts, footprints, warnings and spans, and a digest over every finding, are the same before and after: with water on and off at 1024, 2048 (1, 2 and 4 threads) and 4096 (2 threads), and on two synthetic maps.

### Growth

A synthetic map of 4 km with 100 streams, 50 ponds and 20 roads, and one of 8 km with 500 streams, 250 ponds and 60 roads:

| | small, before | large, before | large, after |
|---|---:|---:|---:|
| whole build, water on | 122 s | 728 s | 596 s |
| `stage.water_spurs` | 40 s | 205 s | 180 s |
| `stage.corridor` | 1.6 s | 90 s | 79 s |
| of it the solves | 1.0 s | 77 s | 70 s |

The spurs grow with the number of streams. What compared every line with every other line, lake or area in the corridor step now asks an index of boxes. What still grows faster than the map is the solve: on a dense map the lines join into one group, and every round solves all of it again.

### What the solver could still give

The eight large problems fall into 1000 to 1350 parts that share no unknown once the held samples are put in as constants, the largest of 5,800 to 8,500 unknowns. A trial that solves the parts on their own took 1.5 to 2 s in place of 12 to 16 s for each of them; `stage.corridor` took 39 s and the build 128 to 152 s, with the same digest for one and two threads. **It does not give the same result**: the solver stops within a tolerance, and it stops elsewhere. The counts of the findings move by a few either way (`corridor_exception` 143 to 145, `road_not_drivable` 118 to 122, `road_gap` 73 to 72), with water off too. So it is not in this change and needs a decision of its own.

Without it, twice the time of a build without water is out of reach: the eight solves alone take longer than that. With it the build comes to about three times.

## 11. The corridor problem solved part by part (2026-12-27)

`qp::solve_parts_until` puts the held unknowns in as values and solves what then shares no unknown on its own, on all threads (the proposal at the end of section 10). Same data, four threads, warm fit cache, one run after the other, load of the machine 6 to 9:

| Example, 2048 | before | after |
|---|---:|---:|
| generate, water on | 386 s | 124 s |
| of it up to the end of the corridor step (spurs left out) | 301 s | 46 s |
| generate, water off | 65 s | 53 s |
| generate at 1024, water on | 413 s | 162 s |

The digest is the same with 1, 2 and 4 threads.

**The result is not the old one, and the new one is the better answer.** Every problem of the build was solved both ways and compared:

- The large ones (77,000 to 80,500 unknowns): the unknowns differ by 0.04 m at most, the cost by less than 1e-7 of it. The old solve broke a row by up to 9e-6, the new one by 2e-7.
- Four problems of about 8,000 unknowns: the old solve ended at its limit of 200 iterations (`AlmostSolved`) and broke rows by up to 6e-3, the new one by 1.6e-4. There the unknowns differ by up to 0.5 m.

What follows the solve decides by thresholds (which line may move, what is cut out), so a small difference can become metres at a place. To tell that from chance the old solver ran with a tolerance of 1e-8 and 2e-7 instead of 1e-7, and so did the new one:

| 2048, water on | old | old, 1e-8 / 2e-7 | new | new, 1e-8 / 2e-7 |
|---|---:|---:|---:|---:|
| room still missing, m2 | 88,269 | 87,976 / 87,976 | 87,865 | 87,468 / 86,664 |
| pairs more than 2 m short | 471 | 472 / 472 | 466 | 468 / 465 |
| `road_not_drivable` | 127 | 126 / 127 | 131 | 131 / 132 |
| `road_water_conflict` | 159 | 161 / 161 | 164 | 162 / 158 |
| `road_gap` | 61 | 59 / 59 | 62 | 60 / 60 |
| `road_grade` | 21 | 21 / 24 | 24 | 24 / 30 |
| `corridor_road_dropped` | 5 | 5 / 5 | 4 | 4 / 4 |

`road_not_drivable` is four higher for a reason: six sections are new and two are gone. Two of the new ones, (1426, 6275) and (1468, 6249), are on way 43869298, which was cut out over 196 m before and now stays, 15 m aside. One, (6421, 7339), belongs to the other place that changes much: way 23479166 at (6470, 7430) now moves 10 m aside, which leaves it 4.3 m short of its room to the stream instead of 5.2 m, and way 39623750 beside it gets a gap of 0.9 m at (6413, 7353). At 1024 the count is the same before and after. None of these places was looked at in the game.
