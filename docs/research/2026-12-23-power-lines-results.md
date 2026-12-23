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
- One bug was fixed (below). The figures and pictures are from the build with its first fix. With the final rule the
  example gives the same power report, objects and plants, byte for byte.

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
| poles on a road, building, water, deck, lot, path or painted street (1 m plus half the base) | 0. Closest: path 1.02 m, building 1.04 m, street 1.14 m, road 1.32 m, stream 3.7 m beyond the half base (and half the width of a path or street) |
| wires under their height at the lowest point, sag taken off | 0 (worst -8 mm on open ground, rounding). Lowest over a road: 6.60 m on a painted street, 7.00 m on a road piece |
| trees whose crown comes within 2.5 m of a wired line | 0. The same check gives 143 on the build of 2026-12-19 and 260 on this forest without the stage |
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
| `01-site33-eye.png` | the same camera now: a strip open of trees, three wires, a pole on the slope and poles down in the valley |
| `02-site33-top.png` | site 33 from above: pole, wires, the trees gone from under the line. Bushes still stand in the strip, as the rule wants |
| `03-site33-pole.png` | a pole on the steep slope below site 33, upright. A bush hides its foot; that the foot is on the ground rests on the object check |
| `04-site33-high.png` | the line through the forest from 110 m: visible as a thin lane, not a wide one |
| `06-insulators.png` | close up: the wires lie on the three insulators of a straight pole |
| `07-joint-close2.png` | the joint pole: the through line on the lower arm, the branch on the upper one |
| `12-line-end.png` | the end pole (with its transformer and base, as the model has them) beside a road |
| `04-steep-span2.png`, `06-slope-pole.png` | the steepest span along a rock face; the deepest pole, on a slope: its foot is 0.90 m below the ground at its centre |
| `14-beside-road.png`, `15-beside-road-top.png` | a line beside a gravel road, on one side, clear of it |
| `09-road-crossing.png` | wires over a road |
| `01-truck-road.png` | `Truck_01_Covered` under the wires on a road (7.6 m): far below them |
| `03-truck-street.png` | the same on the lowest crossing (6.7 m where it stands, painted street): far below them |
| `16-map1.png`, `18-map3.png`, `09-map-mid2.png` | the in-game map: the lines are thin black lines. In `09-map-mid2.png` (middle zoom) they are barely visible |

Not shown because the example has none: a taller `Wood4_A` pole, a wire over a bridge, a joint of four.

At the widest map zoom tried (scale 0.4) no power lines and no forest are drawn.

The truck test shows the height of one truck standing still. It was not driven.

## Bug found and fixed

- **Two poles side by side at the map edge.** The line was cut 1 m inside the edge, and a mapped pole 1.7 m or
  4 m before the cut was built as well: poles 1.3 m and 4.5 m apart, with wires of that length between them.
  173 poles became 171. A `minor_line` now gets no pole at a cut that has another site within 20 m: it ends at
  the last mapped pole before the cut, else at the pole of a bend. A line left with one site is not built, keeps
  its OpenStreetMap strip and is no arm of a joint.
  Commits "fix: a power line ends at its last pole when the map edge is near" and "fix: no two poles side by
  side at the map edge".

## Open points for the maintainer

1. **Some trees far from the lines differ with power on.** 638 and 648 plants more than 15 m from any line (of
   718 000), in 14 tiles. `fill/crowns.rs` draws species and size in one sequence per stand and tile. The built
   strip and the 1 m around the poles change which places are masked, so later trees of that stand shift, and
   neighbouring tiles of a higher colour see the change. No density, spacing or closeness changes, and the number
   stays about the same (715 606 and 715 608 far from the lines; the largest change of a 128 m cell is 5.4 %,
   148 to 156). Accepted, as for any changed road.
2. **59 of 171 poles are counted as moved**, 44 mapped ones by more than 2 m, the farthest by 20 m. All stay within
   the rules of the design.
3. **Steep spans.** The steepest wire slopes 42.7 degrees. The official maps have 99 % under 15 degrees. It looks
   right in the game, along a rock face.
4. **The strip is narrow.** In forest it is easy to see from the ground along the line, and thin from above.
5. **Height only.** Wires are checked against what is below them, not against a steep slope beside them.
6. On the mid zoom of the in-game map thick red and yellow lines appear too. The wires are thin black lines; what the
   thick ones are was not looked into.
7. The example has no high-voltage line; see *High-voltage lines* below for that class.

## High-voltage lines

The game check of `power=line`, on the build of commit 3a68d092 (branch `power-lines-high-voltage`), with
`POWER_ENABLED` and `VEGETATION_ENABLED` on in a copy of the source only.

### What was tested

- The real 110 kV way 105180509 at scale 1:1, terrain 512.
- Synthetic places added to a local copy of the OSM data: bends of about 45 and 90 degrees, two joints of three large
  lines (one with the third line at 20 degrees), a minor line ending at a tower, minor lines crossing large ones, a
  tower node on a road, a road under a span and a mixed wood under a line.
- A real build, then a local server and the headless client at noon in clear weather.

The build made 70 poles and towers (18 added, 8 moved, none dropped), 593 wires, 2 spans without wires (a minor line
under a large one, and the third line at 20 degrees), no interruption.

### Measured

| Check | Rule | Measured |
|---|---|---|
| sag of large spans | 1.5 % | 1.49 to 1.51 %; 4.29 m on a span of 286 m |
| conductors | 6 and the earth wire | on every wired large span |
| chains of wire pieces | no kinks | no turn at any joint of two pieces |
| ground clearance | at least 5 m | large 5.09 m or more; minor 4.99 to 5.01 m (rounding) |
| road clearance | at least 6 m | 6.09 m or more |
| tower yaw | along the line; the bisector at a bend | as expected at ends and bends |
| own tower at a joint | 12 m | 12.0 m at both joints |
| minor end pole beside a tower | 6 m short | 6.0 m |
| tower on a road | moved off | three towers moved, 2.2 to 8.0 m |
| spans | towers added for height only | the long spans of the data stay (330.8 m, sag 4.96 m) |
| forest strip | 15 m to each side, bushes stay | no tree nearer than 15.1 m to a large span; bushes down to 0 m |
| wires through masts | none | only at the 20-degree joint, see below |

### What the game showed

- The six conductors hang in clear curves and meet the insulators. The sag is easy to see obliquely and along the
  line; in a pure side view it is hard to see.
- Bends of 45 and 90 degrees are right: no wire touches a mast and no conductors cross. The insulator strings stay
  along the axis of the model while the wires leave at up to 45 degrees to them; hardly noticeable.
- Towers moved off roads, tower feet on slopes and the strip through the wood look right.
- Minor lines still kink visibly at their poles.

### The shallow joint

At the joint with a third line at 20 degrees, that line's own tower, 12 m from the joint, stood inside the wires of
the through line: conductors passed through its mast and its insulators were empty. 12 m along a line at 20 degrees
is only 4.1 m to the side.

The tower of such a line now stands further out, `room / sin(a)`, at least 12 m and at most 60 m, with `a` the
smallest angle below 90 degrees to another line end at the joint and `room` about 6.3 m (arm reach of the tower, its
outermost conductor and 1 m): about 18 m at 20 degrees. Angle and distance are those towards the first point of the
line that is far enough for that distance, so a line that bends beside the joint is covered too. Below about 6 degrees
the 60 m are not enough: at 4 and at 0 degrees the third line gets no wires, and the wires of the through line run
through its tower. A finding now tells of any tower that wires run through (`power_wire_through_tower`). **These
changes are checked by calculation and tests only, not again in the game.**

### Known limits

- Wires thin out, break up or vanish when seen from the side from farther than about 80 to 150 m.
- A minor line crossing a large one on flat ground usually loses its wires there (finding
  `power_span_without_wires`): the lowest large conductor hangs about 7.8 m high at 300 m, the minor wires are at
  9.2 m.
- Towers are added for height where OpenStreetMap has none, and some stand oddly, for example close to an end tower.
- The outer insulators of end towers stay empty, with jumper loops hanging (from the model).
- Large and small lines look alike on the in-game map.
- A blocked tower between spans of 300 m or more can hardly move along its line and may interrupt a 1:1 map.
- Of one joint only 32 ends of large lines are built.

## When the railways branch (PR #60) is merged

The two branches change the same parts of the build. These points need care in the merge.

- Give every pole a pitch of 0. On the railways branch `world_objects` zips the objects with `Generated::pitches`,
  which are built before the poles are added. Without entries for the poles they vanish without an error, and their
  wires stay.
- Build the shared surroundings with the rails in them before the power stage, also when only power is on.
- Add the rail bridges to the deck surfaces, with a kind: a wire needs 7 m over a rail deck and 6 m over any other
  deck. Use the higher end of the deck.
- Add the bridges and the moved channels of the water stage. Poles avoid the water as built. The 5 m over water are
  counted from the water surface, not from the dug bed.
- Keep both sets of archives, addons, stage flags and report sections. `Rule::ALL` then has 104 entries.
- `crates/naves-export/tests/common/mod.rs` exists on both branches.
- Test with a line across a rail bed, along a moved railway, over a rail bridge and over a dug river, each with the
  vegetation off and on.
