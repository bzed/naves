<!--
SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
SPDX-License-Identifier: AGPL-3.0-or-later
-->

# The road that ends at a T lies under the road that runs on

**Goal (maintainer, 2026-12-18):** where roads meet without a junction piece and one road ends on another that runs
on (a T), the ending road always lies **under** the road that runs on, whatever their ranks: "the ending road should
not end on the middle of the crossing road, it should have a nice connection". Where both roads run on (an X), the
ranking stays as it is ("yes"): the higher-ranked road lies on top and the lower one is cut under its edges.

This replaces one sentence of the overlay rule of 2026-11-14 (`docs/superpowers/specs/2026-11-15-road-look-design.md`
§2.1, `docs/superpowers/specs/2026-12-08-t-junction-rule-design.md` decision 1): "A higher road that ends on a lower one
that runs on lies on top of it, without an end cap."

**Why:** game photos of Berchtesgaden (`terrain_size` 2048, main `997612ef`) show the side road drawn over the
through road at two kinds of sites:

- **A, the rule:** site 2 (5096.4, 5905.0), way 219167864, a City road ending on an Asf3 road; site 4 (2466.1, 6839.3),
  way 23554846, asphalt ending on gravel. The ending road ranks higher, so by today's rule it lies on top.
- **B, the heights:** site 1 (4420.2, 6477.2), way 23480202, a City road ending on Asf1. It is the lower road and should
  lie 5 cm under, but it comes down a slope of about 7 % and its end piece rises through the Asf1 road (City pieces at
  291.6 to 292.9 m, Asf1 at 291.0 to 291.2 m there). The example reports `road_conflict` "Two roads want heights 0.6 m
  apart" at (4412, 6472); sites 4 and 68 (621, 7747) got such findings (0.6 m, 0.7 m) with the deeper cuts of PR #62.
  **Hypothesis:** `overlay_joints` (`crates/naves-core/src/profile/holds.rs`, about line 790) holds an ending road on
  the junction's plane at the edge of the top road's band only where the ground there lies within `HOLD_COST_M`
  (1 m) of the held height; otherwise the joint is left out and the road keeps its hold at its end only, so its own
  slope carries it up through the road above. Other candidates: the merge with an existing joint
  (`MERGE_JOINT_M`), a levelled crossing (`Junction::fixed`), or the pieces being placed level (all objects at site 1
  have up = (0, 1, 0)), so that a sloped piece cannot follow the plane.

**Code:** `crates/naves-core/src/roadplace.rs` `overlay_at` (about line 1080; the `else` branch: "this road runs on: the
side roads end on it (on top of it if they are the higher ones)") and `lies_over`; `crates/naves-core/src/profile/holds.rs`
`overlay_joints`, `overlay_drop`, `HOLD_COST_M`; `crates/naves-core/src/validate.rs` (about line 1530, the heights at
an overlay's ports, and the `road_conflict` rule).

## Task 0: measure (no code committed)

On the example at 2048 (main):

1. Count the overlay T ends (a road ends on a road that runs on, no piece): how many have the ending road on top by
   the rank rule (it is not in the overlay's `lower`), how many under.
2. For the ends that should lie under: how many end up above the road on top, or less than 5 cm below it, at the
   top road's band edge and inside the band (from the placed pieces and the solved heights; the world file's objects
   are a cross-check). For each, which cause: the joint at the band edge left out because of `HOLD_COST_M`, merged,
   fixed plane, or something else. Site 1 in detail.
3. Report the table. It decides Task 2. Do not change the hold rules before the report is read.

## Task 1: the rule

In `overlay_at`'s `else` branch (the chain runs on), every side road that ends there goes into `lower`, whatever its
rank; the chain that runs on is never lowered there. The `may_cut && crossing` branch (an X: the higher road crosses
and the lower one is cut) is unchanged. A ring is still not lowered under itself. Check every other user of
`lies_over` and `overlay_rank` for the T case (e.g. the order of placement, `junctions.rs` `crossing_junctions`, the
duplicate-road rule must stay as it is) and say in the report what each does.

Tests first (`crates/naves-core/tests/`, the existing overlay tests in the roadplace tests are the model):

- a City road ending on an Asf3 road (no piece): the City road is in the overlay's `lower`, the Asf3 road is not, and
  the City end is cut under the Asf3 edge like a lower road's end;
- an X of the same families: unchanged (City on top, Asf3 cut);
- an Asf3 road ending on City (the old lower-ends case): unchanged.

## Task 2: the heights (after the Task 0 report)

Make the ending road lie `OVERLAY_DROP_M` under the top road's plane across the band, also where the ground does not
make that cheap. The default proposal, if Task 0 confirms the hypothesis: an **ending** road always gets its joint at
the band edge (no `HOLD_COST_M` check for the band exit of an end; passing roads keep the check), so its last metres
drop to the plane before they reach the road above. The extra earthwork is accepted; the maintainer judges the look
from photos. Where it still lies above (a fixed plane, pieces that cannot follow), it is a finding: a new rule
`overlay_end_above` (name proposal) with the height it lies above, listed in the manual. If Task 0 shows another cause,
propose the fix in the report first.

Tests first: a road that comes down a 7 % slope and ends on a level road whose band edge lies more than 1 m above the
ground: the ending road is at least `OVERLAY_DROP_M` under the plane at the band edge; the case where it cannot be is
reported.

## Task 3: the example

Berchtesgaden at 2048, main `997612ef` against the branch, before → after: the Task 0 counts (ends on top by rank, ends
above by height), `overlay_end_shows` (all, ≥ 1 m, ≥ 2 m), `road_conflict`, `road_gap`, `road_not_drivable`,
`road_misses_terrain`, `earthworks_capped`, `road_grade`, total findings and the placement time (must not grow by more
than 10 %). Sites 1, 2, 4, 68 and site 12 (overlay order wrong way round, open since 2026-12-13): which road is on top
now and how far below. A count that gets worse by more than 3 is explained before the branch is done.

## Task 4: documentation

The spec sentences named above (marked as changed by the maintainer on 2026-12-18), the rustdoc of `overlay_at` and
`overlay_joints`, the manual (`docs/manual/src/troubleshooting.md`; a new finding if Task 2 adds one), `CHANGELOG.md`
(Unreleased → Changed, in the same commit as the behaviour change), and a line with the Task 3 numbers in
`docs/research/2026-11-10-road-alignment.md` §11.6.

## Rules

- Branch `t-end-under` from `main`, worktree `.worktrees/t-end-under` with its own `target/` (already made, with the
  main checkout's build copied in).
- Every cargo, test and example run under `nice -n 19 ionice -c3`, in `systemd-run --user --scope -p CPUQuota=400%
  -p MemoryMax=16G` (the example: `MemoryMax=24G`), with `CARGO_BUILD_JOBS=4`. The example's data is only in the main
  checkout: build in the worktree, run the binary with the main checkout as the current directory, or build a copy of
  the project `/var/tmp/naves-gamecheck-1215.mwE3tY/proj-base` (see `maps.sh` there) in a new `mktemp -d` folder under
  `/var/tmp`.
- `make fastcheck` before every commit, never `make check`. Test first. No game run; the maintainer's session
  photographs the sites afterwards.
