<!--
SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>

SPDX-License-Identifier: AGPL-3.0-or-later
-->

# Objects in the 3D view: frame times and the check against the game

2026-12-25, commit `c29d24f6`. Task 7 of `docs/superpowers/plans/2026-12-05-naves-3d-phase3-objects.md`.

**Result.** Placed models that are turned, pitched, rolled, scaled or lifted stand in the game where the 3D view draws them:
the client reports the same matrix, and rays cast in the game hit the containers' sides on planes that are flat to 1 mm when
they are taken back with our matrix. The transform needs no change. The view is far
faster than 60 pictures per second. One rule of Place needed a decision: on a truss bridge it put a model on the top of the
bridge's box, 4.3 m above the deck. That was decided and changed after this check: the box of a bridge ends at its deck
now, and Place puts a model there. The text below is as it was measured.

## Setup

- A copy of the Berchtesgaden example, scale 1:2, `terrain_size` 2048 (cells of 4 m), 25 171 generated objects.
- Nine models of the game, put down by the editor itself: seven through its edit function, the slope with **Shift+G**, the
  two on a deck with a click of **Place** in the 3D view. The editor wrote `edits/objects.toml`. The GUI and the release
  build of `naves build` read the same file.
- Game: client and server 1.30, `tools/ingame-check` copied and extended in a scratch folder: camera poses in full
  precision, and a probe in which the client writes the transform of each object, the screen position of given points
  (`GetScreenPos`), the ground, and what given rays hit. One start, no crash. The tool in the repository is unchanged.
- 15 camera poses. The 3D view was drawn from the same poses without a window, at the field of view of the game.

## Frame times

Ryzen 9 9900X, Radeon RX 9070 XT, Mesa 26.2.8, release build. Median (99 %) of 300 pictures in ms. "Picture" is from the
start of the preparation on the CPU to the end of the work on the GPU, without the copy back; the GPU part is from
timestamps of the pass. Other jobs of the machine were running (load 12 of 24 threads).

| Camera | Boxes drawn | 1920x1080: CPU / GPU / picture | 3840x2160: CPU / GPU / picture |
|---|---|---|---|
| overview, 200 m up | 8 544 | 0.07 / 0.13 / 0.29 (0.40) | 0.13 / 0.38 / 0.60 (0.66) |
| street, 2.6 m up | 8 547 | 0.08 / 0.14 / 0.30 (0.42) | 0.09 / 0.34 / 0.51 (0.62) |
| along a valley, 50 m up | 16 559 | 0.17 / 0.16 / 0.41 (0.59) | 0.19 / 0.34 / 0.62 (1.22) |
| whole map | 25 181 | 0.47 / 0.23 / 0.79 (1.11) | 0.46 / 0.21 / 0.77 (1.06) |
| valley, with 100 000 boxes more on the map | 40 066 | 0.15 / 0.22 / 0.46 (0.60) | 0.22 / 0.42 / 0.74 (1.07) |
| whole map, with 100 000 boxes more | 125 181 | 0.49 / 0.44 / 1.03 (1.41) | 0.46 / 0.48 / 1.03 (1.37) |

These include the box of the model that hangs at the pointer. The terrain alone takes 0.26 to 0.78 ms. The slowest single
picture took 2.7 ms (terrain alone, at 3840x2160).

The interface on the CPU (the whole app and its triangles, window of 1920x1080, the pointer moves in every frame):

| State | Median | 99 % |
|---|---|---|
| Select | 0.80 ms | 1.15 ms |
| Place, the box follows the pointer | 0.82 ms | 1.49 ms |
| the gizmo is shown | 1.10 ms | 1.65 ms |
| a ring of the gizmo is dragged | 1.34 ms | 2.06 ms |

The worst medians together are 2.4 ms, against 16.7 ms for 60 pictures per second: the target is met with a factor of
about seven. Not measured: the real window (its copy, the drawing of the interface, the display's rate), map layers draped
over the terrain, and a weak or integrated GPU.

## The models

Site: a meadow beside the metal bridge at x 3079, y 5921 (map metres), the slope south of it, and for no. 9 a bridge of
concrete panels at x 2907, y 5951.

| No. | Model | Entry | Game against view |
|---|---|---|---|
| 1 | `house_1w02` | yaw 30 | agrees |
| 2 | `container_1bo` | yaw 75, pitch 20 | agrees |
| 3 | `wreck_hb01_aban1_police` | yaw 200, roll 20 | agrees |
| 4 | `container_1a` | yaw 120, pitch 25, roll -15 | agrees |
| 5 | `container_1b` | yaw 310, pitch 10, scale 1.5 | agrees |
| 6 | `wreck_lada_red` | yaw 60, 3 m above the ground (1.5 m on the map) | agrees |
| 7 | `wreck_hb02_aban1_blue` | yaw 40, Shift+G gave pitch -19.56, roll -8.73 | agrees |
| 8 | `wreck_hb02_aban2_red` | yaw 100, Place on the metal bridge gave 13.844 m | agrees, but it hangs 4.33 m over the deck |
| 9 | `wreck_lada_green` | yaw 20, Place on the panels gave 2.25 m | agrees, stands on the deck |

### Measured

- **Transform.** The position the client reports is ours in all nine, to less than 0.1 mm. Its three axes (`GetTransform`)
  are ours to 0.0003 degrees, with the factor 1.5 in no. 5; axes taken from `ModelToWorld`, which is coarser, to 0.014
  degrees. This says that the game keeps what the world file holds and does
  not move, straighten or lay down any of them; it does not yet say how it draws them.
- **Angles.** `GetOrientation` gives the yaw, pitch and roll of the entries, with the same signs: (120, 25, -15) for no. 4,
  (40, -19.56, -8.73) for no. 7. For the scaled no. 5 it gives a pitch of 15.1 instead of 10: it takes the sine from the
  scaled axis (1.5 · sin 10° = sin 15.1°). Whoever compares angles of scaled objects must use the axes.
- **Surfaces.** Nine rays were sent at each side of the three containers; the hit points were taken back into the model with
  our matrix. Between three and nine rays hit a side (none the back of no. 2). All hits on one side lie on one plane within
  1 mm, in each of the three kinds of rays (view, geometry, fire). Nos. 4 and 5 give the same walls (x -1.202 and 1.166,
  z -3.044 and 3.038) although one is pitched and rolled and the other pitched and scaled. Their floor and roof are equally far
  apart (2.529) but lie 1.9 cm lower in no. 4; these are two model files, whose boxes differ in height too, so this pair
  says nothing about the height. No. 2 does: its floor is hit at the bottom of our box and its roof 2 mm over the top. The
  red and the green Lada (nos. 6 and 9, the same shape) agree within 1 mm on the sides that the same rays hit. So the
  rotation, the order of the turns, the scale and the centre are right.
- **Camera.** The game's vertical field of view at `SetFOV(1.0)` is 73.74 degrees (its tangent of the half is 0.75; 106.3
  degrees across at 16:9). With it our projection gives the game's own screen position of the 47 to 268 points in view to
  0.05 pixels of a 3840 wide picture, from every pose.
- **Photo.** The edges of the containers, drawn from the planes the rays hit, against the photos (1920 wide): of the 21
  edges with a clear contrast 19 lie within 2.25 pixels, median 0.75; the other two lay at the end of the search range, on
  probably on another line of the picture. At these distances a pixel is 1.6 to 8 cm.
- **Slope.** The up axis of no. 7 is 0.07 degrees from the normal of the ground (slope 21.3 degrees). The plane it stands on is
  between 1.5 cm in the ground and 2.0 cm over it, over the whole length and width of the car.
- **Decks.** A ray down hits the panels at 320.337 m; the zero of no. 9 is at 320.345 m, 8 mm over it. The deck of the metal
  bridge is at 318.385 m; the zero of no. 8 is at 322.71 m.
- **Road pieces.** At 216 corners of road pieces and junctions the ground of the view and `SurfaceY` of the client differ by 0.3 mm at
  most. The surface to drive on is the ground at 213 of them (1 mm); the others are 3 mm, 2 cm and 19 cm over it.

### Only looked at

- Our boxes drawn over the photos fit every model from all poses: which corner is up, which end is low. The walls of the
  containers lie inside the box (measured: up to 15 cm; one of no. 2 lies 2.4 cm outside it), because their door handles and corner posts belong to it.
- The road lies on the ground where the view has it, also where the view lifts the corners of the boxes. Its asphalt is
  narrower than the boxes, because the pieces carry a verge with a faded edge. At both ends of the metal bridge and at one
  corner of the panels a triangle of ground shows over the edge of the road in the game.
- The terrain has the same shape in both.

## Differences and findings

1. **Place on a bridge with a truss (no. 8).** The top of the box is the top of the truss, 4.33 m over the deck; in the game the
   car hangs in the air between the two trusses. The manual says that the top is that of the box until real models are drawn.
   From the sizes in the model files the same happens on `bridge_stone_25` (0.95 m) and hardly on `bridge_wood2`
   (0.11 m) and `bridge_concrete3` (0.01 m); those three were not tried. The road catalogue has the height of each deck, so
   Place could take it as the top of a bridge. Until then the Z arrow or the height in the properties corrects it.
   *Changed after this check:* the box of a bridge ends at its deck, so Place puts a model on the deck.
2. **Doors of wrecks.** The hatchbacks stand with open doors in the game, which reach out of the box: rays hit them 0.47 m
   (no. 3) and 0.53 m (no. 7) beside it. On no. 8 the open tailgate and bonnet were only seen. Suspected cause: the box holds
   the doors as the model file stores them, and the animations `Doors1` to `Doors3` open them; not verified. The body stands
   right, so it is not the transform.
3. **The box of a truss bridge hides its deck** in the 3D view, and with it what stands on the deck.
   *Changed after this check:* the box ends at the deck, which is seen with what stands on it.
