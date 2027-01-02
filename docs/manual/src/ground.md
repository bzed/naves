<!--
SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>

SPDX-License-Identifier: AGPL-3.0-or-later
-->

# Ground

Every cell of the map has one ground class: grass, rock, snow, a meadow, a forest floor and so on. The class decides
what the terrain looks like from close up (the ground material, and with it the grass tufts and plants the game draws)
and what colour the cell has on the satellite image where there is no imagery. This page says where each class comes
from and in what order the sources are asked.

## The order of the sources

The first source that has an answer decides a cell:

1. **Water beds**: the lakes and reservoirs of OpenStreetMap (`natural=water`, `landuse=reservoir`). Where
   the water is built, all ground that water stands over (rivers, streams, lakes) is rock instead, because no plants
   grow on that material; what you paint there wins.
2. **Paved lots**: a car park or a camp site with a paved surface, and a pedestrian area or a paved square, which are
   paved places.
3. **OpenStreetMap ground areas**: everything else OpenStreetMap draws — meadows, grass, scrub, farmland, orchards,
   forests, snow and ice, sand and beaches, rock faces, and settlements. Where areas overlap, the **smallest** one
   decides: a scrub patch drawn inside a forest, a park drawn inside a village, or a forest inside a training area is
   the more specific drawing. Two areas of the same size are decided in the order they were read in (ways, then
   relations, each by number), so a build is the same every time.
4. **The land cover** ([ESA WorldCover](https://esa-worldcover.org/)): 10 m pixels of tree cover, grassland,
   cropland and so on, for everything OpenStreetMap does not draw. One exception: a cell the land cover calls **bare
   ground**, **grassland** or **moss and lichen** and that lies **above the snow line** is snow, because the land cover
   is a summer classification and calls the bare summit of a mountain bare ground at every altitude. Every other land
   cover class keeps its class above the line: tree cover stays a forest floor, shrubland, cropland, built-up land,
   water and wetland stay what they are.
5. **Height and slope**: snow above the snow line, bare rock on slopes above 35° and above the grass line, grass
   everywhere else. This is what a map looks like when neither source has data for a cell.

**OpenStreetMap wins over the land cover.** A drawn meadow is a statement about that field; WorldCover is a classifier
that guesses from a satellite image. This decides the ground class of a cell only: the outline of a forest that
vegetation fills still comes from WorldCover (the design's section 5.3), and that stage is described in [Vegetation](vegetation.md). OpenStreetMap is
decided before the land cover, and the snow line reaches only its rock: a ridge drawn as `natural=bare_rock`,
`natural=scree` or `natural=shingle` above the line is snow, a meadow drawn above the line stays a meadow.

## The classes

| Class | Comes from |
|---|---|
| water bed | OpenStreetMap `natural=water`, `landuse=reservoir`; WorldCover water |
| tarmac | a lot whose own OpenStreetMap `surface` tag says paved (a car park, camp site or rest area), a pedestrian area or a paved square, and a footpath whose own `surface` tag says paved where it runs over a settlement |
| snow | OpenStreetMap `natural=glacier`; WorldCover snow and ice; OpenStreetMap rock areas and WorldCover bare ground, grassland and moss above the snow line; ground above the snow line that no source covers |
| sand | OpenStreetMap `natural=sand`, `beach`, `desert`; WorldCover bare ground in a `dry` climate |
| rock | OpenStreetMap `natural=bare_rock`, `scree`, `shingle`, `landuse=quarry`; WorldCover bare ground and moss outside a `dry` climate; a slope above 35° or ground above the grass line |
| meadow | OpenStreetMap `landuse=meadow`, `natural=grassland`, `landuse=village_green` |
| grass | OpenStreetMap `landuse=grass`, `leisure=park`, `garden`, `pitch`, `golf_course`, `landuse=cemetery`, `recreation_ground`, `allotments`, `natural=heath`, `fell`; WorldCover grassland and wetland |
| scrub | OpenStreetMap `natural=scrub`; WorldCover shrubland |
| farmland | OpenStreetMap `landuse=farmland`; WorldCover cropland |
| orchard | OpenStreetMap `landuse=orchard`, `vineyard` |
| forest floor (conifer) | OpenStreetMap `landuse=forest` and `natural=wood` without a broad-leaved `leaf_type`; WorldCover tree cover and mangroves |
| forest floor (deciduous) | OpenStreetMap forest and wood with `leaf_type=broadleaved` (or the old `wood=deciduous`) |
| settlement | OpenStreetMap `landuse=residential`, `retail`, `commercial`, `industrial`, `farmyard`, `military`; WorldCover built-up land. It is drawn as soil: the buildings come from the game's models and put no surface of their own on the ground, with the [building stage](buildings.md) on and off |
| grass (fallback) | ground below the grass line that no source covers |

A footpath, cycleway or another painted line whose own `surface` tag says paved (`asphalt`, `paved`, `concrete`,
paving stones, sett, cobblestone and their variants) is painted with **tarmac** where it runs over a **settlement** (a
village, a town, a farmyard or an industrial area) or over ground that is paved already, such as a paved square or
another paved path it crosses. A path of earth that crosses it does not cut it. So the pavement of a town stays paving instead of turning
into brown earth. Anywhere else it is painted as before, in brown earth: a paved path across a field is still a trace
on the ground, not a road. A path that only touches a settlement with part of its line changes the ground where it
lies on it, cell by cell. `roads.paved_path_m` in `build/report.json` counts the metres of a paved footpath painted
this way and `roads.paved_path_earth_m` those that stay earth because the ground under them is no settlement.

A lot is painted tarmac only where **its own** `surface` tag says paved, or where it is a paved place by what it is: a
pedestrian area and a square that passed as paved ground. Where only the roads inside it, the access
road it keeps or a street beside it made the lot paved, it is painted **soil**: those tags describe the road, not the
lot, and a gravel car park beside an asphalt street is the usual case. A lot that no road serves is grass, and so is a
pedestrian area whose own tag says `surface=grass`.

## Slots on a tile

A terrain tile has four layer slots (black, red, green and blue in its mask), so it shows at most four ground
materials. **Every tile picks its own four**: the classes with the most pixels on that tile, the largest share in slot
0, then the others in descending order. Two classes with the same share are decided by the class order of the code
(`SurfaceClass::ALL`: grass, rock, the conifer floor, soil, tarmac, meadow, scrub, farmland, orchard, the deciduous
floor, settlement, water bed, snow, sand) — the one that comes first there keeps its slot. The tile's material lists
those four and leaves the spare slots empty, so a tile with two classes names two materials and a tile with five names
four.

A class that a tile has no slot for is drawn with its nearest class: a meadow, scrub and an orchard with grass, snow
with rock, the deciduous floor with the conifer floor, and sand, farmland, the settlement, tarmac and the water bed
with soil. A nearest class that is itself not on the tile follows the same table once more, and a class that ends
nowhere — grass, rock and soil have no nearest class at all — is drawn with the class of slot 0. The affected pixels
take that class's slot in the mask and keep their own colour on the satellite image. On most tiles four or fewer
classes occur, so merging is the exception.

Tarmac from a lot or from a paved footpath competes like every other class: it takes one of the tile's four slots by
its share of the tile and is drawn with soil where it does not make the four. A car park is usually a small part of a
400 m tile, so a paved lot shows as soil; a lot that fills a good share of its tile gets the tarmac material. The same
holds for a paved footpath: on a tile whose four classes are taken it is drawn as soil, and `ground.merged` in
`build/report.json` counts the tarmac that a tile could not show (the `ground_class_merged` entry, with `class`
`tarmac` and its `share` of the map's mask pixels).

The seam between two tiles of different palettes is a hard, straight line; where both name the same surface the seam
is invisible. Grass tufts and other clutter follow the surface, so they end at the seam where the surfaces differ.

## Materials per climate

The climate (`climate` at the top of `naves.toml`) picks the world class the map inherits and, with it, which game
surfaces the ground classes are drawn with. What the game plants on a surface comes with it: snow and sand have no
clutter, grass and the forest floors have theirs.

| Class | `temperate` | `cold` | `dry` |
|---|---|---|---|
| grass | `en_grass1` | `sakhal_grass_green` | `nasdara_grass_dry` |
| meadow | `en_flowers1` (with the grass normal map) | `sakhal_grass_brown` | `nasdara_grass_dry` |
| rock | `en_stones` | `sakhal_gravel` | `nasdara_stony` |
| forest floor (conifer) | `en_forest_con` | `sakhal_forest_spruce` | `nasdara_forest_pine` |
| forest floor (deciduous) | `en_forest_dec` | `sakhal_forest_birch` | `nasdara_forest_pine` |
| soil, settlement, water bed | `en_soil` | `en_soil` | `nasdara_soil` |
| farmland | `en_stubble` | `en_soil` | `nasdara_soil` |
| scrub, orchard | `en_grass1` | `sakhal_grass_green` | `nasdara_grass_dry` |
| tarmac | `en_tarmac_old` | `en_tarmac_old` | `en_tarmac_old` |
| snow | `sakhal_snow` | `sakhal_snow` | `sakhal_snow` |
| sand | `nasdara_sand` | `nasdara_sand` | `nasdara_sand` |

The `en_*` surfaces are in the Livonia pack (`surfaces_bliss`) that ships with the game, and tarmac is Livonia's
worn `en_tarmac_old` because the game's `en_tarmac` has no texture files. **Snow and sand come from the DLC packs**: a
cold map needs the **Sakhal** surfaces (they hold the snow) and every map that shows sand needs the **Nasdara** ones.

Where a pack is missing, the classes it would draw are drawn with a texture that is installed: the Livonia material of
the class, and where that one is a DLC surface too — snow and sand are the surfaces of every climate, not only of the
cold and the dry one — the material of the class's nearest class in the table further up, so **snow is drawn as rock**
(`en_stones`) and **sand as soil** (`en_soil`). No tile names a texture of a pack the install lacks, and the world does
not require a surface addon that is not there. The build warns `ground_material_missing` once per pack that a
class of the map needs, naming every class of that pack the map uses and the surface it was drawn with
instead; a pack that no tile of the map names is not mentioned.

The world class of the climate (`Enoch`, `Sakhal`, `Nasdara`) brings the sky, the weather stages, the ocean and the
terrain materials **by reference**, but not the values: the temperatures of the coldest and the warmest month,
sunrise and sunset, the snowfall of Sakhal and the sandstorm of Nasdara are the map's world data. The game picks that
data by the world's name and gives a name it does not know Chernarus' weather, temperatures and music
(`MissionBase.InitialiseWorldData` in the game's own scripts), so the mod ships a small mission script
(`scripts/5_Mission/naves_climate.c`) that gives this map the world data of its climate. Nothing has to be set for
it: the map is cold or dry as soon as the mod is loaded. The script takes the climate's world data without the
player restricted areas of the vanilla map (Sakhal's names a warhead storage this map does not have, and the game
would log an error at every mission start).

A server admin can still override the map's temperatures and its lighting in the mission's `cfggameplay.json`, but
the game reads that file only with `enableCfgGameplayFile = 1` in `serverDZ.cfg`, and Náves neither writes nor needs
it.

## What players need

A map that names snow anywhere needs the **Sakhal** surfaces on every player's client: `sakhal_snow` is the only snow
surface the game has, so a glacier gives a temperate map that requirement just as a cold map meets it everywhere, and
the world's `requiredAddons` lists `DZ_Surfaces_Sakhal` as soon as one tile names it. A map that names sand needs
**Nasdara** (`DZ_Surfaces_Nasdara`) the same way. On top of that a cold map inherits the world class `Sakhal` and a dry
one `Nasdara` (`DZ_Worlds_Sakhal`, `DZ_Worlds_Nasdara`): without that pack the client does not know the class and the
world does not load at all ([Troubleshooting](troubleshooting.md#ground) has the warning the build gives then).

Rocks, beetle traps, anthills and some plants come from the archives of Livonia (`*_bliss.pbo`). They lie in the `Addons`
folder of the base game, so players need no DLC for them.

The DLC data folders come with the game and are installed in every player's install, whether the account owns the DLC
or not. Whether a player whose account does not own **Frostline** (the DLC that brings Sakhal) or the **Nasdara** DLC
can join a server of such a map is **not verified**; nothing in Náves changes the answer, and a map for such players is
one with `climate = "temperate"`, no sand and no glacier.

## Ground under the vegetation

Two rules of the vegetation stage change the ground, before the lots, the paths, your own ground edits and the road
beds are painted over it, so those still win:

- **Earthwork ground.** Where the build moved the terrain by half a metre or more (a road cut or fill, an embankment,
  the pad of a placed model), the ground is **rock** where the finished slope is steeper than 35 degrees and **grass**
  where it is flatter and the ground was open (grass, meadow, farmland, orchard or settlement ground). Other classes,
  tarmac and water beds stay as they are. Cells you edited by hand are never touched.
- **The forest floor.** A cell that is forest gets the deciduous or the conifer forest floor, decided in this order:
  the `leaf_type` of the OpenStreetMap forest area, if it has one; the conifer floor in a dense conifer stand near the
  tree line; else the trees of the stand at the cell (see *Stands and crowns* in the Vegetation chapter): the shares of
  the stand's species are added up per leaf type, which is taken from the tag file, and the larger side decides, so a
  spruce monoculture stands on needles even where the altitude band is mostly broad-leaved. Where the two sides are
  equal or no species has one leaf type, and where a `[[fill]]` of `forest` replaces the default forest, the deciduous
  floor is used where the altitude band of the cell has a `broadleaved` share of 0.5 or more, else the conifer floor. A
  species the tags list but your install has no model for still counts for the floor. A cluster of trees too small to
  be a forest (under 0.1 ha real) is grass, not forest floor.

## Soft edges

Where one ground class ends and the next begins, the game would show a straight line. Náves softens it: the two
classes mix over a band, so a forest floor fades into the meadow beside it and snow breaks up into the rock below it.

**How wide:** `[ground] edge_m` (8 m by default, 0 to 32) is the width of the band in metres of the map. 0 is a hard
edge. Widths are kept in steps of 0.125 m, so the largest is 31.875 m and `edge_m = 32` is that.

**What the band looks like:** the game draws one ground layer at each point and does not blend two. Náves therefore
mixes the classes pixel by pixel: in the band every pixel of the terrain mask is one of the two classes, chosen by a
fixed noise pattern, with more of the far class the further the pixel is from the edge. In the game that reads as
clumps of one class in the other, about 1 to 3 m across, and the grass tufts and plants follow the layer, so they
thin out across the band. The edge itself wanders a little along its length instead of following the cells. The pattern
depends only on the position on the map, so a build is the same every time and two neighbouring tiles agree. Without
imagery the satellite image blends the colours of the two classes in the band; with imagery it is the photograph, as
before.

**Which cell's width counts:** the band of a pixel has the width of the cell under that pixel, not of the cell on the
other side of the border. Where two classes meet with different widths, each side is dithered with its own width: a
cell with width 0 is hard and shows only its own class, while a neighbouring cell with a soft width still mixes in the
class of the hard one.

**What stays hard:**

- **Paths and road beds.** Cells that a path or a road covers have an edge of 0 whatever `edge_m` says, so the ground
  beside a road fades into the grass but the road keeps its straight edge. Lots keep the edge of the setting.
- **Seams between tile palettes.** Every tile has its own four slots (see [Slots on a tile](#slots-on-a-tile)), and
  the seam between two tiles is a straight line where their palettes differ. A soft edge does not cross it.
- **Classes without a slot.** A class that a tile has no slot for is drawn with its nearest class, in the band as
  anywhere else. If both classes of a band end up in the same slot, the band is invisible on that tile.

**Ground edits** (`edits/ground.toml`, see [Project file](project-file.md#editsgroundtoml)) set the class and the edge
width of the cells they paint, each stroke or area with `class`, `edge_m` or both; a field that is left out keeps what
the cell has. `class = "auto"` puts back the class the map had before the edits. `edge_m = "auto"` puts back the
project width `[ground] edge_m`, not the width the cell had before: a path cell stays soft after the eraser, and
a class edit without `edge_m` over a path keeps the path's hard edge. An area painted with `edge_m = 0` is hard on its
own side only: the cells around it keep their width and still dither toward it (see *Which cell's width counts*). A class that edits painted on at least 16
square metres of a tile takes a slot of that tile before the other classes, the one with the most edited pixels first,
so a hand-painted patch is not merged away as a rare class. If more than four classes of a tile qualify, the ones that
do not fit are drawn with their nearest class.

The rock under the water comes right after them, also from 16 square metres on: merged into
another class it would have that class's plants, and they would stand in the water.

## Settings

Two altitudes shape the ground: `[ground] grass_line_m` (2100 m by default, above which bare ground takes over from
grass, where neither source says anything) and `[ground] snow_line_m` (the climate's line unless the project sets one:
2900 m in a temperate climate, 1200 m in a cold one and 4500 m in a dry one). Both are real metres and are multiplied
by `scale.height` like every other height; see [Project file](project-file.md). The climate itself is `climate` at the
top of `naves.toml`.

`[ground] edge_m` (8 m by default, 0 to 32) is the width of the soft band between two ground classes; see
[Soft edges](#soft-edges).

The snow line also reaches into the land cover: where the land cover calls a cell bare ground, grassland or moss and
the cell's real altitude is above the line, the cell is snow. That is how snow reaches a summit that no OpenStreetMap
area covers, whose rock a summer classification calls bare ground. An OpenStreetMap rock area above the line
(`natural=bare_rock`, `natural=scree`, `natural=shingle`) is snow too; every other OpenStreetMap area keeps its class.
