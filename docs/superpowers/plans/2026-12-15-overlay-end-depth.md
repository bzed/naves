<!--
SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
SPDX-License-Identifier: AGPL-3.0-or-later
-->

# Overlay ends at the best depth

**Goal:** where a road ends under another road without a junction piece (an overlay end), its end is cut at the
depth that hides it best, so that fewer ends show beside the road above. The maintainer's goal for a join
(2026-12-15): the joining road is connected and leaves no gap and no visible stub; how it gets there is open.

**Why this first:** the exploration of 2026-12-15 (fading end pieces; Berchtesgaden, `terrain_size` 2048, main
`65a2983e`) found:

- fading end pieces (`*_6konec`) do not hide a showing end: their fade runs along the road, the corner that pokes
  out is at their opaque start;
- the cut the placement uses lies p50 1.8 m from the geometric optimum (cut p50 1.95 m from the crossing); a cut at
  the best depth on the road's own line hides 237 of the 446 modelled showing ends with nothing else changed.
  Modelled `overlay_end_shows` 456 → about 209 (≥ 1 m 250 → 92, ≥ 2 m 124 → 41, ≥ 5 m 7 → 2), no new finding
  among the 571 ends hidden today. The rest cannot be hidden by any depth (flat angles, a wide road under a narrow
  one); they are a later step.

**Code:** `crates/naves-core/src/overlay_end.rs` (`candidate_depths`, `exposure`, `STALL_TRIES`, `DEPTH_STEP_M`),
`crates/naves-core/src/roadplace.rs`: the start of a part under a road (the search on `line.pose_at(depth)`, about
line 1510) and the end of a part under a road (a fit per depth with `fit_part`, `EndGoal::Free`, about line 1760);
`crates/naves-core/src/roadfit.rs` (`run_pieces`: a straight run ends exactly at its end, the last straight may
overlap the one before).

## Task 0: measure where the 1.8 m comes from (no code committed)

For every end under another road on the example at 2048 (main), log: the depth the search chose; the best depth on
the road's own line (`exposure(line.pose_at(s))` minimised over `s` in 0.05 m steps from `MIN_UNDER_M` to where the
road's centre reaches the far edge of the road above); the exposure at both; the fitted end's distance from the cut
that was asked for (along and across the line); whether the last fitted piece is a straight. Split the 1.8 m into
(a) the search (coarse steps, stop at `STALL_TRIES`, first-hidden break) and (b) the fit (its end does not land on
the cut). Report the table; it decides how Task 1 treats (b). The tool and how to run it:
`.worktrees/square-curved/.superpowers/sdd/2026-12-14-square-joins-on-curved-roads/explore-caps-report.md`
(the probe patch is `/var/tmp/capx2.EQ013l/explore-caps.patch`).

## Task 1: the depth search

1. **The end of a part:** first search the depth on the road's own line, without fitting (cheap, like the start
   side): fine steps (0.1 m) over the whole range, no stall, the least exposure wins, ties to the shallower cut.
   Then fit once to that depth. If the fitted end shows more than the line's best by more than
   `SHOWS_TOLERATED_M`, try fits at the depths nearest to it (in 0.25 m steps, up to ±2 m), and keep the best fit.
   **Today's candidate depths are always tried as well**, so the result is never worse than today's.
2. **The start of a part:** the same fine search on the line (it has no fit per depth today; keep it so).
3. If Task 0 shows that (b) is large (the fit does not land on the cut, e.g. the last piece is an arc), say so and
   propose the fix in the report before building it; do not change `roadfit` in this task without that.
4. A part whose other end is fitted to a fixed port keeps its default start depth, as today (the comment at the
   start search says why).

Tests (test first, `crates/naves-core/tests/`, the existing overlay-end tests in the roadplace tests are the model):

- an overlay join at a flat angle (about 35°) where today's search leaves the end showing and a depth exists that
  hides it: hidden now;
- one where no depth hides it: the exposure is not larger than today's, and the end is still reported;
- the start of a part under a road, the same two cases;
- every existing test keeps passing unchanged.

## Task 2: the example

Berchtesgaden at 2048, main against the branch, before → after: `overlay_end_shows` (all, ≥ 1 m, ≥ 2 m, ≥ 5 m),
`road_gap`, `road_not_drivable`, `road_conflict`, `road_misses_terrain`, `junction_angle_overlaid`, and the
placement time (it must not grow by more than 10 %). Site 68 (way 64879954, near (621, 7747)): how far it shows now.
A count that gets worse by more than 3 is explained before the branch is done.

## Task 3: documentation

`overlay_end.rs` module docs, the manual (`docs/manual/src/troubleshooting.md`, `overlay_end_shows`), `CHANGELOG.md`
(Unreleased → Changed; in the same commit as the behaviour change, per AGENTS.md), and a line with the Task 2 numbers
in `docs/research/2026-11-10-road-alignment.md` §11.6.

## Rules

- Branch `overlay-end-depth` from `main`, worktree `.worktrees/overlay-end-depth` with its own `target/`.
- Every cargo, test and example run under `nice -n 19 ionice -c3`, in `systemd-run --user --scope -p CPUQuota=400%
  -p MemoryMax=16G` (the example: `MemoryMax=24G`), with `CARGO_BUILD_JOBS=4`. The example's data is only in the
  main checkout: build the example in the worktree, run its binary with the main checkout as the current directory.
- `make fastcheck` before every commit, never `make check`. Test first. No game run; the maintainer's session
  photographs the sites afterwards.
