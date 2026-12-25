<!--
SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
SPDX-License-Identifier: AGPL-3.0-or-later
-->

# Rocks: real build and game check

## Question

Do the stones and big rocks lie right on a real map? Do they look natural? What do they cost? The design is
`docs/superpowers/specs/2026-12-24-forest-objects-design.md`, 5.8.

## How it was measured

- Code: 446f9b5a. Vegetation, forest objects and rocks were switched on for this check only.
- Project: a copy of Berchtesgaden, terrain size 2048, `[rocks] big_rocks = "bright"`. Release build, real `binarize`.
- A second build had only the rocks switched off. It is used for the frame rate and to see what else changes.
- Heights: the author's zero, the box and the real mesh of each model against the finished ground, triangulated as the
  game does it. The model data came from `dayzmake`, not from Náves. All rocks were measured.
- Game: headless client and own server, noon, clear. 64 pictures, and 8 views for the frame rate. A test mod moved the camera.

## Counts

| Ground | Stones | Big rocks |
|---|---:|---:|
| forest, lower half | 20 669 | 153 |
| forest, upper half | 16 470 | 159 |
| dwarf-pine belt | 14 539 | 269 |
| rock above the belt | 3 848 | 122 |
| snow above the belt | 768 | 53 |
| grass above the belt | 0 | 0 |
| rock below the tree line | 33 800 | 859 |
| steep grass | 1 532 | 0 |
| **together** | **91 626** | **1 615** |

- 93 241 rocks. The limit is 150 000.
- The stage takes 1.5 s (big rocks 0.5 s, stones 1.0 s) with 4 threads and a load of about 20. The limit is 10 s.
- The two builds have the same ground. With rocks, 1 649 plants are missing, all others are the same. Nothing else changes.

## Depth

Depth of the zero below the ground, less the depth of the design's table, as a share of the rock's height. The table is
1.8 m for `rock_apart1`, 1.5 m for the monoliths and 0 for all others, times the scale. Medians by slope. The design
wants 0 to 0.10. Moss and snow versions are counted with their bare model.

| Model | Count | Height, m | Below 5° (count) | 5–15° | 15–25° | 25–35° | over 35° | 95 % of all | Max |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| `stone1` | 5 433 | 2.1 | 0.05 (70) | 0.05 | 0.05 | 0.05 | 0.06 | 0.11 | 0.67 |
| `stone2` | 5 340 | 2.7 | 0.04 (46) | 0.05 | 0.05 | 0.05 | 0.05 | 0.10 | 0.68 |
| `stone3` | 5 539 | 1.8 | 0.05 (82) | 0.05 | 0.05 | 0.05 | 0.05 | 0.09 | 0.10 |
| `stone4` | 5 297 | 1.7 | 0.05 (61) | 0.05 | 0.05 | 0.05 | 0.06 | 0.10 | 2.44 |
| `stone5` | 5 649 | 1.1 | 0.06 (84) | 0.05 | 0.05 | 0.05 | 0.05 | 0.10 | 0.32 |
| `stone6` | 13 389 | 0.7 | 0.05 (261) | 0.05 | 0.05 | 0.05 | 0.07 | 0.15 | 2.12 |
| `stone7` | 13 500 | 0.6 | 0.05 (241) | 0.05 | 0.05 | 0.05 | 0.07 | 0.16 | 1.17 |
| `stone8` | 12 825 | 0.9 | 0.05 (248) | 0.05 | 0.05 | 0.05 | 0.08 | 0.18 | 1.85 |
| `stone9` | 11 895 | 1.0 | 0.05 (206) | 0.05 | 0.05 | 0.05 | 0.15 | 0.39 | 2.69 |
| `stone10` | 12 759 | 1.9 | 0.05 (215) | 0.05 | 0.05 | 0.05 | 0.05 | 0.10 | 0.48 |
| `rock_bright_apart1` | 360 | 8.2 | 0.04 (6) | 0.06 | 0.05 | 0.06 | 0.06 | 0.10 | 0.43 |
| `rock_bright_apart2` | 419 | 4.9 | 0.04 (11) | 0.05 | 0.05 | 0.05 | 0.03 | 0.10 | 0.10 |
| `rock_bright_monolith3` | 387 | 5.4 | 0.06 (6) | 0.05 | 0.06 | 0.05 | 0.06 | 0.09 | 0.66 |
| `rock_bright_monolith4` | 449 | 5.1 | 0.05 (7) | 0.06 | 0.05 | 0.05 | 0.06 | 0.10 | 0.25 |

- On flat ground every model is within 10 % of its height. The big rocks have few places on flat ground (30 together).
- **Rocks on slopes are not buried too deep.** The middle of the top of a stone stands 63 % of its height above the
  ground on flat ground and 76 % on 35 to 45°. For big rocks it is 43 % and 57 %.
- 576 stones (0.6 %) show less than 35 %, nearly all on slopes over 35°. 23 have the middle of their top below the ground,
  and one is wholly below it. They lie at sharp steps of the ground, such as road banks.

## Hanging edges

| Check, all rocks | Stones | Big rocks |
|---|---:|---:|
| a bottom corner of the leaned box above the ground by more than 1 mm | 1 (1 mm) | 0 |
| a bottom edge of the box above the ground by more than 2 cm, between two corners | 23 | 0 |
| the same by more than 10 cm | 3 (at most 26 cm) | 0 |
| real mesh wholly above the ground | 0 | 0 |

- The edges that hang between two corners lie over a gully or a sharp step, most of them on road banks.
- **`stone8` is not flat below.** On flat ground one end of its mesh is up to 0.2 m above the ground, by its shape. On
  steeper slopes, where the lean stops at 25°, it is more: over 0.3 m at 1 321 of 12 825 stones, nearly all of them on
  slopes over 30°, and at most 0.8 m. It touches the ground, but it looks as if it stood on one end.
  `stone7` has the same up to 0.2 m, the others hardly at all.

## Binarized world against the staged world

Both worlds have 870 229 objects. All 93 241 rocks are in both, with the same model. Position, lean and scale are equal
bit for bit.

## Neighbours

The visible part of the real mesh against the feet of plants and the meshes of roads and rails.

| Check | Rocks |
|---|---:|
| on the trunk of a tree | 0 |
| **on the foot of a bush** | **430 stones** |
| stone in a big rock (boxes) | 0 |
| on the driving track of a road | 0 |
| on the soft edge of a road piece | 1 |
| on a rail bed | 0 (2 touch the buried part of the ballast) |
| against another object | 0 |
| pairs of stones whose boxes meet | 8 026 |
| pairs of big rocks whose boxes meet | 43 |

The map has no houses yet, so "against a building" was not tested here.

## Density and pattern

- No squares and no rows from the 32 m tiles, neither in the pictures from above nor in the numbers: the count of
  16 m cells changes no more across a tile border (1.57) than inside a tile (1.70).
- Above the belt the stones lie in loose groups with empty ground between them. It looks natural.
- **Ledges at steep faces are crowded.** The number of a tile is drawn for its whole area, also for the part that is too
  steep for a rock. All of them are then put on the part that is left. In tiles that are rock only:

| Share of the tile that is 45° or less | Tiles | Stones per ha of that part |
|---|---:|---:|
| all | 4 734 | 33 |
| 75 to 100 % | 1 606 | 53 |
| 50 to 75 % | 1 108 | 76 |
| 25 to 50 % | 1 135 | 118 |
| 10 to 25 % | 768 | 202 |
| under 10 % | 678 | 327 |

  The design doubles the number below a rock face. That explains a factor of 2, not 10. Big rocks show the same (1 per ha
  against 9). In the picture from above, some rows of stones follow the edge of a face.

## Grass above the belt

The report says 0 rocks on grass above the belt. That is right, but not because of the grass line. The grass line is only
used where neither OpenStreetMap nor the land cover says anything, and here they cover the ground.

| Real height, m | Map area, ha | Rock | Grass | Meadow | Snow |
|---|---:|---:|---:|---:|---:|
| 2100–2200 | 205 | 155 | 19.9 | 29.4 | 0.3 |
| 2200–2300 | 97 | 86 | 0.3 | 10.6 | 0.4 |
| 2300–2400 | 51 | 49 | 0 | 1.7 | 0.5 |
| over 2400 | 35 | 15 | 0 | 0 | 20 |

The green ground up there is `natural=grassland` in OpenStreetMap. Náves makes it a meadow, and a meadow gets no rocks
at any height. So the alpine meadows are empty, also in the belt, between slopes full of stones.

## What was seen in the game

| Site | Seen |
|---|---|
| forest floor, low, 2 sites | mossy stones between ferns and trees, partly hidden; a big rock behind a clearing |
| forest below the tree line | few stones, half in the plants; natural |
| belt, 2 views | dark stones between dwarf pines; a small spruce grows out of a stone |
| rock slope above the belt, 3 views | loose groups of stones, all on the ground |
| edge of the snow | snow versions on the snow, bare stones beside it |
| foot of a rock face, 2 views | blocks lie where the face ends; a believable place for them |
| rock below the tree line | groups of stones in a hollow |
| `rock_apart1` from below and the side, 34° | four pillars deep in the slope, no gap |
| `rock_apart2` from below and the side, 35° | stands out far downhill, but its foot is in the ground |
| `rock_monolith3` from below and the side, 30° | lies along the slope, no gap |
| `rock_monolith4` from below and the side, 35° | the same |
| big rock under snow, 33° | no gap; the view was too close for more |
| `rock_monolith4` on a meadow edge, 4° | lies deep in the grass, natural |
| two big rocks that meet | stand close together and look like one group |
| `stone1` on 43°, 2 sites | deep enough, no gap |
| `stone8` on 43° | one end clearly off the ground, with a shadow below it |
| `stone8` on 38° and on 7° | lower side a little clear at one end, looks right |
| `stone9` on 39° and 40° | flat on the slope, no gap |
| `stone9` in a hollow, 40° | touches the ground; the dark line at one side is mostly shadow |
| `stone8` on a road bank, 52° | sticks out of the ridge of the bank like a nose; looks wrong |
| `stone8` on a bank, 46° | lies on the bank, the lower end is clear of it |
| `stone7` and `stone9` in a gully on a bank | lie across the gully; a gap below was not visible from the place of the camera |
| `stone8` in ferns, 41° and 44° | the plants hide the end that is off the ground |
| most deeply buried stone | not to be seen at all |
| `stone9`, 0.6 m deep | about a third of it shows; looks like a rock in the ground |
| stone at a dirt road | on the verge, the track is free |
| 2 stones beside the rails | beside the ballast, track and road are free |
| stones that meet | look like a heap; the seam between them is visible from close by |
| bushes in stones, 3 more sites | the dry top of a spruce comes out of one stone; not clear at the other two |
| meadow between rock slopes | no stone on the meadow, many on both sides |
| 6 views from 200 to 260 m above | loose fields and groups, no squares; rows only along edges of faces |

The colours do not fit well. The bare stones are dark grey to black and the "bright" big rocks are brown, on ground that is
nearly white. All stones stand out from far away.

## Frame rate

**Provisional.** The machine was not quiet: other builds ran all the time. The runs with and without rocks took turns.
Each value is the median of about 10 averages of 64 frames, in frames per second. Four places above the belt, each from
2 m and from 30 m above the ground, 3840 × 2160, own output with 240 Hz. The highest possible value is about 245.

| View | With rocks, run 1 / 2 / 3 | Without rocks, run 1 / 2 / 3 |
|---|---:|---:|
| place 1, 2 m | 152 / 182 / 139 | 203 / 226 / 181 |
| place 1, 30 m | 123 / 157 / 94 | 195 / 225 / 170 |
| place 2, 2 m | 112 / 168 / 128 | 191 / 207 / 203 |
| place 2, 30 m | 119 / 161 / 120 | 230 / 213 / 142 |
| place 3, 2 m | 155 / 185 / 116 | 234 / 212 / 136 |
| place 3, 30 m | 169 / 172 / 101 | 201 / 199 / 158 |
| place 4, 2 m | 168 / 212 / 113 | 217 / 187 / 167 |
| place 4, 30 m | 148 / 225 / 106 | 231 / 163 / 159 |
| **all values, median** | **149** | **201** |
| lowest 5 % of the values | 96 | 135 |
| lowest value | 78 | 112 |
| load of the machine, median | 30 / 19 / 27 | 21 / 18 / 23 |

- With rocks the median is about a quarter lower (6.7 ms for a frame instead of 5.0 ms). It is lower in 22 of the 24 pairs.
- The load was higher in every run with rocks. So a part of the difference is not from the rocks. How much is not known.
- Even with the load, no average with rocks was below 78. The rocks do not make the map unplayable here.

## Findings

1. **430 stones stand on a bush** (0.5 %). The stones keep away from trunks only. The bushes are not passed on to the
   stage (`rock_stage.rs`). Most are small spruces and beeches.
2. **Ledges at steep faces get up to ten times the density.** The number of a tile does not leave out the ground that is
   too steep (`tiles` in `rocks/place.rs`).
3. **Alpine meadows get no rocks** when OpenStreetMap maps them as grassland. The row "above the belt, on grass" is
   never used on this map.
4. **`stone8` stands on one end on steep slopes.** The corners of its box are in the ground, its mesh is not.
5. **A few stones at sharp road banks look wrong:** they stick out, or are buried. The lean comes from 1 m around the
   zero and does not fit a step in the ground.
6. **The stones are too dark** for this map's limestone.

Nothing was changed because of these findings.

## Not verified

- The frame rate on a quiet machine, with other players, or on a slower computer.
- Walking on or against the rocks.
- Grey big rocks and the dry and cold climates.
- Rocks against buildings.
- The script of the game does not list the rocks. Their places were judged by picture and world file.

## Fixed afterwards

The findings 1 to 5 above are fixed. Finding 6 (the colour of the stones) is not. The same project was generated
again with the same three switches on, without `binarize` and without the game. Heights are against the finished
terrain, triangulated as the game does it.

### What changed

1. Stones keep the foot of every bush 0.3 m outside their leaned outline, as they keep their half width plus 0.3 m
   from trunks. Stones give way; no plant changes.
2. A point that is too steep for the kind counts as 0 in the number of its tile.
3. `natural=grassland` counts as grass above the tree line. In the height of the belt it counts as the belt, above it
   as grass above the belt. `landuse=meadow` and other farmed ground get nothing; below the tree line nothing
   changed. The ground classes paint a grassland and a meadow alike, so the rock stage reads the areas again.
4. A rock model has its own greatest slope. The rule: on a plane of the slope, at scale 1, no side of the real mesh
   stands more than 0.15 m clear of the ground (the measure of the game check, worked out for every model and every
   turn). Only `stone8` fails it below 45°: its limit is 22°. Another stone is drawn there.
5. A place is not used where a bottom edge of the box stands more than 0.05 m above the ground, or where the ground
   in the middle rises above the model's ground plane by more than half of what the rock shows on flat ground.
   "Above the model's ground plane" and not above the bottom of the box: many boxes reach more than half their height
   below the ground on flat ground, so that rule would refuse flat places.

### Numbers

| | before | after |
|---|---:|---:|
| stones / big rocks | 91 626 / 1 615 | 77 353 / 1 126 |
| forest, lower half (stones / big) | 20 669 / 153 | 18 822 / 116 |
| forest, upper half | 16 470 / 159 | 14 528 / 117 |
| dwarf-pine belt | 14 539 / 269 | 13 993 / 228 |
| rock above the belt | 3 848 / 122 | 2 811 / 69 |
| snow above the belt | 768 / 53 | 544 / 24 |
| grass above the belt | 0 / 0 | 78 / 6 |
| rock below the tree line | 33 800 / 859 | 25 460 / 566 |
| steep grass | 1 532 / 0 | 1 117 / 0 |
| seconds, big rocks and stones | 0.5 and 1.0 | 0.4 and 1.2 |
| plants taken away by the big rocks | 1 649 | 1 260 |
| stones on a bush | 430 | 0 |
| stones with a bottom edge more than 2 cm above the ground | 23 | 3 |
| the same by more than 5 cm | 14 | 0 |
| stones with the middle of their top below the ground | 23 | 0 |
| stones that show less than 35 % | 576 | 1 |
| `stone8` with a side more than 0.3 m clear of the ground | 1 321 | 9 |
| the same, greatest gap | 0.8 m | 0.45 m |

- The rocks on meadows between 1 900 and 2 400 m real went from 0 to 2 330. Most lie in the height of the belt and
  are counted as belt; the 84 above it are the row "grass".
- There are 16 % fewer stones and 30 % fewer big rocks. Refusing steps (5) accounts for about 700 of the 14 800
  rocks fewer. Most of the rest is the ledges (2) and the bushes (1).
- `stone8`: 280 of 3 314 still have a side more than 0.15 m clear, 9 more than 0.3 m. On flat ground the mesh
  leaves up to 0.2 m at scale 1.3, and the real ground is not a plane.

Stones per hectare of the usable part (45° or less) of tiles that are rock only:

| Usable share of the tile | before | after |
|---|---:|---:|
| all | 33 | 33 |
| 75 to 100 % | 50 | 45 |
| 50 to 75 % | 76 | 47 |
| 25 to 50 % | 116 | 40 |
| 10 to 25 % | 200 | 30 |
| under 10 % | 284 | 14 |
| tiles with 10 % or more: median / 99th percentile / most | 30 / 530 / 1 081 | 23 / 156 / 268 |

The table allows up to 150 per hectare on rock below the tree line and 240 above the belt (the patches give up to 3
times the number, a rock face above doubles it). Single tiles lie above that: a tile's number is taken from 16 points,
which can miss how little of it is usable.

None of this had been seen in the game when it was written; see the next section.

## Second look in the game

The same project, built in full at 30afd6bf with the three switches on. Two game starts, 73 pictures. The numbers of the
world file are those of the table above (77 353 stones, 1 126 big rocks), and `binarize` keeps every rock bit for bit.

| Place | Seen |
|---|---|
| rock slopes of 40° and 36° above the belt, from below and the side | loose groups, every stone lies on the slope, no gap |
| `stone8` on 32° (the steepest left) and 31° | lies along the slope; the 32° one has a dark gap at its lower end, small |
| `stone8` with 0.29 to 0.32 m clear, 3 places | right at two; at one, on the upper edge of a road bank, the lower end juts out over the bank |
| road bank of picture 36 | the stone is gone, the bank is bare |
| three stones at other steep road banks | two stand at the foot of the bank, one lies on a gentle part; all look right |
| ledges of picture 46, same view | still many stones, but fewer (577 rocks within 200 m, 728 before); loose, no rows along the edge |
| one ledge there from the side, two others from above and the side | stones spread over the ledge, none over the edge; the fullest one is dense but not a heap |
| foot of a rock face, view of picture 10 | few blocks, natural |
| the bush of picture 05 | the stone is gone, the bush stands free |
| a stone 1.25 m from the nearest plant, and one on high grass | both free, nothing grows through them |
| alpine grass at 2 250 and 2 315 m real, 4 views | single stones deep in the grass; looks natural |
| big rock at the edge of alpine grass, 30° | no gap |
| big rocks on 33° and 26°, from below and the side | deep in the slope, no gap |
| rows of 3 to 5 wood piles, 7 places | straight, parallel to the road, all on the ground |
| a row set out by 1.5 m and one by 0.5 m | look like the others; the distance to the road is not odd |
| rows on bends, 4 places | straight rows beside the curved road; the road is free |

Grey against bright: a second build with `big_rocks = "grey"` differs only in the models of the 1 126 big rocks. The same two big
rocks were photographed in both. The bright ones are brown and stand apart from the grey stones around them. The grey ones
have the colour of the darker stones, but are darker still. In the pictures the bright rock has about 35 to 65 % of the brightness
of the ground beside it, the grey one 25 to 45 %. Neither looks like light limestone.

Open points:

- The colour (finding 6): all stones and both kinds of big rocks are much darker than this ground.
- `stone8` at the upper edge of a bank can still jut out. The greatest gap that is left (0.45 m) was not photographed: plants stand
  close around that stone (5496.0/7560.5).
- On a bend the end of a row can come near the road: 0.2 m from the edge of the road piece at one place (its soft edge, not
  the track). The row is laid along a straight line.
- One small grass patch at 1 950 m real (0.2 ha, the meadow of the first check) still has no stone. About 3 would be usual.
  The cause was not looked for.
- The frame rate was not measured again: the load of the machine was about 20.

## Other bright rocks

The `rock_bright_*` models are brown in the game, and limestone is a bright grey. A bright map (`colour = "bright"`) now
uses `rocks_bliss\rock_wallh4` and `rock_wallh6` as big rocks, and only the grey stones `stone6` to `stone10` as bare
stones. Forests keep the mossy stones. The game has no snow version of the two wall rocks, so snow keeps the snow models.

The wall rocks are parts of cliff walls. Both models were rendered from below, above, four sides and eight low angles,
with back faces culled. No side is open: no back face shows (wallh6: at most 0.014 % of the pixels). The open edges of the
visual mesh are inside, where its stones cross each other. Their zero is where they are widest (wallh4) or close to it
(wallh6), so the zero lies on the ground and no corner overhangs much.

| Model | Size at scale 1 (m) | Above flat ground (m) | Zero below ground (m) | Livonia: zero below ground, median (m) |
|---|---|---|---|---|
| `rock_wallh4` | 13.4 x 13.3 x 8.3 | 4.6 | 0 | 3.3 |
| `rock_wallh6` | 19.7 x 15.5 x 8.9 | 4.5 | 0 | 2.8 |

Livonia places each about 250 times, scale 0.85 to 1.9 (5 to 95 %), upright in most places, on ground of 4 to 29°. It buries
them deeper, as parts of cliffs. By the 0.15 m rule of the mesh both could stand on up to 45°; the limit for big rocks, 35°,
applies.

The project copy of the Berchtesgaden example, `colour = "bright"`: 77 319 stones and 1 098 big rocks (forest low 110,
forest high 115, belt 225, high grass 6, high rock 68, low rock 550, high snow 24). The big rock step takes 0.36 s, the
stone step 1.08 s. The rocks drop 2 420 plants of 752 735; with the old bright models it was 1 260, because the new rocks
are larger.

Seen in the game: the next section.

## Bright grey rocks in the game

The project copy with `colour = "bright"`, built in full at dff2a8fa, where vegetation, forest objects and rocks are on by
default. Two game starts, 65 pictures, noon and clear, field of view 1.0. The world has 77 348 stones and 1 100 big
rocks: 505 `rock_wallh4`, 571 `rock_wallh6` and 24 with snow. `binarize` keeps every rock bit for bit.

### Time of the build

Release build of Náves, 4 threads, load of the machine 14 to 25, cache of the road fits warm: **6 min 1 s** in all.

| Part | Seconds |
|---|---:|
| `binarize` | 160 |
| ground classes, forest objects, big rocks, planting, stones (one stage, `paint_surfaces`) | 80 |
| of these: forest objects 4.4, big rocks 0.3, stones 1.1 | |
| surface layers | 54 |
| roads and rails | 42 |
| writing the world and the images | 15 |
| all others | 10 |

### Ground and underside

- **No open underside** at any of the 10 places, nor at the two rocks that are least deep by the numbers. In the real mesh, the
  lowest point of every one of 8 sides is at least 1.35 m below the ground, for all 1 100 big rocks. The lower corners
  and edges of the box are at least 0.15 m below it.
- **`rock_wallh6` has an overhang at one end.** A block juts out over the ground: 2.1 m, at 2.7 m above the ground, on 34°
  (2572/2956), and 1.2 m at 1.5 m above the ground on a meadow (7472/1007). Its lower side is closed and has a texture. It
  looks like a boulder that leans out, not like an error, but from close by it is the oddest view of the two models.
  `rock_wallh4` has less of it (0.8 m at the place measured).
- **Fixed afterwards, not seen in the game:** `rock_wallh4` is now sunk by 1.0 m and `rock_wallh6` by 0.89 m (design 5.8); on flat ground the overhang of `rock_wallh6` falls from 2.05 to 1.31 m, and the map keeps 1 096 of 1 100 big rocks.

### What was seen

| Place | `rock_wallh4` | `rock_wallh6` |
|---|---|---|
| nearly flat, 6° and 4° | pile of boulders, stands well | rounded blocks in high grass, the best picture of all |
| 34°, open | sits in the slope, no gap; from below it is a dark block with steep sides | long and low, with the overhang at one end |
| forest, 26° and 34° | natural, plants reach its foot | natural; the dark streaks of the texture are plain to see and look like wet rock |
| belt, 34° and 12° | **wall-like:** upright slabs side by side, with nearly vertical ends | flat blocks in the grass, with the overhang |
| above the belt, 33° and 32° | pile of boulders | pile of boulders |
| from 45 m | small outcrop | small outcrop; several together look like one rib of rock |

- **Boulders or cut-off walls?** Mostly outcrops of stacked boulders. No cut face and no hole was seen. The exception is
  `rock_wallh4` seen square on from its steep side: it looks like a piece of masonry put on the slope (picture "wallh4 in
  the belt, low"). Neither looks like a single boulder that rolled down.
- **Size.** Beside a person the rocks are 2 to 3 times as high and 7 to 10 times as wide. That is right for an outcrop. They are
  much larger than the old monoliths, and stand out more on open slopes.
- **Sites A and B** of the comparison before: a `rock_wallh4` stands at both. A is a clear gain over the brown pillars. At
  B it hides more of the view than the flat monolith did.

### Colour

Mean brightness of the rock against the ground in the same picture, by hand-picked areas:

| Place | Now | Brown "bright" models | Grey models |
|---|---:|---:|---:|
| A, from below | 0.55 | 0.42 | 0.33 |
| B, from below, in the shade | 0.30 | 0.40 | 0.30 |
| `rock_wallh4` / `rock_wallh6`, sunny side | 0.62 / 0.68 | | |
| `rock_wallh4`, shaded side | 0.35 to 0.37 | | |
| bare `stone6`, `stone8`, `stone9`, `stone10` | 0.51, 0.56, 0.45, 0.43 | | |

- The **hue is right now:** neutral grey like the ground (red to blue 0.92 to 1.07). The brown is gone, and big rocks and
  stones fit each other.
- They are **still too dark** for limestone. On the sunny side it is acceptable. On the shaded side the rocks are nearly
  black on nearly white ground, and from far away all rocks are dark spots. The new models are not brighter in the shade
  than the old ones. No fix was tried.

### Stones, forest and forest objects

- `stone6` to `stone10` lie on the limestone without a gap and look like broken rock. `stone8` was taken twice, as the first
  one lay in high grass.
- Two slopes above the belt: loose stones and a few outcrops, no rows and no squares.
- Two forest floors: mossy stones between ferns, natural.
- Two hunting stands and one shack: feet and ladders reach the ground, access is free. Nothing got worse.

### Navigation mesh

`naves navmesh` ran once on this map, with 4 threads and a load of 12 to 19: **39 min 31 s**, no error, exit code 0.

- 26 569 tiles, 13 of them empty, about 11 tiles per second. 648 016 polygons, 9 615 links. The file has 120.7 MB.
- Memory: at most 3.5 GiB for the whole run (`DayZDiag` 1.5 GiB, `naves` 0.5 GiB).
- The mesh was not packed, and nothing was seen walking on it.

### Not checked

- The frame rate: the load of the machine was between 9 and 160, so the measurement was left out.
- The colour in other weather, or at another time of day.
- Walking on or against the new rocks.
- In some of the 45 m and low pictures plants or the edge of the slope hide most of the rock. In the picture of
  `rock_wallh6` on flat ground the person is not visible.
