<!--
SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>

SPDX-License-Identifier: AGPL-3.0-or-later
-->

# Buildings: how the official maps place them, a catalogue, and fitting them into a scaled map

2026-12-24. Groundwork for a building design; sections 5.4 and 5.5 of `2026-11-04-naves-design.md` are the outline it
builds on. Three questions: how do Livonia and Chernarus place buildings, can Náves generate a building catalogue
(entrances included) from the user's install, and how do buildings fit when the map is scaled down but they are not.

All code was throwaway. Game files were only read; nothing from them is in the repository apart from the figures here.

## Summary

1. **The catalogue can be generated.** `dayzmake-core` 0.7.1 gives everything needed. Reading 3516 structure models with
   their collision, floor and memory meshes takes under a second. Entrances come out of the geometry; about ten models
   used on the official maps need a hand-made tag.
2. **"Entrance faces the road" is too strict.** The rule of the official maps is closer to "the entrance does not face
   away from the road": front or side, seldom the back.
3. **At 1:2, spread first and drop second.** On Berchtesgaden this keeps 51 % of the buildings with the roads as built today
   and up to 59 % with small residential streets and no service roads (section 6). Dropping alone keeps 14 % even with
   narrower roads. The result is about as dense as the real place.
4. **Towns need more than spreading.** Street rows dissolve and landmarks get lost; towns need a street-row step and
   landmarks placed first.

## 1. Method

- Objects: the 64-byte object records of `enoch.wrp` and `ChernarusPlus.wrp` (about 2.93 and 2.97 million). Check: all 5753 and
  11 679 entries of the server missions' `mapgrouppos.xml` were found with the same position, height and rotation.
- In this record the first three floats are the image of the model's x axis, as in the 8WVR.
- Terrain: the height grid of the same files (2048 x 2048). Check: the author's zero of the buildings lies on it within
  0.2 m for 80 % of them.
- Roads: the road pieces among the objects, including tracks and paths, as convex hulls.
- Settlements: buildings near a `Capital`, `City` or `Village` name of the world config (900, 600, 350 m). "Rural" is
  the rest, so it contains hamlets.
- A building is a structure model of at least 9 m² and 1.8 m height that is not a wall, road, rail, ruin or similar, by
  folder and name. The house figures use `residential\houses` only.

## 2. How the official maps place buildings

10 % / 50 % / 90 % values, in metres unless noted.

| Houses (`residential\houses`) | Livonia village | Chernarus village | Livonia city | Chernarus city |
|---|---|---|---|---|
| number | 511 | 1082 | 270 | 722 |
| wall to the road's edge | 1.6 / 6.0 / 36 | 2.4 / 6.8 / 17 | 2.0 / 6.2 / 39 | 1.8 / 5.3 / 11 |
| wall to the next building of any kind | 3.0 / 8.7 / 20 | 2.8 / 6.6 / 16 | 2.6 / 7.1 / 16 | 2.4 / 5.6 / 13 |
| wall to the next house, along a street | 8 / 18 / 46 | 7 / 16 / 45 | 7 / 18 / 41 | 0 / 14 / 32 |

- **Sheds and barns stand behind the house**: village sheds 16 to 27 m from the road's edge (median), farm buildings 18 to 43 m.
- **Built-up ground** here and below: the outlines of all buildings of 12 m² or more of a settlement (houses, town buildings, sheds, farms, churches, industry), each grown by 25 m, joined, and shrunk by 15 m. A lone
  building of 100 m² covers 12 % of its own built-up ground, so the figure says little about loose groups.
- **Outbuildings** (sheds, garages, anything under 40 m²) are 17 to 22 % of the built ground in villages and cities, and about half of the buildings.
- **Density**: villages have 13 to 14 buildings per hectare of built-up ground and cover 11 to 13 % of it (medians).
  Cities cover 14 to 17 %, the two large Chernarus cities 20 %.
- **Variety**: in villages a house has the same model as one of its three nearest neighbours in 1 % (Chernarus) and 6 %
  (Livonia) of cases; chance would give about 13 %. Repeats are avoided on purpose. Chernarus cities repeat at 16 %
  (chance 12 %), from rows of the same town houses.
- **Few models do most of the work**: 33 to 40 different house models per settlement kind.

### Which way the entrance faces

Houses and other buildings of at least 40 m² with exactly one outside door, within 25 m of a paved road. Chance is 25 / 50 / 25.

| | front | side | back |
|---|---|---|---|
| Chernarus village | 60 % | 35 % | 5 % |
| Chernarus city | 47 % | 41 % | 12 % |
| Livonia village | 32 % | 53 % | 14 % |
| Livonia city | 45 % | 40 % | 14 % |

Front is more common than chance and the back much rarer, but the side is normal, mostly so on Livonia. Walls are square to
the road (within 10°) for 73 to 76 % of village buildings.

### Slope

| Houses | median | 90 % | largest |
|---|---|---|---|
| slope of the ground within 30 m | 5 to 6 % | 13 to 14 % | 30 to 41 % |
| height difference under the footprint | 0.4 m | 0.9 m | |

The official maps do not level the ground fully under a house: the foundation, 1.5 to 2.1 m deep on most houses, takes up the rest.
Alpine terrain will exceed these figures often; there a pad or a refused site is needed.

## 3. A generated catalogue

Náves can build the catalogue on the user's machine at first use and keep it in its cache, for the game and for chosen
mods. The repository then holds no game data, only our own tag file. It fits onto `ModelCatalog` of the
`model-catalog` branch.

| Needed | Source | State |
|---|---|---|
| footprint, height | collision mesh, slices from 0.3 to 2.5 m above the ground | works |
| depth of the foundation, ground level | collision mesh, bounding centre | works |
| outside doors: place, direction, width, sill height | door parts of the collision mesh and a flood from outside with all doors shut | works, see below |
| openings without a door | the same flood, reaching floor under a roof | works for sheds; porches give extra hits |
| use (Village, Town, Farm, Industrial, …) | `usage` in `mapgroupproto.xml` of the server missions | works where the class is listed; needs the DayZ Server files |
| kind on the map (house, church, hospital, …) | model property `map` | works; spellings need cleaning up |
| how often and where it is used | object lists of the official worlds | works |
| style (city, village, rural), storeys | folder, name, usage, height | rule of thumb, needs tags |

Of 808 building models, 314 have an outside door, 182 only an opening, 312 neither. Of the 356 used on the two
maps the numbers are 162, 59 and 135. The 135 were read through by name: nearly all are containers, silos, towers, monuments, bunkers and tents.
The real misses are `barn_metal_big` (two colours), `boathouse`, `mil_reinforcedtank2`, `city_stand_news2`,
`slum_house2`, `lighthouse` and the open sheds, which are open on whole sides. These get a hand-made tag.

The figures come from the client's model files. The files of the DayZ Server, which Náves builds from, give the same footprints and entrances for all 808 models.

One model (`village_pub`) was compared with its render: all three entrances were right. The other detected doors have only been
checked by plausibility, so a contact sheet of the 162 models belongs to the first implementation task.

## 4. Fitting buildings into a scaled map

At 1:2 a place has a quarter of its ground, and buildings and roads keep their size. Map-making knows the
problem as *generalisation*: select, displace, simplify.

Prototype on Berchtesgaden: 7143 OSM buildings of 12 m² or more, as rectangles with the area of the real footprint, and roads and
tracks with full width at scaled places. Wanted: 4 m between buildings and 1.5 m to a road. The roads here
were 4 to 7 m wide, narrower than Náves builds them; section 6 has the figures with the real widths.

- **Drop only**: of two buildings in conflict the less important one goes; a building on a road goes.
- **Spread, then drop**: buildings push each other and the roads push them, up to 15 m from their place, 30 m for groups
  of up to 8 buildings. Then the losers of the conflicts that are left go, and it starts again until none is left.

| Kept | 1:1 | 1:2 | 1:3 |
|---|---|---|---|
| drop only | 65 % | 14 % | 6 % |
| **spread, then drop** | **96 %** | **54 %** | **36 %** |
| &nbsp;&nbsp;one or two buildings | 99 % | 92 % | 83 % |
| &nbsp;&nbsp;farm or hamlet (3 to 8) | 99 % | 85 % | 70 % |
| &nbsp;&nbsp;village (9 to 60) | 99 % | 52 % | 28 % |
| &nbsp;&nbsp;town (over 60) | 93 % | 35 % | 16 % |

- Nothing is left in conflict. Buildings move 7.6 m at the median at 1:2. The slowest run took 15 s in Python on one core.
- **Density comes out right by itself.** In towns 22 % of the ground is covered at 1:2 after spreading, as in the real
  place at 1:1 (22 %). Unscaled and unmoved it would be 57 %. That is above the official maps (14 to 20 %); a gap of 8 m
  gives 18 % and keeps 47 % of all buildings.
- The scale is only a number in the method, so other scales need no other code.

What the prototype does badly:

- **Landmarks**: only 65 of 116 churches, hotels, schools and similar are kept at 1:2. Large buildings do not fit between full-width
  roads. They must be placed first, may move further, and may push smaller roads out of the way or take a smaller model.
- **Street rows**: in towns the survivors are scattered between the roads. A real street needs its buildings in a row, at one
  distance from the road.
- **Access roads**: service roads and driveways of dropped buildings stay and eat the space. They should go with the
  buildings they serve.
- It ignores slope, water, rails, forest and the real size of the chosen models.

## 5. Proposal for the design

1. **Catalogue** (section 3), with a contact sheet to check the entrances and a small tag file.
2. **Space**: what is free after rails, water, roads and slope, at any scale.
3. **Landmarks first**, with the largest allowed move.
4. **Single buildings, farms and hamlets**: keep the group together and spread it outwards; drop only as a last resort.
5. **Villages and towns**: per street side, keep the order of the buildings and set as many as fit in a row, with the
   distances of section 2; fill the ground behind with sheds and yards; then drop what is left over, evenly.
6. **Model choice** by footprint, use, storeys and place, avoiding a neighbour's model.
7. **Orientation**: walls square to the road; entrance to the front or side, never to the back when another way fits.
8. **Ground**: a pad where the height difference exceeds what the foundation covers; no building where the slope is too large.
9. **Dropped buildings** stay in the project as "dropped for scale", as the main design says.

Order: the catalogue does not depend on railways or water and can start now. Placement has to give way to both, so it
follows their merge.

## 6. Decisions (maintainer, 2026-12-24) and the tests behind them

1. **Town density**: start with the 14 to 17 % covered ground of most official cities, as a setting.
2. **Farm buildings may move up to 30 m** in the game (left to the tests). At 1:2, 10 m keeps 66 % of the farm and hamlet buildings,
   20 m 83 %, 30 m 85 %; 45 and 60 m add nothing. Half of them move 8 m or less.
3. **Service roads and driveways go with their buildings. In towns only the very main road through the place stays big**; in Germany
   that is a Bundesstrasse, Staatsstrasse or Landesstrasse. **All other streets become small.** In OpenStreetMap terms, which also
   work elsewhere: `motorway`, `trunk`, `primary` and `secondary` keep their width, `tertiary`, `unclassified`, `residential`,
   `living_street` and `service` get the narrowest paved road (`asf3`, 7 m). The "7 m" rows below are this rule.
4. **Roads between farm buildings may become gravel roads** (`grav`, 6 m), even where the real road is paved. Proposed reading:
   service roads, farm access roads and small dead ends in a farm or hamlet; a road that goes on to the next place keeps its surface.

Section 4 was measured with roads narrower than Náves builds them: residential streets are the 10 m `city` family today,
primary roads 12 m, secondary 9 m. With the real widths, at 1:2 and with a 4 m gap:

| Roads | road share of town ground | buildings kept, all / town | landmarks kept (of 116) |
|---|---|---|---|
| as built today | 29 % | 51 % / 30 % | 61 |
| residential streets 7 m (`asf3`) | 25 % | 52 % / 32 % | 61 |
| the same, no service roads | 18 % | 59 % / 38 % | 79 |
| the same, narrow street blocks merged | 17 % | 59 % / 39 % | 83 |
| residential streets 5 m, no service roads | 14 % | 60 % / 40 % | 84 |

- **The service roads take the most space**, not the residential streets. The runs drop all of them, so this is the upper
  bound; the rule keeps those that still serve a building.
- `asf3` (7 m) is the narrowest paved family; 5 m would mean a dirt road and gains almost nothing.
- Merging blocks too narrow for a row of houses removes 66 street pieces. It helps landmarks a little. Taking an edge between
  two blocks cannot cut the network.
- With small streets and no service roads, buildings that merely fit cover 23 % of the towns. That is above the wanted 14 to 17 %, so
  **the density setting, not the lack of space, decides how many stay in a town**. The spare room can go to landmarks, street rows and yards.

## 7. Not looked at

Fences and yards, loot positions, Sakhal and Nasdara, models of mods, the performance cost of dense towns, and which houses can be
entered. The two official maps are the only yardstick for "looks right"; no generated placement has been seen in the game.
