<!--
SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>

SPDX-License-Identifier: AGPL-3.0-or-later
-->

# Terrain layers: geometry of the satellite, mask and tile materials

Observed on Livonia (`worlds_enoch_data.pbo`, read-only, files extracted to a temporary folder and not kept) and
checked against Náves' own output in the binarize experiment (`binarize-world.md`). Livonia is a 12 800 m map
with a terrain grid of 2048 × 2048 vertices (6.25 m) and a land grid of 256 × 256 cells (50 m per cell), read from
the header of the binarized `enoch.wrp`; Chernarus has the same grids with 60 m land cells.

## What a tile is

The map is cut into square tiles. Per tile the game needs

- a satellite image `s_XXX_YYY_lco.paa` (colour seen from far away),
- a mask `m_XXX_YYY_lca.paa` (which surface layer shows where),
- a tile material `p_XXX-YYY_<layers>.rvmat` that binds both and lists the surface textures of its layers.

Náves paints the satellite image from imagery (GeoTIFF files, merged where they overlap) where there is any,
and from the class colours of the ground with a light baked hillshade where there is none. The imagery already
holds its own shadows, so it is not shaded again. The mask is never taken from imagery: it always follows the
ground classes.

`XXX` is the tile column from the west, `YYY` the tile row **from the north** (tile 000_000 is the north-west
corner). All three files of one tile exist in `data\layers\` of the world's data folder. Livonia has 32 × 32 = 1024
tiles of each image.

## Numbers measured on Livonia

| Quantity | Value | How |
|---|---|---|
| tile size in the world | 400 m (12 800 m / 32) | tile count |
| image size | 512 × 512 px (`paa2img` on `S_000_000_lco.paa` and `M_000_000_lca.paa`) | observed |
| overlap | 16 px on every side, so 480 px cover the 400 m | `pos.x` of tile 0,0 is 0.03125 = 16 / 512 |
| pixel size | 400 m / 480 px = 0.8333 m | derived |
| `uvTransform.aside` | 0.0023437499 = 1 / (512 px × 0.8333 m) | observed in every tile |
| tile 0,0 `pos` | (0.03125, 30.031248) | observed |
| tile 1,0 `pos` | (-0.90624994, 30.031248) | observed |
| tile 0,1 `pos` | (0.03125, 29.093748) | observed |

## Formulas

With `n` tiles per side, `E = 480 / 512 = 0.9375` (the part of an image that is the tile itself) and
`O = 16 / 512 = 0.03125` (one side's overlap):

- `pos.x(tx) = O − tx · E`
- `pos.y(ty) = O + (n − ty) · E` (tile row `ty` counts from the north)
- `aside = 1 / (512 · px_m)` and `dir = (0, −aside, 0)`, `up = (0, 0, aside)`
- the material's `TexGen3` (satellite) and `TexGen4` (mask) carry the same transform
- `u = pos.x + aside · x` and `v = pos.y − aside · z` with `x` east and `z` north in metres: on the tile's own
  area `u` runs from `O` to `1 − O`, and `v` from `O` (north edge) to `1 − O` (south edge)

Check: `pos.y(0) = 0.03125 + 32 · 0.9375 = 30.03125`, `pos.y(1) = 29.09375`, `pos.x(1) = −0.90625`.

## Relation to the land grid

Livonia's land cells are 50 m, 8 cells per tile and 60 px per cell, with 8 terrain cells per land cell. Náves
uses the same ratios:

- `land_size = terrain_size / 8`, `cell_m = map_size / land_size`
- `tile_m = 8 · cell_m`, `n = land_size / 8` tiles per side
- `px_m = cell_m / 60`; images are always 512 × 512 with 16 px overlap

These ratios are not a matter of taste. The game client takes the land cells that share one satellite texture (the
tile) as the size of its land segments and asks for (segment + 4) × (terrain cells per land cell) heights per
segment edge, which must fit a fixed buffer of 128 heights: Livonia needs (8 + 4) × 8 = 96. A map with 32-cell
tiles and 4 terrain cells per land cell needs 144, overflows that buffer and crashes the client a few seconds after
it enters the world; with 4 terrain cells per land cell the client also renders a terrain level whose texture was
never created and crashes. Both were found with a debugger on the client, see
`docs/research/2026-11-05-reference-terrains.md`.

The tile must also be **256 to 1024 m long**. Only then does the client take the tile as its land segment. With a
shorter tile it picks a segment of several tiles from the view distance (two tiles at a view of 10 km). Such a
segment has more terrain levels than the land cell can hold, and the client reads the texture of a level that it
never created (a null read at `+0xa0`) a few seconds after it enters the world. With 8 land cells per tile and 8
terrain cells per land cell, this means terrain cells of 4 to 16 m. Measured: 3.125, 3.5 and 3.75 m crash, 4 and
6.25 m load (2026-11-14, research note above).

## Mask colours

Each mask pixel selects a layer slot of the tile material. Read from Bohemia's Test_Terrain sample, whose material
names show how many slots a tile uses (`P_000-000_L00` uses one):

| Slots in the tile | Colour that appears | Slot |
|---|---|---|
| 1 | black, alpha 255 (the whole mask) | 0 |
| 2 | red, alpha 255 | 1 |
| 3 | green, alpha 255 | 2 |
| 4 | blue, alpha 255 | 3 |
| 5 or more | colours at alpha 128 | 4 and up (Livonia's masks: alpha 128 selects slot 4 and alpha 0 slot 5, whatever the colour) |

Livonia's masks use the same colours (71 of its masks fitted against their material variants, 3840 land cells without
a violation: alpha 128 is slot 4, alpha 0 is slot 5, the colour of such a pixel is free). Náves writes four slots, and
**which ground class a slot holds is the tile's own choice** (the palette, below):

| Slot | Mask colour | A tile of Livonia |
|---|---|---|
| 0 | black, alpha 255 | grass |
| 1 | red, alpha 255 | rock |
| 2 | green, alpha 255 | forest |
| 3 | blue, alpha 255 | soil |

Slots 2 and 3 are read from Bohemia's Test_Terrain sample; the in-game check of 2026-12-11 (below) drew all four
slots of a tile.

Náves paints slot 0 with the class that has the most mask pixels on the tile, then the slots in descending order; of
two equal shares the class that comes first in `SurfaceClass::ALL` wins. A tile with fewer than four classes leaves
the remaining slots empty (empty stages, as in Livonia's own materials of tiles that use fewer layers). The class of a
slot is the tile's material, not a fixed one: see *Per-tile palettes and the climate worlds* for the in-game check.

The surface of a class is the file the tile material names; the temperate ones are `en_grass1`, `en_stones`,
`en_forest_con`, `en_forest_dec`, `en_soil`, `en_stubble`, `en_flowers1` (meadow), `en_tarmac_old`, and snow and sand
come from the DLC packs (`sakhal_snow`, `nasdara_sand`). The table under *Which climates have which surfaces* lists
them all.

A class that a tile has no slot for is drawn with its nearest class (the fixed table in `naves-export`): meadow,
scrub and orchard with grass, the farmland, the settlement, the water bed, sand and tarmac with soil, snow with rock,
and the two forest floors with each other. A nearest class that is itself not on the tile follows the table again, and
a class that ends nowhere (grass, rock and soil have no nearest class at all) takes slot 0's class. Its mask pixels
take the target's slot, while the satellite image keeps the class's own colour.

**There is no fifth slot.** A fifth layer by alpha does not show in the game. Game check of 2026-11-27 on the
Berchtesgaden example (a car park of 12 600 m² and others, mask pixels written with `(0, 0, 0, 128)` and a tile
material that lists the layer): the client draws the layer of the pixel's *colour* and ignores its alpha. Alpha 0, 64,
128 and 192 with black gave grass, with red rock, with green forest, with blue soil; swapping the tarmac textures for
stones in `Stage11`/`Stage12` changed nothing; the same result came with Livonia's own mask file (`M_000_005_lca.paa`,
whose alpha 128 patches show the layer of their colour) in a tile material of the same shape as Livonia's
(`TerrainX`, slot 4 in `Stage11`/`Stage12`, empty slots as `texture = ""`), with Livonia-style material names
(`p_XXX-YYY_L00_L01_L02_L03_L04_N.rvmat`) and with `UsedTerrainMaterials` (the generated config inherits Livonia's
list anyway). Whether Livonia's own alpha channels work in the game was not checked on Livonia itself; if they do,
what makes them work is not in the mask, the tile material, the material names or the config. Tarmac is therefore a
ground class like any other: it fights for a slot in the tile's palette (nearest: soil). A lot is painted tarmac only
where its own `surface` tag says paved, and a lot that only the roads inside it or a street beside it made paved is
painted soil (`docs/manual/src/ground.md`), so a tile around a small lot usually lists soil there and only a tile that
a large paved lot fills lists tarmac.

## Mixed mask pixels

**The client does not blend layers by the mask's weights: each point shows one layer, the one with the largest
share.** A gradient in the mask gives a hard edge where the shares cross; a soft edge needs a dither.

Game check of 2026-12-12 (soft-edges Task 0) on the Berchtesgaden example at terrain size 2048 (32 m land cells,
`px_m` 0.533 m), on a flat meadow at map (4660, 6280) to (4894, 6304), tiles 18/7 and 19/7. Slot 0 of both tiles is
meadow (`en_flowers1`, tall grass clutter with flowers), slots 1 and 2 soil (`en_soil`), slot 3 grass (`en_grass1`).
A scratch build hook replaced the mask pixels of eight 24 m patches, 30 m apart, before they became PAAs (DXT5, as
every Náves mask); `tools/ingame-check` photographed each at eye height from 6, 30 and 60 m and from above, at noon in
clear weather. The shots are not in the repo (they hold the game's textures); they were in
`/var/tmp/naves-gc/masklook2/`.

| Pattern | Mask pixels | What the game drew |
|---|---|---|
| pure slots | 6 m strips of black, red, green, blue | the four layers, each with its clutter, hard edges |
| 50/50 | `(128, 0, 0)` everywhere | not seen: a road runs over this patch |
| ramp | red from 0 to 255 across 20 m | meadow up to the middle, then soil, a **hard line** where red passes 50 %: no fade of the texture, the clutter stops at the same line |
| a third each | `(85, 85, 0)` | meadow only, the same as the plain surroundings |
| two-class dither, white noise | each pixel black or red, south half 50 %, north half a 0 to 100 % ramp | a ragged mix: clumps of meadow and of soil of about 1 to 3 m, more soil to the east of the ramp half; reads as a natural transition |
| two-class dither, 4×4 Bayer | the same shares with a Bayer threshold | at 50 % **blocks of several metres** in a grid, not a fine checker; the ramp half steps in straight-edged blocks |
| three-class dither, white noise | black, red, green | mostly soil (two of the three slots are soil here) with scattered meadow tufts |
| three-class dither, Bayer | black, red, green | the same mix, more regular |

The clutter follows the layer the point shows: grass and flowers grow exactly where the meadow layer is drawn, so a
dither also dithers the clutter (tufts in the soil, bare spots in the meadow). From 30 m the dithered patches still
show their clumps; from 60 m at eye height nothing of any pattern can be told apart behind the clutter, and from above
a dithered patch reads as a lighter area with a soft outline, a ramp as a hard-edged rectangle.

What this means for a soft edge between two ground classes:

- a **gradient** (weights summing to 255) gives the same hard edge as no soft edge at all, at the middle of the band;
- a **dither** gives a band in which both layers and their clutter interleave. White noise (a hash of the global
  pixel, so the build stays reproducible and neighbouring tiles agree in their overlap) looks natural; a 4×4 Bayer
  matrix shows a regular block grid.

The engine seems to read the mask coarser than one pixel (the Bayer blocks are larger than its 2.1 m period); the
grain of a dither is therefore about 1 to 3 m whatever the pixel size. Not measured further.

### How Náves writes a soft edge

The soft band between two ground classes (`[ground] edge_m`, 8 m by default) is a dither of the mask, as the checks
above found. Every pixel of a tile is written in this order:

1. The pixel's integer **global mask coordinate** (column from the west, row from the north; negative in the overlap
   margin) gives its map position. Everything below derives from that coordinate and never from a tile-local index, so
   two tiles that overlap write the same pixel the same way.
2. The cell of the surface grid under the pixel holds an edge width in steps of 0.125 m (`u8`, 0 is hard). With 0,
   or when the nearest cell of another class is further away than the band can reach (a chamfer distance pre-pass
   over the grid decides that without sampling), the pixel is its cell's class. Only the width of **this** cell
   counts: a cell with 0 is hard on its own side, while a neighbouring cell with a soft width still samples the hard
   cell's class and dithers toward it (so an area painted with `edge_m = 0` is hard inside and soft outside).
3. Otherwise the ground is sampled at 24 points of a golden-angle spiral in a disc of half the edge width. The disc's
   centre wanders by up to a quarter of the edge width with a smooth hashed noise field (a lattice of 8 pixels, linearly
   interpolated), so the band does not follow the cell staircase. A sample counts `(1 - r)^2` of its radius `r`. The
   shares per class (in `SurfaceClass::ALL` order; below 1/255 they are dropped) are the pixel's mix.
4. The mix is **dithered with white noise**: a hash (SplitMix64) of the global column and row gives a threshold in
   0..1, and the first class in `SurfaceClass::ALL` order whose cumulative share exceeds it is the pixel's class.
   A white-noise threshold, not a Bayer matrix, because the game check showed blocks of several metres for Bayer.
5. The class goes through the tile's palette: its own slot, or the slot of the class it is merged into. A class the
   tile does not know at all (a band pixel at the tile's edge that samples a neighbour tile's class) takes the slot
   of its nearest class in the palette. So a band never crosses a seam between palettes: both sides of it are written
   from their own palette.

The satellite image of a band pixel without imagery is the mean of the class colours weighted by their shares. Paths
and road beds set the edge of their cells to 0 after the ground is painted, so they keep a hard border. A class that
ground edits painted on at least 16 m² of a tile is ranked before the others for the tile's four slots (most edited
pixels first, then pixel count), so an edited patch gets a slot instead of being merged into its nearest class.

## Where grass ends

Where neither land-cover nor OSM data says anything, Náves makes ground rock on slopes above 35° and above a real altitude of 2100 m (map
height divided by `scale.height`). The limit is measured: ESA WorldCover 2021 (10 m) against Copernicus GLO-30 on the
Berchtesgaden example area gives trees on 31 % of the ground at 1700 to 1900 m and 2.5 % at 1900 to 2100 m; bare
ground on 27 % at 1900 to 2100 m, 58 % at 2100 to 2300 m and 87 % at 2300 to 2500 m. The limit fits the Alps; other
regions differ.

The limit is a setting now: `[ground] grass_line_m` (2100 m by default, the limit these figures fit) and
`[ground] snow_line_m`, which the climate gives while a project leaves it out (2900 m temperate, 1200 m cold, 4500 m
dry). Ground above the snow line is snow, whatever its slope.

## PAA tags

Livonia's satellite images carry the PAA tags `AVGC` (average colour, stored blue, green, red, alpha; `25 44 3f ff`
on `S_010_010_lco.paa`) and `MAXC` (`ff ff ff ff`) before `OFFS`; its masks also carry `FLAG` = 1. armake2's
`img2paa` writes only `OFFS`. Náves adds them after the conversion (`naves_formats::paa`), with the average colour of
the source image.

The game draws a tile in its `AVGC` colour until it can read the image, and in dark red without the tag. So when
tiles show flat colours with straight edges along the tile grid, their images do not load. A diagnostic that finds
this quickly: label every satellite tile and set a marker colour in `AVGC`.

armake2 appends one byte to every LZO-compressed mipmap (512 and 256 px), after the stream's end marker `11 00 00`.
The game cannot read such a mipmap, and neither can armake2's own `paa2img`; the raw smaller mipmaps still work, so
only far tiles show their image. Náves removes the byte after the conversion. dayzmake 2.0.0's `img2paa`
(checked 2026-11-15) no longer writes it, and still writes only `OFFS`; the removal then finds nothing to do.

## Tile material (`.rvmat`)

Livonia's tile materials have `PixelShaderID = "TerrainX"`, `VertexShaderID = "Terrain"` and

- `Stage0` = satellite image (`texGen = 3`), `Stage1` = mask (`texGen = 4`),
- `Stage2` = the placeholder `#(rgb,1,1,1)color(0.5,0.5,0.5,1,cdt)` (`texGen = 0`),
- `Stage3 … Stage14` = six layers as pairs: the layer's `_nopx` texture (`texGen = 1`), then its `_ca` texture
  (`texGen = 2`); an unused layer has `texture = ""` (Náves writes the four slots of the tile's palette and leaves the
  other two empty; a tile with fewer than four classes leaves its spare slots empty too),
- `TexGen0` identity, `TexGen1` and `TexGen2` scale the surface textures by 10.

The file name lists the layer ids of the six slots (`P_000-000_L00_L01_L02_L10_L09_L04.rvmat`; `N` = unused slot).
Náves names its materials with the plain tile address (`p_XXX-YYY.rvmat`); the name has no meaning for the game
as long as the 8WVR's material list points at the file.

## Per-tile palettes and the climate worlds

Checked in the game on 2026-12-11 (DayZ 1.30, client and server of the install, a synthetic 1 km project, no imagery):
whether the four layer slots of a tile may name **different** surfaces from tile to tile, how the seam between two
palettes looks, and that surfaces of `surfaces_bliss`, `surfaces_sakhal` and `surfaces_nasdara` work in one world.

### What was built

A 1024 m map (`terrain_size` 256, `land_size` 32): 16 tiles of 256 m. The generator was patched on a scratch branch
(not committed) so that a tile's material takes its four slots from the tile **column**: even columns `en_grass1`,
`en_stones`, `en_forest_con`, `en_soil`; odd columns `sakhal_snow`, `en_stones`, `nasdara_sand`, `en_grass2`. A
synthetic WorldCover file gave four bands across the whole map (bare ground, cropland, tree cover, and a 40 m band of
grassland on top of them), so that every tile of row 2 uses all four slots and a strip of grass runs across the seam at
x = 256 m, where tile column 0 meets column 1. The world's `CfgPatches` lists `DZ_Surfaces_Sakhal` and
`DZ_Surfaces_Nasdara` next to `DZ_Surfaces_Bliss` in `requiredAddons`.

### Result: per-tile palettes work

The client draws every tile with its own four surfaces. The seam at x = 256 m is a **hard, straight line**: grass with
its clutter on one side, bare snow on the other, no blending band, no gap, no dark edge, nothing stretched. Where both
palettes name the same surface (`en_stones` in slot 1) the seam is invisible — the pebble texture runs through
uninterrupted. The client logged no missing material or texture.

The palette seam shows only where the detail textures show, that is within `noDetailDist` (65 m, as on Livonia).
Further out the game draws the tile's satellite image, which Náves paints from the class colours, so a palette seam is
invisible from a distance and hard up close.

The materials of a tile need **not** be in the world's `UsedTerrainMaterials`: the world inherits Livonia's list, which
holds only the `surfaces_bliss` materials, and the Sakhal and Nasdara surfaces drew anyway.

Clutter follows the **surface**, not the tile: `CfgSurfaces.<name>.character` names a group of `CfgSurfaceCharacters`,
and the game places that group's models wherever the surface shows. `sakhal_snow` (`character = "empty"`) and
`nasdara_sand` (`character = "Empty"`) have no clutter; `en_grass1`, `en_grass2`, `en_soil` and `en_forest_con` have
theirs, so a tile of snow next to a tile of grass shows the grass tufts and ferns ending in a straight line at the seam.

### The surface packs

| Addon (`CfgPatches`) | PBO | PBO prefix | `requiredAddons` |
|---|---|---|---|
| `DZ_Surfaces_Bliss` | `Addons/surfaces_bliss.pbo` | `DZ\surfaces_bliss` | `DZ_Surfaces` |
| `DZ_Surfaces_Sakhal` | `sakhal/Addons/surfaces_sakhal.pbo` | `DZ\surfaces_sakhal` | `DZ_Surfaces` |
| `DZ_Surfaces_Nasdara` | `nasdara/addons/surfaces_nasdara.pbo` | `DZ\surfaces_takistan` | `DZ_Surfaces`, `DZ_Worlds_Nasdara` |

The Nasdara pack's prefix is `DZ\surfaces_takistan`, not `DZ\surfaces_nasdara`: its textures are at
`dz\surfaces_takistan\data\terrain\...`. `DZ_Worlds_Nasdara` exists only inside `nasdara/addons/worlds_nasdara.ebo`,
which cannot be read (see below); requiring it did not stop the world from loading.

**The DLC folders load by themselves.** The client was started with `-mod=@naves_seamspike;@NavesCam` only, and still
loaded the Sakhal and Nasdara configs — its RPT shows `walkErc_sakhal_snow_*` and `walkProne_nasdara_*` sound sets being
loaded — and their surfaces rendered. Neither `sakhal/` nor `nasdara/` needs an entry in `-mod=`.

The `dayzmake` config index does **not** see these packs: `dayzmake api config CfgPatches` on the install lists the
addons of `Addons/` only and none of the DLC folders. The names above were read from the PBOs
(`dayzmake cat <pbo> config.bin | dayzmake derapify`).

### Which climates have which surfaces

Every file below is `<prefix>\data\terrain\<name>_nopx.paa` and `..._ca.paa`; a tile material names both.

| Climate | Ground | Surfaces | `_nopx` | `_ca` |
|---|---|---|---|---|
| temperate | grass | `en_grass1`, `en_grass2` | yes | yes |
| temperate | meadow (flowers) | `en_flowers1`, `en_flowers2`, `en_flowers3` | **no** | yes |
| temperate | rock | `en_stones` | yes | yes |
| temperate | forest floor | `en_forest_con`, `en_forest_dec` | yes | yes |
| temperate | farmland | `en_stubble` | yes | yes |
| temperate | soil | `en_soil` | yes | yes |
| cold | grass | `sakhal_grass_brown`, `sakhal_grass_green` | yes | yes |
| cold | rock, gravel | `sakhal_gravel` | yes | yes |
| cold | forest floor | `sakhal_forest_spruce`, `sakhal_forest_birch` | yes | yes |
| cold | snow | `sakhal_snow`, `sakhal_snow_forest` | yes | yes |
| dry | grass | `nasdara_grass_dry` | yes | yes |
| dry | rock, gravel | `nasdara_desert_gravel`, `nasdara_stony` | yes | yes |
| dry | forest floor | `nasdara_forest_pine` | yes | yes |
| dry | sand | `nasdara_sand`, `nasdara_sand_windswept`, `nasdara_desert` | yes | yes |

Also present, not in the climate table: `en_deforested` (**no `_nopx`**), `en_tarmac_old`, `sakhal_beach`,
`sakhal_concrete`, `sakhal_ice_lake`, `sakhal_ice_sea`, `sakhal_volcanic_red`, `sakhal_volcanic_yellow`,
`nasdara_asphalt*`, `nasdara_grass_green`, `nasdara_grass_flowers1/2/3` (**no `_nopx`**), `nasdara_lake`,
`nasdara_mud`, `nasdara_oil`, `nasdara_soil`.

**Surfaces without a `_nopx` file**: `en_flowers1`, `en_flowers2`, `en_flowers3`, `en_deforested`,
`nasdara_grass_flowers1`, `nasdara_grass_flowers2`, `nasdara_grass_flowers3`. Their own surface material borrows the
normal map of a grass (`dz\surfaces_bliss\data\terrain\en_grass1_nopx.paa` for the bliss ones,
`dz\surfaces_takistan\data\terrain\nasdara_grass_green_nopx.paa` for the Nasdara ones). A tile material that names such
a surface has to borrow that `_nopx` too, or leave the layer's `_nopx` stage empty; what the engine draws then was not
checked.

### The world classes of cold and dry

| Climate | `CfgWorlds` class | Where it is | Class body |
|---|---|---|---|
| cold | `Sakhal` | `Addons/sounds_hpp.pbo` patches `class Sakhal: CAWorld` | `sakhal/Addons/worlds_sakhal.ebo` |
| dry | `Nasdara` | `nasdara/addons/sounds_nasdara.pbo` and `nasdara/addons/surfaces_nasdara.pbo` patch `class Nasdara: CAWorld` | `nasdara/addons/worlds_nasdara.ebo` |

Both are `CfgWorlds` classes inheriting `CAWorld`, like `Enoch`. The addon that defines them (`requiredAddons`) is
`DZ_Worlds_Nasdara` for Nasdara — `surfaces_nasdara.pbo` requires it — and `DZ_Worlds_Sakhal` for Sakhal, the name
`worlds_sakhal_ce.pbo`, `worlds_sakhal_data.pbo` and `worlds_sakhal_nav.pbo` carry next to their own
(`DZ_Worlds_Sakhal_CE` and so on); both live in the obfuscated `worlds_*.ebo` and cannot be read directly. What a world class carries can be read off `Enoch`
(`Addons/worlds_enoch.pbo`): `worldName`, `ceFiles`, `class Weather` (`Overcast` → `Weather1` … `Weather12`, each with
`overcast`, `sky`, `skyR`, `cloud`, `farCloud`, `horizon`, `godrayStrength`, …), `class OutsideTerrain`, `class Grid`,
`class Navmesh`, the ocean materials (`oceanMaterial`, `hasOcean`), `class UsedTerrainMaterials`,
`latitude`/`longitude` and `clutterGrid`/`clutterDist`. Inheriting `Sakhal` or `Nasdara` brings that class's own copy
of the list: its sky, cloud and horizon set, its ocean material, its material list. Their bodies are inside the
`worlds_*.ebo` pack, which is obfuscated — no readable config, `dayzmake` cannot open it — so the member lists cannot
be quoted from the install. Observable are the class names and the CE folder the class points at:
`DZ\worlds\sakhal\ce` (`sakhal/Addons/worlds_sakhal_ce.pbo`) and `DZ\worlds\nasdara\ce`
(`nasdara/addons/worlds_nasdara_ce.pbo`).

**Inheriting a world class brings no climate behaviour.** Neither the temperature, nor the lighting, nor the snowfall
limits, nor the sandstorm are in the world class. They are the mission's world data, which
`MissionBase.InitialiseWorldData()` (`dta/scripts.pbo`, `scripts\5_Mission\mission\missionBase.c`) picks by the
lowercased world name — `ChernarusPlusData`, `EnochData`, `SakhalData` or `NasdaraData` from
`scripts\4_World\Classes\Worlds\`, each with its temperatures (`m_MinTemps`/`m_MaxTemps`), sunrise, sunset and its
`SetupWeatherSettings`/`WeatherOnBeforeChange` — and every name it does not know falls to `ChernarusPlusData`. A
world of our own is such a name, so it needs a script of its own (`modded class MissionBase` in the mod's
`scripts/5_Mission`) to get its climate; the mod does that since 2026-12. What a server admin's `cfggameplay.json`
holds are the same entries, and the game reads it only with `enableCfgGameplayFile = 1` in `serverDZ.cfg`:

| `WorldsData` entry | Livonia | Sakhal | Nasdara |
|---|---|---|---|
| `environmentMinTemps`, coldest / warmest month | -7.4 / 20.4 °C | -10 / 10 °C | 3.4 / 14.4 °C |
| `environmentMaxTemps`, coldest / warmest month | -2.5 / 25 °C | -5 / 17 °C | 17.4 / 38.4 °C |
| `lightingConfig` | 0 | 2 | 3 |
| only here | `wetnessWeightModifiers` | `playerRestrictedAreaFiles` | `bunkerBroadcastEnabled`, `SandstormData`, `ExternalLockData` |

The DayZ Server install carries one such file per world in
`mpmissions/dayzOffline.{enoch,sakhal,nasdara,chernarusplus}/`; a build copies the template it was started from, so a
map built from the default template gets Livonia's temperatures whatever its world class. A cold or dry map needs its
climate's `cfggameplay.json` (or hand-edited values) as well.

`cfgweather.xml` sits in the same CE folder, but all three worlds carry `<weather reset="0" enable="0">`, so it does not
decide the weather: the overcast, fog, rain and snowfall phenomena come from the world's `class Weather` stages and from
what the mission sets at run time (`Weather.SetSnowfall`, `SetSnowfallThresholds`). Where Sakhal's snowfall limits
(`snowfall` → `thresholds min="0.3" max="1.0"`) are applied in practice was not traced.
