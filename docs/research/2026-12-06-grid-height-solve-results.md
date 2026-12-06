<!--
SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>

SPDX-License-Identifier: AGPL-3.0-or-later
-->

# The grid height solve measured against the joint solve

Measured on 2026-12-05 and 2026-12-06 on the Berchtesgaden example at `terrain_size = 2048` (4 m cells), the plan
`docs/superpowers/plans/2026-12-05-naves-grid-height-solve.md` Task 8, against the spec's "How it is judged"
(`docs/superpowers/specs/2026-11-18-grid-height-solve-design.md`). The game check (Task 9) is not part of this note.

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
constants (below), unless a row says otherwise.

## Size, time, memory, repeatability

| | joint solve | grid solve |
|---|---|---|
| unknowns / rows / nonzeros | (per joint) | 2 555 724 / 6 082 345 / 35 558 563 |
| solver | — | 57–71 s (clarabel), 62–77 s for the whole solve |
| whole run (placement included) | 635–710 s | 690–782 s |
| peak memory | 0.69 GB | 7.1 GB |
| two runs byte-identical | — | yes (heightmap dumps compared with `cmp`) |

The grid solve stays well inside the 12 GB cap, so the region split of the plan's Task 8 Step 2 was **not built**.
A larger map (4096) would have about four times the unknowns and would need it.

## Earthwork and the distance to the original ground

| | joint solve | grid solve |
|---|---|---|
| cut | 4.71 million m³ | 3.83 million m³ |
| fill | 6.36 million m³ | 3.01 million m³ |
| deepest cut / highest fill | 47.95 m / 30.68 m | 25.96 m / 24.93 m |
| road to original ground, p50 / p90 / p99 / max | 0.76 / 2.45 / 5.31 / 16.6 m | 0.37 / 2.17 / 6.54 / 20.7 m |

## Grade and lean along the roads (the game's surface, every half cell)

| | joint solve | grid solve |
|---|---|---|
| grade p50 / p90 / p99 / max | 0.066 / 0.185 / 0.297 / 2.84 | 0.076 / 0.223 / 0.360 / 0.74 |
| share over the family's grade ceiling | 0.12 % | 0.36 % |
| … Asf1 / Asf2 / Asf3 / City / Grav / Mud | 0.11 / 0.19 / 0.09 / 0.10 / 0.18 / 0.10 % | 0.07 / 0.15 / 1.19 / 0.19 / 0.53 / 0.02 % |
| lean p50 / p90 / p99 / max | 0.0001 / 0.019 / 0.129 / 1.70 | 0.0018 / 0.016 / 0.113 / 1.38 |
| share leaning more than 10 % | 1.43 % | 1.18 % |

The joint solve's grade is measured between its joints too: its 2.84 maximum and its 7.5 m terrain misses are the
crests and dips a piece cannot bridge (Task 1: a road piece lies on the terrain). The grid solve has no such steps;
its tail is grade held at the ceiling over longer stretches, mostly on `Asf3` and gravel roads.

The worst lean in both solves is on two roads: way 39810876 near (6296, 4285) and way 24291590 near (7072, 6528)
(the joint solve's worst, 1.70, is on the second, near (7049, 6478)). Both are steep roads beside a cliff where the bank rule cannot be
kept either (the grid's worst `bank_too_steep` findings are at (6294–6306, 4224–4264)).

## The rules that gave way (grid solve findings)

| rule | findings (one per rule and 50 m square) | largest |
|---|---|---|
| `bank_too_steep` | 138 | 6.46 m |
| `road_grade` (grade and grade break) | 263 | 0.41 |
| `road_not_drivable` (lean, flat across) | 141 | 1.78 |
| `bridge_end_step` | 4 | 1.43 m |
| `bridge_clearance` | 5 | 3.44 m |

The worst ten are eight `bank_too_steep` at (2194, 4240), (2202, 4240), (6306, 4224), (6302, 4264), (6294, 4236),
(6298, 4184), (7000, 6498), (5860, 2874) and two `bridge_clearance` at (6744, 7378) (way 74208396/74208422, a bridge
over a road) and (4689, 7321).

## The build's own checks on the same terrain

`RULE` lines of the example (the build's violations, counted on the final terrain):

| rule | joint solve | grid solve |
|---|---|---|
| `road_misses_terrain` | 3694 (p50 0.26 m, max 7.48 m, > 2 m: 96) | 12020 (p50 0.30 m, max 3.56 m, > 2 m: 8) |
| `road_not_drivable` | 135 | 111 |
| `path_too_steep` | 169 | 111 |
| `road_grade` | 17 | 0 (reported by the solve's own findings instead) |
| `road_conflict` | 788 | 0 (the grid has one surface; nothing to conflict) |
| `earthworks_capped` | 83 | 0 (no cap in the grid solve) |
| `bridge_buried` | 5 | 0 measured by the build path; the example counts 9 |
| `bridge_end_step` | 2 | 33 |
| `bridge_clearance` | 2 | 4 |
| total | 5599 | 12983 |

`road_misses_terrain` counts a straight piece between its joints against the terrain under it. Task 1 measured that
a road piece has no surface of its own and a car drives on the terrain, so on the grid solve's terrain this rule
counts the bends of a road surface that the game drives on, not gaps; its large misses (> 2 m) fall from 96 to 8.
Whether the rule should stay as it is for the grid solve is for the maintainer (it is a reason the total doubles).

`bridge_end_step` (33) and the example's count of decks with ground in them (9) are open: the grid solve reports 4
deck-end findings and no buried deck, so the build's checks and the solve's rows still differ at some bridge ends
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

## What this means for the default

The grid solve moves half the ground, keeps the bridge ends on the ground and removes the joint solve's steps
(steepest grade 0.74 against 2.84), at about 80 s more per build and 7 GB of memory. It has more road length held at
the grade ceiling and its findings are counted differently from the joint solve's. The default stays `joints` until
the game check (Task 9) and the maintainer decide.
