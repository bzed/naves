<!--
SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
SPDX-License-Identifier: AGPL-3.0-or-later
-->

# Náves: hunting stands, feeding places, wood piles and rocks

Status: approved by the maintainer on 2026-12-24, with the condition that correct placement and ground levels are part of the plan (3.6 and 5.4 were
added for it).

## 1. Intent

The forests of a map hold nothing but plants. The maintainer wants hunting stands, feeding shacks, beetle traps and similar
items in them, placed where a hunter or forester would put them. The vegetation design (9.4, decision 3) named this as a later
object rule; this is that rule.

What the maintainer decided:

- Hunting stands stand at open areas in the woods or at the forest line, with the **ladder towards the forest**.
- The big feeding shack needs enough space between the trees; the small rack is less critical.
- Objects mapped in OpenStreetMap go **first**, all others are placed at random.
- A **stage of its own, before the trees**.
- **Wood piles** belong to it, and **random rocks**: the higher in the mountains the more rocky areas, especially above the dwarf-pine belt.

The design has two parts that can be built one after the other: the forest objects (5.1 to 5.7) and the rocks (5.8).

## 2. Goals, non-goals, anti-goals

- **Goals:** every place looks chosen; the stands and shacks can be climbed and hold loot; the same input gives the same places;
  each object can be moved, turned, replaced and deleted.
- **Non-goals:** other OpenStreetMap point objects (benches, crosses), forest huts, fences, loot for other buildings, `areaflags.map`,
  own models, cliffs built from rock models (`rock_wall*`, `rock_spike*`: they have to be fitted to the terrain, a design of its own).
- **Anti-goals:** a stand that looks into a wall of trees, a tree through a shack's roof, anything on a road, a hanging leg.

## 3. What was measured (2026-12-24)

### 3.1 The official maps

From the object lists of Livonia and Chernarus. "Per km²" is per km² of forest, my estimate (20 m cells with 4 trees or more).
Distances are from the object's centre, to a trunk or to the centre of a road piece; ranges are medians of the two maps.

| Object | Livonia, per km² | Chernarus, per km² | Nearest tree | Road or path | Next of its kind |
|---|---|---|---|---|---|
| `Misc_DeerStand1` and `2` | 1.8 | 2.7 | 6 m | 94–125 m | 650–1100 m (same model) |
| `Misc_FeedShack` | 1.1 | 1.4 | 6 m | 29–45 m | 800–900 m |
| `Misc_FeedRack` | 2.4 | 5.4 | 4 m | 34–106 m | 240–530 m |
| `Forest_BeetleTrap1` to `3` | 1.7 | none | 4 m | 46–75 m | 470–680 m (same model) |
| `Forest_Anthill` | 13.9 | none | 3 m | 90 m | 20 m |
| `Misc_WoodPile_Forest1` to `3`, rows in the forest | 0.7 | 4.0 | – | 9 m | – |

- **Stands:** at 81 to 90 % the quarter in front (4 to 45 m) has less than half the trees of the quarter behind the ladder. Median
  1 tree in front, 26 to 33 behind. The opposite happens at 2 to 4 %.
- **Houses** are 300 to 380 m from a stand (median), over 100 m at 95 %.
- **Shacks:** on Livonia the ladder points to the road or track (within 60° at 82 % of those within 60 m); on Chernarus only 55 %.
- **Slope** (90th percentile): stands 13 to 17°, shacks 10 to 13°, racks 11 to 17°, traps 12 to 13°, anthills 15°.
- **Upright:** stands, shacks and traps 2 and 3 are never tilted. Anthills lean with the ground.
- **Conifers:** 97 % of the traps and 96 % of the anthills stand where most trees are conifers.
- **Wood piles** in the forest stand in rows, mostly 3 long, 2.5 m from pile to pile along the model's x axis, parallel to the road
  or track; 79 % are within 20 m of it.

### 3.2 The models

Sizes in metres; "below" is how far the model reaches under its author's zero. The ladder is given in model axes.

| Model | x × height × z | below | Ladder |
|---|---|---|---|
| `Misc_DeerStand1` | 2.57 × 7.21 × 2.66 | 0.15 | +z, view −z |
| `Misc_DeerStand2` | 3.98 × 7.34 × 3.44 | 1.25 | +z, view −z |
| `Misc_FeedShack` | 7.62 × 6.55 × 4.45 | 0.93 | −x |
| `Misc_FeedRack` | 1.92 × 2.20 × 1.52 | 0.34 | – |
| `Forest_BeetleTrap1`, `2`, `3` | 0.11 × 1.61 × 0.65, 0.13 × 1.59 × 1.07, 0.57 × 1.91 × 2.20 | 0.31, 0.20, 0.10 | – |
| `Forest_Anthill` | 2.80 × 1.11 × 2.74 | 0.12 | – |
| `Misc_WoodPile_Forest1`, `2`, `3` | 2.72 × 1.59 × 2.01, 2.54 × 1.55 × 2.01, 2.46 × 1.50 × 2.34 | 0.02, 0.02, 0.03 | – |

`Misc_*` stands, shack and rack are in `dz\structures\residential\misc\`, the piles in `dz\structures\industrial\misc\`, traps and anthill
in `dz\structures_bliss\specific\forest\`.

The **author's zero** is the point the modeller built the model around: ground level, near the middle of the ground plan. It is not the point a world file stores (3.6).
Outlines and corners are taken from the real box around the author's zero; for the shack that box is lopsided (x from −5.38 to 2.24 m).

The rocks are in the base game: `dz\rocks\` (`stone1` to `stone5`, `rock_*`), `dz\rocks\snow_rocks\` (their snow versions, same archive), `dz\rocks_bliss\` (`stone6` to `stone10`, bare and `_moss`).

### 3.3 Rocks on the official maps

- **Livonia** has 253 000 rock objects, about 37 per hectare of forest. 99 % stand among trees, and 97 % are the mossy stones `stone6_moss` to `stone10_moss`
  (1 to 2 m), upright, at scale 0.73 to 1.27, 8 m from the next of the same model.
- **Chernarus** has 34 500, about 4 per hectare of forest, 65 % of them among trees. Most are `stone5` and `stone4` (1.6 and 3.9 m), typically tilted by 4° and up to 29°; about 2 500 are single
  rocks of 8 m and more (`rock_apart*`, `rock_monolith*`, `rock_spike*`).
- Neither map reaches above a tree line, so they say nothing about the high ground. The numbers for it in 5.8 are proposals.
- The game has a grey and a bright set of the big rocks (the bright one looks brown, see 5.8), and snow-covered versions of both and of `stone1` to `stone5`.

### 3.4 The Berchtesgaden example (scale 1:2)

33 km² of mapped forest at map scale. OpenStreetMap has 15 `amenity=hunting_stand` and 2 `amenity=game_feeding` on the map. All 17 are in mapped
forest, the stands 45 to 820 m (real) from its edge, and 8 of the stands less than 10 m from a road or path, which at 1:2 with roads of full
width can lie on the road. 7 of the stands have `raised=no` (a blind on the ground).

### 3.5 The mission

`mapgroupproto.xml` of Livonia has loot groups for `Land_Misc_DeerStand1`, `Land_Misc_DeerStand2` and `Land_Misc_FeedShack` (usage `Hunting`, 2 to 3
items each), none for the other models. Náves copies that file and empties `mapgrouppos.xml`, the list of where the groups stand.

### 3.6 Ground levels

- **A world file stores the bounding centre of a model, not its author's zero.** To stand a model with its zero at a point, the position is that point plus the centre, turned, leaned and scaled
  like the model. `binarize` moves nothing: in two real builds (2 689 and 32 970 objects) every position came out as it went in. The branch `model-catalog` found the same and documents it in `docs/formats/binarize-world.md`.
- **On the official maps the author's zero is on the ground** for all objects of 3.2: the lowest point lies under the ground by the "below" of the table, within 5 cm (median).
- **The engine leans the wood piles with the ground by itself** (`placement = slopelandcontact`); in the file they are upright.
- **The stones** lie with their zero on the ground too, which hides 25 to 50 % of their height. The big rocks lie deeper (medians): `rock_apart1` with the zero 1.8 m under the ground, `rock_apart2` 0 m, `rock_monolith3` 2.3 m, `rock_monolith4` 3.3 m.
- **Náves gets it wrong today in two places.** Models placed by hand are written with the centre at ground height, so a hunting stand is 3.4 m too deep; `model-catalog` fixed that, and this work took their ground from `sample_game`, as the game draws it. Generated **plants** had the same fault: a
  large spruce (`t_PiceaAbies_3f`, 29 m) stood 12 m too deep. This was fixed before the vegetation was switched on; every picture of the forest taken before shows it.
- The dwarf pines were judged on such pictures. Their setting of 0.6 to 1.0 m was really 2.5 to 2.9 m, because the centre of the small Scots pine is 1.93 m above its zero.

## 4. Approaches

1. **A stage of its own before the trees.** It places the objects once the forest outline is known and reserves their ground; the trees
   grow around them. Room is guaranteed, and a moved object takes its clearing along. Costs a new stage. **Picked by the maintainer.**
2. **After the trees,** in gaps that are large enough. The trees stay as they are, but dense forest has few gaps for a shack, and mapped
   places would need trees removed all the same.
3. **As presets of the vegetation fill.** Least new code, but the fill knows no direction, view or distance to a road.

## 5. The design

### 5.1 Stage and order

The stage runs after `ground_for_vegetation` (which decides the forest outline, on the final terrain, with roads, lots and power poles
known) and after the ground is painted (lots, paths, road beds), directly before `vegetation`: it needs the finished ground classes.
It does, in this order:

1. place the mapped objects (5.2);
2. place the random ones (5.3), kind by kind: stands, shacks, racks, wood piles, traps, anthills;
3. apply the user's edits of these objects;
4. add what each object keeps free to the `Surroundings` (5.5), from which the vegetation makes its mask.

The user's trees and models of `edits/objects.toml` are already known then and are avoided like anything else in the way. The stage changes no terrain, ground
class or forest outline. Its switch is a constant (`FOREST_OBJECTS_ENABLED`), on since 2026-12-25 together with the vegetation and the rocks. It needs the vegetation stage: without it there is no outline, and nothing is
placed. With it off, the world and the mission are byte for byte the ones of before (only the count of OpenStreetMap elements in the report
may grow by the feeding places).

### 5.2 Mapped objects

- `amenity=hunting_stand` gives a stand, also with `raised=no`: the game has no model of a blind on the ground.
- `amenity=game_feeding` gives a shack where one is free (5.4, slope and height included) within 15 m, otherwise a rack. `osmkind` must learn this tag as a `PointObject`.
- A node stands at its place, an area at its centroid. Mapped objects need no forest, clearing, road or distance to each other.
- If the place is not free (5.4), the nearest free one within 25 m is taken. If there is none, the object is left out and reported.
- **Direction of a stand:** the ladder points to the forest. At or near an edge (30 m) the view is the way out of the forest. Deep in the forest the view is, of
  16 directions, the one with the largest share of open ground up to 60 m; between equal ones the one that falls away most, then the seed decides.
- Lengths are map metres, as everywhere in this section.

### 5.3 Random objects

The number of a kind is its density times the forest area of the map (cells of the outline), rounded, **less the mapped ones** of that kind, and never below 0.

| Kind | Per km² of forest | Least distance to its kind | Where |
|---|---|---|---|
| Hunting stand (both models, half each) | 2.0 | 300 m | at the forest line or at a clearing of 0.25 ha or more |
| Big shack | 1.2 | 400 m | 10 m or more inside the forest, 10 to 100 m from a road or path |
| Small rack | 3.0 | 150 m | 5 m or more inside the forest, 10 m or more from a road or path |
| Beetle trap (three models) | 1.7 | 100 m | conifer stands, 5 m or more inside the forest |
| Anthill | 10 | – | conifer stands; groups of 1 (75 %), 2 or 3, within 25 m |
| Row of wood piles | 2.0 | 150 m | beside an unpaved road or a track that runs through forest |

**Forest** here is the outline without the dwarf-pine belt and the tree groups. A **conifer stand** is one whose chosen species are at least half conifers by weight.

**Stands** need all of this:

- the foot is on the forest side of the edge, 0 to 6 m inside;
- the view is the way out of the forest, and at least 70 % of the quarter in front, up to 45 m, is open ground: no forest, water, lot or building;
- no building within 100 m, and none in the quarter in front up to 150 m;
- 10 m or more from a road.

Places at a clearing inside a wood count double against places at the outer line, and places 50 to 170 m from a road or track count double against others.

**The shack's ladder** points to the nearest road or path. Racks and traps get a random direction. A **row** has 2 to 5 piles (mostly 3), 2.5 m
apart along the model's x axis, parallel to the road, the near side 1 m beyond the road's edge. Where the whole row does not fit there it is set out by 0.5, 1 or 1.5 m (bends, the outlines of road pieces). Places
where the whole row fits come first; only while rows are missing is a row shortened to its longest part that fits, at least 2.

**How a place is chosen.** The map is divided into tiles. Each tile draws a fixed number of candidates per kind from the project's vegetation
seed, the kind and the tile, drops the ones that break a rule, and keeps the best one. The kept candidates of the map are taken in the order of a seeded hash, skipping any that is too near
one that already stands, until the number is reached. If the map has fewer good places, fewer are placed, and the report says so; no rule is relaxed.

### 5.4 Free places and height

- **Free** means that the outline of the model, turned, touches no road, path, rail bed, water, lot, building, deck, placed model, runway, piste, power pole or other
  object of this stage. A margin of 1 m is kept to all of them, 2 m to a road or rail bed (a row of piles: 1 m to the road). Under a power line or an aerialway only racks, traps, anthills and piles may stand.
- **Not on moved ground:** no random object where the build changed the height by more than 1 m.
- **Slope** at most 15°, for the shack 12°. Mapped stands and racks have no limit.
- **Height:** objects stand upright. Their **author's zero** lies at the ground height at its own place, and is lowered until no corner hangs: the ground at every corner is at least
  as high as the lowest point of the model. If the ground at a corner is then more than 0.6 m above the zero, a random place is not used; a mapped stand or rack is built all the same. Anthills lean with the ground instead. Wood piles are written upright with the zero on the ground, because
  the engine leans them. No object is scaled.
- **Ground** is the finished terrain, triangulated as the game does it (`sample_game`), after all earthwork.
- **World file:** the build adds the model's centre to every position (3.6), for plants too. The build checks the installed models against the table, as it does for the poles.
- **Plants** stand with their author's zero on the ground, less the sinks of the vegetation design (9.8). The default of `belt_pine_sink_m` becomes 2.5 to 2.9 m, so the dwarf pines keep the look the maintainer picked.

### 5.5 What is kept free of plants

| Object | Trees (trunks) | Bushes |
|---|---|---|
| Stand | 2 m around the outline, and the **view**: a sector of 80° and 30 m from the front | 1 m around the outline |
| Shack | 2.5 m around the outline, and 5 m in front of the foot of the ladder, 3 m wide | the same |
| Rack | 1.5 m | 1 m |
| Trap | 1.5 m | 1 m |
| Anthill | 0.5 m | 0.5 m |
| Pile | 1 m | 0.5 m |

The view gives a mapped stand deep in the forest its own small opening of about 600 m². At the edge it only takes the small trees of the soft edge away. The forest outline and the
forest floor stay as they are, so the ground in an opening is forest floor with bushes.

The user's edits of trees come first: they are matched against all plants, then the generated plants in a free place are taken away. A tree the user moved, replaced or put there stays, a deleted one stays deleted.
The same holds for big rocks (5.8), also for one that the user put in the place of a stone. The stones keep off the trunks as they were before that last clearing, so no stone moves for it.

### 5.6 Loot

- The mission's `mapgrouppos.xml` gets one `<group>` for every object of the **finished** object list whose model is one of the two stands or the shack. So a moved, replaced or deleted object is
  right, and a stand the user placed by hand has loot too.
- Form: `name` is the class (`Land_Misc_DeerStand1`), `pos` the object's position in the world file, so its **centre** (east, height, north), `rpy` is `0 0 yaw` and `a` is `90 − yaw`, both in degrees, wrapped to ±180. Checked
  against all 5753 groups of Livonia: positions equal, angles within 10⁻⁶.
- The order is by position, so the file is reproducible.
- The groups come from the general loot list of the build (every object of the world whose class the mission's
  `mapgroupproto.xml` has), so they do not depend on the switch of 5.1: a stand placed by hand has its group also
  while the stage is off.
- **Known limit:** loot tiers come from `areaflags.map`, which is still Livonia's.

### 5.7 Editing, settings, report

- Ids have their own preset, `forest`. A mapped object is named by its OpenStreetMap element, a random one by kind, tile and the **number of the candidate** in its tile. The candidates depend
  only on the seed, the kind and the tile, so a change elsewhere never gives an id to another place.
- Edits are matched by id, not by model. With the stage off they wait in the file, with a warning.
- **An edited object stays, also when the build would no longer choose it** (a new road made another candidate better): a moved or replaced one is built where the user has it (a replaced one at the place and heading it had when it was replaced). The random
  choice does not look at edits at all, so two objects may end up close together if the user puts them there. A deletion of a candidate that is not chosen does nothing. Only an edit of a mapped object that OpenStreetMap no longer has is reported as orphaned; a moved
  one is then kept as an object of its own, as for the roads.
- A model from 3.2 gets its height by 5.4, also after a move or as a replacement. Any other model that replaces one stands with its author's zero on the ground.
- Models placed by hand (`edits/objects.toml`) stand with their author's zero on the ground plus the user's offset. The centre came with `model-catalog`. This work changed the ground under them from the bilinear height to `Heightmap::sample_game`, the two triangles per cell that the game draws, and checked it in the game.
- A deleted object is not replaced by another one, and an edit moves no other object. An edited object stands where the user put it, whatever the rules say.
- `naves.toml` gets a table `[forest_objects]` with the density of each kind per km² (`hunting_stand`, `feed_shack`, `feed_rack`, `beetle_trap`, `anthill`, `wood_piles`), 0 to 50, 0 for none **of the random ones**. The seed is `[vegetation] seed`.
- `report.json` gets a section `forest_objects`: per kind mapped, random, wanted, moved and left out. Findings only for mapped objects that were left out.

### 5.8 Rocks

Two kinds, because one needs room and the other fits anywhere:

- **Big rocks** (`rock_apart1`, `rock_apart2`, `rock_monolith3`, `rock_monolith4`; on bright maps `rock_wallh4`, `rock_wallh6`; 6 to about 18 m) are placed after the forest objects and **before the trees**, which keep 1 m from their outline.
- **Stones** (1 to 4 m) are placed **after the trees**, in the gaps between the trunks. So they change no tree.

**How many**, per hectare of map, at density 1:

| Ground | Stones | Big rocks |
|---|---|---|
| Forest, low | 4 | 0 |
| Forest, just below the tree line | 15 | 0.2 |
| Dwarf-pine belt | 20 | 0.5 |
| Above the belt, on grass | 15 | 0.7 |
| Above the belt, on rock or scree | 40 | 2 |
| Rock or scree below the tree line | 25 | 1 |
| Snow above the belt | 25 | 2 |
| Open grass below the tree line, steeper than 25° | 3 | 0 |
| Fields, meadows, lots, settlements, water, other open ground | 0 | 0 |

- **Grass above the belt** goes by height. `natural=grassland` in OpenStreetMap, which the ground classes paint as a meadow, counts as grass there (and as the belt within it).
  Farmed ground (`landuse=meadow` or `farmland`, village greens, pastures, orchards, lots, settlements) gets none at any height, also where the same area is tagged as grassland. Below the tree line a grassland is as a meadow: none.
- **Only the ground they can stand on counts:** the number of a tile takes points that are too steep for the kind as 0.
- **With the height:** in the forest the number rises linearly from the lowest forest of the map to the tree line. The heights are the effective ones of the
  vegetation design (9.5), so the change wanders with the tree line instead of following a contour. A map without a tree line keeps the low number.
- **In fields, not evenly:** a seeded noise (wavelength about 60 m) gives patches with up to three times the number and patches with none; the mean stays.
- **Below rock faces:** the number is doubled where the slope above, within 40 m, is steeper than 40°. That is where blocks come to rest.
- **Which model:** mossy stones in the forest, bare ones in the belt and above, snow-covered ones on snow and everywhere in the cold climate. In the dry climate the forest gets bare
  ones too; the sand-coloured versions belong to a DLC and are not used. Rocks are grey or bright by a setting, because Náves does not know the
  geology; default grey, the Berchtesgaden example gets bright. Bright means limestone: the big rocks are the two wall rocks below, and the bare
  stones are the grey `stone6` to `stone10` only (not the dark `stone1` to `stone5`). Mossy stones stay in the forest. Snow keeps the snow models,
  because the game has no snow version of the wall rocks.

  | Big rocks | Models | Size at scale 1 | Zero below ground (m) |
  |---|---|---|---|
  | grey | `rock_apart1`, `rock_apart2`, `rock_monolith3`, `rock_monolith4` | 8 to 14 m | 1.8, 0, 1.5, 1.5 |
  | bright | `rocks_bliss\rock_wallh4`, `rocks_bliss\rock_wallh6` | 13.4 x 13.3 x 8.3 m, 19.7 x 15.5 x 8.9 m | 1.0, 0.89 |
  | snow | the snow models of the set, as before | | |

  The wall rocks are parts of cliff walls, but they are closed from every side (checked on the meshes: no back face is seen). Their zero is
  at about half height, where they are widest. With the zero on the ground one end of `rock_wallh6` leaned out by up to 2.1 m in the game.
  So both are sunk, by one rule: the smallest depth at which the mesh above flat ground reaches at most about 0.5 m beyond its own section
  at the ground (at scale 1), but never so deep that less than 2.5 m shows at the smallest scale (0.7). Where the two conflict, the height wins, and it does for both:

  | Model | Depth for 0.5 m of overhang | Depth used | Overhang at scale 1, before and after | Shows at scale 0.7 |
  |---|---|---|---|---|
  | `rock_wallh4` | 1.2 m | 1.0 m | 0.56 and 0.60 m | 2.5 m |
  | `rock_wallh6` | 2.05 m | 0.89 m | 2.05 and 1.31 m | 2.5 m |

  So `rock_wallh6` keeps an overhang. The random extra depth (below) can hide up to 0.6 m more. Livonia buries them about 3 m (median), as parts of cliffs;
  here they stand on open ground.
- **How they lie:** turned at random, scale 0.7 to 1.3 (`rock_wallh6`: 0.7 to 0.9, that is 13.8 to 17.7 m), leaning with the ground up to 25°. The author's zero lies on the ground; for the big rocks it lies lower: 1.0 m for `rock_wallh4`, 0.89 m for `rock_wallh6`, 1.8 m for `rock_apart1`, 0 m for
  `rock_apart2`, 1.5 m for the monoliths (the snow versions, grey and brown, alike) (deeper than that, as on Chernarus' slopes, little of them would show on open ground), and
  up to 10 % of the height lower at random, always so deep that no corner hangs in the air. Up to 45° slope for stones, 35° for big rocks.
  `stone8` (all looks) only up to 22°: its mesh does not fill its box, and on steeper ground one end stands more than 0.15 m clear (at scale 1; worked out from the mesh). Another stone lies there.
  A place is not used where a bottom edge would stand more than 0.05 m above the ground, or where the ground in the middle rises above the model's ground plane by more than half of what the rock shows on flat
  ground (a step, such as a road bank). Nor where, at the rim, the ground lies further below the model's ground plane than half the depth of the model below its zero (but 0.6 m is
  always allowed): the mesh narrows there and its underside would show, as over a ledge. The rim is the middles of the sides of the box and points 70 % of the way to its corners. On slopes over about 38° this rule also changes the mix of models: rocks lean by at most 25°, so they lie deeper there, and models that are low for their width are refused first.
- **Plants:** stones keep 0.3 m plus their half width from a trunk, and the foot of every bush stays 0.3 m outside their leaned outline. No plant gives way.
- **Kept free:** nothing on a road, path, rail bed, water, lot, building, runway or piste, nor on a forest object. Stones keep 1 m from a road's edge, big rocks 4 m. No big rock stands in the view of a stand, in front of a shack's ladder,
  or under a power line. Stones may lie on moved ground, big rocks not (their edges are looked at about every metre).
- **Objects and edits:** ids have the preset `rock` and are named by tile and slot. Edits work as for trees (by place), but a replaced rock stays at the place and heading of the edit, because the plants gave way there; like trees the editor shows them only when zoomed in.
- **Settings:** a table `[rocks]` in `naves.toml` with `density` (0 to 4, default 1) and `colour = "grey"` or `"bright"`. The seed is `[vegetation] seed`.
- **Report:** `report.json` gets a section `rocks` with the counts per kind and ground.
- **Switch:** a constant of its own (`ROCKS_ENABLED`). It needs the vegetation stage, like the forest objects.

**Amount of objects.** The example has about 275 000 plants, and a build with one million was playable. The rocks must stay under 150 000 on the example. The frame rate is measured
above the belt with and without them, on a quiet machine, before the switch-on.

## 6. Constraints

`AGENTS.md` holds: test first, no game data in the repository, no panics on file contents, reproducible output, manual and `CHANGELOG.md` in the same
commits. The mod ships no game models. The archives of the models must be part of the unpack step for `binarize` (a missing archive stopped full builds
before, PR #75). The forest objects add at most 5 s to the example's build, the rocks at most 10 s. Traps and anthills come from the Livonia archives, as the power poles do.

The railways and water (PR #60) are not a condition: they come in through the `Surroundings`.

## 7. Testing

- Synthetic maps: a straight forest line gives stands with the ladder to the forest (all four directions); a clearing of 0.3 ha gets one, a gap of 0.1 ha does not; no stand looks at a building.
- Mapped: a stand on a road moves off it; one with no free place is reported; `raised=no` gives a stand; a mapped stand in deep forest has an empty view sector after planting; mapped ones count towards the number.
- No trunk within the distances of 5.5 of any object; outside them the forest is the same, tree for tree, as without the stage. The fills place their plants without the objects and then take away the blocked ones, so nothing fills in next to a removed tree.
- Heights: on a slope of 12° no corner hangs and none is buried by more than 0.6 m. The y in the written world is the height of the zero plus the centre, for an upright, a leaning and a scaled object, and for a tree.
- **Ground levels of a real build:** a script reads the binarized world and compares every object of this design and every plant with the terrain under its author's zero. In the game: a big spruce, a stand on
  a slope, and a stand placed by hand, seen from the ground next to their feet.
- Edits: move, turn, replace, delete; ids survive an unrelated road edit; a moved stand stays when a new road changes the choice in its tile; the clearing follows a moved shack.
- Loot: the groups of a small map as text, with a turned, a moved and a deleted stand, and one placed by the user.
- The same input twice gives the same bytes. Switched off, the build is byte for byte as before.
- Rocks: none on a road, in a field or in a stand's view; more per hectare above the belt than below it on the same ground class; no hanging edge on a slope of 40°; the trees are the same with and without stones;
  a map without a tree line builds.
- In the game (`tools/ingame-check`), with the vegetation's joint check: a stand at the forest line and one at a clearing (from the ground and from the platform), a mapped one in deep forest, a shack, a rack, a trap, a row of piles; climb a
  stand and a shack; see loot in both. For the rocks: a forest floor, the belt, a meadow and a scree slope above it, and the foot of a rock face.

## 8. Left to the builder

Names of modules and types, tile sizes and the number of candidates, how the edge direction is read from the outline, how the shares of open ground are sampled, how a
sector is described in the `Surroundings`, and the split into commits.

## 9. Designer's calls to check

These are my proposals, not decisions of the maintainer:

1. Loot for stands and shacks (5.6).
2. Anthills belong to "similar items" (5.3).
3. The densities. They lie between the two official maps; anthills are a little below Livonia's.
4. Mapped objects count towards the number, so a well mapped area does not get more than others.
5. `raised=no` gives a normal stand (5.2).
6. A mapped feeding place is the big shack where it fits, otherwise the rack.
7. A mapped stand in deep forest gets its own opening of 30 m (5.5).
8. The shack's ladder points to the road or track.
9. No stand within 100 m of a building or looking at one within 150 m.
10. Traps and anthills only in conifer stands.
11. The numbers of rocks (5.8). In low forest they follow Chernarus, not Livonia, which has nine times as many.
12. No rocks on fields and meadows below the tree line.
13. Stones after the trees, big rocks before them.
14. Grey rocks by default, bright ones for the example.
15. Cliffs from rock models are left for later.
16. Mapped stands and racks are built on any slope, even if the uphill legs are deep in the ground.
17. An edited object stays even if the build would now choose another place.
18. The dwarf pines keep the look of the pictures, by a new default depth (5.4). All other plants become taller than in the pictures so far.
19. The monoliths lie less deep than on the official maps (5.8).
