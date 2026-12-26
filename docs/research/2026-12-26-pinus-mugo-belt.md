<!--
SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
SPDX-License-Identifier: AGPL-3.0-or-later
-->

# Our own *Pinus mugo* in the dwarf-pine belt: game check

## Question

The game has no dwarf mountain pine. Until now spruce bushes and sunk small Scots pines stood in for it. Do our own two
models look better in the belt, do they fit beside the game's plants, and what do they cost? The design is
`docs/superpowers/specs/2026-12-24-plant-models-design.md`, the models are in `models/pinus_mugo/`.

**The maintainer has not yet decided on the density and the sizes of the plants.** The pictures wait for the same
judgement. They are not in the repo, because they show the game.

## Set-up

- Berchtesgaden example, terrain size 2048, with vegetation, forest objects and rocks. Release build, real `binarize`.
  Commit d071462d with the branch that switched the vegetation on. Later runs only exchanged the model archive.
- Two builds with the same program: **new** has our plants, **old** has the game's stand-ins, by a
  `vegetation-tags.toml` that takes our two models out of the belt (the manual says how).
- The ground of both is equal bit for bit; roads, rails and forest objects are the same. Besides the belt's plants, some
  thousand stones, trees and bushes in the belt and at its foot differ, because they keep clear of the plants there.
- Headless client and own server, summer, noon and clear, for the belt. A second set-up on Livonia has single bushes on slabs
  beside the game's spruce bush, from 2 to 400 m, at several hours, and groups for the frame times.

| | new | old |
|---|---:|---:|
| our flat plant | 90 179 | 0 |
| our full-grown plant | 192 100 | 0 |
| `b_piceaabies_1f` and `_1fb`, whole map | 174 707 | 462 116 |
| `t_pinussylvestris_1f`, whole map | 18 226 | 176 443 |
| plants of the `dwarf_pine` fill | 286 739 | 451 370 |

The belt has 36 % fewer plants than with the stand-ins. The foot of every plant was measured against the ground: none
stands above it, the lowest is 0.13 m (flat) and 0.22 m (full-grown) below it.

### Places

Camera 1.7 m above the ground at x, z (map metres), and a second picture from 22 m up. *Flat / full* counts our plants that
can be seen in the middle of the picture.

| Id | What | x, z | Yaw, pitch | Distance, m | Real height, m | Slope | Flat / full |
|---:|---|---|---|---:|---:|---:|---:|
| 1 | thicket near, full-grown | 7584.3, 166.5 | 313, -1 | 5 | 2032 | 13° | 3 / 30 |
| 2 | thicket near, flat | 7807.9, 4692.8 | 47, 9 | 7 | 2219 | 25° | 138 / 2 |
| 3 | thicket across a slope | 7763.1, 300.7 | 121, -11 | 115 | 2050 | 20° | 319 / 1180 |
| 4 | thicket across a slope | 160.6, 2994.0 | 107, -12 | 147 | 2239 | 17° | 2022 / 250 |
| 5 | patch near | 1702.7, 306.9 | 206, -14 | 7 | 2100 | 8° | 6 / 29 |
| 6 | patch far | 8027.7, 936.2 | 292, 0 | 147 | 2093 | 13° | 1579 / 1276 |
| 7 | change of the plants with height | 729.9, 3910.1 | 87, 4 | 115 | 2111 | 28° | 436 / 517 |
| 8 | change of the plants with height | 1979.8, 720.9 | 246, -14 | 159 | 2102 | 18° | 1007 / 774 |
| 9 | both plants side by side | 1991.0, 1351.2 | 111, -15 | 11 | 2134 | 9° | 64 / 68 |
| 10 | flat plants on over 25° | 7543.5, 797.5 | 304, -11 | 7 | 2078 | 32° | 78 / 37 |
| 11 | flat plants on over 35° | 781.8, 4302.7 | 160, 4 | 8 | 2279 | 37° | 92 / 0 |
| 12 | beside a big rock | 7115.0, 1520.7 | 295, -17 | 7 | 2102 | 31° | 8 / 21 |
| 13 | beside a big rock | 2283.9, 1143.7 | 150, 13 | 7 | 2049 | 18° | 0 / 12 |
| 14 | lower edge, last trees | 328.5, 3271.7 | 43, 9 | 59 | 1997 | 17° | 21 / 388 |
| 15 | lower edge across a slope | 368.9, 3787.8 | 104, -11 | 120 | 2006 | 24° | 15 / 352 |

## What the first run showed

The materials still had the light and wind numbers of the game's spruce bush.

Good, compared with the stand-ins:

- closed, low thickets instead of single small spruces;
- no line between the flat and the full-grown plants by their shape (places 7, 8, 9);
- no crown visibly sticks out of a rock (12, 13), and nothing floats at this picture size.

Not good:

1. The bushes were too light and too yellow, most in the grassy places (1, 2, 6, 10, 12).
2. They jumped from light to very dark where the far level begins, at about 145 m (flat) and 195 m (full-grown). In the belt
   this was a visible border (3, 6, 10, 15). The game's spruce bush has such a jump too, at 92 m and weaker.
3. From a slope the far level had a dark band (full-grown) or showed the ground between its pictures (flat).
4. The full-grown bush seemed not to move in the wind.
5. The full-grown bush is open under its lower edge on flat rock (5, 13).
6. From above, the plants are rather even round balls of like size (1, 2, 13).

## What was changed, and why

- **Colour.** The green of our textures is about 1.9 times as bright as that of the spruce's (linear), so the same numbers
  give a much lighter bush. The materials got light numbers of their own, chosen in the game from about 25 variants.
- **Far level, brightness.** Its colour factor `color(0.5,0.5,0.5,1,MC)` is not neutral, white is; its pictures were made about
  four times darker than the near ones; and numbers of its own made up for both at noon, but not at dusk. Now the factor is
  white, the pictures are brighter with less contrast, and the light numbers are those of the near levels but for two.
- **Far level, shape.** The picture from above is now a roof of 4 triangles over the two upright pictures. The level still
  has 12 triangles.
- **Far level, dark rim.** The first correction left a dark rim, a wedge and a line. The third number of `treeColorization`
  makes the edges of the pictures lighter; the far level now has 10, the near ones 4.
- **Wind.** Point 4 was an error of the measurement: it followed the middle of a box that the full bush fills. Following small
  tiles of the picture shows that it moves. The materials got wind numbers of their own all the same; they halve the movement.

Points 5 and 6 were not changed. Closing the lower edge needs more low branchlets, and the nearest level has 1998 of the 2000
triangles that the design allows.

## Before and after

Mean colour (red, green, blue, 0 to 255) of the bush. The spruce bush, as a control, differs by at most 1 between the two runs. "After" is
the first round of changes. The second one (the far rim and the wind numbers) changed the far level only a little: see the next table.

| View | Full before | Full after | Flat before | Flat after | Spruce |
|---|---|---|---|---|---|
| noon, from the south-west, 5 m | 63, 80, 30 | 51, 66, 32 | 80, 99, 39 | 62, 78, 38 | 39, 47, 28 |
| noon, from the north, 5 m | 29, 45, 18 | 23, 37, 17 | 73, 93, 40 | 50, 67, 32 | 34, 42, 26 |
| noon, from the south-west, 100 m | 81, 94, 36 | 55, 64, 33 | 103, 114, 48 | 73, 80, 43 | 30, 37, 11 |
| noon, from the south-west, 200 m (far level) | 26, 36, 10 | 48, 62, 27 | 38, 47, 18 | 62, 76, 36 | 37, 42, 19 |
| noon, from the north, 200 m (far level) | 28, 37, 12 | 42, 57, 25 | 34, 44, 15 | 51, 65, 30 | 28, 35, 14 |
| 20:00, from the south-west, 5 m | 12, 22, 7 | 8, 15, 7 | 15, 26, 9 | 10, 18, 9 | 5, 8, 6 |
| 20:00, from the south-west, 100 m | 16, 24, 8 | 9, 14, 7 | 23, 33, 14 | 15, 20, 11 | 4, 4, 2 |
| 20:00, from the south-west, 200 m (far level) | 5, 4, 3 | 8, 10, 5 | 6, 6, 4 | 9, 13, 6 | 7, 7, 5 |

Green just before and just after the change to the far level, with the final materials:

| Light | Full | Flat |
|---|---|---|
| noon, from the south-west | 55 → 63 | 75 → 83 |
| noon, from the north | 52 → 58 | 64 → 70 |
| dusk, from the south-west | 10 → 11 | 20 → 16 |
| dusk, from the north | 17 → 13 | 25 → 16 |

In the belt the border at places 3, 6 and 10 is gone. The bushes have about the brightness of the grass there (about 57, 69, 26) and
a cooler green.

## What the numbers of a material do

The shaders `TreeAdv` and `TreeAdvTrunk` are not documented. This is what each number did in our pictures, not a description of the
shader. The game keeps a material by its name, so variants need file names of their own.

| Number | Effect | Leaves | Far level |
|---|---|---|---|
| `ambient` | shapes the light of the sun; a higher one makes the bush too light | 0.05, 0.55, 0.2, 0.2 | the same |
| `diffuse` | multiplies the colour of the picture | 0.28, 0.3, 0.26, 1 | the same |
| `forcedDiffuse` | light without the sun, most of what is left at dusk. Steep in the far level: a third more, and it glows against the sun. The fourth number changed next to nothing | 0.42, 0.3, 0.26, 0.52 | 0.44, 0.315, 0.273, 0.52 |
| `emmisive` | shines through with the sun behind the bush. The fourth number changed next to nothing | 1.5, 1.5, 1.5, 0.75 | the same |
| `treeColorization` | tint. With the second at -12 instead of -25 the bush is lighter. The higher the third, the lighter the edges of the pictures, and with them levels 1 and 2 | -0.1, -25, 4, 0 | -0.1, -25, 10, 0 |
| `specularPower` | nothing here, as `specular` is 0 | 100 | 100 |
| `plantWind` | the first two move the whole plant a little; with 0 nothing moves at all. The third showed no effect. The fourth says how far the wind mask moves the shoots: 1 little, 2.5 twice as far, 5 five times | 0.02, 0.02, 25, 1 | 0.02, 0.02, 0, 0 |
| colour factor (`MC` picture) | white is neutral, 0.5 makes the plant several times darker | a picture | white |

The game also seems to leave out a face whose normals stand square to the view. The roof of the far level uses that: its normals
point up, so it does not show at eye level.

### Wind

Movement of small tiles of the full-grown bush over ten pictures, as the distance from their mean place in pixels of a picture 1280
wide, median (90th percentile):

| `plantWind` | 0 m/s | 3 m/s | 12 m/s |
|---|---|---|---|
| the game's spruce numbers in our bush | 2.75 (5.1) | 2.44 (4.7) | 3.24 (5.5) |
| the final numbers | 1.33 (2.3) | 1.21 (2.5) | 1.37 (2.4) |
| the game's spruce bush itself | 0.35 (2.5) | 0.64 (3.5) | 0.86 (3.9) |

## Frame times of the bush groups

Groups on Livonia: 169 of our plants, half flat and half full-grown, against 225 of the stand-ins (75 of them pines). The camera stood
inside the group or in front of it. Ten rounds, both groups in each. The difference is ours minus the stand-ins, with the
standard error of the mean of the ten pairs.

| Run | Inside | In front |
|---|---:|---:|
| first run, first materials | 0.03 ± 0.18 ms | 0.02 ± 0.13 ms |
| run while tuning, colours almost final | -0.45 ± 0.37 ms | -0.12 ± 0.14 ms |

A frame took about 5 ms in the first run; in the second 6 to 7 ms inside the group and 5.6 to 5.8 ms in front of it. No extra cost can be seen. The figures are weak all the
same: other programs kept the machine busy (load 13 to 18), the clock of the graphics card changed, and in the single runs the empty
place took between 3.9 and 6.2 ms. A difference below about twice the standard error (0.3 to 0.4 ms in the first run, 0.7 ms inside the group in the second) would not be noticed. They were not
measured again with the final models; those have the same limits of triangles.

## Frame times of the belt

Measured with builds of the merged branch (commit e08fded7) and the final models: 286 700 plants in the belt with ours, 451 319 with
the stand-ins. Seven of the places above, eye level, mean of three runs each, in ms. The builds ran one after the other, in
the order old, new, new, old, each in a game of its own.

| Id | old, 1st | new, 1st | new, 2nd | old, 2nd |
|---:|---:|---:|---:|---:|
| 1 | 5.8 | 4.9 | 4.7 | 5.1 |
| 2 | 5.2 | 4.7 | 4.8 | 4.5 |
| 3 | 6.6 | 5.5 | 4.7 | 5.3 |
| 4 | 5.4 | 4.8 | 4.7 | 4.7 |
| 7 | 4.4 | 4.0 | 3.8 | 4.2 |
| 8 | 5.0 | 4.5 | 4.5 | 4.9 |
| 14 | 4.6 | 5.0 | 3.9 | 4.7 |
| mean | 5.3 | 4.8 | 4.4 | 4.8 |

With our plants a frame was 0.5 ms shorter on average in the first round and 0.3 ms in the second. At 11 of the 14 pairs it was shorter,
at 3 longer. Other programs kept the machine busy (load 8 to 15), and one build differs between its two games by up to
1.3 ms at a place, so the size of the gain means little. No extra cost of our plants can be seen.

## What is still not good

- The far level is a little smoother than the near ones, without their speckle. Who looks for the change can see it.
- From the south-west a far bush has a line in the middle, clearest on the flat one: its two upright pictures get different light. From a
  slope the roof is a little lighter than the pictures behind it.
- At dusk the flat bush gets darker where the far level begins (25 → 16 from the north).
- The full-grown bush is open under its lower edge.
- The wind speed makes no clear difference: our bushes move as much in still air as at 12 m/s, with every set of numbers,
  the game's included. The spruce bush reacts a little. The cause is not known.

## What was not checked

- Other seasons, weather and sun heights than summer noon and dusk; the light was compared from two directions only.
- The final materials on the single bushes at all distances: the full set of those pictures is from before the last round.
- 683 plants have a crown that reaches over the box of a big rock (no foot is inside one). Two such places were looked at, not all.
- The belt with other scales, terrain sizes or `[vegetation] density` settings.
- A walk through the belt in person.
