<!--
SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>

SPDX-License-Identifier: AGPL-3.0-or-later
-->

# Plant models: what the test bush showed in the game

2026-12-24, branch `plant-models-design`. Task 3 of `docs/superpowers/plans/2026-12-24-plant-models-1-models.md`; it
answers section 7 of `docs/superpowers/specs/2026-12-24-plant-models-design.md`.

## Answers

| Question | Answer |
|---|---|
| Cards visible from both sides? | **No.** The game leaves out faces seen from behind. Cards and far pictures must be doubled. |
| Mirrored? | **No.** The arm on Blender's +X points east, the side at +Y faces north. |
| Wind? | **Yes**, leaves and shadow move and the foot stays. The top moves less than the spruce bush's. |
| Seasonal colour? | **Unclear.** The colour varies as little from place to place as the spruce bush's; no other season was tried. |
| `autocenter=0`? Origin at the foot? | **Not needed.** With `CreateStaticObjectUsingP3D` at scale 1 the foot stands on the ground. |
| As fast as today's thicket? | **No difference found** in ten paired rounds. The machine was busy and the test sheet is mostly opaque: measure again. |
| Shadow? | **Works** as for the spruce bush. |
| Fading? | **Works the same**: a hard change of level, for the spruce bush too. |
| Collision? | **Surfaces as for the spruce bush.** The feel of walking, sounds, AI sight and vehicles were not judged. |

Two findings that nobody asked for:

- Leaf cards also vanish when their **vertex normals** stand nearly across the view, doubled or not (below).
- Our far picture is much too bright, and neighbouring fields of the sheet bleed into the crown from about 100 m.

## Setup

- Vanilla Livonia, a local server and the headless client, a changed scratch copy of `tools/ingame-check`. 17 July, clear,
  window 3840 × 2160. Distances depend on the player's graphics settings and on the camera's field of view (0.75).
- In a row, 6 m apart: `test_single` (300 crosses of cards, one-sided), `test_doubled` (150 crosses, 1.41 times larger, each card with a
  turned copy) and the game's `b_PiceaAbies_1f`. Both test bushes have 1379 / 909 / 449 triangles in the source.
- Marks: one arm on +X; a card at the +Y side, red towards +Y and blue towards -Y.
- Not done as planned: there was no control run without the mod (the spruce bush in the same picture is the control, and the client never
  crashed), and the plants were spawned by commands to a helper mod, not from `init.c`.

## Both sides

- From the north the mark is clean red, from the south clean blue, in both models. So faces seen from behind are not drawn.
- `test_single` loses most of its crown seen from above and a part of it at 2 m. `test_doubled` is closed from all sides and from above.
- The far level of `test_single` is gone from the north from 164.5 m on; from the south it is there.
- The lying far picture shows the flat outline from above. Without one the bush looks like an upright card from there.
- `binarize.exe` merges a near card and its copy, which have the same vertex normals, into one face. The faces of the built file are:

| Level | single | doubled |
|---|---|---|
| 0 | 702 | 402 |
| 1 | 462 | 262 |
| 2 | 232 | 132 |
| 3 | 3 | 4 |

- The far pictures and their copies had opposite normals and were **not** merged: two doubled pictures are 4 quads, 8 triangles, in the
  source and in the built file. Whether copies with the same normals would be merged there was not tried.

**What follows:** double all cards and all far pictures. Two upright pictures and a lying one, all doubled, are 12 triangles in the
source. The design allows 8, so this needs a decision (see the end).

## Normals across the view

The cards of the arm have normals that point along the arm. Seen straight from the north or the south, at 4.5 to 8 m, they vanish in both
models and only the stem is left. Two metres to the side (14° at 8 m) they are back.

- More than half of the arm cards' area is turned towards the viewer (53 % single, 56 % doubled). So it is not the plane of the cards.
- The cosine between the vertex normals and the view is 0.04 to 0.09 where they vanish. From above it is 0.2 to 0.26, and the arm
  is missing there too. Two metres to the side it is about 0.24 and the arm is there. So the limit is
  somewhere near 0.2 to 0.25. This is an estimate, not a measurement.

The design lets the normals point outwards from the crown. That thins out the arms and the outline of the bush, where outward normals stand
across the view. A mix of the outward direction and the card's own normal would probably help. This was not tried, and the normals of
the spruce bush were not read.

## Light and colour

| Mean colour (RGB) | test bush | spruce bush |
|---|---|---|
| noon, near | 34, 45, 16 (doubled) | 44, 53, 33 |
| opaque part of the far picture | 64, 75, 45 | 20, 22, 15 |
| in the game before → after the change to the far level, from the north | 31, 34, 21 → 78, 104, 25 (doubled) | 105, 109, 70 → 36, 39, 18 |

- Near, our bush is darker and lacks the pale sunlit shoots. Our `_mca` is a flat 128, the spruce bush's has a mean of 232. This is the
  probable cause; it was not tried.
- The far picture must be about a third as bright. The spruce bush changes its brightness there too, but to darker.
- At 19:00, 20:00, 20:45 and 21:15 nothing glows and no card turns black.
- From about 100 m there are red and blue specks in the crown: the marks beside the shoots on the sheet bleed in through the small mipmaps.
- Colour from place to place, 16 places on 120 × 140 m: the ratio red/green varies by 0.002 (ours) and 0.003 (spruce bush). That is too little to say more.

## Wind

Movement of the outline at the top, sideways, standard deviation in cm (a coarse measure from pictures):

| Wind | single | doubled | spruce bush |
|---|---|---|---|
| 0.1 to 12 m/s | 1.0 to 1.1 | 0.7 to 0.9 | 2.7 (0.1 m/s), 2.9 (3 m/s), 5.9 (12 m/s) |

Our bush does not move more in a stronger wind. The masks are alike (ours 0 to 215 from base to tip, the spruce bush's 0 to 255). The cause was not found.

## Foot of the plant

- `CreateStaticObjectUsingP3D` adds the centre of the model's box to the position (0.85 m up for the test bushes, 0.65 m for the
  spruce bush). At scale 1, y = ground puts the foot on the ground.
- It does **not** turn that centre with the plant. A plant whose box centre is off the stem moves when it is turned; `test_doubled` is off by
  0.04 m.
- Scaled plants stood right by eye with y = ground + centre · (scale - 1). This was not measured.

## Shadow and levels

- Shadows near the camera follow the near geometry, although levels 1 to 3 have `lodnoshadow=1`. Single cards give a shadow with
  holes, doubled ones a closed one.
- No level fades, in ours or in the spruce bush. The new level is there in the first picture, 0.12 s after a jump.

| Change, from the north | single | doubled | spruce bush |
|---|---|---|---|
| to level 2 | 89 to 94 m | 106 to 112 m | not seen |
| to the far level | 164 m | 202 m | 95 m |
| no longer drawn | not told (one-sided) | still there at 430 m | 321 to 340 m |

The change from level 0 to 1 is near 20 to 22 m for `test_single`, not exact.

## Collision

- Rays on server and client hit the crown with `coniferFoliage.bisurf` and stem and arm with `wood.bisurf`. The surface values are those of
  the spruce bush.
- View geometry: only the crown is hit. Geometry: crown, stem and arm.
- `RayCastBullet` hit none of the three plants on any of seven layers, so nothing was learned from it.
- Walking at 1.5 m/s was equally fast inside all three plants and in the open. The speed was forced by a script, which may bypass the
  slowing. A person has to try it.
- The game takes our objects as `BushSoft`. They cannot be cut, because they have no config class of their own; the spruce bush has one.

## Frame time

13 × 13 test bushes 2.7 m apart; today's mix 15 × 15, 2.4 m apart, 75 of them pines. Times in ms; no frame cap.

Three runs of 20 s, order changed (mean of each run; the median, 5th and 95th percentile are the medians of the runs):

| Camera | Plants | runs | median | 5 % to 95 % | GPU clock, MHz |
|---|---|---|---|---|---|
| inside | none | 3.89 5.16 4.29 | 4.15 | 2.9 to 5.9 | 2998 |
| inside | single | 5.58 4.54 5.46 | 5.25 | 3.9 to 7.1 | 2290 |
| inside | doubled | 5.26 4.61 5.14 | 5.40 | 3.9 to 6.8 | 2367 |
| inside | today's mix | 4.18 4.13 4.86 | 4.00 | 2.9 to 5.9 | 3109 |
| 30 m in front | none | 5.33 5.33 4.68 | 5.49 | 3.9 to 7.1 | 2785 |
| 30 m in front | single | 5.39 5.50 5.09 | 5.40 | 3.9 to 7.1 | 2627 |
| 30 m in front | doubled | 4.41 5.04 4.36 | 4.30 | 2.9 to 6.1 | 3000 |
| 30 m in front | today's mix | 4.24 6.23 5.29 | 5.30 | 3.9 to 7.1 | 2670 |

These runs alone decide nothing. Inside, the test bushes look slower than the mix, but an empty meadow is slower than a thicket in front, and the times follow the clock
of the graphics card, which other work on the machine moved. So the layouts were compared again in ten rounds, 6 s each, one directly after the
other, order turned each round:

| Difference to today's mix (mean ± standard error) | inside | 30 m in front |
|---|---|---|
| doubled | -0.36 ± 0.33 | -0.08 ± 0.15 |
| single | -0.45 ± 0.41 | +0.22 ± 0.14 |

- None of these differs clearly from zero. A doubled thicket slower than the mix by more than about 0.3 ms (of about 5.5) is unlikely.
- The work of the graphics card (time × load × clock) points the same way: inside, 10 million cycles a frame for the doubled bushes against 13
  for the mix; in front about 12 for both.
- So the cards were not halved.
- Limits of this result: the test sheet is mostly opaque, and real needles leave more see-through area that is drawn over and over. Level 0 of the test
  bush has 1379 triangles, not the allowed 2000.

## What follows for the real bushes

1. Doubled cards in all visual levels, and doubled far pictures. The flat bush needs a lying picture too.
2. Twins with the same vertex normals, so that `binarize.exe` merges them.
3. `autocenter` stays as it is. Keep the box centred on the stem in x and z.
4. Paint the far picture about a third as bright as the test one, and `_mca` near 230 with the inner crown darker. Compare both in the game.
5. Gutters on the sheet that hold for small mipmaps, filled with the colour of the shoot.
6. Properties, collision parts and their materials stay. The triangle limits of levels 0 to 2 stay.
7. With the real bushes, measure the frame time again on a quiet machine, and let a person walk in, shoot, listen and drive.

## For the maintainer to decide

- **Normals (design 5.1).** "Outwards from the crown" makes cards vanish at the outline. Proposal: mix in the card's own normal, and try it in
  the game before both bushes are built.
- **Far level (design 5.2).** At most 8 triangles does not hold three doubled pictures. Either 12, or 10 with the lying picture seen from
  above only (enough for the flat bush; a tilted one, as planned for the full-grown bush, needs both sides).

## Not known

The seasonal colour in another season, the exact limit for the normals, why the wind moves our bush less, the effect of `view_density` (-5 against
-1.84 for the spruce bush), and how the bush feels to a player, to infected and to a car.
