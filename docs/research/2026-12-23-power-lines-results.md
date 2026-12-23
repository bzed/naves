<!--
SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>

SPDX-License-Identifier: AGPL-3.0-or-later
-->

# Power lines: Berchtesgaden and the game check

2026-12-23, branch `power-lines-build`. Task 8 of `docs/superpowers/plans/2026-12-22-power-lines.md`.
`POWER_ENABLED` and `VEGETATION_ENABLED` were on in the working tree only and are off again.

## Setup

- Berchtesgaden example, scale 1:2, `terrain_size` 2048, with land cover and tree cover, in a project copy.
- A real build (binarize under Proton), then checks on the written world file (`8WVR`) and on the generated data.
- Game: `tools/ingame-check` copied and extended in a scratch folder (free camera, in-game map, a truck with wheels).
  Local server and headless client, client sound off. The tool in the repository is unchanged.
- One bug was fixed (below). The figures and pictures are from the build with the fix.

## Figures (`report.json`, section `power`)

| length | poles | added | moved | dropped | wires | spans without wires | interruptions | high-voltage skipped |
|---|---|---|---|---|---|---|---|---|
| 6005 m | 171 | 13 | 59 | 0 | 462 | 0 | 0 | 0 |

- No `power_*` finding and no power warning.
- Poles: 138 `Wood5`, 32 `Wood5_End`, 1 `Wood5_J`, no `Wood4_A`.
- Spans: 8.3 to 86.6 m, median 35 m.

## Checks on the written objects

A script of its own, not the stage's code.

| Check | Result |
|---|---|
| poles on a road, building, water, deck, lot or path (1 m plus half the base) | 0. Closest: road 1.32 m, building 1.04 m, stream 3.7 m beyond the half base |
| wires under their height at the lowest point, sag taken off | 0 (worst -8 mm on open ground, rounding). Lowest over a road: 6.38 m on a painted street, 7.00 m on a road piece |
| trees whose crown comes within 2.5 m of a wired line | 0 (143 before) |
| plants within 1 m of a pole | 0 |
| wire ends against the attachment points of their poles | 924 ends, all within 1 mm |
| pole feet on the lowest ground under the base | 170 of 171 within 0.1 m; one 0.18 m lower (on a slope of about 45 degrees) |
| two poles within 1 m | none; nearest pair 8.3 m |
| two builds of the same project | the same plants |

## Time

Three runs each, power off and on in turn, the same machine, capped at 4 cores. Other work ran at the same time.

| | off (median) | on (median) |
|---|---|---|
| power stage itself | - | 0.14 s |
| vegetation steps (forest and planting) | 31.5 s | 33.4 s |
| whole generate | 891 s | 877 s |

The stage adds about 2 s. That is less than the 5 s of the design. The whole run is dominated by the road stages
(about 850 s), which vary by 40 s, so only the step times say something.

## Pictures

They are not in the repository. They are in `.superpowers/sdd/2026-12-22-power-lines/pictures/` of the worktree.

| Picture | What it shows |
|---|---|
| `00-site33-before.png` | site 33 (8109/7631) on 2026-12-19: dense trees, nothing to see of a line |
| `01-site33-eye.png` | the same camera now: an open strip, three wires, a pole on the slope and poles down in the valley |
| `02-site33-top.png` | site 33 from above: pole, wires, the ground under the line cleared |
| `03-site33-pole.png` | a pole on the steep slope below site 33, upright, foot on the ground |
| `04-site33-high.png` | the line through the forest from 110 m: visible as a thin lane, not a wide one |
| `06-insulators.png` | close up: the wires lie on the three insulators of a straight pole |
| `07-joint-close2.png` | the joint pole: the through line on the lower arm, the branch on the upper one |
| `12-line-end.png` | the end pole (with its transformer and base, as the model has them) beside a road |
| `04-steep-span2.png`, `06-slope-pole.png` | the steepest span along a rock face; the deepest pole, buried a little on the uphill side |
| `14-beside-road.png`, `15-beside-road-top.png` | a line beside a gravel road, on one side, clear of it |
| `09-road-crossing.png` | wires over a road |
| `01-truck-road.png` | `Truck_01_Covered` under the wires on a road (7.3 m): far below them |
| `03-truck-street.png` | the same on the lowest crossing (6.4 m, painted street): far below them |
| `16-map1.png`, `18-map3.png`, `09-map-mid2.png` | the in-game map: the lines are thin black lines, at close and middle zoom |

Not shown because the example has none: a taller `Wood4_A` pole, a wire over a bridge, a joint of four.

At the widest map zoom tried (scale 0.4) no power lines and no forest are drawn.

The truck test shows the height of one truck standing still. It was not driven.

## Bug found and fixed

- **Two poles side by side at the map edge.** The line was cut 1 m inside the edge, and a mapped pole 1.7 m or
  4 m before the cut was built as well: poles 1.3 m and 4.5 m apart, with wires of that length between them.
  A `minor_line` whose last pole lies less than 20 m before the cut now ends at that pole. 173 poles became 171.
  Commit "fix: a power line ends at its last pole when the map edge is near".

## Open points for the maintainer

1. **Trees change far from the lines.** With power on, plants more than 15 m from any line are not all the same as
   with power off: about 640 of them differ on each side (of 718 000), up to 170 m from a line. Their number stays
   the same (715 606 and 715 608), and no 128 m cell changes by more than 5 %. The likely cause: a stand draws its
   species and places in one sequence per tile, and the built strips and pole shapes change which places of a stand are
   usable. The crown rule itself only removes trees. Not fixed: it is the forest density's placement, and the design
   asks that nothing else changes.
2. **59 of 171 poles are counted as moved**, 44 mapped ones by more than 2 m, the farthest by 20 m. All stay within
   the rules of the design.
3. **Steep spans.** The steepest wire slopes 42.7 degrees. The official maps have 99 % under 15 degrees. It looks
   right in the game, along a rock face.
4. **The strip is narrow.** In forest it is easy to see from the ground along the line, and thin from above.
5. **Height only.** Wires are checked against what is below them, not against a steep slope beside them.
6. On the mid zoom of the in-game map thick red and yellow lines appear too. The wires are thin black lines; what the
   thick ones are was not looked into.
7. High-voltage lines have no poles yet (Task 9). The example has none.
