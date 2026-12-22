<!--
SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>

SPDX-License-Identifier: AGPL-3.0-or-later
-->

# Náves: ground, climate, forests, hedges and single trees

Date: 2026-11-28. Status: draft for approval. Third of three designs agreed on 2026-11-28; needs
`2026-11-28-osm-store-design.md` (the OSM copy and the feature table) and comes after
`2026-11-28-rail-and-water-design.md` (vegetation keeps clear of tracks and water beds). Extends
`2026-11-04-naves-design.md` sections 5.2 (presets), 5.3 (stages 6 and 8) and the land-cover plan
(`2026-11-06-naves-land-cover.md`); where this document and those disagree, this one wins. Figures are the
Berchtesgaden example, OSM counted on 2026-11-28 (areas once; the counts are approximate), models and ground materials
from the local DayZ 1.30 install read with `dayzmake inspect`.

## 1. Intent

Forest today is only coloured ground; the land-cover plan named trees as "the natural next step". This design adds the
objects that make land look like land: **forests, scrub, hedges, tree rows and single trees**, chosen by forest type
and altitude from DayZ's tree models. It also fixes the **ground** first, because trees stand on it and the grass the
game draws comes from it.

Maintainer's decisions (2026-11-28):

- **Grass/woods generated automatically.** "Check OSM for data about the forest (mixed, needle/leave trees), check the
  height. Match DayZ models to height levels and create a randomized forest. Also take care of hedges and similar
  features."
- **"Ensure grassy areas from OSM are all marked properly."** Today they are not read at all (below).
- **Where OSM has no data on the ground, grass or rock depending on the height** is the fallback.
- **Deserts and dry environments, snow and cold areas** are supported; the Sakhal (Frostline) and Nasdara content is in
  the game.
- **Climate (option b):** the world has **one climate for its weather** (temperate, cold, dry); **ground and trees are
  chosen per place from the data** (snow on the Watzmann under temperate weather).

## 2. What exists today

- `SurfaceClass`: grass (slot 0), rock (1), forest (2), soil (3), tarmac (4). Ground materials from `surfaces_bliss`:
  `en_grass1`, `en_stones`, `en_forest_con`, `en_soil`, `en_tarmac_old`. **Only four slots work in game**: the client
  picks the layer from the mask's colour and ignores alpha, so slot 4 (alpha 128) does not show (game check of
  2026-11-27, `docs/formats/terrain-layers.md`); paved lots are painted soil. Each tile has
  its own material (rvmat) that names the texture of each slot, so the four slots can hold **different materials on
  different tiles**.
- Decision per cell (`surface::build_surfaces`), first answer wins: an OSM area (only `natural=water`,
  `landuse=reservoir` → soil; `glacier`, `bare_rock`, `scree`, `shingle` → rock; residential, industrial, commercial,
  farmyard, military → soil); the WorldCover class (`landcover::surface_of`: tree cover → forest, shrubland, grassland,
  wetland → grass, cropland, built-up, water → soil, bare, snow, moss → rock; mangroves → forest); the procedural rule (rock above 35° or
  above 2100 m real, else grass).
- **OSM grass, meadow, heath, scrub, farmland and forest tags are not read** (`osm.rs`: "Forest and grass tags are
  deliberately not read: ESA WorldCover draws those edges better"). On the example that is about 520 meadows, 110
  `landuse=grass`, 220 grassland, 260 scrub, 200 forest and 50 wood areas; grass shows only where WorldCover also says
  so.
- WorldCover snow (70) becomes rock: "no snow texture exists among the vanilla surfaces". Out of date: the install has
  `sakhal/Addons/surfaces_sakhal.pbo` (`sakhal_snow`, `sakhal_snow_forest`, `sakhal_grass_brown`, `sakhal_grass_green`,
  `sakhal_forest_birch`, `sakhal_forest_spruce`, `sakhal_gravel`, `sakhal_beach`, …) and
  `nasdara/addons/surfaces_nasdara.pbo` (`nasdara_desert`, `nasdara_desert_gravel`, `nasdara_sand`,
  `nasdara_sand_windswept`, `nasdara_grass_dry`, `nasdara_grass_green`, `nasdara_forest_pine`, `nasdara_stony`,
  `nasdara_soil`, `nasdara_mud`, …).
- `surfaces_bliss` alone has more than Náves uses: `en_grass2`, `en_flowers1/2/3`, `en_forest_dec`, `en_stubble`,
  `en_deforested`; `surfaces` (Chernarus) has `cp_grass_tall`, `cp_gravel`, `cp_conifer_*`, `cp_broadleaf_*`.
- The game draws grass tufts and small plants (**clutter**) from the ground material: each material has a surface
  character that lists clutter models, and the world's `class Clutter` defines them. Náves' world inherits Livonia's
  (`class <world>: Enoch`), so Livonia's clutter exists; Sakhal's and Nasdara's **[verify]** do not unless the config
  adds them.
- Tree and bush models in the install (by folder): `Addons/plants.pbo` (140 trees, 12 bushes, `DZ\plants`),
  `plants_bliss.pbo` (77 trees, 12 bushes, Livonia), `sakhal/Addons/plants_sakhal.pbo` (`winter`, `frozen`, `latefall`,
  `dark` variants of birch, spruce, poplar), `nasdara/addons/plants_nasdara.pbo` (16 trees, 21 bushes: Aleppo pine,
  olive, fig, date palm, oleander, …). Names carry the Latin species: `t_PiceaAbies_3f`, `t_FagusSylvatica_2s`,
  `t_LarixDecidua_1f`, `t_PinusSylvestris_2fb`, `b_corylusAvellana_2s`, …; `_Trail_B/G/R/Y` variants carry painted
  trail markers.

## 3. Goals, non-goals, anti-goals

**Goals**
- Every grassy OSM area is grass of the right kind on the map; every OSM ground tag of the feature table has a ground
  class.
- Where neither OSM nor WorldCover says anything: grass or rock by height and slope (as today), and snow above a snow
  line.
- Snow, sand, desert and dry grass grounds from the data, wherever they are, under one world climate.
- Forests and scrub filled with trees and bushes of the right type for the place: the OSM leaf type where tagged, else
  the altitude band; edges with bushes and young trees; clearings, roads, rails, water, lots and buildings kept free.
- Hedges, tree rows and single trees from OSM.
- Seeded and stable: the same project gives the same trees; an edited tree stays edited.
- A generic **fill mechanism** (inside an area, along its edge, along a line, at a point) that later serves fences,
  power lines and props (spec 5.2 presets): the groundwork item of this design.

**Non-goals**
- Clutter models placed as objects (the game draws clutter from the ground material).
- Seasons (a winter map of a summer place) beyond what the climate setting gives.
- Buildings, fences, power lines, props: their generators come later; this design keeps their ground free where OSM has
  them (buildings, power line corridors) so they fit later.
- Painting vegetation by hand: the editing design's item selector places single trees later; brush tools are milestone
  2.
- Real tree heights or crown sizes from LiDAR or canopy height maps (memory: no finer DEM; global data only).

**Anti-goals**
- Forest that looks planted: regular grids, the same model over and over, hard straight edges.
- A forest in a meadow OSM draws, trees on roads, tracks, in rivers or lakes, or in houses.
- Palms in the Alps, broadleaved trees above the tree line, green grass in a desert.
- A map that the game cannot run smoothly because of the object count.
- Grass where OSM says meadow and the map shows bare soil (the case the maintainer named).

## 4. Constraints

- `AGENTS.md` (as in the other designs).
- No game data in the repo: the tree catalog is read from the install at run time (all four plant PBOs, and the DLC
  folders `sakhal/Addons` and `nasdara/addons`, not only `Addons/`). The **tag file** that says which model is which
  species, size and use holds only model names and our tags, as the building tag file of the spec does.
- **Ground layers per tile: four.** Slots 0 to 3 (black, red, green, blue) are what works in game; a fifth slot by
  alpha was disproven (section 2). So the class set of this design is a **palette per tile**: each tile chooses the
  four classes it needs most and writes their materials into its own rvmat; the other classes on that tile are mapped
  to their nearest class (5.2). **[verify] first** (a spike before the ground plan): that slot materials may differ
  from tile to tile in game (Livonia's per-tile rvmats suggest so; the satellite image hides small seams), how the
  seam between two tiles with different palettes looks, and that mixing materials from `surfaces_bliss`,
  `surfaces_sakhal` and `surfaces_nasdara` in one world works (CfgPatches `requiredAddons`, clutter). A fifth slot
  stays a later finding, not something this design needs.
- **DLC content.** The maintainer's statement: the Sakhal (Frostline) and Nasdara content is in the main game, so its
  materials and plants may be used on any map without a fallback. **[verify]** once in game with an account state as
  close to "no DLC" as is available (or from Bohemia's notes), and record the addon names in `requiredAddons`.
- **Object count.** Trees are objects in the world file. The example map is 8.2 km × 8.2 km = 67 km² of map, roughly
  half forest; at 250 trees per hectare that is about 0.8 million trees. The build, the world file, binarize and the
  game must cope; the plan measures it before choosing densities (5.6).
- Scale: trees keep their real size (spec 5.5); densities are per hectare of **map**.

## 5. The design

### 5.1 Climate of the world

`climate = "temperate" | "cold" | "dry"` at the top of `naves.toml` (not in `[world]`: the top-level `world` is the
map's name), default `temperate` **[my call]**.

| Climate | World inherits (weather, sky, temperature, snowfall) | Grass | Bare | Forest floor |
|---|---|---|---|---|
| temperate | `Enoch` (today) | `en_grass1/2`, `en_flowers*` | `en_stones` (rock) | `en_forest_con` / `en_forest_dec` |
| cold | `Sakhal` **[verify]** the class name and what inheriting it brings (freezing, snow on objects) | `sakhal_grass_brown/green` | `sakhal_gravel`, rock | `sakhal_forest_spruce` / `sakhal_forest_birch` |
| dry | Nasdara's world class **[verify]** | `nasdara_grass_dry` | `nasdara_desert_gravel`, `nasdara_stony` | `nasdara_forest_pine` |

The climate picks the world class and the **default material for each ground class**; the data picks the ground class
per cell (5.2). Snow and sand are classes of their own and look the same under every climate. Changing the climate of a
map is a setting change and a rebuild; nothing else moves.

### 5.2 Ground classes

The classes grow from five to the set below **[my call]**; each has a material per climate (5.1). A tile uses at most
four (section 4): it takes the four classes with the most cells on it, and maps every other class on it to its nearest
neighbour in a fixed table (flowers → grass, stubble → soil, gravel → rock, snow → rock, sand → soil, conifer floor ↔
deciduous floor, …) **[my call]**; the build reports the share of merged cells per class (`ground_class_merged`). On
most tiles of the example four or fewer classes occur (valley: grass, meadow, forest floor, soil; mountain: rock,
grass, forest floor, snow), so merging is the exception; the plan measures it.

| Class | Source (first match wins, in this order) |
|---|---|
| water bed | lake and river beds (rail and water design), as soil today |
| tarmac, concrete | paved lots (exists) |
| snow | OSM `natural=glacier`; WorldCover 70 (snow and ice); the procedural rule above the **snow line** |
| sand | OSM `natural=sand`, `beach`, `desert`; WorldCover 60 (bare) in the `dry` climate |
| rock | OSM `natural=bare_rock`, `scree`, `shingle`, `landuse=quarry`; WorldCover 60 and 100 (moss and lichen) outside the `dry` climate; the procedural rule (steep or above the grass line) |
| meadow (flowers) | OSM `landuse=meadow`, `natural=grassland` (`grassland=meadow`), `landuse=village_green` |
| grass | OSM `landuse=grass`, `leisure=park`, `garden`, `pitch` (natural surface), `golf_course`, `landuse=cemetery`, `recreation_ground`, `allotments` (as grass **[my call]**), `natural=heath`, `natural=fell`; WorldCover 30 (grassland) and 90 (wetland) |
| scrub ground | OSM `natural=scrub`; WorldCover 20 (shrubland): grass material, scrub fill (5.5) |
| farmland | OSM `landuse=farmland` (`en_stubble`, else soil); WorldCover 40 (cropland) |
| orchard | OSM `landuse=orchard`, `vineyard`: grass material, orchard fill (5.5) |
| forest floor (conifer, deciduous) | the forest outline (5.3): the floor follows the forest type |
| settlement ground | OSM residential, commercial, retail, industrial, farmyard, military: soil today; stays soil until buildings come **[my call]** (grass in gardens comes with the buildings) |
| fallback | grass or rock by height and slope **(maintainer)**, as today (rock above 35° or the grass line of 2100 m real); snow above the snow line |

- **OSM ground tags win over WorldCover** **[my call]**: an OSM meadow is a deliberate drawing, WorldCover is a
  classifier; this is what "marked properly" asks for. The exception is the forest **edge** (5.3).
- **Snow line**: `[ground] snow_line_m` in real metres, default from the climate (temperate 2900 m, cold 1200 m, dry
  4500 m **[my call]**); on the example it does nothing outside WorldCover snow and the three glacier areas.
- **Grass line**: stays 2100 m real (measured on WorldCover around Berchtesgaden); a project setting
  `[ground] grass_line_m` **[my call]** so other mountains can set theirs.
- **Satellite image**: the classes keep their average colours for the procedural satmap; with real imagery nothing
  changes.

### 5.3 Where forest is

- **The outline**: WorldCover tree cover (10 m pixels) is the outline **[my call, as decided in the land-cover plan]**,
  cleaned: clusters smaller than 0.1 ha real are not forest but **tree groups** (the `group` fill, 5.5), holes under
  0.05 ha real are closed **[my call]**.
- **OSM adds** forest where WorldCover has none and OSM has `landuse=forest` / `natural=wood` (newer clearings or
  forests WorldCover misses), and **OSM removes** forest where OSM draws a meadow, grass, farmland, water, a lot, a
  building or a power line corridor inside it (clearings are well mapped).
- **Kept free inside forest** (the fill's exclusion mask, map metres at game size from the edge of each, since they keep game objects clear): roads (half width + 3 m),
  paths (1 m), rails (bed + 4 m), water beds (bank + 2 m), lots, OSM buildings (footprint + 3 m), power lines
  (`power=line`: 15 m each side; `minor_line`: 4 m), aerialways (10 m), ski pistes (`piste:type=downhill` areas and
  ways, 15 m) **[my call]** on all figures. This mask is shared with the later generators.
- **Slope**: no trees above 45° (rock faces) **[my call]**; between 35° and 45° the density halves.

### 5.4 Which trees

**Type of a forest area**, per cell, first answer wins:
1. OSM `leaf_type` (`broadleaved`, `needleleaved`, `mixed`, `leafless`) of the OSM forest or wood area the cell lies
   in; the old tag `wood=coniferous|deciduous|mixed` the same.
2. The **altitude band** of the cell's real height (project setting, defaults below).
3. Nothing (no OSM area, no band): the band's default.

Only about 15 % of the example's forest areas carry a leaf type, so the bands decide most of it.

**Altitude bands** (real metres, `[[vegetation.band]]` in `naves.toml` or a shareable preset file; defaults per
climate **[my call]**, the temperate ones fit the northern Alps):

| Temperate band | Mix (share of trees) |
|---|---|
| below 800 m | broadleaved 60 % (beech, oak, ash, maple, birch), spruce 30 %, pine 10 % |
| 800 to 1400 m | mixed: spruce 50 %, beech 35 %, larch 10 %, others 5 % |
| 1400 to 1800 m | spruce 70 %, larch 30 % |
| 1800 to 2000 m (tree line) | larch and spruce, density 1.0 in the band: the thinning towards the line is done by the code (9.5) |
| 2000 to 2300 m (belt) | no trees; bushes (small spruce), small pines as dwarf-pine stand-ins, see 9.5 |
| above 2300 m | none |

Cold: birch and spruce (Sakhal's models), `winter`/`frozen` variants on snow cells. Dry: Aleppo pine and olive in
forest, fig, oleander, date palm only near water and settlements **[my call]**. A `leaf_type` from OSM picks the
band's broadleaved or needleleaved part only.

**The tag file** (`data/vegetation-tags.toml`, in the repo, names only **[my call]** on the path): per model name:
`species` (Latin, from the name), `leaf` (broadleaved, needleleaved), `form` (tree, bush, dead, stump), `size`
(1 small, 2 middle, 3 large; from the digit in the name **[verify]** against the models' bounding boxes), `stand`
(`f` forest, `s` solitary, `fb`/`sb`… variants; **[verify]** what the letters mean by looking at the models),
`climate` (temperate, cold, dry), `variant` (winter, frozen, late fall, dark, trail marker). A model the install has
but the file does not know is reported and not used; a model the file names but the install lacks is skipped. The
build reads the bounding box of each model it uses (as for road pieces) for spacing and the exclusion mask. The first
version of the file is made by name rules plus a look at each model (MCP render or in game), as the spec proposes for
buildings.

### 5.5 How they are placed: fills

A **fill** turns a feature into objects (spec 5.2 presets): `inside` (an area), `edge` (a band along an area's edge),
`along` (a line), `point`. It has a weighted model list, a spacing (minimum distance between objects), a density, a
slope limit, a size mix and the exclusion mask. Fills are data **[my call]**: built-in defaults per climate, a project
may override them (`[[fill]]` in `naves.toml` or a preset file), so a later fence or power line generator is a fill
with other models.

**Units.** Trees keep their real size (spec 5.5), so everything that is about the distance between objects is in **map
metres** (spacing, row and hedge intervals, densities per hectare of map); everything that is about the land is in
**real metres** and converted with `scale.horizontal` (edge band width, cluster and hole sizes,
riparian strip). A real tree row 400 m long becomes 200 m on a 1:2 map and keeps 8 m between its trees: half as many
trees, not a wall **[my call]**. Clearances to game objects (the exclusion mask, 5.3) are map metres, as in the rail and water design. A spacing is never smaller than the crowns of the two models allow (bounding boxes).

**Density field.** A fill's density is a base value times a factor that may vary with place: distance to the forest
edge, distance to roads, rails and settlements, slope **[my call]**. The defaults are flat (factor 1) except the
slope rule; the field exists so that a low object budget (5.6) can keep the forest dense where players see it (along
roads, edges, near settlements) and thin it in the interior, if the measurement calls for it.

Placement: **Poisson-disc sampling** (minimum distance, seeded) per map tile of 256 m **[my call]**, each tile's seed
from the project seed and the tile index, points near a tile border checked against the neighbour's (so tiles join
without seams and a change in one tile changes only it and its neighbours). Each point then draws a model from the
band's mix (weighted), a random rotation, a small random scale (0.9 to 1.1 **[verify]** that tree scaling looks right
in game) and a small random tilt only for bushes.

**Identity and edits.** Identity: `veg/<feature>/<tile>/<n>`, stable across rebuilds while the tile's inputs do not
change. When they change (a road nudged, a density change, an OSM refresh), the Poisson points of the tile and its
neighbours are drawn anew and `n` no longer names the same tree. So an override of a tree is matched **by id first,
then by place** **[my call]**: if the tree with that id is not where the edit was made (further than 3 m map), the
edit takes the nearest generated tree of the same model within 3 m; failing that, the spec's orphan rule applies (the
edit is kept exactly as it is: a moved or re-typed tree becomes a placed object, a deleted tree becomes a small
"no tree here" exclusion of 3 m, with a warning). The editing design's "cut out" area tool (Vegetation level, R) is an
exclusion area, independent of ids, and survives any change.

| Fill | Where | Spacing / density (map) | Models |
|---|---|---|---|
| forest inside | forest outline | 6 m minimum, about 250 trees per ha (tuned in 5.6) | the band's trees, sizes 3:2:1 = 50:35:15 %, `f` stand |
| forest edge | the outer 15 m real of every forest outline | denser bushes, trees of size 1 and 2, `s` stand | the band's bushes and small trees |
| undergrowth | forest inside | 1 bush per 200 m² | the band's bushes |
| scrub | scrub ground | 3 m, bushes; a tree per 400 m² | bushes, small trees |
| orchard | orchard | rows 8 m apart, 6 m in the row, along the area's long axis | fruit trees (apple, pear, plum, walnut) |
| tree row | OSM `natural=tree_row` | every 8 m along the line | solitary trees of the leaf type, else the band's broadleaved |
| hedge | OSM `barrier=hedge` | every 1.5 m along the line, alternating sides by 0.3 m | hedge bushes (hazel, blackthorn, dog rose, hawthorn, elder), `height` picks bush sizes |
| tree group | WorldCover tree clusters under 0.1 ha real (5.3) | forest inside density, at least one tree | the band's trees, `s` stand |
| single tree | OSM `natural=tree` | at the node | by `species`/`genus` if the tag file knows it, else `leaf_type`, else the band; `s` stand, size 3 |
| riparian | 10 m real along rivers and streams outside forest | sparse (1 per 150 m²) | willow, poplar, alder-like (`salixAlba`, `populus*`) |

All figures **[my call]**; the riparian strip and the orchard are what the research doc listed ("riparian strips",
"orchards"). Trail-marker trees (`_Trail_*`) are left for later (they would go along marked hiking routes: OSM route
relations).

### 5.6 Object budget

Before densities are fixed, the plan measures on the example: build time and memory with 0.25, 0.5 and 1 million trees;
world file size; binarize time under Proton; the game's frame rate at three fixed views (tool `tools/ingame-check/`).
The default density is the largest one that keeps the map playable, compared with a Livonia forest at the same view
**[my call]**. The build reports trees per km² and per fill (`vegetation` in `report.json`). A project setting
`[vegetation] density = 1.0` scales all fills.

### 5.7 Stages

```
… → earthwork (roads, rails, water) → ground classes (5.2) → forest outline and exclusion mask (5.3)
  → fills (5.5) → surfaces (the floor under forest follows its type) → checks → export
```

Vegetation comes after the earthwork **[my call]**: trees stand on the final ground, and the exclusion mask knows the
final road, rail and water beds.

### 5.8 Checks

- `tree_on_road`, `tree_in_water`, `tree_on_rail`, `tree_in_building` (the mask failed: should never fire);
- `tree_above_tree_line` (a model above its band);
- `vegetation_model_missing` (the tag file names a model the install lacks), `vegetation_model_untagged` (information);
- `ground_class_merged` (5.2), `ground_material_missing` (a climate material the install lacks, for example a missing
  DLC folder);
- measures: forest share, trees per ha per band, share of forest cells typed by OSM and by band.

## 6. Testing

- Ground: one test per table row of 5.2 (an OSM meadow over WorldCover cropland is meadow; WorldCover snow is snow; a
  `dry` climate turns WorldCover bare into sand); the fallback; old projects build the same ground as before for the
  classes that exist today unless OSM grass now applies (the change is the point; the regression test pins the new
  result on a synthetic project).
- Fills: Poisson-disc spacing holds; seeded output is identical across runs; a tile's change moves only that tile and
  its neighbours; exclusion mask (no tree on a synthetic road, rail, river, lot, building); bands pick the right models;
  `leaf_type` wins over the band.
- Tag file: parsing (fuzz target, seeds run in `make test`); an unknown model is reported.
- Real catalogs only in `#[ignore = "needs DayZ"]` tests.
- In game: the three views of 5.6; a meadow in a forest clearing; the tree line on the Watzmann; snow on a glacier; a
  hedge; a single OSM tree; a cold and a dry test map (a small synthetic area under `cold` and `dry`) to check the
  inherited world class, the materials and clutter.

## 7. Left to the builder

- The exact ground class list (names, merging rules), the materials per climate after the slot spike.
- Poisson-disc implementation (crate first: `fast_poisson`, `poisson-diskus` and others, reviewed).
- Fill data format and where presets live.
- The tag file's first content and the name rules.
- Tile size of the placement.
- Whether hedges use bushes or a hedge model if the install has one (`DZ\plants` has none by name **[verify]**).

## 8. Designer's calls to check

1. `climate` setting with three values; temperate default; the world class per climate (5.1).
2. OSM ground tags win over WorldCover, except the forest edge (5.2, 5.3).
3. More ground classes, rarest merged per tile when slots run out (5.2).
4. Snow line defaults 2900 / 1200 / 4500 m; grass line stays 2100 m and becomes a setting (5.2).
5. Settlement ground stays soil until buildings come (5.2).
6. Forest outline from WorldCover, cleaned at 0.1 ha / 0.05 ha (5.3).
7. Exclusion distances (5.3), no trees above 45° (5.3).
8. Altitude bands and mixes (5.4); dry-climate palms only near water and settlements.
9. Fill figures (5.5); riparian strips and orchards included; trail-marker trees later.
10. Density chosen by measurement, not fixed now (5.6).
11. Vegetation after the earthwork (5.7).
12. Four classes per tile as a per-tile palette, rarest merged to the nearest class (4, 5.2).
13. Spacing in map metres, land sizes in real metres (5.5).
14. Tree edits matched by id, then by place within 3 m, else the orphan rule (5.5).
15. A density field with flat defaults (5.5); small tree clusters get a group fill (5.3, 5.5).

## 9. Review of 2026-12-18

The design was read again against the code of `main` (2f43b047), the ground work that is merged (PR #55, #56, #58)
and the corridor design on the branch `railways` (`2026-12-13-rail-road-corridor-design.md`, PR #60). Sections 5.1
and 5.2 are built. Sections 5.3 to 5.8 are not. What follows changes or adds to them; where it disagrees with the
text above, this section wins. Everything here is **[my call]** until the maintainer says otherwise. The plan is
`docs/superpowers/plans/2026-12-18-naves-vegetation.md`.

### 9.1 What changed since the design was written

- **Lines are not where OpenStreetMap draws them.** The network clean-up drops side paths, stubs, islands and
  bypasses and merges junctions; curves are widened outwards; lots take roads away; the corridor step moves a road up
  to 20 m, a stream up to 10 m, a river 6 m and a track 8 m, and drops minor roads. The fitted pieces lie some metres
  from the line anyway.
- **Roads and tracks keep their real width on a map at half scale.** A hedge that stands 4 m from the middle of a
  real road is 2 m from it on the map, under a 6 m road.
- **Earthwork is wide.** A cut or fill reaches up to 60 m from the road (`conform::MAX_EARTHWORK_M`); the corridor
  step adds slopes between members and dug channels.

### 9.2 Rules that follow

1. **Everything reads the map as built.** The exclusion mask (5.3) is made from the placed pieces, junctions, caps,
   decks, rail beds and dug channels, never from OpenStreetMap lines. A line that was dropped keeps nothing free. A
   tunnel that got no pieces keeps nothing free: the forest runs over it.
2. **One description of the built surroundings** (`Surroundings`), filled by every stage that builds lines or areas
   (roads now; rails and water when their stages are merged). Vegetation, and later fences, power lines and
   buildings, read only this. Per line it holds the OpenStreetMap line, the line as built, the half width and the
   kind.
3. **What stands along a line follows it.** A hedge, a tree row or a single tree within 15 m real of a road, a track
   or a waterway, and (for hedges and rows) running within 30° of its direction, is put on the same side of the line
   as built, at the same station, at its own distance from the middle or at the edge of what the line keeps free plus
   0.5 m, whichever is more. It is not deleted by the mask. One that finds no free place is dropped and counted
   (`followers_dropped`).
4. **Forest closes over a line that left.** Cells without tree cover within the old line's half width plus 5 m real
   of a line that was dropped or moved by more than 3 m become forest when forest lies on both sides within 15 m.
5. **Keep-free distances depend on what is placed**, trees and bushes apart (map metres from the edge):

   | Kept free | Trees | Bushes |
   |---|---|---|
   | road | 3 | 1 |
   | path | 1 | 0.5 |
   | rail bed | 4 | 4 |
   | water bank | 2 | 0.5 |
   | lot | 1 | 1 |
   | building | 3 | 1 |
   | bridge deck (new) | 2 | 2 |
   | placed model of `edits/objects.toml` (new) | 2 | 1 |
   | `power=line` / `minor_line` | 15 / 4 | 0 |
   | aerialway | 10 | 0 |
   | piste | 15 | 15 |
   | `man_made=cutline` (new) | half its width (default 4) | 0 |
   | `aeroway` runway, taxiway, apron, helipad (new) | 10 | 10 |

   Bushes under a power line or a cable car are what such a strip looks like; the strip gets the scrub fill at half
   density where it crosses forest.
6. **Earthwork.** Trees stand on reshaped ground; the slope rule of 5.3 is read from the finished terrain. Where the
   terrain was moved by more than 1 m, only trees of size 1 and 2 and bushes are placed (a new slope carries young
   growth). Where it was moved by more than 0.5 m and is steeper than 35°, the ground is rock whatever the data says;
   where it was moved by more than 0.5 m and the data says farmland, meadow, orchard or settlement, the ground is
   grass. Road beds, rail beds and channels keep their own ground.
7. **Not done:** warping ground polygons to moved lines (road beds are painted along the pieces already, and
   polygons are much larger than a move); sight triangles at junctions and level crossings.

### 9.3 What was missing

- **The object budget comes first, not last.** It is the largest risk of the design (section 4). The plan starts with
  a spike that scatters 0.25, 0.5 and 1 million trees and measures the build, the world file, binarize, the navmesh
  run, the frame rate and the forest on the in-game map, before anything else is written.
- **Trees are kept apart from the other objects** in the build's result. `footprints`, `apply_overrides` and the
  editor's object lists are written for some thousand road pieces, not for a million trees.
- **Under bridges, on placed models, in cut lines and on runways** nothing was kept free (table above).
- **Until the water stage is merged** there are no banks. Lakes and river areas are kept free at their outline;
  waterway lines at a nominal half width (river: half its `width` × scale, else 3 m; canal 3 m; stream 1 m; ditch and
  drain 0.5 m, map metres).
- **The forest edge on a 10 m raster is a staircase** (5 m on the map). The outline is read as the share of tree
  cover around a point (bilinear) and a tree is accepted with that probability, so the edge is ragged, not stepped.
- **OSM forest against a WorldCover clearing.** 5.3 lets OSM add forest wherever WorldCover has none. OSM forest
  areas are drawn coarsely and contain clearings, alpine pasture and storm damage. New rule: inside an OSM forest a
  WorldCover area without trees of 0.25 ha real or more whose class is grass, shrub or bare stays open; a smaller one
  is forest.
- **The forest floor** follows only the OSM leaf type today, and is conifer without one. It follows the band where
  OSM says nothing: deciduous floor where the band's broadleaved share is half or more. (Superseded for the default
  forest, maintainer 2026-12-22: the floor follows the stand, see 9.9.)
- **Tiles that join without a chain.** "Checked against the neighbour's" (5.5) must not let a change travel. Each
  tile draws its own candidates from its own inputs; of two candidates of neighbouring tiles closer than the spacing,
  the one with the lower hash is dropped, judged on the candidates as drawn. So a tile's trees depend on that tile
  and its eight neighbours and on nothing else.
- **The seed** cannot be `[world] seed` (the old plan): `world` is the map's name. It is `[vegetation] seed`.
- **How a tree stands**: upright, at the terrain height of its trunk, sunk by slope × 0.3 m so that the downhill
  side of the trunk is in the ground **[verify]** in the spike with the model's origin.
- **Parks, gardens and cemeteries** are grass without a tree unless OSM maps each one. A `park` fill: one solitary
  tree per 600 m² map, off where OSM has tree nodes inside the area.
- **Vineyards** get the orchard's fruit trees. They get rows of small bushes, 2 m apart, unless the spike finds a
  better model.
- **The editor** has to show a forest without drawing a million outlines: an area tint, single trees only when
  zoomed in.
- **The rail and water seam.** The vegetation stage must run unchanged with those stages off, on, or not merged. One
  function per stage adds its lines to the surroundings (rule 2); the plan has it as its own task after PR #60.

### 9.4 Maintainer decisions (2026-12-18)

1. **Rule 3 is right.** Hedges, rows and roadside trees move with the road and stand clear of it. Where there is
   not enough space for them, they are cut away (and counted).
2. **Rule 6: young growth.** "Moved" means the ground height that the build changed for a road, a track, a
   channel or a flattened lot (cut, fill, embankment), compared with the heightmap from the DEM. Such ground gets
   young growth, not full forest (maintainer 2026-12-20, after the game views of road cuts in the results note:
   rock with sparse young spruce and ferns on the steep faces, trees at the top and the foot).
3. **Clearings stay open.** A WorldCover clearing of 0.25 ha or more inside an OSM forest stays open. Such a
   clearing is a good place for a hunting stand or a feeding shack: a later object rule may place one there
   (not part of this plan; OSM `amenity=hunting_stand` and `amenity=game_feeding` are placed where mapped).
4. **Under power lines and cable cars:** bushes are fine. Grass is fine too, and in steeper terrain pieces of
   rock.

### 9.5 The tree line (maintainer, 2026-12-19)

The bands of 5.4 end at hard heights, so the forest stops along contour lines (at 800, 1400, 1800 and 2000 m real)
and the last band simply ends. The maintainer asked for a tree line that does not look like a straight line around
the map, and for the progression seen in the Alps: tall forest, then smaller and sparser trees (mostly conifers), then
the dwarf-pine belt (*Latschen*, *Pinus mugo*), then nothing.

**Where a band ends.** A plant does not use the real height of its point but an **effective height**:

- real height, plus
- a seeded, smooth **noise** over the map (value noise of two octaves, wavelengths about 400 m and 120 m real,
  amplitude ±60 m real in total), so a boundary wanders up and down the slope instead of following one contour;
- an **aspect term**: up to +80 m on a south-facing slope, −80 m on a north-facing one (the tree line in the northern
  Alps lies higher on sunny slopes), scaled by the slope (none on flat ground); for a southern-hemisphere map
  (negative latitude in our terms, that is positive `latitude` in the config) the signs swap.

Between two bands a plant picks the upper or the lower band at random, with a probability that runs linearly over a
**transition** of 100 m effective height centred on the boundary. The choice is a hash of the project seed and the plant's position (not a draw
from the fill's stream), so every caller that asks about a place gets the same band and the share, the model and the
validator agree; the build stays reproducible, and the noise is a pure function of the map position and the project seed, so a
tile's trees still depend only on that tile and its neighbours (9.3).

**Towards the tree line** (the top of the last band with trees): over the last 250 m below it the forest density falls
smoothly to 0.3 of the band's, the size class shifts down (no size 3 in the last 150 m, size 1 preferred in the last
50 m), and the scale of each tree falls to 0.8 of its normal at the line. Trees thin out in clumps, not evenly: the
same noise decides where a gap opens first.

**Above the tree line: the dwarf-pine belt.** A band may hold bushes and no trees; the default temperate set gets one
from the tree line (2000 m) to 2300 m real: low conifer bushes in patches (a thresholded noise gives patches of 20 to
80 m with open ground between; within a patch the bush spacing of the forest edge), single small trees of the last
tree band scattered at a low density in its lower 100 m (the *Kampfzone*). The belt (its patches, thickets and small
trees) grows only on grass, meadow, scrub and forest ground and on rock up to 35° of slope (real mountain pine grows on
limestone and scree; steeper rock stays bare), not on tarmac, settlement ground, water beds, farmland, orchard ground,
sand or bare soil, and not on snow except on a cold map or with the boreal profile, whose belt
lies above its snow line (the maintainer's ruling, 2026-12-20, and its correction), and not on slopes above 45°. The game has no *Pinus mugo*. Candidates, to be judged in the game (Task 14 Step 2): the spruce bushes
`b_piceaabies_1f` and `b_piceaabies_1fb`, small pines `t_pinussylvestris_1f` and `_1s` at scale 0.5 to 0.7, the
dwarf birches `betulanana` and `betulahumilis` (Sakhal), and `b_pinusbrutia_1s` (Nasdara, a low Mediterranean pine
that may look the most like a dwarf pine; it needs that archive to be installed and a temperate climate entry in the
tag file if chosen). The default takes the spruce bushes and the small pines; the tag file decides, so a better model
later is a tag change.

**Checks.** `tree_above_tree_line` measures against the effective height, not the real height. A band with neither
trees nor bushes is refused; a band with bushes only is the dwarf-pine belt and is allowed.

### 9.6 Dense pine stands and a tree line per climate (maintainer, 2026-12-19)

The game check of 9.5 (results note `docs/research/2026-12-19-vegetation-results.md`) showed the upper forest and
the belt as an even, sparse sprinkle. The maintainer: the tree line can have random areas of really dense pine trees,
which matches the Alps, and different areas of the world have different requirements.

**Dense stands.** A second seeded noise (its own salt, value noise of two octaves, wavelengths about 150 m and 50 m
real) marks **stands** where the forest does not thin out but closes up:

- in the last 250 m below the tree line, a stand keeps the band's full density and its conifers only (the band's
  needleleaved trees; no broadleaved tree in a stand), with the size limits of 9.5 still applying, so a stand near the
  line is a thicket of small conifers rather than tall forest;
- in the dwarf-pine belt, a stand is a closed thicket: the bush spacing falls to that of a hedge (the plants touch),
  and the small pines and the dwarf-pine models stand inside it;
- outside the stands the thinning of 9.5 stays as it is, so dense stands sit next to open ground and single trees.

The share of the area in stands is a parameter of the tree-line profile (below). The thresholded noise gives stands
of roughly 30 to 150 m real across. The belt as a whole also gets denser: the patches of 9.5 cover more ground (the
game check found the default belt far too sparse to read as *Latschen*).

**The dwarf-pine model.** The game check (Task 14) found the default spruce bush closer to *Pinus mugo* in colour and
mass than `b_pinusbrutia_1s`, which reads as a light green upright rosette (best at scale 1.0, still visible at 0.7,
lost in the grass at 0.5). The default belt therefore stays the spruce bushes with the small pines. The game pictures
of 2026-12-21 then took the Nasdara pine out of the alpine belt again (the note at the end of this section); the
candidate stays in 9.5 and a project may still name it in a `[[fill]]`.

**A tree line per climate.** The numbers of 9.5 (wander, aspect, transition, thinning, belt, stand share) are the
**alpine** profile of the temperate climate. Each climate has its own profile, chosen by the project's climate and
overridable in the project file:

| Profile | Climate | Tree line | Towards the line | Above the line | Stands | Aspect |
|---|---|---|---|---|---|---|
| alpine | temperate | 2000 m, belt to 2300 m | as 9.5 | dwarf-pine belt | about 25 % of the last 250 m, dense in the belt | south higher |
| boreal | cold | the last band's top (1200 m default) | thinning over 150 m, birch and spruce, size 1–2 | a belt of dwarf birch and low spruce bushes 150 m deep, sparse, in patches | about 10 %, spruce only | south higher, ±40 m |
| dry | dry | the last band's top (1500 m default) | open pine woodland, thinning over 300 m to 0.2 | scrub (the band's bushes) in loose patches 200 m deep, no thicket | about 15 %, pines only, on north-facing slopes only | north higher (moisture), ±80 m |

The boreal and dry rows are starting values to be judged in the game, like the alpine ones were. A dry map's lower
tree line (forest ending downwards into steppe) is out of scope. The models for the boreal belt follow the tag file
(cold climate bushes; Sakhal's dwarf birch only where the tag file says the archive is in every install).

**Checks.** `tree_above_tree_line` accepts the dwarf-pine plants of the belt only (the pine species and the belt's
bushes), not every plant of a `dwarf_pine` fill.

**The Nasdara pine out of the alpine belt (maintainer, 2026-12-21).** In the game pictures the lime green crowns of
`b_pinusbrutia_1s` read wrong beside the dark spruce bushes; it is no *Latsche*. The default alpine belt therefore
holds no *Pinus brutia* at all: a patch is about 35 % small Scots pines and 65 % spruce bushes of the belt's band
(of the former 15 % of brutia 5 go to the pines and 10 to the bushes). The brutia models stay tagged for the dry climate, so
the dry belt and a fill of a project that names the model still plant it, and the alpine belt needs no archive beyond
the base game.

### 9.7 Scrub with altitude, conifer-only stands, thickets that close (game check of 9.6, 2026-12-20)

The game check of 9.6 (results note, "Task 16 Step 6") found three things:

- **The scrub fill ignores the altitude bands.** It follows the ground surface only, so on the Watzmann map about
  2,300 lowland hedge shrubs (rose, elder, blackthorn, hawthorn, hazel) stand between 1,750 and 2,000 m real.
  From now on the scrub fill takes its bushes from the altitude band at the place, like the forest's undergrowth:
  in a band with broadleaved trees the scrub bushes as before (weighted by the band's broadleaved share); in a
  conifer band the band's bushes (or the small models of its trees, 9.5); in the dwarf-pine belt the belt's plants;
  above the last band no scrub bush. The tree-line thinning of 9.5 applies to scrub as it does to the forest.
- **Stands hold conifer bushes too.** Inside a stand (9.6) the undergrowth and the edge bushes are limited to
  needleleaved models, like the trees; where the band has no needleleaved bush, a stand has no undergrowth.
- **The belt does not close at hedge spacing.** At density 1.0 the belt stands are already at the hedge spacing
  (nearest neighbour about 1.8 to 2.1 m) and still read as single dark clumps: the bush models are too small.
  Inside a belt stand the plants get a scale of 1.4 to 1.8 (instead of 1.0), and their spacing is reduced so that
  neighbouring crowns touch (spacing about 0.8 of the scaled crown). Outside the stands the belt is unchanged.

These are starting values to be judged in the game, like those of 9.5 and 9.6.

### 9.8 Density that varies, sunk dwarf pines, the test client (maintainer, 2026-12-20)

**Density varies across the map.** One `[vegetation] density` for the whole map fills every forest alike. Real
woods are loose in one place and closed in the next. A third seeded noise (its own lattices, value noise of two
octaves, wavelengths about 600 m and 200 m real) gives every place a factor between `1 - density_variation` and 1,
and the area fills that make up a forest multiply their density by it: `forest`, `forest_edge`, `undergrowth`,
`scrub` and `tree_group`. Lines, rows, single trees, parks, orchards and vineyards keep their density.

- `[vegetation] density` stays the overall factor and becomes the upper end: the densest woods get it, the loosest
  get `density × (1 - density_variation)`.
- `[vegetation] density_variation`, 0 to 1, default 0.5. 0 gives the uniform density of today.
- The dense stands of 9.6 and the belt thickets of 9.7 are not thinned by it: a stand keeps the band's full density
  wherever it lies.
- The noise depends on the place and the seed only, so a tile still depends on itself and its eight neighbours
  (9.3), and the same project gives the same plants.
- The tree-line thinning of 9.5 and the slope halving of the presets multiply with it.

**Sunk dwarf pines.** The game has no *Pinus mugo*, and the small Scots pines of the belt read as thin upright trees.
A Scots pine sunk into the ground up to its crown may read as the low, dark mat of a *Latsche*. The belt's small
pines (`pinussylvestris`, size 1, `t_pinussylvestris_1f` and its `_summer` variant among them) get a sink depth and
a scale range of their own. The values are found in the game: a test build places them at a few depths (none, a
third, half and two thirds of the model's height) and scales (1.0 and 0.7), and the maintainer picks from the
pictures. Until then the belt is unchanged.

The game check (results note, sections "Task 21" and "Task 21 shallow depths") found these fractions of the box height too
deep: the visible crown of the `1f` is about 2 m of its 4.85 m box, so the useful range is 0.3 to 1.0 m.

**The pick (maintainer, 2026-12-20).** The belt's small pines are `t_pinussylvestris_1f` (and its `_summer` variant)
at scale 1.0, each sunk by a random depth between 0.6 and 1.0 m. The `1s` model is hidden by the grass and no longer
stands in the belt. The depth of a pine follows from the vegetation seed and its place only, so a build repeats
and a tile stays local; an edited pine in the belt gets the depth of the place where it stands now.
`belt_pine_sink_m` is therefore a range.

**The test client without sound and on one GPU.** The crashes of the in-game check (results note) are not tied to
the sound output; the logs end in heap corruption and in the graphics driver rejecting work. The machine has two
GPUs, and the headless sway, which has no screen, picks its render device itself (`Failed to get backend DRM FD` in
every sway log). `tools/ingame-check` therefore starts the client with Wine's sound drivers switched off for that
process only (`WINEDLLOVERRIDES`, no change to the Wine prefix, no virtual sink), and pins sway and the game's Vulkan
device to one GPU, chosen by an environment variable with the discrete GPU as the default. If the client runs
without sound, that is the default from then on, and every later game check counts its starts and crashes, so that
the crash rate can be compared between runs.

### 9.9 Stands, spacing by crown, soft forest edges (maintainer, 2026-12-21)

The maintainer: not every forest is equally dense; there is a lower limit; large oaks need much more room, so the
density depends on the size of the trees; monocultures and mixed woods both exist; what OpenStreetMap says about the
trees is honoured; the forest edge should be soft, with some fruit trees, small trees and hedges. This section
replaces the density noise of 9.8 for the forest and the tree groups, and the edge band of 5.5. The rest of 9.5 to
9.8 stays.

**Crowns.** The radius of a model's crown is half the larger horizontal side of its bounding box (read from the
install, never stored in the repo) times the scale of the plant. Measured for the temperate forest models: spruce
2.0, 3.6 and 4.3 m (sizes 1 to 3), pine 1.9 to 4.4 m, beech 6.3 to 7.5 m (sizes 2 and 3), oak 9.5 to 10.6 m.

**Stands.** Forest consists of stands. A connected wood under 5 ha real is one stand. A larger forest is split into
irregular stands of about 3.6 ha real on average (a jittered grid of 190 m real, its borders bent by noise). Every
stand draws, from the vegetation seed and its own key only:

- **monoculture or mixed**, half and half. In a monoculture 95 % of the trees drawn are the main species, so that at
  least 90 % stand; the main species is drawn from the altitude band's trees in proportion to their shares, with
  spruce (`picea`) counted three times. A mixed stand has the band's trees, each share times a factor of 0.3 to 1.7
  of the stand;
- **age**: young (20 % of the stands; sizes 1 and 2 at 80:20), middle (35 %; sizes 1 to 3 at 15:70:15), old (45 %;
  5:25:70). The size limits of the tree line and of earthwork still apply;
- **closeness** `k`, see below.

A stand that crosses into another altitude band takes that band's species with the same draws. The dense stands of
9.6 keep their conifers and grow at the closest `k`.

**OpenStreetMap.** `species`, else `genus`, of a forest area names the main species of all its stands (a list
separated by `;` shares the 95 % equally); names for which the game has no model are skipped, and an area without a
usable name counts as untagged. `leaf_type` limits every stand in the area, its main species included, to that leaf
type. Altitude decides the rest, but not whether a named species may grow, except above the tree line.

**Spacing.** Two forest trees stand at least `k × (r1 + r2)` apart, `r` the crown radii and `k` the mean closeness of
their stands, and never less than 3 m. `k` is uniform between 0.65 and `0.65 + 0.4 × density_variation`; values above
0.85 are cut to 0.85. The climate then thins the forest and the tree groups like `density` does (maintainer
2026-12-22: cold and dry forests are thinner): `k` is divided by the square root of 1.0 in a temperate climate, 0.8 in
a cold one and 0.48 in a dry one (the old 250, 200 and 120 trees per ha of 5.5), so `k` reaches 0.95 and 1.23. The
dense stands of 9.6 keep 0.65 without the factor, and a `[[fill]]` of the project does not use it. A tree is drawn first and then a place is looked for, so that small trees do not take over a wood of large
ones; a stand is full when its crowns cover the target of its cover and a draw found no place, or when 8 draws in a row found none. A placed tree is then thinned by the altitude band's density, the
tree line and the slope as before.

- **Lower limit:** in a temperate climate, at `density` 1 or more the crowns cover at least 50 % of the ground of a closed forest (measured as
  covered ground, overlaps counted once), except where the tree line, a steep slope, earthwork or a keep-free distance
  thins it (a stand at the margin of steep or cut ground can fall just under 50 %). A cold or dry climate is thinner
  and has no such limit (measured with crowns of 4 m: 73 % cover temperate, 63 % cold, 40 % dry, with 0.81 and 0.51
  of the temperate trees).
- `[vegetation] density` divides `k` by its square root (on top of the climate's factor); below 1 the lower limit
  does not hold, 0 plants nothing.
- `density_variation` 0 gives every stand the closest `k`. Undergrowth, scrub and edge keep the noise of 9.8.
- A project's `[[fill]]` with the id `forest` or `tree_group` keeps its fixed spacing and density.
- Tree groups use the crown spacing too, around their centre tree.

**The edge.** The distance to the forest's outline is shifted by noise of up to 6 m real either way (wavelengths
45 m and 17 m real), so that the outline wanders. Inside the forest the shifted distance is never below the smaller of
the true distance and 4 m (times the factor below), so that a narrow wood keeps its trees. The edge zone shrinks with
a narrow wood: `w` is the largest unshifted distance to the outline inside (real metres) found at the place and on
rings of 6, 12 and 18 m real around it (8 directions each). Where `w` is below 16.6 (18 m times the cosine of 22.5
degrees, the least that 8 directions find at a straight outline at any angle; a place 16.6 m or more inside is wide
without a look around) the unshifted inside distance is multiplied by `f = 18 / max(`w`, 4)`, and the shift is added
after that, so that the middle of a wood narrower than 33 m real lies at 18 m and the shift moves it to 12 m at
least: it is forest, and the outline still wanders by the full 6 m. A wide wood changes nothing (up to the few metres
at a convex corner, where the ring does not reach 16.6 m inside), and outside distances are unchanged. It lives in
one function (`edge_real_m`) for the shares and the choices. The
edge has 800 plants per ha at 2.5 m spacing. Measured from the shifted outline, in real metres:

| Distance | What grows |
|---|---|
| 10 to 0 m outside | hedge bushes in clumps, from none at 10 m to dense at the outline |
| 0 to 15 m inside | bushes, 90 % at the outline falling to 30 %, and small trees (sizes 1 and 2, crown radius up to 5 m) |
| 10 to 18 m inside | the edge fades out and the forest fades in |

Outside the forest cells nothing of the forest or its edge grows except on grass and meadow: not on scrub (which
has its own fill), fields, orchards, settlement ground or roads. In the lowest band of a temperate map 6 % of the edge's trees are wild apple, pear or plum
trees, 20 % within 300 m real of settlement ground (looked for on rings at 100, 200 and 300 m real in 8
directions, so that a small settlement between the rings can be missed).

**Determinism.** Tiles are filled in four interleaved passes, so that a tile sees the finished trees of its
neighbours and no seam shows. A tile depends on the tiles up to three away (9.3 said one), the result stays the same
whichever tiles are asked for.

**Approaches considered.** (a) Spacing per stand from the average crown: simpler, but a mixed stand of oak and spruce
is wrong for both. (b) A dense Poisson set thinned by crown conflicts: small trees fill every gap between large ones
and a monoculture of oak would end up mostly spruce. (c) Draw a tree, then find it a place: chosen.

**The floor under the stands** (maintainer, 2026-12-22; supersedes the band rule of 5.4 and 9.2 for stands). The
ground of a forest cell is chosen in this order; cells you edited are not touched, and tree groups stand on no floor:

1. the OpenStreetMap `leaf_type` of the area (broadleaved: deciduous floor, needleleaved: conifer floor);
2. else the conifer floor in a dense stand of 9.6 (not where a `[[fill]]` of `forest` has models of its own, whose
   trees the dense stands do not choose);
3. else the stand at the cell: the weights of the species of the stand there (the same stand, band and OpenStreetMap
   species names as the trees use) summed per leaf type, the larger sum decides, so a monoculture is decided by its
   main species. The leaf type of a species comes from the tags (the shipped file and the project's
   `vegetation-tags.toml`); larch counts by its tag;
4. else, on a tie or with species of unknown leaf type only, the band rule: deciduous where the band's broadleaved
   share is 0.5 or more. The band rule also holds where a `[[fill]]` of `forest` replaces the default (no stands).

The floor is painted before the plant catalogue of the install is read, so where a species of the list has no model in
the install the floor can differ from the trees. It also does not ask the water rule of the dry climate (palms, figs
and oleander do not count).

**Left out.** The floor is one of two classes per cell; a mixed stand near half and half gets the floor of the slightly
larger share. Not yet judged in the game.
