<!--
SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
SPDX-License-Identifier: AGPL-3.0-or-later
-->

# Square joins on curved through roads (site 68)

**Goal:** a side road that meets a *curved* through road at a flat angle is bent so that it arrives square, as step 5
of the road simplification already does on a straight through road. Today such a join is left as it is and reported
`road_join_not_squared` with the reason `through_not_straight`; its end then shows beside the through road.

**Why:** the maintainer's verdict on site 68 in the game (2026-12-13, research note
`docs/research/2026-11-10-road-alignment.md` §11.6): "the road coming from the left needs to join the road in the
middle properly". The left road (way 64879954) meets the middle road at 47 degrees, is not squared
(`through_not_straight`) and its end shows 1.7 m beyond the middle road's edge. It is not one place: on the
Berchtesgaden example at `terrain_size` 2048 (overlay-ends branch, 2026-12-13) 260 of the 406
`road_join_not_squared` findings have this reason, and 249 overlay ends show 1 m or more.

**Code:** `crates/naves-core/src/netclean/square.rs` (`consider`, `fillet`, `fillet_with_lead`); the T rule's
numbers in `crates/naves-core/src/roadnet.rs` (`T_ARM_MIN_DEG` 70, `T_ARM_MAX_DEG` 110, `T_THROUGH_BEND_MAX_DEG` 10,
`T_BEND_REACH_M` 6.25, `T_ARM_REACH_M` 12.5). The design is step 5 of
`docs/superpowers/specs/2026-12-08-road-simplification-design.md`.

## What refuses today

`consider` returns `through_not_straight` in two places:

1. **Bend at the node:** `angles.bend_deg >= SQUARE_THROUGH_MAX_DEG` (10 degrees, the T rule's limit). The comment
   says squaring would gain nothing because no T piece fits there. That is true for the junction piece, but the
   join is then an overlay, and an overlay at a flat angle is exactly what shows (site 68). Squaring still gains the
   hidden end.
2. **Not straight where the arc ends:** `runs_straight(lean_line, at, axis, f.shift_m + r)`: the fillet is
   constructed against the straight line through the node (`axis`, from 6.25 m behind to 6.25 m ahead) and is only
   taken if the through road stays within 1 m of that line over the whole shift plus one radius. On a curve the node
   moves 10 to 30 m, so almost any curve fails.

## The change

### Task 0: measure first (no code committed)

Split the 260 `through_not_straight` refusals by the place that refuses (1 or 2 above), and give for each the
through road's radius at the node (from its bend over `T_BEND_REACH_M`) and the angle. Say which case site 68 is (way
64879954, near map (621, 7747)). A throwaway example or a `tracing` line is fine; do not commit it. Report the table
before going on: it decides how much of the 260 the change below can reach.

### Task 1: the fillet against the through road's own line

Replace the straight-line assumption by the through road's tangent **at the new node**, found by iteration:

1. Start with the fillet of today (`fillet(at, axis, arm, r)`), giving a shift `s` along the lean line.
2. Take the node `N` at distance `s` along the lean line (`slice_points` / `reach_point`), and the tangent `t` of the
   lean line at `N` (the heading between the points `T_BEND_REACH_M / 2` before and after `N`, or the segment's
   direction; whatever `roadnet` already offers).
3. The crossing `X'` of the side road's line (from `at` along `arm`) with the tangent line through `N`; the angle
   `θ'` between `t` and `arm`. If they do not cross ahead of the side road, or `θ'` is out of (0, 90) degrees:
   refuse (`through_not_straight`).
4. `fillet(X', t, arm, r)` gives a new node; its distance along the lean line from `at` (project it onto the lean
   line) is the new `s`.
5. Repeat from 2 until `s` changes by less than 0.05 m, at most 8 times; no convergence: refuse
   (`through_not_straight`).

Then accept the fillet only if:

- the through road stays within `STRAIGHT_TOL_M` (1 m) of the tangent line over `T_BEND_REACH_M` on both sides of
  `N` (the footprint the end of the side road lies on, not the whole shift); a tighter curve is refused
  (`through_not_straight`), and the reason's doc comment says so;
- the arc and the lead-in do not cross or touch the through road anywhere but at `N` (check with
  `line_crossings` against both the lean and the other line; the arc of today lies in the wedge by construction,
  on a curve that is no longer given);
- every other check of `consider` stays as it is (shift ≤ `SQUARE_SHIFT_MAX_M` measured along the through road,
  side road long and straight enough, `junction_near`, `would_cross`, fixed roads, ranks).

The node is put on the lean line at `s` as today (`cut`), so the through road keeps every point.

### Task 2: the bend gate

Drop the early refusal for `angles.bend_deg >= SQUARE_THROUGH_MAX_DEG`; the tangent check of Task 1 (1 m over
±6.25 m) is the limit on how curved the through road may be. Do not change the T rule or the placement: they still
decide whether a junction piece fits (a bent through road gets none, the join stays an overlay, now square). If Task 0
shows that the curve check alone lets through joins on curves tighter than the through family's tightest arc piece,
also refuse those (`through_not_straight`).

### Tests (test first, `crates/naves-core/tests/`, the existing squaring tests are the model)

- A through road on a circle of 80 m radius, a side road of the same family meeting it at 40 degrees: it is squared
  (`road_join_squared`), the side arm reads at least 75 degrees against the through road's tangent at the node at
  12.5 m out (use `junction_angles` as the existing tests do), the node lies on the through road, and the placed
  network shows no end of it (`ends_showing` empty for that stretch).
- The same with the side road on the inner side of the curve and on the outer side (the through road curving
  towards and away from it).
- A through road too tight (radius 15 m): refused with `through_not_straight`, the graph unchanged.
- An arc that would cross the through road (side road nearly along a curve that turns into it): refused.
- Every existing test in `netclean`/`roadplace` keeps passing unchanged.

### Task 3: the example

Run the Berchtesgaden example at 2048 (`road-analysis`, see the research note for how; it needs the data and the
DayZ tools) on `main` and on the branch and give, before → after: `road_join_squared`, `road_join_not_squared` by
reason, `overlay_end_shows` (all, ≥ 1 m, ≥ 2 m, ≥ 5 m), `road_gap`, `road_not_drivable`, `junction_angle_overlaid`,
`road_conflict`, `road_misses_terrain`. Say whether way 64879954 at site 68 is squared now and how far its end shows.
A count that gets worse by more than a few is a finding to explain before the branch is done.

### Task 4: documentation

- The spec's step 5 (`docs/superpowers/specs/2026-12-08-road-simplification-design.md`): the through road may be
  curved, the tangent at the new node and the 1 m / ±6.25 m check, the dropped bend gate; mark it as the change of
  2026-12-14 with the maintainer's site 68 verdict as the reason.
- The manual (`docs/manual/src/getting-started.md`, the simplification paragraph on squared joins, and
  `troubleshooting.md` for `road_join_not_squared`): what `through_not_straight` means now.
- `CHANGELOG.md` under Unreleased → Changed.
- The research note §11.6: a line with the Task 3 numbers.

## Rules

- Branch `square-curved` from `main`, worktree `.worktrees/square-curved` in the main checkout with its own
  `target/` (copy the main checkout's `target/debug` with `cp -a --reflink=always`, never a plain copy).
- Every cargo, test and example run under `nice -n 19 ionice -c3`, in `systemd-run --user --scope -p CPUQuota=400%
  -p MemoryMax=16G`, with `CARGO_BUILD_JOBS=4`. The example runs with `MemoryMax=24G`.
- `make fastcheck` before every commit, never `make check`. One logical change per commit, conventional prefixes,
  tests and docs in the same commit.
- Do not run the game; the maintainer's session photographs site 68 afterwards.
