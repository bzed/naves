<!--
SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>

SPDX-License-Identifier: AGPL-3.0-or-later
-->

# The simple models of the 3D view, measured and compared with the game

2026-12-26, branch `simple-models`. Task 7 of `docs/superpowers/plans/2026-12-26-naves-simple-models.md`.

**Result.** The window draws the models of the game where the game draws them. In nine camera poses of the phase 3
check (`docs/research/2026-12-25-3d-phase3-check.md`) the outline of the drawn model lies on the game's own edge to a
median of 0.25 to 1.25 pixels of a 1920 wide picture, from every side, with the same writing and the same way round;
the one exception is `container_1a` in E at −3.50 px, which stands cut by the frame's edge and half sunk in grass. 400
houses of the game around one place of the map are drawn as models 1.1 to 1.4 s after the first picture, 396 of them as
their model and 4 as boxes, because their model would be under 12 pixels at 1920 x 1080; at 2560 x 1440 the same village
draws 408 models with 7 550 729 triangles beside 44 756 boxes.
The goal is met: at 2560 x 1440 the median picture takes 3.24 ms on the Radeon RX 9070 XT and **23.07 ms on the weak
chip, the Radeon 610M of the processor**, against the 33 ms of the plan, with its 99 % at 27.06 ms. With the triangle
budget full, 600 houses, it is 24.78 ms. The one visible difference is the one the earlier check found: the wrecks
stand with their doors open in the game, and the model file has them closed. Their rust and dark bumpers are not drawn at all,
they come from stages of the material that the window does not read (see *Colours*).

## Setup

- Nine models that a game placed on a copy of the Berchtesgaden example (a house, three containers, four wrecks, one of
  them on the deck of a bridge), from the 15 poses of the phase 3 check: the poses B, C, D, E, F, G, H, I and K.
- The data of that check: `boxes.json` (matrix, box, kind, path of every instance) and `poses.json` (camera in map
  metres, yaw clockwise from north, pitch up); its photos were taken on 2026-12-25 and are not changed.
- New ignored test `models_of_a_real_game_against_its_photos` in `crates/naves/src/gui/tests/game_photos.rs`: those
  instances with `Instance::model` for the buildings and props, read through `Read` and the `ModelLibrary` on four
  threads as the window reads them, drawn at 1920 x 1080 with the game's own vertical field of view (73.74°, the tangent
  of the half is 0.75), on flat ground 3 m below the lowest model. Roads and bridges are left out: boxes, not models.
- Per pose three pictures in the folder of the plan, not committed: `task-7-<pose>.png` (the view),
  `task-7-<pose>-pair.png` (photo left, view right) and `task-7-<pose>-overlay.png` (the view's outline over the photo,
  where the frame differs from the same frame without objects).
- Nine models, 232 151 triangles, all nine were read in 0.2 s. Radeon RX 9070 XT and the Radeon 610M of the processor,
  RADV, release build.
- The village: 400 houses of the game, 31 different models cycling over them, 30 m apart in a 20 by 20 square around
  the busiest place of the road network of the copy, (5685.92, 5227.99), each turned a little. Two of the 31 are no
  houses but parts from `houses\proxy\`, the set of windows of a house and the boards of a pub, which `house_models`
  leaves out since the final review: the village measured has 29 houses and these two parts. Every run works on a
  fresh copy of the example, and the test removes what an earlier run placed before it places its own, as a user would;
  after placing, the project holds exactly 400 placed objects (asserted). The view held 31 to 33 models at the end: the
  31 of the houses and up to two of the project's own that stood in the same picture, 31.3 MB of geometry and 94.1 MB of
  pictures. The first picture to the last model took 1.1 to 1.4 s in three runs.

```
NAVES_PHOTO_CHECK_DIR=<the photos and the data of that check> NAVES_3D_OUT=<folder for the pictures> \
  XDG_CACHE_HOME=<folder> cargo test -p naves --release -- --ignored --nocapture models_of_a_real_game_against
```

## Frame times

Ryzen 9 9900X, release build, `cap.sh` scope, 2560 x 1440. Median (99 %, longest) of 300 pictures after 30 warm ones, in
ms. "Picture" is from the start of the preparation on the CPU to the end of the copy back to the CPU, which
`OffscreenRenderer::render` always does; without that copy it would be a few ms lower. The camera sits at 45° over the
village, 700 m across.

| Chip | Village | Median | 99 % | Longest | Models drawn |
|---|---|---|---|---|---|
| Radeon RX 9070 XT | 400 houses, at rest | 3.24 | 4.42 | 4.53 | 408 / 7 550 729 triangles |
| Radeon RX 9070 XT | 400 houses, turning 0.04° per picture | 3.20 | 3.69 | 3.93 | 405 |
| Radeon 610M (of the processor) | 400 houses, at rest | 23.07 | 27.06 | 27.66 | 408 |
| Radeon 610M (of the processor) | 400 houses, turning 0.04° per picture | 23.19 | 26.60 | 27.73 | 405 |
| Radeon RX 9070 XT | 600 houses, at rest, budget full | 3.33 | 3.92 | 4.47 | 533 / 9 991 936 triangles |
| Radeon 610M (of the processor) | 600 houses, at rest, budget full | 24.78 | 26.73 | 26.90 | 533 |

The load was 9.9 to 3.2 of 24 threads for the rows of the graphics card and 3.2 to 7.8 for those of the weak chip; other
test binaries of the project ran on other worktrees meanwhile, and no game ran. The goal, at most 33 ms on the weak chip,
is met with 23.07 ms and its 99 % with 27.06 ms, so the margin is no longer thin and `TRIANGLE_BUDGET` was not touched.
400 houses are 7.5 of its 10 million triangles, so it holds the whole village and a touch more: the 600 houses of the
last two rows use 9.99 million, 529 of them drawn as models, and the other 35 stay boxes.

| Case | RX 9070 XT | Radeon 610M |
|---|---|---|
| the models arriving on the card, per picture, in ms | 11.2, 6.0, 6.2, 5.8, 6.5, 5.8, 7.0, 7.2, 7.4, 5.5 | 21.2, 19.7, 18.2, 20.3, 21.0, 23.3, 23.5, 26.5, 28.3, 24.5 |
| the models arriving on the card: all of them together | 69 ms | 226 ms |
| a jump from an empty side to the village, marks of every box new | 3.7 ms | 22.0 ms |

The arrival is no stall: measured against the same scene with `models` emptied and warmed first, so that pipelines,
terrain and all 44 756 boxes are already there, the ten pictures that bring the models cost what the ones before cost,
11.2 ms for the first and 5.5 to 7.4 for the rest on the graphics card, 18.2 to 28.3 on the weak chip. The 113 to 384 ms
of the first measurement of this check were the pipelines and the boxes of that picture, not the 96 MB of models. The
jump, with the choice and the marks of all boxes new (the open point of Task 4), is a picture like any other.

```
NAVES_3D_PROJECT=<fresh copy of the project> NAVES_3D_OUT=<folder for the pictures> XDG_CACHE_HOME=<folder> \
  cargo test -p naves --release --bin naves -- --ignored --nocapture --exact \
  gui::tests::stand_ins_real::the_times_of_the_village_of_a_real_game     # MESA_VK_DEVICE_SELECT=1002:13c0!
```

`MESA_VK_DEVICE_SELECT=1002:13c0!` in front of it takes the chip of the processor, `1002:7550!` the graphics card, and
the test prints the adapter it used. The pictures come from `...::the_village_of_a_real_game` beside it, which measures
no frame time and writes `village.png`, `village-marked.png` (with a red mark on every house that the count says is drawn
as a model and a blue one on every house that stays a box), `house.png` (one house near) and `house-face.png`. At
1920 x 1080 it counts 396 of the 400 houses drawn as models, none outside the picture, 4 whose model would be under
12 pixels there, none left over by the budget: 402 models with 7 530 687 triangles beside 44 756 boxes, and the marked
picture shows the 400 houses of the grid, each mark on a roof, so picture and count agree. At 2560 x 1440 the same
village draws 408 models, because a house further out then reaches the 12 pixels.

## What the comparison shows

Per pose, what someone sees with the photo on the left and the view on the right:

| Pose | What is seen |
|---|---|
| B from north | The site from above: house, three containers, the red Lada, the police car. Same order and same sides, no mirroring. The house's side towards us is darker than in the photo, which the sun does not light on both the same way. The red Lada (#6) hangs over the ground in both, and in both it stands over the truss of the bridge. |
| C from east | The house in front with its long wall: roof, the window at the right end and the wall's edge lie on the same places. The camo container and the red one behind agree. |
| D container pitched 20° | The red container pitched over its end, the camo one behind it, the police car and the house: all in their places. "cearo" reads left to right in both, at the same place on the same band. The container's feet are hidden by grass in the photo; our outline runs on over the grass there. |
| E car rolled 20° | The police hatchback on sloping grass: body, wheels, the blue band and the loose parts at its feet lie on the photo's own outline. In the photo the front door stands open and "POLICJA" is written on that door, further right than in our picture and in shadow; our model has its doors closed and the writing on the closed door, so only the reading direction agrees. The photo also has the bonnet up, dark bumpers, dark sills, a dark underside and rust over the whole body, where ours is plain white. The red Lada of #6 floats over the truss in both. |
| F container pitched and rolled | The red container leaning the same way with "cearo" on it, the camo one, the container at the left edge and the two wrecks: same places. |
| G container scaled 1.5 | The enlarged camo container close to the eye: its size, its pitch and the pattern with the door latches on its end face agree. The red container and the police car behind sit where the photo has them. |
| H car offset | The red Lada over the ground, the dark blue hatchback on the slope behind the camo container, the red container on the right: same. |
| I car on a slope | The hatchback on the slope seen from behind, leaning as the ground leans. Shape, rear window and wheels agree. In the game it is a dark blue with rust and a black bumper band; ours is a clear blue with a light grey band. |
| K the house | The house near: gable, ridge, walls and roof edges lie on the house; the camo container and the red one beside it as well. Window holes and the roof's texture match. |

### Colours

The containers, the house and the police car are close enough that one recognises them at once; no model is inside out,
none is missing, nothing is mirrored. The dark and the rusty parts are a known difference, not a matter of the light:
`police.p3d` names `niva_rust_body_mc.paa`, `niva_rust_body_dtsmdi.paa` and `niva_rust_body_nohq.paa` beside the colour
and picks between them with `niva_body_mask.paa`, `blue.p3d` does the same with `hatchback_02_body_mask.paa`,
`hatchback_02_body_as.paa` and the `blue_rust` materials. Of those only `_co` and `_ca` become a colour in our reader, so
mask, rust and shadow map (`_as`, `_smdi`) are not drawn: the body keeps its plain colour, bumpers and sills stay light.
The renderer is not changed by this.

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
container behind it touch, so the points of #1 include that container's. The other poses, the same measurement, the
largest piece of each model: the medians lie between −1.25 and +0.50 px in B, C, E, F, G, H and I as well, but for
`container_1a` in E at −3.50 px, which stands cut by the right edge of the frame with its near end in the grass of the
rising ground: that outline has the frame's border and a green slope to lie on, not an edge of the game's own.

### Only looked at

- "POLICJA" on the police car and "cearo" on the red containers read left to right in both, on the same band, so neither
  model nor camera is mirrored. Door latches (G), the house's window holes (K, C) and the wrecks' wheels (E, I, H) are in
  the same places; the photo's rust and the grass in front of them are not in the view.
- Everything stood on flat ground: a model's feet against the ground, its shadow, and how the terrain hides a foot were
  not part of this check (the phase 3 note has them for boxes).

## What was not measured

- Anything about the window itself: its copy, the drawing of the interface and the display's rate.
- How a village behaves while *new* models are read: the 31 models were read before the times, so these hold the drawing
  and the sending to the card, not the reading of the files.
- One machine and two chips; how the view looks with the models of mods, and with a model that has more than one picture
  per surface.
