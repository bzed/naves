<!--
SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>

SPDX-License-Identifier: AGPL-3.0-or-later
-->

# The simple models of the 3D view, measured and compared with the game

2026-12-26, branch `simple-models`. Task 7 of `docs/superpowers/plans/2026-12-26-naves-simple-models.md`.

**Result.** The window draws the models of the game where the game draws them. In nine camera poses of the phase 3
check (`docs/research/2026-12-25-3d-phase3-check.md`) the outline of the drawn model lies on the game's own edge to a
median of 0.25 to 1.25 pixels of a 1920 wide picture, from every side, with the same writing and the same way round.
The one visible difference is the one that check already found: the wrecks stand with open doors in the game, and a
model has its doors closed. 400 houses of the game around one place of the map are drawn as models 1.5 s after the
first picture, and that picture fills the triangle budget of 10 000 000 with about 530 models. The goal is met: at
2560 x 1440 the median picture takes 5.5 ms on the Radeon RX 9070 XT and **30.2 ms on the weak chip, the Radeon 610M of
the processor**, against the 33 ms of the plan. Its 99 % lies at the goal (33.4 ms), so the margin is thin.

## Setup

- Nine models that a game placed on a copy of the Berchtesgaden example (a house, three containers, four wrecks, one of
  them on the deck of a bridge), from the 15 poses of the phase 3 check: the poses B, C, D, E, F, G, H, I and K.
- The data of that check: `boxes.json` (what the window had as an instance: matrix, box, kind, path) and `poses.json`
  (camera in map metres, yaw clockwise from north, pitch up). Its photos were taken on 2026-12-25 and are not changed.
- New ignored test `models_of_a_real_game_against_its_photos` in `crates/naves/src/gui/tests/game_photos.rs`: the
  instances of that file with `Instance::model` for the buildings and props, read through `Read` and the `ModelLibrary`
  on four threads as the window reads them, drawn at 1920 x 1080 with the game's own vertical field of view
  (73.74°, the tangent of the half is 0.75), on flat ground 3 m below the lowest model so that nothing of a model is
  behind it. Roads and bridges are left out: they are boxes, not models, in this plan.
- Per pose two pictures in the folder of the plan, not committed: `task-7-<pose>.png` (the view),
  `task-7-<pose>-pair.png` (photo left, view right) and `task-7-<pose>-overlay.png` (the outline of the view over the
  photo). The outline is where the picture of the frame differs from the same frame without objects.
- Nine models, 232 151 triangles, all nine were read in 0.2 s.
- Radeon RX 9070 XT and the Radeon 610M of the processor, RADV, release build.
- The village: 400 houses of the game, 31 different models cycling over them, 30 m apart in a 20 by 20 square around
  the busiest place of the road network of the copy, each turned a little. The view held 31 to 33 models at the end: the
  31 of the houses and up to two of the project's own buildings that stood in the same picture, 31.1 to 31.3 MB of
  geometry and 93.8 to 94.1 MB of pictures. The first picture to the last model took 1.4 to 2.3 s in five runs, at a load
  of 10 to 20 of 24 threads.

```
NAVES_PHOTO_CHECK_DIR=<the photos and the data of that check> NAVES_3D_OUT=<folder for the pictures> \
  XDG_CACHE_HOME=<folder> cargo test -p naves --release -- --ignored --nocapture models_of_a_real_game_against
```

## Frame times

Ryzen 9 9900X, release build, `cap.sh` scope, 2560 x 1440. Median (99 %, longest) of 300 pictures after 30 warm ones, in
ms. "Picture" is from the start of the preparation on the CPU to the end of the copy back to the CPU, which
`OffscreenRenderer::render` always does; without that copy it would be a few ms lower. The camera sits at 45° over the
village, 700 m across.

| Chip | Camera | Median | 99 % | Longest | Models drawn |
|---|---|---|---|---|---|
| Radeon RX 9070 XT | at rest | 5.48 | 8.14 | 9.61 | 539 / 9 991 401 triangles |
| Radeon RX 9070 XT | turning 0.04° per picture | 4.91 | 6.43 | 6.71 | 539 |
| Radeon 610M (of the processor) | at rest | 30.17 | 33.36 | 34.74 | 529 / 9 985 477 triangles |
| Radeon 610M (of the processor) | turning 0.04° per picture | 29.96 | 32.52 | 33.31 | 529 |

Load 11.8 → 10.0 of 24 threads for the first two rows, 9.9 → 12.2 for the last two; no game ran. A run of the same test
at a load of 16.5 gave 4.84 (8.19, 9.30) and 5.09 (8.54, 13.45) on the RX 9070 XT, so the load shows in the tail, not in
the median. The goal of the plan, at most 33 ms on the weak chip, is met with 30.17 ms; `TRIANGLE_BUDGET` was therefore
not touched, although the 99 % (33.36 ms) sits at the goal and the picture uses 9.99 of the 10 million triangles.

The other two pictures that the plan asked for:

| Case | RX 9070 XT | Radeon 610M |
|---|---|---|
| the models arriving on the card: pictures, longest of them | 10, 113 to 384 ms | 10, 271.7 ms |
| the models arriving on the card: all of them together | 196 to 478 ms | 575 ms |
| a jump from an empty side to the village, marks of every box new | 5.4 to 6.0 ms | 28.9 ms |

The arrival is where the view stalls: 96 MB of pictures and 31 MB of geometry go to the card in ten pictures, so the
first picture after a jump to a full village holds for a fifth to two fifths of a second on the strong chip. The jump
itself, with the choice and the marks of all 47 000 boxes changed at once (the open point of Task 4), is a picture like
any other.

```
NAVES_3D_PROJECT=<copy of the project> NAVES_3D_OUT=<folder for the pictures> XDG_CACHE_HOME=<folder> \
  cargo test -p naves --release --bin naves -- --ignored --nocapture --exact \
  gui::tests::stand_ins_real::the_times_of_the_village_of_a_real_game
```

Set `MESA_VK_DEVICE_SELECT=1002:13c0!` in front of it for the chip of the processor, `1002:7550!` for the graphics card;
the test prints the adapter it used.

The pictures come from the test beside it, which measures no frame time:

```
NAVES_3D_PROJECT=<copy of the project> NAVES_3D_OUT=<folder for the pictures> XDG_CACHE_HOME=<folder> \
  cargo test -p naves --release --bin naves -- --ignored --nocapture --exact \
  gui::tests::stand_ins_real::the_village_of_a_real_game
```

It writes `village.png` (the whole village) and `house.png` (one of its houses, near) and prints the models and the
triangles drawn: 531 to 536 models with 9.98 to 9.997 million triangles beside 45 000 to 48 000 boxes. The budget of
10 000 000 therefore is what limits that picture, not the drawing: with every house of 30 m around, the nearest ones win
and the rest stay boxes.

## What the comparison shows

Per pose, what someone sees with the photo on the left and the view on the right:

| Pose | What is seen |
|---|---|
| B from north | The site from above: house, three containers, the red Lada, the police car. Same order and same sides, no mirroring. The house's side towards us is darker than in the photo, which the sun does not light on both the same way. The red Lada (#6) hangs 1.5 m over the ground in both, and in both it stands over the truss of the bridge. |
| C from east | The house in front with its long wall: roof, the window at the right end and the wall's edge lie on the same places. The camo container and the red one behind agree. |
| D container pitched 20° | The red container pitched over its end, the camo one behind it, the police car and the house: all in their places. The writing on the red one reads left to right in both. The container's feet are hidden by grass in the photo; our outline runs on over the grass there. |
| E car rolled 20° | The police hatchback rolled over its side: the wheels, the blue band and "POLICJA" on the door at the same place and the same way round. The photo has the door open, which takes the writing with it and puts it a little further right than in the view. The red Lada of #6 floats over the truss in both. |
| F container pitched and rolled | The red container with "CTB" leaning the same way, the camo one, the container at the left edge and the two wrecks: same places. |
| G container scaled 1.5 | The enlarged camo container close to the eye: its size, its pitch and the pattern with the door latches on its end face agree. The red container and the police car behind sit where the photo has them. |
| H car offset | The red Lada 3 m over the ground, the dark blue hatchback on the slope behind the camo container, the red container on the right: same. Our red is a shade lighter than the photo's dull brick red. |
| I car on a slope | The hatchback on the slope seen from behind, leaning as the ground leans. The shape, the rear window and the wheels agree; our car is clearly lighter and less green than the photo's. |
| K the house | The house near: gable, ridge, walls and roof edges lie on the house; the camo container and the red one beside it as well. Window holes and the roof's texture match. |

Colours: the containers, the house and the white police car are close enough that one recognises them at once. Our light
is a little brighter and flatter than the game's: the dark blue hatchback comes out pale grey-blue, and the red of the
Lada is lighter. No model is inside out, none is missing, and nothing is mirrored.

### Measured

The outline of our model against the photo: at 1 point every 6 px along the outline, a search for the strongest edge of
the photo within 8 px along the normal of the outline, points at the frame's border and flat spots left out; the offsets
are in pixels of the 1920 wide picture. The models were assigned to the instance whose projected box centre is nearest.

| Pose | Model | Points with an edge | Median | Half within | 90 % within |
|---|---|---|---|---|---|
| K | house_1w02 (#1) | 116 | −0.25 | 1.75 | 5.88 |
| K | container_1a (#4, pitched and rolled) | 106 | −0.25 | 2.25 | 6.00 |
| D | house_1w02 (#1) | 90 | −0.25 | 1.25 | 6.03 |
| D | container_1bo (#2, pitched 20°) | 107 | +0.25 | 2.25 | 6.35 |
| D | wreck_hb01_aban1_police (#3) | 106 | −0.25 | 1.75 | 6.50 |

The outliers of up to 7 px are places where the photo has no edge of that model: grass over the feet, the open doors of
the wrecks, a ridge of the ground over a roof, and texture stripes. In K the outline of the house and of the camo
container behind it touch, so the points of #1 include that container's.

Six points of them, the strongest, as the pixel they sit on and how far the game's edge lies from it:

| Pose | Point | Moved by |
|---|---|---|
| K, house | (1192, 416) | (+0.17, +0.99) |
| K, house | (1249, 406) | (+0.21, +1.23) |
| K, house | (1196, 600) | (+2.92, +0.71) |
| K, house | (1029, 404) | (−6.17, −2.73) |
| K, house | (841, 412) | (−0.25, +0.03) |
| K, house | (1281, 403) | (−0.03, −0.25) |
| K, container_1a | (1429, 515) | (0.00, 0.00) |
| K, container_1a | (1461, 520) | (+0.03, +0.25) |
| K, container_1a | (1766, 581) | (+0.13, −0.22) |
| K, container_1a | (1403, 540) | (+3.28, −3.08) |
| K, container_1a | (1498, 577) | (+2.40, −3.81) |
| K, container_1a | (1543, 598) | (−0.40, +1.18) |
| D, house | (401, 325) | (+0.02, +0.75) |
| D, house | (456, 504) | (+0.51, +3.97) |
| D, house | (283, 348) | (−0.24, −0.07) |
| D, house | (361, 341) | (+1.25, −3.27) |
| D, house | (205, 378) | (+0.14, +0.48) |
| D, house | (351, 310) | (+0.01, −0.25) |
| D, container_1bo | (1185, 523) | (−0.79, +2.11) |
| D, container_1bo | (1056, 472) | (−0.08, +0.24) |
| D, container_1bo | (978, 367) | (+0.67, +0.74) |
| D, container_1bo | (793, 398) | (−0.01, +2.75) |
| D, container_1bo | (761, 388) | (−0.06, −0.24) |
| D, container_1bo | (1088, 485) | (+0.27, −0.70) |
| D, wreck_hb01_aban1_police | (533, 502) | (−0.05, −0.25) |
| D, wreck_hb01_aban1_police | (623, 504) | (+0.35, −0.35) |
| D, wreck_hb01_aban1_police | (581, 495) | (+0.03, +0.25) |
| D, wreck_hb01_aban1_police | (655, 546) | (−0.74, +0.13) |
| D, wreck_hb01_aban1_police | (498, 528) | (+0.08, +0.24) |
| D, wreck_hb01_aban1_police | (448, 538) | (−1.45, −6.34) |

The other poses, the same measurement, the largest piece of each model: the medians lie between −1.25 and +0.50 px in
B, C, E, F, G, H and I as well. The one exception is `container_1a` in E at −3.50 px, which stands at the right edge of
that picture where only a sliver of it is in the frame.

### Only looked at

- The writing: "POLICJA" on the police car's door and "CA…" on the red container read left to right in both, at the same
  places on the same band, so neither the model nor the camera is mirrored.
- The door latches of the camo container (G), the window holes of the house (K, C) and the wheels of the wrecks (E, I,
  H) are in the same places; the photo's rust and the grass in front of them are not in the view.
- Everything stood on flat ground, not on the terrain of the map: a model's feet against the ground, its shadow, and how
  the terrain hides a foot were not part of this check (the phase 3 note has them for boxes).

## What was not measured

- Anything about the window itself: its copy, the drawing of the interface and the display's rate.
- How a village behaves while *new* models are read: the reading of the 31 models happened before the times, so the
  times hold the drawing and the sending to the card, not the reading of the files.
- The 99 % has one number at the goal; a second machine or a hotter one may exceed it. Only two chips were measured.
- How the view looks with the models of mods, and with a model that has more than one picture per surface.
