<!--
SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
SPDX-License-Identifier: AGPL-3.0-or-later
-->

# Forest objects: real build and game check

## Question

Do the hunting stands, shacks, racks, wood piles, beetle traps and anthills stand right on a real map? Can a player
climb the stands and shacks? The design is `docs/superpowers/specs/2026-12-24-forest-objects-design.md`.

## How it was measured

- Code: 88dc86f4. The vegetation and the forest objects were switched on for this check only.
- Project: a copy of Berchtesgaden, terrain size 2048, with both tree cover files. Release build, real `binarize`.
- Two builds. The second one had three stands placed by hand and one mapped stand moved by an edit.
- Heights: the author's zero of each model (position less the turned model centre) less the ground below it, with the
  ground triangulated as the game does it. The model centres came from `dayzmake`, not from Náves.
- Game: headless client and own server, noon, clear, two complete runs. A test mod moved the camera and the player.

## Stage time

4.1 s and 3.8 s in the two builds, with 4 threads on a busy machine (load about 15). The target is at most 5 s.

## Heights

Zero less ground, in metres. Negative is below the ground. First build.

| Kind | Count | Min | Median | Max |
|---|---:|---:|---:|---:|
| stand, random | 44 | -0.405 | 0.000 | 0.000 |
| stand, mapped | 17 | -1.638 | 0.000 | 0.000 |
| shack | 36 | -0.057 | 0.000 | 0.000 |
| rack, random | 89 | -0.024 | 0.000 | 0.000 |
| rack, mapped | 2 | -0.303 | -0.151 | 0.000 |
| wood pile | 152 | 0.000 | 0.000 | 0.000 |
| beetle trap | 52 | -0.196 | 0.000 | 0.000 |
| anthill | 304 | -0.042 | 0.000 | 0.000 |

- All medians are within 5 cm of 0. No stand or shack is above the ground. No random object is deeper than 0.6 m.
- The ground at the highest corner of a random stand, shack, rack or trap is at most 0.57 m above the zero (limit 0.6 m).
- No corner of a stand, shack, rack or trap hangs by more than 1 mm.
- The mapped stand at -1.64 m stands on a slope of 33°. Mapped stands have no slope limit.
- The wood piles are upright in the file, so on paper a corner hangs by up to 0.63 m. In the game the engine leans them.

## Binarized world against the staged world

| | Objects |
|---|---:|
| all objects, 8WVR and OPRW | 778618 and 778618 |
| forest objects | 696 |
| equal model | 696 |
| position equal, bit for bit | 696 |
| whole transform equal, bit for bit | 614 |

The other 82 differ only in the rotation, by at most 0.000000015. In the game, the positions of 13 stands and shacks
were equal within 5 mm, and the game's ground under them was equal to ours within 6 mm.

## Trees and direction

- Distances to trunks and bushes keep the rules of design 5.5 for every object. No trunk stands in the view of a stand.
- Random stands have a median of 1 tree in the quarter in front (4 to 45 m) and 27 behind the ladder. The official
  maps have 1 and 26 to 33.
- Of 20 shacks with a road piece within 60 m, 16 have the ladder within 60° of its direction. Painted paths were not
  counted here, so the other 4 may point to a path.
- All wanted numbers were reached. No mapped object was left out. 10 mapped stands were moved, by 2 to 5 m.

## What was seen in the game

| Site | Seen |
|---|---|
| stand at the forest line | stands on the ground, ladder to the trees, open meadow from the platform |
| stand at a clearing | the same; low bushes and small spruces in the view, nothing hides it |
| stand on 12.5° | all legs reach the ground, view over the clearing |
| stand on 14.5° | downhill legs reach the ground |
| mapped stand in deep forest, 27° | uphill legs deeper, no leg hangs; an own opening in front, forest behind it |
| mapped stand in deep forest, 7° | stands beside a track; opening in front, the track runs through the view |
| mapped stand on 33°, 1.6 m deep | uphill feet and part of the braces are in the slope; looks short but not wrong |
| mapped stand moved by an edit | stands where the edit has it, on a road bank of 59°; the uphill side is deep in the bank |
| stand placed by hand, 5° | stands on the ground; one corner is 6 cm too high by the numbers, not visible in the grass |
| stand 2 placed by hand, 11° | stands right, the long legs reach the ground |
| stand 1 placed by hand, 11° | stands right |
| shack on 12.3° | posts and ladder reach the ground, door and ladder free, the track is seen from the door |
| shack on 6.5° | the same |
| rack on 15°, mapped rack on 34° | legs reach the ground; no tree touches them |
| beetle traps 1, 2 and 3 (up to 18°) | posts in the ground, upright |
| anthills on 16° | lie on the slope, no gap |
| rows of wood piles on 16° and 18° | the engine leans each pile with the ground; parallel to the road, next to it; small steps between piles |

## Climbing

A script gave the character the order to walk or to climb. The game did the movement.

| Object | Floor expected | Character stood at |
|---|---:|---:|
| stand 2, forest line | 556.66 | 556.69 |
| stand 1, clearing | 693.77 | 693.76 |
| stand 1, slope 12.5° | 699.88 | 699.87 |
| stand 1, placed by hand | 315.11 | 315.11 |
| shack, slope 12.3° | 521.80 | 521.80 |
| shack, slope 6.5° | 340.66 | 340.67 |

- At the four stands the game's own "enter ladder" action was allowed. The character climbed up, left the ladder on
  the platform by itself and stayed there for more than 20 s.
- At the shacks the character walked up the ladder and through the door.

## Findings

1. **Models placed by hand use another ground.** They take the smooth (bilinear) height, not the triangles of the game.
   The three stands were off by 6, 4 and -9 mm. On this map the two heights differ by 5 mm in the median, by 5 cm at
   95 % and by up to 1.9 m at steep edges. So a model placed by hand on a sharp edge can hang or sink. The forest objects
   are not affected. Fixed after this check: they use the triangles of the game now.
2. **A stand placed by hand is not lowered on a slope.** Its zero is put on the ground, as design 5.7 says. Model 1
   reaches only 15 cm below its zero, so a corner can hang.
3. **Most rows of wood piles were short (fixed after this check).** 37 of 61 rows had 2 piles, 19 had 3, 4 had 4 and
   1 had 5. The design wants mostly 3. A row was cut at the first pile that did not fit. 34 rows lost piles this way,
   30 of them at the third pile (a row whose second pile did not fit was dropped). What was in the way of that pile
   (several can apply):

   | Cause | Rows |
   |---|---:|
   | the outline of a placed road or rail piece within 1 m | 21 |
   | ground that the build moved by more than 1 m | 13 |
   | the road itself within 1 m (a bend) | 5 |
   | a path | 2 |

   Bridge decks, slope, buried corners and "more than 4 m from the track" cut no row. The piles stood at exactly 1 m
   from the road, so the outline of a road piece or a slight bend easily reached into that metre.

   Now a row that does not fit is set out by 0.5, 1 or 1.5 m, and the places where the whole row fits are used first.
   On the same project: **15 rows of 2, 33 of 3, 7 of 4 and 6 of 5** (187 piles instead of 152), still 61 rows, at
   least 150 m apart, no row cut, all other forest objects unchanged. Neither change was enough alone (setting out:
   26 / 23 / 8 / 4; whole rows first: 34 / 21 / 4 / 2). Piles that each follow the track gave 42 / 14 / 4 / 1. The
   game was not started again for this. The pile step takes 0.55 s instead of 0.1 s.

## Not verified

- The key press for "enter ladder". The script asked for the action's condition and then gave the climbing order.
- Climbing down, and climbing the stands on slopes steeper than 13°.
- Loot. It is a later task.
- Frame rate.
- Traps, anthills, racks and piles were judged by picture and world file. The game's script does not list them.
