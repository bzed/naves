<!--
SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>

SPDX-License-Identifier: AGPL-3.0-or-later
-->

# The grid height solve measured against the joint solve

Measured on 2026-12-05 and 2026-12-06 on the Berchtesgaden example at `terrain_size = 2048` (4 m cells), the plan
`docs/superpowers/plans/2026-12-05-naves-grid-height-solve.md` Task 8, against the spec's "How it is judged"
(`docs/superpowers/specs/2026-11-18-grid-height-solve-design.md`), and the game check (Task 9, at the end).

## How it was measured

```sh
cargo build --release -p naves-export --example road-analysis
# from a directory whose examples/berchtesgaden holds the example's data:
NAVES_HEIGHT_SOLVE=joints road-analysis 2048 > joints.txt
NAVES_HEIGHT_SOLVE=grid HEIGHTMAP_DUMP=/var/tmp/h.bin road-analysis 2048 > grid.txt
```

Each run under `systemd-run --user --scope -p MemoryMax=12G`, six threads, peak memory from the process's
`getrusage`. Both solves start from the same placement (the placement itself takes about 575–630 s of each run);
the `JUDGE` lines measure the final terrain with the game's cell rule (`docs/formats/terrain-cell.md`), sampled every
half cell along every road strip, bridge decks left out. The figures for the grid solve are those of the final
constants (below) and of the branch after its final review (the bank rule fixes, see *The final review's fixes*),
unless a row says otherwise.

## Size, time, memory, repeatability

| | joint solve | grid solve |
|---|---|---|
| unknowns / rows / nonzeros | (per joint) | 2 709 764 / 6 544 465 / 36 790 883 |
| solver | — | 59 s (clarabel), 64 s for the whole solve (57–71 s over the runs before the fixes) |
| whole run (placement included) | 635–710 s | 683–782 s |
| peak memory | 0.69 GB | 7.5 GB |
| two runs byte-identical | — | yes (heightmap dumps compared with `cmp`, before and after the fixes) |

The grid solve stays well inside the 12 GB cap, so the region split of the plan's Task 8 Step 2 was **not built**.
A larger map (4096) would have about four times the unknowns and would need it.

## Earthwork and the distance to the original ground

| | joint solve | grid solve |
|---|---|---|
| cut | 4.71 million m³ | 3.32 million m³ |
| fill | 6.36 million m³ | 2.78 million m³ |
| deepest cut / highest fill | 47.95 m / 30.68 m | 17.98 m / 18.06 m |
| road to original ground, p50 / p90 / p99 / max | 0.76 / 2.45 / 5.31 / 16.6 m | 0.36 / 2.06 / 5.42 / 15.1 m |

## Grade and lean along the roads (the game's surface, every half cell)

| | joint solve | grid solve |
|---|---|---|
| grade p50 / p90 / p99 / max | 0.066 / 0.185 / 0.297 / 2.84 | 0.076 / 0.221 / 0.360 / 0.60 |
| share over the family's grade ceiling | 0.12 % | 0.32 % |
| … Asf1 / Asf2 / Asf3 / City / Grav / Mud | 0.11 / 0.19 / 0.09 / 0.10 / 0.18 / 0.10 % | 0.05 / 0.13 / 0.93 / 0.23 / 0.45 / 0.03 % |
| lean p50 / p90 / p99 / max | 0.0001 / 0.019 / 0.129 / 1.70 | 0.0018 / 0.015 / 0.099 / 1.02 |
| share leaning more than 10 % | 1.43 % | 0.99 % |

The joint solve's grade is measured between its joints too: its 2.84 maximum and its 7.5 m terrain misses are the
crests and dips a piece cannot bridge (Task 1: a road piece lies on the terrain). The grid solve has no such steps;
its tail is grade held at the ceiling over longer stretches, mostly on `Asf3` and gravel roads.

The worst lean in both solves is on two roads: way 39810876 near (6296, 4270) and way 24291590 near (7072, 6528)
(the joint solve's worst, 1.70, is on the second, near (7049, 6478)). Both are steep roads cut into a cliff; the grid
solve's worst `road_not_drivable` finding (0.82) is the first of them.

## The rules that gave way (grid solve findings)

| rule | findings (one per rule and 50 m square) | largest |
|---|---|---|
| `bank_too_steep` | 5 (138 before the fixes) | 0.44 m |
| `road_grade` (grade and grade break) | 236 | 0.33 |
| `road_not_drivable` (lean, flat across) | 131 | 0.95 |
| `bridge_end_step` | 4 | 1.43 m |
| `bridge_clearance` | 5 | 3.43 m |

The worst ten are five `bridge_clearance` (the largest at (6744, 7378), way 74208396/74208422, a bridge over a road,
and (4689, 7321)), three `bridge_end_step` ((6199, 7053), (6170, 7040), (6747, 7384)) and two `road_not_drivable`
((6804, 6660) and (6297, 4271) on way 39810876). Before the fixes eight of the ten were `bank_too_steep` up to 6.46 m:
natural cliffs beside roads, which the solve regraded or reported (see below).

## The build's own checks on the same terrain

`RULE` lines of the example (the build's violations, counted on the final terrain):

| rule | joint solve | grid solve |
|---|---|---|
| `road_misses_terrain` | 3694 (p50 0.26 m, max 7.48 m, > 2 m: 96) | 12012 (p50 0.30 m, max 2.26 m, > 2 m: 2) |
| `road_not_drivable` | 135 | 93 |
| `path_too_steep` | 169 | 109 |
| `road_grade` | 17 | 0 (reported by the solve's own findings instead) |
| `road_conflict` | 788 | 0 (the grid has one surface; nothing to conflict) |
| `earthworks_capped` | 83 | 0 (no cap in the grid solve) |
| `bridge_buried` | 5 | 9 (the build reports them since the final review's fix 3) |
| `bridge_end_step` | 2 | 33 |
| `bridge_clearance` | 2 | 4 |
| total | 5599 | 12955 |

`road_misses_terrain` counts a straight piece between its joints against the terrain under it. Task 1 measured that
a road piece has no surface of its own and a car drives on the terrain, so on the grid solve's terrain this rule
counts the bends of a road surface that the game drives on, not gaps; its large misses (> 2 m) fall from 96 to 2.
Whether the rule should stay as it is for the grid solve is for the maintainer (it is a reason the total doubles).

`bridge_end_step` (33) and the decks with ground in them (9) are open: the grid solve reports 4 deck-end findings and
no clearance finding at those decks, so the build's checks and the solve's rows still differ at some bridge ends
(the solve's deck is one level per bridge, the build's checks read the deck from the solved profiles). For the game
check.

## The named bridge sites

The step between the deck and the terrain at the outer ends (m, first end / last end):

| way | joint solve | grid solve |
|---|---|---|
| 39674984 | 0.00 / −0.01 | 0.01 / −0.01 |
| 48450084 | −0.39 / −0.03 | 0.01 / 0.01 |
| 240795460 | 0.04 / −0.00 | 0.01 / 0.01 |
| 74208396 | 2.33 / 0.11 | 0.30 / 0.01 |
| 299428041 | 0.07 / 0.20 | 0.01 / 0.01 |
| 286196692 | 0.02 / 0.41 | −0.01 / 0.01 |
| 130657216 | 0.19 / −0.03 | 0.01 / −0.01 |

## Tuning: what changed from the start values

- **`W_LEAN_AIM` (new, 300).** The plan's objective had no lean term; the first run left the roads at the lean
  ceiling on every hillside (lean p50 0.14, p99 0.20). Measured at 10 / 100 / 300 / 1000: the share of samples
  leaning more than 10 % was 7.6 / 2.0 / 1.2 / 0.7 %, the `road_grade` findings 176 / 201 / 263 / 350, the
  earthwork (cut + fill) 5.4 / 6.4 / 6.8 / 7.4 million m³. 300 is the first value with less lean than the joint solve;
  1000 trades it for many more grade findings.
- **Deck underside rows** follow the build's own buried-deck check (its end guard and band); before, 50 bridges had
  ground above the solved underside, after it 8–9.
- **Unchanged start values:** `MARGIN_MIN_CELLS` 3, `MARGIN_MAX_M` 40, `W_GROUND` 1, `W_GRADE_AIM` 1, `W_SMOOTH` 30,
  `SLACK_COST` 1e4, `FLAT_TOLERANCE_M` 0.05, `EQUAL_TOLERANCE_M` 0.01. The runs gave no reason to move them; the
  grade tail on `Asf3` and gravel is the next thing to look at (`W_GRADE_AIM`) if the game check finds those roads
  too steep.

## The final review's fixes

The branch's final review found that the bank rule held every pair of neighbouring corridor vertices to the cut and
fill slopes, also where the original ground was steeper, so the solve regraded natural cliffs up to 40 m from a road
or reported them as `bank_too_steep`; that the step from a road's edge to the first vertex beside it had no bank row;
and that a grid build dropped the build's `bridge_buried` and `bridge_post_floats` checks. After the fixes (the bank
limit is the larger of the slope and the ground's own jump; the road's edge has a bank row; the build runs its bridge
checks on the solved terrain) at 2048: `bank_too_steep` 138 → 5 findings (largest 6.46 → 0.44 m), cut + fill
6.84 → 6.10 million m³, deepest cut 25.96 → 17.98 m, lean over 10 % 1.18 → 0.99 %, grade over the ceiling
0.36 → 0.32 %, `road_grade` findings 263 → 236, and the build now reports 9 `bridge_buried`. The tables above are
after the fixes; the tuning figures below are from before them.

## In the game (Task 9)

Both builds (`naves build`, the same project, `height_solve` `joints` and `grid`, after the final review's fixes) were
photographed with `tools/ingame-check` at 25 sites, eye level and overhead, at 3840×2160: the ten vertices where the
two solves differ most (10–48 m), the seven named bridges, two hairpins and a tight arc, three junctions, the worst
`road_not_drivable` finding (7072, 6528) and the worst lean (6296, 4285). Nobody drove a car over them.

- **Cuttings:** the joint solve leaves vertical walls of up to tens of metres beside its roads where it cuts into a
  hillside (the sites where the solves differ most: (2164, 4248), (5860, 2920), (2944, 5008), (6048, 4068),
  (7680, 6612), (4544, 7428), and a saw-tooth wall along the road at bridge 48450084). The grid solve has no such walls
  at any of these sites; its banks follow the ground.
- **Bridges, hairpins, junctions:** alike in both builds. Bridge 299428041 sits in a cutting with a steep ramp in the
  joint solve and on a smooth embankment in the grid solve.
- **Lean (open, blocks a default change):** where a road runs along a slope steeper than the cut slope for the whole
  corridor margin, the grid solve leaves the road leaning with the hillside instead of cutting it level: at the worst
  lean site (way 39810876 near (6296, 4285)) the road lies on the cliff face at about 45° and cannot be driven, and
  the `road_not_drivable` site (way 24291590 near (7072, 6528)) leans visibly. The joint solve cuts both level with
  a vertical wall beside them. Not yet verified: the lean and the bank rows probably give way against each other
  there (both are slacks at the same cost), and a level road needs a cutting taller than the corridor's margin can
  ramp down at the cut slope. A fix needs a rule for which gives way (a road may not lean; a bank may stand steeper, as a wall, where the ground
  leaves no room) and is not part of this branch.

The photos are outside the repository (`/var/tmp/naves-gridsolve/game/look/{grid,joints}`, `index.md` and
`sheet*.png` in each).

## What this means for the default

The grid solve moves half the ground, keeps the bridge ends on the ground and removes the joint solve's steps
(steepest grade 0.60 against 2.84), at about 60 s more per build and 7.5 GB of memory. It has more road length held at
the grade ceiling and its findings are counted differently from the joint solve's. In the game it removes the joint
solve's cut walls, but it leaves roads leaning on cliffs where the joint solve cuts them level, and those roads cannot
be driven. The default stays `joints` until that is fixed and the maintainer decides.
