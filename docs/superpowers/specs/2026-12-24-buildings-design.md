<!--
SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>

SPDX-License-Identifier: AGPL-3.0-or-later
-->

# Náves: buildings

Status: design, 2026-12-24, awaits the maintainer's approval. Measurements: `docs/research/2026-12-24-buildings-study.md`
("the study"). It details sections 5.4 and 5.5 of `2026-11-04-naves-design.md` and replaces them where they differ.

## 1. Intent

OpenStreetMap knows the buildings of a place, and Náves copies them but builds none. A map without houses has no villages, no
loot and nothing to go to. This design puts buildings on the map that a player recognises as that place and can use: enter, loot, walk
around. On a scaled map buildings keep their real size, so the design also decides which of them stay and where they go.

## 2. Goals, non-goals, anti-goals

Goals:

- Villages and towns look like streets of houses, in the order they have in reality; farms keep their group of buildings.
- Every entrance can be reached on foot.
- Works at any horizontal scale, with the same code.
- Buildings have loot, and their doors work.
- Same input, same output. A change in one place does not rearrange another.

Non-goals, for later work: fences, walls, gardens and yard props; street lamps; buildings where OpenStreetMap has none; whole industrial or
military sites from an empty area; station buildings; own building models; ruins as a style.

Anti-goals: houses scattered between streets with no relation to them; houses overlapping each other, a road, a rail or water; a main road,
railway or river moved for a house; game data in the repository or the mod.

## 3. Decisions of the maintainer (2026-12-24)

1. Náves generates a **catalogue** of the building models on the user's machine, through `dayzmake-core`.
2. Fewer buildings are fine on a scaled map. Where there is room, as on a farm, they are **spread instead of dropped**.
3. **Town density**: start with 14 to 17 % covered ground, like most official cities, as a setting.
4. **Streets in towns**: only the very main road stays big (Bundes-, Staats-, Landesstrasse), all others become small. Service roads
   and driveways go with their buildings.
5. **Roads between farm buildings** may become gravel, even if paved in reality.
6. **Towns are built as street rows.**
7. How far a farm building may move was left to the tests: 30 m in the game.

## 4. Constraints

- `AGENTS.md` holds: test first, crates before own code, no panics on input, reproducible output, documentation and `CHANGELOG.md` in the
  same commits.
- Placement and the street rule follow the merge of the railways and water branch, because both change the road stage. The catalogue does not wait.
- Only models of the base game's archives. Nasdara and other DLC models stay out while it is open what players without the DLC see.
- Example for all figures: Berchtesgaden, scale 1:2, `terrain_size` 2048. The stage adds at most 20 s to its build.

## 5. Approaches

For towns:

1. **Street rows.** Landmarks first, then each side of a street gets a row in the real order, yards behind. **Chosen by the maintainer.**
   Most work, and the only one that gives streets.
2. **Spread only.** Tested in the study and simple, but houses end up scattered between the streets.
3. **Invented layout.** Fill each block with a typical pattern. Tidy, but no longer the real place.

For the circle "a service road stays if its building stays, a building stands where the roads leave room":

1. **Choose first, place later (this design).** Buildings are chosen on the scaled OpenStreetMap roads, before the roads are built, and placed
   after. One pass. A chosen building that finds no place in the end is dropped, and its service road stays as a
   harmless dead end.
2. Build roads, place, remove roads, build again: twice the time of the slowest stage, and no guarantee that it settles.
3. Remove all service roads: simple, but large farms and yards lose their access.

## 6. The design

### 6.1 Where it runs

| Step | When | Does |
|---|---|---|
| Plan | after the user's edits of the OpenStreetMap data, before the clean-up of the road graph | reads buildings, groups them, chooses who stays and their models, names the roads that go or change (6.3 to 6.6) |
| Place | after roads, rails, water, lots and all their earthwork, before power lines and vegetation | sets the chosen buildings, shapes the ground under them (6.7 to 6.9) |

Both are switched by one constant (`BUILDINGS_ENABLED`), off until the maintainer has seen the result in the game. The street widths
(6.6, rules 1 and 2) need no buildings and get a constant of their own. While both are off, the build is byte for byte the one of today.

### 6.2 The catalogue

One entry per model, made at first use and kept in the cache folder of Náves, keyed by the game version, the version of the builder and the tag file.
It extends the `ModelCatalog` of the `model-catalog` branch. A mod's models can be added later the same way.

| Field | From |
|---|---|
| outline and its rectangle at ground level | collision mesh, 0.3 to 2.5 m above the author's zero |
| height; depth of the foundation below the zero | collision mesh |
| entrances: place, direction, width, sill height, door or opening | study, section 3 |
| can be entered | has an entrance that leads to a floor |
| usage (Village, Town, Farm, …) and whether it has loot | `mapgroupproto.xml` of the mission the build copies |
| category and style | our tag file, else rules on folder, name, usage and size |

- **Categories**: `house`, `row_house` (made to stand wall to wall), `apartment`, `shop`, `office`, `hotel`, `church`, `chapel`, `school`, `hospital`,
  `fire_station`, `police`, `barn`, `stable`, `greenhouse`, `workshop`, `warehouse`, `industrial`, `garage`, `shed`, `hut`, `station`,
  `special` (never chosen by itself).
- **Tag file**: `crates/naves-export/data/buildings.toml`, written by us, keyed by the model path in lower case. It sets the category, style and
  weight, corrects entrances the geometry gets wrong (about ten), and excludes models. It holds names and our numbers only.
- **Damaged and snow variants** (`_dam`, `_snow`) are excluded by a rule on the name.
- Models without a tag still work through the rules. A model whose category is unclear is `special`.
- **Check by eye**: a developer tool renders all chosen models from above with their entrances drawn in, on one sheet. The sheet is looked at once per
  change of the detection and is not committed, as it shows game models.

### 6.3 Reading and grouping the buildings

1. Every `Kind::Building` area of 12 m² or more, except `roof`, `ruins`, `carport`, `service` and `construction`. Smaller ones are left out.
   A building becomes the smallest rectangle around it, shrunk evenly to the real area.
2. **Groups**: buildings whose centres are within 55 m of each other in reality, directly or through others. A group of 1 or 2 is
   *single*, up to 8 *farm or hamlet*, up to 60 *village*, more is a *town*.
3. **Role**: a *landmark* (church, chapel, castle, monastery, school, hospital, town hall, fire station, station, hotel, a named mountain hut, or tagged
   `historic`); an *outbuilding* (tagged as shed, garage or farm auxiliary, or under 40 m² beside a larger building of the same group); else a *main building*.
   Stations are reserved for the railway work and only keep their ground free.
4. **Street side**: in villages and towns a main building belongs to the side of the nearest road that vehicles use, driveways excepted, within
   40 m of its wall in reality. Its place in the row is its foot point along that road. Buildings that also reach a later street
   (corners) belong to the one they are nearer to; ties go to the bigger road, then the lower way id. Main buildings without such a road form the *yard* of their block.

### 6.4 Who stays

Singles, farms and hamlets: all are chosen. They are dropped only in 6.7 when there is no room.

Villages and towns, each group for itself:

1. The **budget** is `density` times the built-up ground. The built-up ground is measured on the map: all real buildings of the group, at scaled
   places and full size, each grown by 25 m, joined and shrunk by 15 m, less water. This is how the study measured the official maps.
2. Landmarks are chosen first and count against the budget, but none is left out for it.
3. Of the rest, 85 % is for main buildings and 15 % for outbuildings, the share of the official villages.
4. Each street side gets a part of the main budget in proportion to the real ground area of its buildings, but never more than its length can hold
   (6.7). What it cannot use goes to the others.
5. Within a street side buildings go one at a time until it fits: the one whose loss hurts least. The cost of a loss is its area times the gap it would leave
   to its neighbours, so a dense stretch is thinned before a lonely house goes, and big before small stays. Ties go to the higher OpenStreetMap id.
6. Outbuildings stay with a main building that stays, the nearest first, at most two each.

If all real buildings are within the budget, all are chosen. This is what makes 1:1 and thin villages work without a special case.

### 6.5 Which model

Chosen with the plan, as the size decides how much fits. For each building, in this order:

1. **Category** from the building's own tags; else from a shop, office or similar inside it; else from the area around it (`farmyard`, `industrial`,
   `commercial`, `retail`, `residential`); else from group and size. In a village or town a plain `yes` is a house up to 250 m² and an apartment
   house above it; on a farm it is a house for the largest building nearest to the road, and a barn, stable or shed by size for the others.
2. **Row houses**: main buildings in a town that touch in reality (gap under 0.5 m) take `row_house` models.
3. **Fit**: length and width each 0.7 to 1.25 times the real ones. A landmark takes the best model of its category whatever its size.
   If nothing fits, the nearest size of the category; then a neighbouring category (a table in the code); a building without any is dropped and counted.
4. **Score** among the fitting: size match, storeys against `building:levels`, can be entered, has loot, the weight of the tag file.
5. **Variety**: a model used by one of the three nearest already chosen buildings is taken only if nothing else fits. Row houses may repeat.
6. A tie is broken by a random number made from the project's seed and the OpenStreetMap id, so a choice does not depend on the order of work.

### 6.6 What changes for the roads

The plan hands a list to the road stage, applied before the clean-up:

1. **Small streets**: `residential`, `living_street` and `service` become `asf3` (7 m, the narrowest paved family) instead of `city` (10 m).
   `tertiary` and `unclassified` already are. `motorway`, `trunk`, `primary` and `secondary` keep their width. This holds in and out of towns,
   as such streets hardly occur outside.
2. **Farm roads**: in a farm or hamlet, `service` roads and those `residential` or `unclassified` roads that end there become `grav` (6 m). A road that
   goes on to another place keeps its surface. A road ends there if it leads, away from the group's main road, to no building of another group
   and to no other road.
3. **Service roads** in villages, towns and farms go unless they serve something that stays: they are the nearest vehicle road of a chosen building, lead to a lot,
   or join two roads that are otherwise not joined within the place. Dead ends are cut back to the last building they serve.
4. **Driveways** (painted paths) stay only up to a building that stays, and end at its wall after placing.
5. **Blocks too narrow for houses**: where the free ground between streets is less than 16 m wide, the least important small street that separates the block from the next
   one is removed. Taking out an edge between two blocks never cuts the network. Main roads and streets with a landmark on them are never taken.

Rules that hold for all five: a road the user edited or marked `naves:keep` is not touched; the number of connected parts of the network never
grows; each change is listed in the report with its rule.

### 6.7 Placing

On the roads, rails and water as built. In this order, each group for itself; what is placed is an obstacle for all that follows.

**Obstacles and distances** (wall to edge, in the game): 1.5 m to a small road, 3 m to a main road, 6 m to a rail bed, 3 m to water, 1 m to a lot,
4 m to another building (row houses 0), 1 m to a model the user placed. In front of an entrance 2 m stay free over its width.

1. **Landmarks**: nearest free place to the scaled one, at most 40 m away, on the same side of the same road if there is one. If none fits, the next
   smaller model of the category is tried; then it is dropped with a finding.
2. **Street rows**: for each street side,
   - the *front* is the side of the built road between its junctions, less the ground of crossing roads, landmarks and other obstacles, so it may have several parts;
   - each building wants its foot point, carried over from the original road to the built one;
   - the places are the ones nearest to the wanted ones that keep the order and the distances. This is a least-squares problem with a fixed order and has an exact
     solution without iteration (isotonic regression);
   - the distance to the road is the real one, not scaled, held between 2 and 10 m and evened out so that neighbours in a row differ by at most 2 m, unless the
     real ones differ by more than 5 m;
   - on a curve a building stands square to the road at its own foot point, and the distances are checked on the real rectangles;
   - what does not fit into its part goes to the next part of the same side, else it is dropped, smallest loss first as in 6.4.
3. **Singles, farms and hamlets**: spread as in the study. Buildings push each other apart and obstacles push them, up to 30 m from their place. They do not cross
   to the other side of a road. Of the conflicts that are left the less important building goes, and the step repeats until none is left.
4. **Yards**: main buildings without a street and then outbuildings, spread the same way within their block, up to 15 m. An outbuilding stays behind the front
   line of its row.

**Which way it faces.** Walls run along the road (the row's direction at the foot point); on farms they keep their real direction. Of the two or four ways a model can then stand, the best score wins:
main entrance to the road 3, to a side 2, away from it 0; the long side as in reality 2; ground in front of every entrance free 1 each. The back is thus chosen only where nothing else fits.
Where several entrances exist, the widest door on the ground floor is the main one. On a farm the entrances face the yard, the middle of the group, or the road.

### 6.8 Height and ground

1. A building's zero may lie between two bounds: high enough that the ground is at most 0.3 m above it anywhere at the wall, and low enough that the foundation reaches 0.2 m into the ground everywhere
   and no entrance has a step of more than 0.4 m that the model's own stairs do not cover. If the bounds leave room, the zero is the mean ground, held to them, and the terrain
   stays as it is. Official maps do the same: the ground differs by 0.4 m under a typical house.
2. Else the ground under the building and 1.5 m around it is levelled to the height that moves the least earth, with a slope of at most 1:1.5 back to the terrain. It never changes ground
   that belongs to a road, rail, water or lot. In a row the pads of neighbours are solved together where they touch.
3. **Too steep**: if a pad would cut or fill more than 2.5 m, another place is tried within the allowed distance, lowest earthwork first; then the building is dropped. A landmark may cut or fill 4 m.
4. Terrain cells are 4 m wide in the example. A pad covers every cell the building's outline touches, so that no ground shows inside. The check is made on the terrain as written.

### 6.9 What other parts get

- **Objects**: each building is an ordinary object with an id from its OpenStreetMap id, so the user can move, turn, replace and delete it. Edits match by id, not by model, and are applied after placing;
  neighbours do not move. A dropped building is listed in the report; the user brings it back with an edit that marks it as wanted, and it then counts like a landmark.
- **Power lines** run after the buildings: poles avoid the placed outlines, and a wire keeps 1 m above a roof, as one more row in the table of that design (5.5).
- **Vegetation** keeps off the placed outlines instead of the OpenStreetMap ones, and off the 2 m in front of entrances. The ground of a dropped building is ordinary ground of its area.
- **Ground**: unchanged. Settlement ground stays as it is.
- **Loot**: `mapgrouppos.xml` gets one entry per placed building whose class is in the mission's `mapgroupproto.xml`, with its final position and rotation.
- **Navigation mesh**: `naves navmesh` reads the finished world and needs no change; its result is checked in the game.
- **In-game map**: comes with the models.
- **Attribution** of OpenStreetMap is already in the mod.

### 6.10 Settings, report, documentation

- `naves.toml`: `[buildings]` with `enabled` (default on once the constant is), `density` (0.155; 0 to 0.4) and `seed` (0).
- `report.json`, section `buildings`: for each kind of group the numbers read, chosen, placed and dropped by reason; landmarks dropped, by name; covered ground per town;
  moved distance; models used; roads changed by rule; pads and earth moved.
- Findings: a dropped landmark, a building without a free entrance, a pad at its limit, a category without a model, no `mapgroupproto.xml`.
- Checks on the built world: no two outlines overlap, none on a road, rail or water, no ground above a floor, no foundation in the air.
- The manual gets a page on buildings: what is built, why some are missing, how to bring one back.

## 7. Order of work

Each part is useful and can be merged by itself.

1. **Proof in the game, before anything else**: a hand-written map with about ten models. Do doors open, does loot appear, is the rotation right, does a pad look right, does the navigation mesh go through a door? The
   object format says nothing of classes, so this is the largest unknown. A "no" changes the plan.
2. **Catalogue** with tag file and contact sheet. Does not wait for the railways.
3. **Small streets** (6.6, rule 1). After the railways merge.
4. **Singles, farms and hamlets**: plan, model choice, spreading, heights, objects, loot, report. The first houses on the map.
5. **Villages and towns**: density, street sides, rows, yards, landmarks, service roads and blocks.
6. **Game check**, then switched on together with what else waits for it.

The street rows have not been prototyped, only spreading and the road rules were. Part 5 therefore starts with a measurement on the example, and with pictures from above for the maintainer, before the rest is built.

## 8. Testing

- Catalogue: synthetic models with a door, two doors, an open side, an inner door, a porch, stairs, no entrance; cache is rebuilt when the game version changes; damaged models give errors and not panics; fuzz target for the tag file.
- Plan: group sizes at the borders; corner buildings; a budget that removes from the dense stretch first; a group under budget loses nothing; a landmark over budget stays.
- Roads: each rule with a case that applies and one that must not; `naves:keep`; the network never falls apart (property test).
- Rows: order kept, distances kept, result equals a brute-force search on small cases (property test); curve; front cut by a landmark; a road that was moved.
- Spreading: no overlap left on random input (property test); nobody crosses a road; the 30 m hold.
- Ground: flat, gentle, steep, beside a road; no road cell changed; the foundation reaches the ground.
- Loot entries match the placed objects in position and rotation, checked against the convention the study verified on 17 432 official entries.
- Same output twice and with 1 and 8 threads; an added building in one town changes no other group.
- Switched off: byte for byte as before.
- In the game: a town street, a farm, a church, a steep site, a mountain hut; walk in, find loot, drive through the town with a truck.

**How it is judged** on the example at 1:2: no overlaps; farms and hamlets keep at least 80 % of their buildings; at least 75 of 116 landmarks placed; towns cover 14 to 17 % of their ground; in villages and towns at least 80 % of the
main buildings within 25 m of a small street are square to it within 10° and 90 % do not turn their back to it. The maintainer's look at the town of Berchtesgaden decides.

## 9. Left to the builder

Module and type names, the search for free places, the exact weights of scores where only their order is given, the cost function's units, the crates for geometry (after the
review that `AGENTS.md` asks for), the split into plans and commits, and how the contact sheet is made.

## 10. Designer's calls to check

These are proposals, not decisions of the maintainer:

1. The density limit also holds for villages. The official ones cover 11 to 13 %, so villages end up slightly denser than those. Hamlets and farms have no limit.
2. At 1:1 the limit also removes buildings: about a third in towns, as the real place covers 22 %.
3. The farm gravel rule leaves roads to the next place paved (6.6, rule 2).
4. Only the base game's models, no damaged variants.
5. Distances to roads are the real ones, not scaled, held to 2 to 10 m.
6. The entrance may face the side; only the back is avoided. The official maps do this.
7. No fences or gardens in the first version. Villages will look bare until they come.
8. Stations wait for the railway work.
9. A landmark that does not fit gets a smaller model before it is dropped.
