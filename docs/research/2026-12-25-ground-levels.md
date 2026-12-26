<!--
SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
SPDX-License-Identifier: AGPL-3.0-or-later
-->

# Plants on the ground: check of the fix a471e67b

## Question

A world file stores the centre of a model. Before a471e67b the plants were written with their centre at ground
height. So they stood too deep. The fix adds the centre. The default sink of the belt pines grew to 2.5-2.9 m,
so that the dwarf pines look as before. Is this right? How much taller is the forest now?

## How it was measured

- Project: Berchtesgaden, terrain size 2048, with both tree cover files (copy of the earlier build `bg2-eu`).
  Vegetation stage switched on for this check only. Release build of a471e67b, real `binarize`.
- "Before": `bg2-eu`, built with bf9e167 and the same settings. It has 753781 trees, the new build 753282.
  The new build also has the later changes of main. The vegetation counts differ by less than 0.1 % per band.
- `ground-levels` (example in `naves-export`): height of the model's origin less the terrain below it.
- Game: the same camera positions before and after, headless client, noon, clear.

## Numbers

Median height of the origin, in map metres. Negative is below the ground.

| model | count (after) | before | after |
|---|---:|---:|---:|
| t_piceaabies_3f | 51050 | -12.27 | -0.14 |
| t_piceaabies_2f | 58789 | -9.76 | -0.15 |
| t_piceaabies_1f | 101573 | -3.71 | -0.15 |
| t_fagussylvatica_2f | 8130 | -12.38 | -0.15 |
| t_larixdecidua_2f | 6508 | -9.06 | -0.16 |
| t_pinussylvestris_1f | 32534 | -2.01 | -0.16 |
| b_piceaabies_1f (bush) | 89217 | -0.79 | -0.14 |

- All tree medians are now between -0.16 and -0.05 m. All bushes are between -0.14 and -0.02 m.
- The 5 % values are about -0.3 m. No 95 % value is above zero.
- Small Scots pines: 5921 stand between -2.5 and -3.5 m (the belt pines, planned depth plus sink by slope).
  Before, 5921 stood in the same range. The other 26613 moved from -1.0 ... -2.5 m to above -0.5 m.

So trees rose by up to 12 m. Small trees rose by 2 to 4 m.

## What the pictures show

The pictures are not in the repository (`compare/` of the work folder). Before is left.

- Trees stand on the ground. I saw no floating tree and no floating trunk base. Ferns hide many bases.
- Trunks and crowns look right. Before, crowns of big trees lay on the ground and branches filled the view
  (12-closed-wood-eye). Now you see bare trunks and can look into the wood.
- The forest is much taller. Forest edges are now high walls (07-meadow-eye, 24-under-10pct-eye).
- At eye level the forest looks more open than before. From above the canopy looks bigger and closed
  (101, 106, 112, 122). My view: the density is fine for a wood. It does not look too thin.
- 24-under-10pct: the tree cover data says 5 % here. The picture now shows a tall, full forest behind the road.
- Upper forest and tree line (03, 13, 23, 27, 28, 103, 113, 123, 127, 128): the normal small pines, spruces and
  larches were sunk and looked like shrubs. Now they are small trees. The zone looks darker and more wooded.

## Dwarf pines

Two belt patches with many belt pines were photographed in both builds (`31`, `131`, `32`, `132`).

- The belt pines themselves are unchanged. Plant by plant near site 31, the old and the new height differ by
  0.2 m at most (about -2.8 to -3.1 m).
- 132-belt-patch-top and 32-belt-patch-eye look almost as before.
- The patches also hold small spruces (`b_piceaabies_1f` and `_1fb`, bushes). They have no belt sink. They
  stood about 1.2 m deep and now stand at -0.18 m. So they stick out more. The patches at 31 and 131 look
  darker, and at 31 a young spruce now stands as tall as a small tree right before the camera.
- Should these small spruces get a sink in the belt too?

## Limits

- Most "before" pictures (01-07, 11, 12, 14, 21, 22, 24) come from the build one step before `bg2-eu`
  (`bg-eu`, 738196 trees). It differs in the upper forest and the belt. Sites 13, 23, 27 and 28 use `bg2-eu`.
- The pictures of sites 1-7, 11-14 and 21-24 have no belt pine within 40 m at the sites checked
  (3, 13, 14, 23, 27, 28). They do not test the dwarf pines; only sites 31, 32, 131 and 132 do.
- Frame rate was not measured. Taller trees can cost frame rate.

## Open questions

- The densities were judged on sunk trees. Should the maintainer judge them again, above all near the tree line?
- Should places with very low measured cover (site 24) get fewer trees?
