<!--
SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>

SPDX-License-Identifier: AGPL-3.0-or-later
-->

# Water: measured and checked in the game

The water stage of `docs/superpowers/plans/2026-12-05-naves-water.md` (spec
`docs/superpowers/specs/2026-11-28-rail-and-water-design.md`) is built and **on** (`naves_core::water::WATER_ENABLED`).
`[water] build = false` in a project turns it off. This note keeps the figures it was switched on with, what the game showed and
what is left; the manual page [Water](../manual/src/water.md) says what is built.

Unless it says otherwise, all is the Berchtesgaden example at `terrain_size` 2048, scale 1:2, with every stage as a build has it:

```sh
NAVES_WATER=on NAVES_RAIL=on NAVES_RAIL_ONLY=1 NAVES_HEIGHT_SOLVE=joints NAVES_FINDINGS=1 \
  cargo run --release -p naves-export --example road-analysis 2048
```

Lengths and heights were measured with scripts on a dump of the laid water and the finished ground, not by the build.

## 1. How the water came to look as it does

| Step | What was wrong | What was done |
|---|---|---|
| Small streams | 10 m wide, on built-up banks | a V cut into the ground with the game's own streambeds, tilted with the ground; 4 m wide |
| Rivers | straight edges of the sheets over the banks | 0.6 m lower in the channel, sheets beside the line where the channel is |
| Rapids | the planes of two sheets do not meet where a falling river bends: 198 of 1706 sheets showed an edge | the sheets are fitted to each other; closing sheets where one still would show |
| Shores | teeth of the 4 m grid | the bank rises evenly with the distance from the line |
| Roads and tracks beside water | water left out where a road was in the bed | a second sideways move of up to 10 m once the roads are laid |
| Culverts | a stream that stops at the fill | concrete pipes at both mouths, where water is seen |
| Plants | trees in the fitted sheets, none on the banks | what is kept free is the bed as dug and the sheets as laid |

## 2. Figures

"Before" is the state of 2026-12-25 with the earlier steps merged, before the sheets were fitted to each other.

| | before | switched on with |
|---|---|---|
| River sheets with an edge in view (over the ground, and 10 cm over the next water) | 198 of 1706 | 6 of 1732, none over 0.3 m |
| Edges of river sheets with a step over 2 / 4 / 6 / 30 cm to the next water or the ground | not measured | 6306 / 3102 / 1304 / 4 m |
| Corners of streambeds over the ground (over 0.2 m) | 87 (28) | 84 (24) |
| Lakes with water / with a hanging edge (length) | 40 / 4 (17 m) | 40 / 3 (14 m) |
| Ends in the air over 0.3 m: rivers / streams / creeks | 1 / 2 / 0 | 1 / 1 / 0 |
| Water to be seen: rivers / streams | 12.65 / 35.15 km | 12.64 / 35.18 km |
| Median width: rivers / streams | 14.0 / 4.25 m | 14.75 / 4.0 m |
| Streams without a piece | 1.45 km | 1.45 km |
| Culvert pipes, all at water | 89 | 89 |
| Holes at the ends of bridges | 2 (3 m²) | 2 (3 m²) |
| `road_not_drivable` / `road_gap` / `road_kink` | 120 / 72 / 11 | 118 / 72 / 11 |
| `road_in_water` / `rail_in_water` / `water_above_road` | 7 / 2 / 8 | 7 / 2 / 8 |
| `water_corner` / `water_leak` / `water_step` | 60 / 14 / 21 | 50 / 12 / 21 |

Of the plants, big rocks, stones and forest objects of the map (593 552 trees, 542 203 bushes, 1067 rocks, 78 304 stones, 729 objects):

| Standing in the water | before | now |
|---|---|---|
| trees | 70 | 0 |
| bushes | 62 | 0 |
| stones of the rock stage | 39 | 0 |
| big rocks, forest objects | 0 | 0 |
| at a culvert pipe | 0 | 0 |

1144 trees and 789 bushes stand within the rectangle of a streambed piece, on the bank that covers it there.

Other sizes of the same area, and a made-up flat map (4 x 4 km, a river, two streams, a ditch, a lake, a pond, four roads). All builds end
normally:

| | 1024 | 2048 | 4096 | flat, 1024 |
|---|---|---|---|---|
| Terrain cell | 8 m | 4 m | 2 m | 4 m |
| River sheets with an edge in view (over 0.3 m) | 7 of 1779 (3) | 6 of 1732 (0) | 13 of 1724 (3) | none seen on maps of six places |
| River line without water, of 13.7 km | 1590 m, 77 places | 466 m, 50 places | 62 m, 9 places | 0 |
| `water_corner` / `water_leak` / `water_step` | 98 / 18 / 18 | 50 / 12 / 21 | 26 / 13 / 23 | 0 / 1 / 0 |
| `road_not_drivable` / `road_gap` / `road_in_water` | 169 / 71 / 8 | 118 / 72 / 7 | 114 / 68 / 6 | 0 / 0 / 0 |
| Generating the map, water off / on | 78 / 405 s | 69 / 298 s | 91 / 330 s | - / 5 s |

The figures of this section are from before the rivers were opened (first point of section 5). After that `river_closed` tells 84 places at 1024, 28 at 2048 and 6 at 4096.

The one `water_leak` of the flat map is a false alarm: a stream meets the river there at the same height. The output is the same with two
threads as with four (checked at 1024), and the same in each run. Fits of road pieces are kept for
the next build: a first build takes 6 to 35 s longer. The times with water are without that search, those without water have 6 to 22 s of it.

## 3. Time

Generating the map with four threads, on a machine that was also busy with other work (load 5 to 16 on 24 threads; it was never free):

| | Time |
|---|---|
| water off | 69 s |
| water on | 298 s (338, 380 and 436 s in other runs of nearly the same program, with more load) |
| a whole build with the water, binarize and packing included | 8 min 3 s |

Where the time goes in the 298 s run:

| Step | Time |
|---|---|
| The corridor solve, which moves roads, tracks and water aside for each other | 219 s (21 s without the water) |
| Water beside the laid roads: the second sideways move, beds and pieces again | 19 s |
| Rivers and streams before the roads | 15 s |

The corridor solve is a quadratic program per round, eight rounds that depend on each other, and the solver (clarabel) uses one thread. More
threads therefore do not help. Fitting the sheets is part of the 16 s that all four rounds of laying the pieces take together.
No change was found that saves much and keeps the output. Solving each connected part of the network by itself took this step from 134 to 39 s in an
earlier trial, but moves the result by small amounts, also without water; that is a decision of its own.

## 4. In the game

A full build of the example with the DayZ server and client 1.30, at noon in clear weather: 53 places at eye height and
from above, and five walks.

- **Good:** small streams and steep streams lie in their V with stony, planted banks; no edge of a sheet stands in the air at any of
  the places; no tree, bush or rock stands in the water; the pipes sit in the fill with water at the mouth; lakes and ponds end at
  their shore.
- **A player:** he wades through a river (1.0 m deep, slower, and climbs the bank on the other side), jogs across two small streams
  and swims in the lake from 1.3 m of depth on. He did not fall, stick or slide.
- **The server log** has no message about the water or about anything else of the world. What is there comes from the game's own files
  (missing sound shaders, presets, road parts without a geometry).

## 5. Left

What a strict player still sees, worst first. Places are x, z on the example.

- **A river stops at a road.** At first no water was to be seen on the line of the river at 50 places, 466 m together of 13.7 km, 27 of them with a slab
  bridge over filled ground. The ground of a road reaches at least a cell to each side, so bridge, side road and track together close a river that
  is two or three cells wide. Now the ground is dug open again where no road loses its ground (`water/openings.rs`): 34 places, 290 m. By cause, the places of 1 m
  counted too:

  | Cause | before | now | longest before | now |
  |---|---|---|---|---|
  | under a bridge or at its end | 19, 268 m | 12, 120 m | 45 m | 28 m |
  | a road across without a bridge | 4, 40 m | 4, 40 m | 25 m | 25 m |
  | between two roads or tracks | 14, 102 m | 12, 110 m | 30 m | 30 m |
  | one road or track beside it | 14, 66 m | 11, 24 m | 26 m | 5 m |
  | no road near | 3, 6 m | 3, 6 m | 4 m | 4 m |

  Of the 30 places over 2 m that are left, 14 have a pipe on both sides, 12 on one side, where the other bank is too flat or too low for one, and 4 of 3 to 5 m none.
  `river_closed` tells them. Longest: (2140,6103), (5090,8164) and (6878,7910) with 27 to 30 m: a bridge with
  roads along both banks, where every opening takes the ground from under one of them. A finer terrain has fewer such places: 1590 m at
  `terrain_size` 1024 and 62 m at 4096, before this step.
- **Thin lines in a river**, 2 to 8 m long, clearest at (8059,8032) and at the tip of an island at (6866,7783), also at (6410,7262), (913,6104) and (6851,7680). They lie where two
  sheets of different tilt pass through each other: the picture of (8059,8032) with the sheets drawn into it shows them there, not at the ends of the
  sheets. The likely reason is the soft shore of the game's water, which makes a sheet clear where something lies just under it, here
  the other sheet. There are about 12.7 km of such crossings; most do not show.
  Fitting the sheets once more, so that the steps at their ends fell from 8 to 2 cm, was tried: the lines looked the same in the game, and the
  sheets no longer covered every bend, so it was taken back. A cure would be to lay the
  sheets so that they meet at the crossing instead of overlapping; that is not built.
- **Ground through a streambed:** a bar of rock across a steep stream at (991,811), a strip at (5944,4349).
- **Teeth at the shore** where a road stands right beside a river that runs aslant to the 4 m grid: the level ground of the road holds the
  vertices at the water, (6410,7260) and (6236,7104). The other bank is even now there: the even banks began at a bed of 12 m, that river has 7.9 m,
  and they now begin at 6.6 m. A narrower river still has teeth on both sides.
- **A river pinched to a point** between two bulges of its bank: (913,6104).
- **Dry gap** of a steep stream at (6708,2808); 0.89 km of streams are dug without a piece.
- **Three edges of lakes** (14 m together) stand up to 0.48 m over the ground, worst (5064,1352).
- Not the water's, but seen beside it: a strip of bare ground between road and bridge at (6850,7692) and (6452,7310), a torn joint at (5730,7058), a
  track that runs across the deck of a road bridge at (6850,7692).
