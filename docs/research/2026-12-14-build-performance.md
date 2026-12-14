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
- Profiler check: `command -v perf` and `command -v samply` both found neither binary installed on this host, and nothing was installed; the full `SpanTimes` tables from `c00-joints` and `c00-grid` are reported below instead of CPU sampling profile frames.
- Wall times: `c00-joints` finished `rail_measure` in `1230.7 s`; `c00-grid` finished `rail_measure` in `1341.1 s` (grid QP: `42` iterations on `2 724 477` unknowns).

## 2. Stage table

Stages below are nested inside `stage.place_roads` where noted (`place_roads` wraps `fitted_graph`, `place_rails`, the second trackbed-in-water `place_rails`, `place_once`, `dips`; `conform` wraps `grid_solve` on grid builds; `fitted_graph` wraps `lots`, `clean`, `bridges`, etc.). Percentages are share of `BUILD` wall time (`1230.7 s` joints, `1341.1 s` grid). `stage.dem_open`, `stage.heightmap`, `stage.osm_read` and `stage.road_catalog` are populated in `naves build` (`build_layers` / `road_catalog` / `load_project`) rather than all top-level CLI steps; `stage.reroute` and `stage.smooth` did not run (`off`), and `stage.place_twice` had no dip triggers.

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

\* `fn.generate.place_rails` minus `stage.place_rails` (the second `place_rails` call triggered in `plan_roads_from` when `trackbed_cuts` finds an abandoned trackbed standing in water).

## 3. Top 20 spans by total time

No `perf`/`samply` profile is available (neither tool is installed), so these are the top 20 `SpanTimes` rows sorted descending by total time.

### `c00-joints` (wall `1230.7 s`, 47 spans recorded)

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

### `c00-grid` (wall `1341.1 s`, 50 spans recorded)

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

Other notable spans: `fn.roadfit.lattice_new` ran `2055` times for `1.531 s` total (`max 0.005 s`) on `c00-joints` (`1.535 s` on `c00-grid`), `fn.profile.qp_solve` took `1.002 s` (`0.993 s` on `c00-grid`), and `fn.profile_holds.overlay_joints` took `0.270 s` across `5220` calls (`0.267 s` on `c00-grid`).

## 4. Why the top five spend their time

1. **`fn.roadfit.fit_line_with` (`1187.9 s` joints / `1186.1 s` grid, `10 922` calls, `max 22.07 s`):** runs the piece-fit beam search (`BEAM_WIDTH = 24`, `CLOSURE_CANDIDATES = 300`, `COST_MARGIN = 12.0`, `BUCKET_M = 5.0`) single-threaded on every road unit, overlay-end depth trial, and rail stretch or lead-in retry (`8 867` road fits plus `2 055` rail fits). Note that `fn.roadfit.lattice_new` (`1.531 s` across `2 055` calls) disproves the hypothesis in `docs/research/2026-12-12-railways-results.md` §5 item 10: building the lattice is negligible compared to the beam search itself.
2. **`fn.roadplace.place_with_shifts` / `place_chain` (`897.9 s` joints / `896.1 s` grid, `3` network passes, `3 831` chains):** `place_network` calls `place_with_shifts` three times in succession (unshifted baseline plus two passes with junction shifts, ~`1 277` chains per pass), re-fitting unaffected chains instead of caching or only re-placing chains near changed shifts.
3. **`fn.roadplace.end_depth` (`500.0 s` joints / `498.9 s` grid, `1 314` calls, `max 13.90 s`):** for each free road end that terminates under another road (`438` ends per pass across `3` passes), tries `overlay_end::candidate_depths` in `0.5 m` steps until exposure reaches `<= 0` or stalls `STALL_TRIES = 3` times, invoking a full `fit_part` beam search per tried depth.
4. **`fn.generate.place_rails` -> `fn.roadplace.rail_stretch` (`314.4 s` joints / `314.3 s` grid, `2` `place_rails` calls, `10` `rail_fit_round` / `place_widened_rails_with` rounds, `14` `place_rail_lines_strict` calls, `280` `rail_stretch` calls):** runs `place_rails` twice (the second time after cutting an abandoned trackbed standing in water in `plan_roads_from`) and refits all `20` active rail stretches across baseline + push rounds + `LEAD_IN_M` / `START_PROBES_M` / `slack` fallbacks, producing `2 055` `fit_line_with` calls (`~7.3` fits per `rail_stretch`).
5. **`fn.gridsolve.solve_grid` / `qp_solve` (`112.2 s` total / `108.3 s` QP solve on `c00-grid`, `1` call) and `fn.railwiden.widen_stretch` (`23.0 s`, `310` calls):** on grid builds the single height-field QP over `2 724 477` unknowns takes `42` solver iterations (`108.3 s`); meanwhile in rail placement `widen_stretch` re-widens candidate curves on every `place_widened_rails_with` round (`310` stretch calls across `10` rounds) instead of reusing widened candidates per stretch.
