<!--
SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>

SPDX-License-Identifier: AGPL-3.0-or-later
-->

# Náves: buildings

Status: design, 2026-12-24, reviewed twice by Opus and revised. The plan is `docs/superpowers/plans/2026-12-24-naves-buildings.md`. Measurements: `docs/research/2026-12-24-buildings-study.md`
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
- Their doors work, and the mission lists them for loot (the loot itself is a later task).
- Same input, same output. A change does not rearrange places out of its reach (6.7).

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
7. How far a farm building may move was left to the tests: **60 m** in the game (Ruling 66).

## 4. Constraints

- `AGENTS.md` holds: test first, crates before own code, no panics on input, reproducible output, documentation and `CHANGELOG.md` in the
  same commits.
- Placement and the street rule follow the merge of the railways and water branch, because both change the road stage. The catalogue does not wait.
- Only models of the base game's archives, and on a dry map the houses of Nasdara that our tags name: its ground needs that DLC
  already (2027-01-02, part 1, point 10). Models of other DLCs stay out while it is open what players without the DLC see.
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
| Plan | after the user's edits of the OpenStreetMap data, before the clean-up of the road graph | reads buildings and the user's edits of them, groups them, chooses who stays and their models, names the roads that go or change (6.3 to 6.6) |
| Place | after roads, rails, water, lots and all their earthwork, before power lines and vegetation | sets the chosen buildings, shapes the ground under them (6.7 to 6.9) |

Both are switched by one constant (`BUILDINGS_ENABLED`), off until the maintainer has seen the result in the game. The small
streets (6.6, rule 1) need no buildings and get a constant of their own; the other road rules belong to the buildings. While both are off, the build is byte for byte the one of today.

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
| archive | the file name of the archive the model was read from, for messages; the export finds prefix and `CfgPatches` addon from the model path |
| lowest floor | floors inside; else the threshold behind a door |

- **Source**: the DayZ Server install, whose collision, floor and memory meshes have the same shape as the client's; footprints and entrances came out the same for all 808 building models (the pictures of the contact sheet may need the client's files). It is the install which roads, plants and the mission are already read from. The hash of its `mapgroupproto.xml` is part of the cache key. No server install gives
  the same error as for the roads.
- **Export**: the archive and addon of every model used drive the unpacking for binarize and the `requiredAddons` of the world. Today both are fixed lists (`EXTRA_ARCHIVES`,
  `world_parts`), and a model outside them stops the build with "missing models".
- **Categories**: `house`, `row_house` (made to stand wall to wall), `apartment`, `shop`, `office`, `hotel`, `church`, `chapel`, `school`, `hospital`,
  `fire_station`, `police`, `barn`, `stable`, `greenhouse`, `workshop`, `warehouse`, `industrial`, `garage`, `shed`, `hut`, `station`,
  `special` (never chosen by itself).
- **Tag file**: `crates/naves-export/data/buildings.toml`, written by us, keyed by the model path in lower case. It sets the category, style and
  weight, corrects entrances, floor, storeys and "can be entered" where the geometry gets them wrong, and excludes models. It holds names and our numbers only.
  It also says which houses go together (`set`), where a model may stand (`places`, `climate`) and the one thing it is made for (`purpose`):
  `2027-01-02-houses-that-fit-design.md`, parts 1 and 2.
- **Damaged and snow variants** (`_dam`, `_snow`) are excluded by a rule on the name.
- Models without a tag still work through the rules. A model whose category is unclear is `special`.
- **Check by eye**: a developer tool renders all chosen models from above with their entrances drawn in, on one sheet. The sheet is looked at once per
  change of the detection and is not committed, as it shows game models.

### 6.3 Reading and grouping the buildings

1. Every `Kind::Building` area of 12 m² or more, except `roof`, `ruins`, `carport`, `service` and `construction`; a `ruins` one with a castle tag (6.5) is read. Smaller ones are left out.
   A building becomes the smallest rectangle around it, shrunk evenly to the real area.
2. **Groups**: buildings whose centres are within 51 m of each other in reality, directly or through others (maintainer, 2026-12-28:
   "up to 51 m"; places that really are one settlement may stay one group). A group of 1 or 2 is *single*, up to 8 *farm or
   hamlet*, up to 60 *village*, more is a *town*.
3. **Role**: a *landmark* (church, chapel, castle, palace, monastery, school, hospital, town hall, fire station, station, hotel, supermarket,
   department store, mall, police station, clinic, pharmacy, petrol station, library, theatre, cinema, museum, a named mountain hut, or tagged
   `historic`, on the building's own tags or, for the uses of these that name what goes on inside, on something in it; a ruin that was no
   castle (6.5) is none, nor is an outbuilding for a castle tag nor for what it holds. Maintainer, 2026-12-28: "churches, medieval castles,
   supermarkets and similar things" stay if possible, while normal houses may go when there is no room. What model a landmark gets is another
   matter (6.5): the tag decides the place, not the model); an *outbuilding* (tagged as shed, garage or farm auxiliary, or under 40 m² beside a larger building of the same group); else a *main building*.
   In a village or a town a building that is a landmark only for being a hotel is no landmark: it is a main building or an outbuilding by the
   rule of the sentence before, while in a single or on a farm a hotel stays a landmark, as does one that is a landmark for anything else, a
   `historic` hotel or a supermarket inside it (ruling of 2026-12-29).
   A station, also one out of use, gets the game's big or small one by its size (2027-01-02, part 1).
4. **Street side**: one side of a road between two junctions, **as the network is after the removals of 6.6**. In villages and towns a main building belongs to the side of the
   nearest such road that vehicles use, driveways excepted, within 40 m of its wall in reality. Its place in the row is its foot point along that road. A corner building belongs
   to the nearer road; ties go to the bigger road, then the lower way id. Main buildings without such a road form the *yard* of their block. Choosing service roads needs the chosen
   buildings and the sides need the roads, so the order is:
   (a) at a scale under 1:1 the net of every village and town (6.6, rule 6.1), which needs the streets, the buildings read and the lots; then the narrow blocks (6.6, rule 5)
   on the roads it leaves, which need only streets and landmarks; (b) nearest road and choice (6.4); (c) driveways, then service roads (6.6, rules 4 and 3); (d) the final sides. After (d) the length limit of
   each side that changed is checked again, and what is left of the budget is handed out **once** to buildings that lost their place in (b).

   How `buildings/plan.rs` goes through them: (a) before anything is chosen; (b) with the budget handed out at once, so that a building that comes back keeps its road and its driveway; (c) with what (b) keeps; (d) after every road change, for the sides that changed, so what comes back there changes no road any more; and `vary` (6.5) last, over all the chosen ones of the map. Who is not chosen is dropped for `density`.

### 6.4 Who stays

Singles, farms and hamlets: all are chosen. They are dropped only in 6.7 when there is no room.

Villages and towns, each group for itself:

1. The **budget** is `density` times the built-up ground. The built-up ground is measured on the map: all real buildings of the group, at scaled
   places and full size, each grown by 25 m, joined and shrunk by 15 m, less water. The official maps were measured with the same formula (study, section 2).
   What counts against the budget is the outline of the **provisional model** of each building (6.5), not the real building.
2. **The limit thins only what is crowded.** A main building can be taken out only while another main building or a landmark stands within 10 m of it at its scaled place (official gaps are 6 to 9 m at the median);
   its own shed does not count. When no such
   building is left the thinning stops, even above the budget. A loose settlement thus loses nothing, whatever the formula says about it.
3. Landmarks are chosen first and count against the budget, but none is left out for it.
4. Of the rest, 80 % of the ground is for main buildings and 20 % for outbuildings, as on the official maps (17 to 22 % in villages and cities); while both have takers, so what one of the two parts cannot use the other may take when the rest of the budget is handed out (6.3).
5. Each street side gets a part of the main budget in proportion to the real ground area of its buildings, but never more than its length can hold
   (6.7). What it cannot use goes to the others.
6. Within a street side buildings go one at a time until it fits: the one whose loss hurts least. The cost of a loss is the **square root** of its area times the gap it would leave
   to its neighbours, so a dense stretch is thinned first and small houses are not all lost to a few big ones. Ties go to the higher OpenStreetMap id.
7. Outbuildings are thinned by themselves, against their own part of the budget: they stay with a main building that stays, the nearest first, at most two each.

What these rules leave open, `buildings/choose.rs` decides so:

- **What the length of a side holds** is a number of square metres: the outline of the largest set of its main buildings that its length holds once the landmarks and the wanted ones have taken their fronts and the gaps, the smallest fronts first. A side gets no more than that, and no more than its own buildings cover.
- **The gap a loss leaves** (rule 6) runs to the ends of the side for the first and the last of a row; in a yard, which has no order, it is twice the distance to the nearest main building that stays.
- **The two parts** (rule 4) hold while both have takers: a group under its budget has no part limits at all, only the two outbuildings of rule 7, and a side that nobody can leave any more keeps more than its part and stays over its budget, which is the rule and not an error.
- **A distance between two buildings** — the 10 m of rule 2 and the 25 m of rule 7 — is the one between their outlines at their scaled places, as the map shows it; the budget counts the outlines of the models, the shares and the costs the real ground.
- **After the final sides** (6.3): a side longer than its street loses by rule 5 first; then the outbuildings stand beside the main buildings that stay, up to 20 % of the rest; then the main buildings that are out come back, the one whose loss costs most first and, of two equal ones, the higher id as when one goes, while the whole group stays within its budget and the place of its side holds them — the length of the street for a row, which is moved along it later, and the 4 m gap to every main building and landmark that stays in a yard, which has no order; then the outbuildings stand once more, beside the main buildings that came back.
- **Water is not taken off the built-up ground** (rule 1) yet: the plan is a pure step and sees no water, so the budget of a group is measured on all its real buildings. Open until the water stage hands its areas to the plan.
- **A building the user put** (6.9) is always chosen and counts against the budget of its group with the outline of the model the edit names; where that is no model of the catalogue and stands on the ground as it is, with a square of a street side (`stage::FOREIGN_SIDE_M`). It is no part of a row, and a walk of `vary` leaves it alone.
- **What the last two steps change** is counted by the plan itself: `BuildingPlan::raised` says how many buildings the handing out of 6.3 (d) chose back, `varied` how many sites `vary` gave another model, so a build report or the developer's tool can tell how much they do.

Measured on the example with rules 1 and 2, where any building within 10 m counted (with rule 2 as written a little more will stay): at 1:2 towns go from 56 to about 15 % covered ground and villages from 43 to 15 % (medians), so **about a quarter of the built ground of a town and a third of a
village stays**. At 1:1 towns go from 22 to 15 %.

If all buildings are within the budget, all are chosen.

**At a scale under 1:1 the streets and the houses are one decision** (Task 21f). The net of rule 6.1 of 6.6 says which streets of the place stay, and the choice above runs on them:

- A main building belongs to the nearest street that **stays**, up to the 60 map metres the placing may move it (`MOVE_M`, `REACH_M`), and not only to one within 40 real metres of its wall. So the budget is
  spent along the streets that stay, and a house whose street went may move to the next one.
- A main building without such a street is **not chosen**: there is no house in a yard whose street is gone. The budget of the group does not shrink for it, its part goes to the sides there are.
- The main buildings of a side that the density leaves out are its **reserve** (`BuildingPlan::reserve`). Where the ground or the room refuses a chosen house in 6.7, another one of the reserve stands for it.
- Landmarks, outbuildings, the buildings the user wants or put, farms, hamlets and singles are chosen as before. At 1:1 and above nothing changes.

### 6.5 Which model

**Before all of it** stands what suits the building (`2027-01-02-houses-that-fit-design.md`, part 1; `buildings/suit.rs`): a model tagged with a purpose or with places is only
ever looked at for a building that is that thing, or stands in one of those places. The rules below choose among the models that are left.

Chosen in two rounds, as size decides how much fits and variety depends on who stays. **Before** the choice of 6.4 every building gets its provisional model, by rules 1 to 4 and 6, looking only at itself. **After** it the buildings that
stay are gone through in the order of their OpenStreetMap ids, and rule 5 may replace the model by another whose outline differs by at most 10 % in length and width, if the length of its street side and the budget of its group still hold it. So neither is exceeded.

1. **Category** from the building's own tags; else from a shop, office or similar inside it; else from the area around it (`farmyard`, `industrial`,
   `commercial`, `retail`, `residential`); else from group and size. In a village or town a plain `yes` is a house up to 250 m² and an apartment
   house above it; on a farm it is a house for the largest building for which the flag changes the category (the largest decides, ties go to the
   lower id; Ruling 67), and a barn, stable or shed by size for the others. There is one such dwelling per farm group, and in every other group one
   per `landuse=farmyard` area that holds main buildings, also in a town; a lone building or a pair on a farmyard the same way. None where the farm or
   that farmyard already has a main building which its own tags make a house.
2. **Row houses**: main buildings in a town that touch in reality (gap under 0.5 m) take `row_house` models.
3. **Fit**: length and width each 0.7 to 1.25 times the real ones. A landmark takes the best model of its category whatever its size, the ones made for it (`purpose`) before the others; a
   station the one of the nearer size. A large house (`apartment`) is chosen by size among the houses and the blocks of flats.
   If nothing fits, the nearest size of the category; then a neighbouring category (a table in the code); a building without any is dropped and counted.
   A school and a hospital (a clinic) are the exception (ruling of 2026-12-29): a landmark of theirs takes a model whose outline covers at most
   **2.0 times** its real ground, of its own category under that limit first and else of the neighbouring categories chosen as for an ordinary
   building, with the houses beside them, and only when none has one is it chosen as before; it stays a landmark either way.
   Before the size comes the height (2027-01-02, part 1, point 7): of the models of the category only those that are low enough, or the lowest.
4. **Score** among the fitting: size match, storeys against `building:levels`, can be entered, has loot, the weight of the tag file; less the fall of the ground under the model (2027-01-02, part 1, point 9).
5. **Variety**: a model used by one of the three nearest already chosen buildings is taken only if no other of its set fits. Row houses may repeat.
   Before the size comes the set of the place (2027-01-02, part 2, villages and quarters).
6. A tie is broken by a random number made from the project's seed and the OpenStreetMap id, so a choice does not depend on the order of work.

**What may stand for it later** (Ruling 63 and 64). A placed building that finds no ground is tried with another model (6.7), from a list made
once, when the group is placed: the models of the chosen model's category whose longer and shorter side are at most 1.25 times and at least 0.5 times
the sides of the real building, long with long and short with short, and whose outline is smaller than that of the model chosen first, the largest
first. For a house that is no landmark they are of its own set, then of the main set of its place (2027-01-02, part 2). A model of the size of the first one, or of one already on the list, within 5 % on both sides, is left out: it would fail for the same reason.
Height is of no account, as only a smaller outline helps with room and ground; the list is gone through one model per round, and when it is through the
building is dropped. A landmark may be much smaller, a palace takes a part less, then the small one, and a real building without a size has no limits.
The model chosen above is not checked.

**Castles and palaces** (maintainer, 2026-12-26). A building with `building=castle` or `palace`, `historic=castle`, `manor`, `palace`, `fort` or `tower_house`, or a `castle_type` is one; its look wins over a school or hotel
in it, a chapel or church and a station stay what they are, and so does a building whose own `building` tag is that of an outbuilding or a farm building (`shed`, `garage`, `garages`, `farm_auxiliary`, `barn`, `stable`, `sty`, `cowshed`): a castle tag makes no
castle, palace or landmark of it. A **palace** is `castle_type=stately`, `palace` or `manor`, or without a type `building=castle|palace` or `historic=castle|manor|palace`; a **castle** is any other type,
`historic=fort|tower_house` and every ruin, also of a palace. A ruin without one of these tags (`building=ruins`, `historic=ruins`, `ruins=yes`) gets no model, is no landmark and does not count for the size of its group (maintainer: a medieval tower on a coal bunker is worse than nothing). A castle takes a tower of the game's medieval castle (tag file: `castle`; gate, walls, stairs and bastions stay
`special`). A palace takes town houses (tag file: `palace = "big" | "small"`, beside the model's own category): from 1500 m² real a row of two or three big ones wall to wall with their fronts in one line, as many as fit into the long side
of the outline on the map (the row may be 0.5 m longer than it, and is two also where not even they fit; the ends equal), else one small one. A row is placed as one rectangle. Without room it loses one part, down to two, then takes the small one, then is dropped. Variety leaves castles and palaces alone.

### 6.6 What changes for the roads

The plan hands a list to the road stage, applied before the clean-up:

1. **Small streets**: `residential`, `living_street` and `service` become `asf3` (7 m, the narrowest paved family) instead of `city` (10 m).
   `tertiary` and `unclassified` already are. `motorway`, `trunk`, `primary` and `secondary` keep their width. This holds in and out of towns,
   as such streets hardly occur outside.
   **Colour, the default** (maintainer, 2026-12-26: "stick to the livonia/chernarus version, we can decide later"): the 7 m roads keep the brown `asf3` pieces of Chernarus and Livonia, with
   their junction pieces, everywhere. No road is split at the edge of a village, and nothing of the Sakhal archive is needed. The choice between this and the option below is made later.
   **Colour, the option, off** (maintainer, 2026-12-25): the brown `asf3` looks like a dirt track in a town. Inside villages and towns (the groups of 6.3) **every** road of the 7 m family is therefore laid
   with the game's grey pieces (`asf3sakhal`): the small streets and also `tertiary` and `unclassified` roads. These two keep their rank and their barriers at level crossings; only
   the colour changes. Outside villages and towns the 7 m family stays brown. A road that crosses the edge of a village or town changes its colour there.
   A gap under 200 m (real) between two places is grey as well. A brown rest under 50 m (map) between a grey part and the end of a road becomes grey, unless the road goes on there as a brown one. Each end is judged on its own: a road that comes from outside and ends 48 m behind the village is brown up to the village and grey from there to its end. A road under 50 m that joins only roads of the other colour takes their colour.
2. **Farm roads**: in a farm or hamlet, `service` roads and those `residential` or `unclassified` roads that end there become `grav` (6 m). A road that
   goes on to another place keeps its surface. A road ends there if all that can be reached
   from it without passing one of its two ends serves this farm or nothing.
3. **Service roads** in villages, towns and farms go unless they serve something that stays: they are the nearest vehicle road of a chosen building, lead to a lot,
   have a driveway or a car park aisle that stays starting at them,
   or join two roads that no other paved road joins. Dead ends are cut back to the last building they serve. A road that mostly lies away from the buildings of the place stays.
4. **Driveways** (painted paths) stay only up to a building that stays, and end at its wall after placing. A turning loop is kept whole or cut before it.
5. **Blocks too narrow for houses**: where the free ground between streets is less than 16 m wide, the least important small street that separates the block from the next
   one is removed. Taking out an edge between two blocks never cuts the network. Main roads and streets with a landmark on them are never taken.
6. **Fewer streets at a scale under 1:1**, in villages and towns only, all distances in map metres. At 1:2 a place has a quarter of its ground but half of its
   street length, so it has twice the streets per hectare it has in reality, and its streets lie 15 to 40 m apart where a row of houses needs more. The maintainer,
   2026-12-29, on the picture of Berchtesgaden: "from the 1:2 scale, there are still too many streets. we need to simplify them more, maybe have a minimum distance.
   remove redundant ways if they are too close." At 1:1 and above this rule changes nothing.
   1. **The net** of a village or a town is chosen anew instead of thinned (`buildings/network/net.rs`; Task 21f, in place of "streets too close" of Task 21c, which reached twice the
      streets of reality). What stays is always joined, because a street only comes in as the end of a chain that begins at the net:
      (a) every road outside the places, the user's roads, the main roads and `tertiary` stay anyway; (b) where taking the streets out parted them, they are joined along the shortest
      streets; (c) every farm beside the place and every landmark gets **one** connection, no further than to its own place; (d) the place grows by the street with the most ground of houses per metre of new street, one that
      closes a loop before a dead end, until it has 1.15 times the metres of street per hectare **of its own reality**. A street that would leave less than 30 m, two rows of houses back to back, to one
      that stays is passed over. Where no whole street fits and the place has less than in reality, it gets the beginning of one.
      A bridge or a tunnel goes with the only street behind it. A street is weighed with all that keeping it takes in, the whole roundabout it reaches once
      each, and those are the metres the place has after it. The streets a place already has are held as they stay, a stretch that is cut short as its part.
      A street no road leads to goes; only where no road near a place leads anywhere, its longest street is what the others are joined to.
   2. **The houses** follow the net (6.4): an ordinary main building is chosen only at a street that stays.
   3. **Dead ends**: a dead end of a small street goes, or is cut back to the last building it serves, when no chosen building has it as its nearest street — again
      until nothing changes. A dead end that leads to a lot, a landmark, a bridge, a level crossing, a road leaving the place or the edge of the map stays.
   4. **Paths beside something**: a footpath or other walk of a place that runs within 15 m of a road or of another path that stays for at least 70 % of its length goes, and of two paths
      side by side the shorter one does. So does a dead end that leads to no chosen building and no landmark. A path that leaves the place, or that is the only way
      between two parts of the network, stays. A driveway is rule 4's and is left alone here.
   5. **Few paths**: what is left of the paths of a place comes back one after the other, one that joins two places of the net before a dead end and the longer one first, until the place has 1.25 times
      the metres of path per hectare of its own reality. The rest goes, and so does a path that hangs on nothing.
   The buildings whose street goes belong to the next street that stays, as in rule 5, and the budget of a group does not shrink because a street went.

**Junction pieces.** The game has a crossroads piece for two `city` streets but none for two `asf3` streets, and no junction with `grav` at all. Rules 1 and 2 therefore turn such
junctions into overlays, as Náves already builds them where no piece exists. The **grey set has no junction piece at all**.
There are two variants: **A**, inside villages and towns every crossing with a grey arm is an overlay; **B**, a primary or secondary road keeps its piece, whose short side arm is brown. The maintainer decides between them from the
pictures of the game. Before either rule is switched on, the lost pieces and the new road findings are counted on the example, and a small crossroads and a farm turn-off
are looked at in the game.

**Lots.** A road inside a lot or touching one is not changed or removed by any of the rules 2 to 5; rule 6 alone may take a street that touches a lot, so that a lot does not hold every street around it (a lot without a street counts as much as two houses for the street that reaches it). The lot step decides from these roads, and from the streets beside a lot without roads, whether the lot is paved, and it removes the inner ones itself.
It judges by the road family **before** these rules, so that a car park does not turn to grass because a road beside it became gravel.

Rules that hold for all six: a road the user edited or marked `naves:keep` is not touched; the number of connected parts of the network never
grows; each change is listed in the report with its rule.

What rule 5 leaves open, `buildings/network/narrow.rs` decides so:

- **A block** is an inner face of the graph of the stretches a vehicle drives on: a railway and a road no vehicle is meant to drive on do not divide one, and neither does a bridge or a tunnel. It counts when the centre of a building of a village or a town lies in it, that building chosen or not, all of them at their places on the map. A face without such a building is a block too, but one that never acts on its own: a street between it and a block beside it may go, and the block that takes it takes its ground.
- **The width** of a block is twice the free ground inside it — the largest distance from a point of the block to the edge of the nearest road around it — in map metres and with the widths the roads are built with, so a small street counts as the 7 m family. Less than 16 m leaves no room for a house of 8 m with its distances to both streets.
- **Which street goes**: the least important of those between this block and the next that are no dead end and are no street at the outside of the network. Service before living street, residential, unclassified and tertiary, then the shorter, then the higher stretch id; a street of any other class — a track, a main road — never goes. A street is left alone when `exempt` names it (the user's, a bridge, a tunnel, a roundabout, a main road, a lot), when a landmark or a building the user wants stands on it, when its class is none of those five, when another rule has changed it already, when a set of paths that is held begins at it, when it lies on a level crossing, or when a bridge or a tunnel would be left without its road at one of its ends.
- **The joining**: the two blocks are one — all the faces of both, so a block joined twice is measured whole — and only the joined block is measured anew; the narrowest block goes first, and a street that went is never picked again, so the work ends. It starts again until no block under 16 m has a street it may lose. The faces of the graph are walked once, not once for each street that goes.
- **The paths**: the street paths of the project form sets, paths that meet in a node hanging on one another. A set is held when one of its paths is one that no rule may cut: a path with no class of a service road, one at a lot or within its own width of one, one at the edge of the map, or one with a point that is no number — the same test `driveways` uses. A held set keeps every street it touches, also through the paths that hang on it. A set that is not held and touches a street that went, and no road that stays, goes wholly with it (rule 4): the driveway of a house that the other street serves, and a driveway hanging on a driveway; a set that joins another road stays.

What rule 6 leaves open, `buildings/network/net.rs` (6.1) and `buildings/network/apart.rs` (6.3 to 6.5) decide so:

- **Every measure is a ratio to the place itself or a size of the game's houses and roads**, so that the rule holds for any region and any scale under 1:1. The streets and paths a place may have come from its own
  metres per hectare in reality; the 30 m between two streets and the ground a metre of street holds come from the houses, which keep their size at every scale.
- **The metres of a place** are those within 40 m of one of its buildings, on the map and in reality, each counted for the nearest place. A street belongs to a place when half of it lies there.
- **A house wants its own street first**: it counts with its real ground for the street nearest to it, and by its distance less for one further away, down to a fifth at the reach of the placing. What a street brings is
  never more than the houses that fit beside it, 14 m² a metre.
- **A town stays a net**: a street that closes a loop counts the way it saves as well, and a dead end counts 20 m more for its junction. A roundabout stays or goes as a whole. Two streets may be closer than 30 m for up to
  three tenths of the new one, and within 45 m of where they meet.
- **Two streets that were joined stay joined**, also when rule 5 runs after the net: it looks only at the roads the net left. Driveways that hang on a street the net takes and on no road that stays go with it.
- **More than reality** is possible in a place where the roads that stay anyway, or what joins them and its farms, are more by themselves; then no street of houses is added.
- **A path that is the only way between two parts of the network** stays, in rule 4 and in rule 5, also where the place is over its 1.25 times reality: it counts
  against the limit, and the paths that nothing holds get what is left of it. Two ways are one path for both questions where
  the one ends at the end of the other and neither a road nor a third path is there. Where paths fork each of them is judged for itself: the dead ends go first, until none is
  left, and a path that ends at another one that stays is none. A path beside a road stays when what it joins would fall apart without it: another path that
  reaches a road only over it, or two parts of the network that meet at a fork. Of two ways
  between the same two forks the shorter one is needed and the other one is not.
- **A dead end** is a stretch of the five street classes with the network going on at one end and not at the other, on the network as the rules before it leave it. It
  stays whole when a chosen building has it as its nearest street, when a landmark stands on it, and when it leads to a lot, a bridge, a tunnel, a level crossing, or
  mostly out of the place. Otherwise it goes back to 2 map metres behind the last chosen building that stands at it, within the 40 real metres a road serves a building
  at; at least 15 map metres of a stub stay, and a cut that saves less than 10 map metres is made as a removal of the whole stub. A stub that a held path begins
  at and that no cut is worth making for stays whole. The work goes on until no dead end
  changes, and the street paths that hang on a removed stub and on no road that stays go with it, as in rule 5.
- **A path** is a footpath or another walk of OpenStreetMap, the ways `street_classes` gives the class `path`; a driveway is rule 4's and is left alone here, as a short
  one lies within reach of the street it begins at for all its length. A path the user holds — a way no class names —, one at a lot and one at the edge of the map stay.
  Of the rest the longest is judged first, so that of two paths side by side the shorter one goes; a path that leaves the place, one whose two ends join two different
  parts of the network, and a dead end that leads to a chosen building or a landmark stay. The share beside a road or another path that stays is measured every 2 map
  metres along the path. A path that leads to a summit, a view point or another named place is not known to this step: its data do not tell, so such a path stays only
  through the rules above.

### 6.7 Placing

On the roads, rails and water as built. In this order, each group for itself; what is placed is an obstacle for all that follows.

**The planned street may have changed.** The clean-up and the railway corridor drop, merge and move roads after the plan. Foot points are carried over with the pairs of original and built line that `Surroundings` keeps
(`BuiltLine`). Where nothing was built of a street, its buildings go to the nearest built road within 40 m, on the side they are on, else to the yard. The fronts are cut at the junctions as built.

**What every building owes the road.** A house of a side and a point of interest wish at their own place moved by
`Front::moved` at their foot, so that what stood beside the road as planned stands beside the road as built, and so does a
single building that stands at a road (rule 3); a farm stays where it is, as its yard is one thing, and a building
without a foot, or whose side has no front, is not moved. `moved_m` of what stands counts from that wish, not from the
place on the map.

**Order and reach.** Groups are placed in the order of their lowest OpenStreetMap id, and a placed group is an obstacle for the next. A change can therefore reach neighbouring groups within the
distances below, and through a group that grows or joins another, but not further.

**Obstacles and distances** (wall to edge, in the game): 1.5 m to a small road, 3 m to a main road, 6 m to a rail bed, 3 m to water, 1 m to a lot,
4 m to another building (row houses 0), 1 m to a model the user placed. In front of an entrance 2 m stay free over its width.

1. **Landmarks**: nearest free place to the scaled one, at most 60 m away, the reach of every building (Task 19b, fix round 1), on the same side of the same
   road if there is one. If none fits, the next smaller model of the category is tried; then it is dropped with a finding.
2. **Street rows**: for each street side,
   - the *front* is the side of the built road between its junctions, less the ground of crossing roads, landmarks and other obstacles, so it may have several parts;
   - each building wants its foot point, carried over from the original road to the built one;
   - the places are the ones nearest to the wanted ones that keep the order and the distances. This is a least-squares problem with a fixed order and has an exact
     solution without iteration (isotonic regression);
   - the distance to the road is the real one, not scaled, held between 2 and 10 m and evened out so that neighbours in a row differ by at most 2 m, unless the
     real ones differ by more than 5 m;
   - on a curve a building stands square to the road at its own foot point, and the distances are checked on the real rectangles;
   - what does not fit into its part goes to the next part of the same side, else it is dropped, smallest loss first as in 6.4.

What step 2 leaves open, `buildings/rows.rs` decides so:

- **Two houses of a row that stand too near each other** — inside a curve the rectangles pull together — have that pair's gap widened by what is missing, at the least a quarter of a metre and a quarter of the gap (a longer front gives less of a chord on a curve), and the part is solved again; only when the part is full even then does the one with the less worth go, and the part is solved again with the usual gaps.
- **A house that finds no room at its distance to the road** is tried at the other distances within the bounds in steps of a metre, the nearest to its own first — one metre nearer the road and one further in turn — and dropped only when nothing of them is free.
- **The front may have holes**: it is every run of the street as built that goes on in the direction of the plan, so a street built in two pieces has a part in each and none between, and a place asked for in a hole takes the nearer end of it.
- **A house goes at most 60 m from its foot along its street**: its part is the nearest one within that reach, and a house whose nearest part lies further off has no place there. Inside a part the neighbours push it no further than that either: the house furthest off gives way and is tried by itself.
- **The order of reality holds inside a part and not across the parts**: a house handed on to another part joins that one in the order of the wishes. What a house leaves behind it says why, for what to try next.
- **The points of interest of every group come first** (Task 19b, fix round 1): the landmarks and the palaces of all the groups of the map are placed before the houses of any street side, so that a house of an early group does not take the ground a church of a later one needs. The groups keep the order of their lowest id, and the sides follow it.
- **A house that the ground refuses where the row puts it is spread along its street** (Task 19b): up to 60 m from its foot, the reach of every building, in steps of a metre up to 20 m from the place the row found and of two beyond, the nearest first; each place with the distances to the road that the row tries, the open room asked first and the ground — the slow part — only for a place that is free, the places of one model asked side by side and the first in order winning so that the answer does not depend on the threads. Not only inside the free parts of the front: those are cut for a house eight metres deep, and a smaller one may fit in a gap the probe refuses. It never stands in a hole of the front. Only when no place within 60 m takes it does it go, and the reason says whether the ground or the room refused it. Of the 996 houses beside the streets of Berchtesgaden the row found a place for 678 by geometry alone, 104 were in a full part and 57 had no part; with the ground, another place along the street and another model 635 of the 948 that want one stand there — the row found a place in the room as it is for 612 of them — and 102 go for the room, 204 for the ground; of the 48 points of interest 42 stand and 6 go for the room; the 242 houses that stood at another place than the row's came there within a median of 8.9 m, 90 % of them within 39 m.
- **Where the ground refused the model and not the room**, the models that may stand in for it come in another order: those whose foundation reaches as deep as that of the model chosen first go first, each half in the order of 6.5. On a slope a deep foundation reaches into the ground where a shallow one cannot.
- **The reserve fills what a street lost** (Task 21f, only at a scale under 1:1, where 6.4 makes one): when the houses of all sides of a group have been tried, the ground of those that found no place is given to houses of
  the reserve, on their own side first and then on all sides of the group, the smallest house first, as long as the ground lasts. One that is no smaller than another the same side refused within 45 m is not tried. They are
  placed like every other house of a row, and a house they stand for is reported as dropped all the same.

3. **Singles, farms and hamlets**: at their road, else spread as in the study. **A building that stands at a road in
   reality stands at a road in the game** (Task 22a, the maintainer: single houses with their own driveway stood in the
   field next to it):
   - **At a road** is one whose wall is at most 10 real metres from the edge of a road, the most a row leaves (rule 2): its
     real distance is then one the rules of a row can keep. The plan gives it a foot like the house of a street. It keeps
     its road as long as that runs past it, also when the plan made it gravel and another one is nearer by the metre it
     became narrower. Where the plan took that road from there, its foot is on the nearest one within its reach, and where
     nothing was built of it, on the one that is nearest **as built**: of a road nearer on the plan perhaps only the far
     end was.
   - **A single building goes along its road first**: on its own side, at its real distance held to the bounds of a row,
     the nearest to its foot first, in steps of 2 m along the road and away from it, then as its stand-ins. Whatever model
     it stands as, its middle is at most 60 m from its place moved with the road. Where its road **ends** (a node of one
     stretch), the places round that end count as well, from beside the road on its own side to beside it on the other; a
     house that stands beyond the end is tried round the end first and then back along the road.
   - **Two singles in one group**: landmarks first, then the more important, whether they stand at a road or not. One that
     has no road, or no place along it, is spread before a lesser one goes along its own.
   - **A farm keeps its yard**: its buildings are spread first, and only one that finds no place goes along its road,
     at most 60 m from its own place, which is not moved with the road.
     Farms along their roads first were measured too: 12 more of their 1440 buildings stand in Berchtesgaden and 63
     instead of 76 stand over 10 m too far off, which is not worth taking the yards apart.
   - **Where it is spread, near a road counts**: a place costs the metres from the wish and two more for every metre that it is
     further from every road than in reality. **A place more than 10 m further off than in reality is none**, but for one no
     further from a road than its own place on the map: a building that only has such places is dropped, for want of room.
     A landmark has no limit; a point of interest keeps its rules and its order, and only the cost counts for it. A
     building at no road, or with no road as built around it, is spread as before, and a building the user put is never
     touched.

   The limit was decided by measurement (Berchtesgaden at 1:2, 3783 chosen; wall to the nearest road as built, against the
   distance in reality, of the buildings that stand and have a road within 15 real metres):

   | | stand | singles over 10 m / 20 m too far | of farms over 10 m / 20 m |
   |---|---|---|---|
   | before, no road in the search | 3188 | 122 / 44 | 250 / 112 |
   | along the road, no limit | 3198 | 83 / 33 | 211 / 97 |
   | limit 20 m | 3157 | 68 / 10 | 161 / 30 |
   | **limit 10 m** | **3112** | **34 / 5** | **76 / 15** |
   | limit 5 m | 3057 | 23 / 5 | 37 / 15 |

   Without a limit most of the fault stays, as a house that finds no place near its road finds one in the field. 10 m costs 2.4 % of the
   standing buildings; 5 m costs as much again and mends much less. What is left over 20 m are landmarks, buildings whose
   road was not built near them, which stand near their real place, and buildings a little further from their road than *at a road* means.
   The weight of the metre off the road (1, 2 or 4) changes next to nothing.

   **The spreading.** Buildings push each other apart and obstacles push them, up to 60 m from their place (Ruling 66: 81 % of the farm buildings stand instead of 67 % at 30 m). They stay on
   their own side of a road, but for the two exceptions below. A landmark for which no place on its own side is found, with none of the models it may stand as, takes the nearest place within its
   reach across **any** road, a main one too, before the other buildings of its group are placed and would take that ground. So does one that has a place on its own side only as a smaller model: it takes that place first (without this the palace of Berchtesgaden lost all its places to less important buildings). Of the conflicts that are left the less important building goes, and the step repeats until none is left. A place where the ground takes no
   building (6.8) counts as taken: the building goes to the nearest free place where it stands. A building that goes tries its wish and the rings around it once more on
   what is left, the more important first. At the very end every building that stands takes the nearest place of those rings that is free and where it stands, if that is
   at least 1 m nearer than where the pushes left it, the more important first; the step of 1.3 times the pushes overshoots. The buildings of one group are then
   taken the more important first, each on the ground as the ones before it left it, and one that finds no ground there is spread again among what is taken; one that
   is still left is tried with the models that may stand in for it (6.5, the list above, one per round), turned again, until the list is through. Which
   way it faces is settled at its wished place, before spreading. **An ordinary building may cross a small road as the very last resort** (maintainer,
   2026-12-28): a building that is still without a place after every group of the map is placed takes the nearest place within its reach on the other
   side of a **small** road, tried with its first model and then its stand-ins, with the ground and the space as the buildings that stand left them, the
   more important first. It runs once, over the buildings of all groups, so that a house of an early group does not take the ground a house of a later
   group needs for its own place: nothing that stands without this rule moves or changes by it. A main road is never crossed by an ordinary building.
4. **Yards**: main buildings without a street and then outbuildings, spread the same way within their block, the main buildings up to 60 m like every other and the outbuildings up to 15 m. An outbuilding stays behind the front
   line of its row. An outbuilding belongs to the nearest main building of its group that **stands**, centre to centre at
   the scaled places of both (not where the main building stands by now: a shed goes along with its own house), ties going to the lower id, within 40 m of real distance; without one it is dropped for want of
   room. It wants to stand behind the back wall of that building, on the side away from the road it faces, as far behind
   as the space keeps two buildings apart (4 m under 6.7's distances), as far sideways as it really stands and held to
   the width of that building, with its walls parallel to its walls; which way its door looks [`best_yaw`] decides, the
   way to its main building counting as the yard. A main building without a road leaves the outbuilding at its own scaled
   place. An outbuilding is spread on its block like the rest, but it may not cross a road, and **no corner of it ever
   stands nearer to the road than the front wall of its main building**: the half-plane its wish keeps is kept by every
   place the placing takes, pushed, ringed or with a stand-in. An outbuilding that finds no place is dropped; it is not
   tried again over the groups of the map as the other buildings are.

**Which way it faces.** Walls run along the road (the row's direction at the foot point); on farms they keep their real direction. Of the two or four ways a model can then stand, the best score wins:
main entrance to the road 3, to a side 2, away from it 0; the long side as in reality 2; ground in front of every entrance free 1 each. The back is thus chosen only where nothing else fits.
Where several entrances exist, the widest door on the ground floor is the main one (of equally wide ones, the one that faces best). On a farm the entrances face the yard, the middle of the group, or the road.

### 6.8 Height and ground

**Fixed and free ground.** A road holds the vertices of the cells its surface comes within 0.5 m of, and no more: exactly what the ground under it is made of, so a building can change nothing of what the road lies on. That is a segment
at a time, and the joint of every bend, whose wedge lies outside both segments. A bridge deck holds the same: a strip as wide as its bed for a railway, the outline of the bridge for a road. A model the user placed holds the cells of its
outline — and with it every road piece, junction and cap, because the build gives the footprint of every solid object as such an outline and the strip of a piece is only the straight line from its start to its end; that is what holds
the outside of a tight curve and the arm of a junction. A rail bed and a water bank hold half their width and 1.5 cells, a lot what is inside it and one cell around. Ground held by a road, rail, water or lot, and ground the user
shaped, is **fixed**: it is an input for the building and is never changed. Only the rest is free. The build has to keep a mask of what the user shaped; today it does not.

1. A building's zero may lie between two bounds: high enough that the ground is at most 0.3 m above it anywhere at the wall and the lowest floor is at least 0.2 m above the highest ground under the outline
   (barns, stables, garages, sheds, workshops, warehouses and industrial halls: 0.02 m), as on the official maps (`docs/research/2026-12-25-buildings-proof.md`), and low enough that the foundation reaches 0.2 m into the ground everywhere
   and no entrance has a step of more than 0.4 m that the model's own stairs do not cover. Where a low floor and a high sill, or a foundation too shallow for it, contradict each other, the floor wins and the step that is left is reported.
   A model without a known floor counts with its lowest sill. The models of a palace share one zero, within the bounds of all of them. The bounds are first taken from the fixed ground alone, as the free ground can follow. With a foundation of 1.5 to 2 m a house can so
   stand along a street that climbs about 8 to 10 %.
2. If the bounds from all the ground leave room, the zero is the mean ground, held to them, and the terrain stays as it is. Official maps do the same: the ground differs by 0.4 m under a typical house.
3. Else the free ground under the building and 1.5 m around it is brought within the bounds, with the least earth and a slope of at most 1:1.5 back to the terrain. The zero is then the one whose largest change of a height, under the building or in the slope, is smallest (of those within 1 cm of it the nearest to the mean ground), so that a
   building is refused only when nearly no zero can do it (the search is careful and refuses a very few it need not: 7 of 2359 in a probe). The zero is chosen by what the building adds to the ground as it is. The 2.5 m (4 m) of step 4 are against the original terrain: no vertex ends further from it than that, or than a neighbour has already taken it, so a row of houses does not add up.
   Ground is shaped at most 40 m from the pad: where the slope back has not met the terrain by then (a natural slope of about 1:1.5), the zero is no solution. In a row the free ground of neighbours is solved together where it touches.
4. **No height is possible**, or free ground would be cut or filled by more than 2.5 m (a landmark: 4 m). In this order: another place within the allowed distance, further from the road if that helps; a model that may stand in for it (6.5), one per round; then the building is dropped and counted under
   this reason. A foundation is never left hanging in the air, and houses never change the road.
5. The check that no ground shows inside and no foundation hangs is made on the terrain as written, over every cell the outline touches. Terrain cells are 4 m in the example and up to 16 m on other maps; on coarse cells more buildings
   will fail step 1, and the report says so.
6. **The sea.** The game's sea lies at 0 m on every map, whatever the DEM shows there, and tide and waves reach 1.75 m (`SEA_M`: `MaxTide` 1.5 and `MaxWave` 0.25 of `CAWorld`). A place with lower ground anywhere under the outline is no height, as in step 4.
   What the user put there stands.

**In front of a landmark's main door ten metres stay free** (`LANDMARK_FRONT_M`, Task 19b) instead of the two metres of an ordinary entrance, over the
width of the door as there: of equally wide doors the one that faces the road or the yard best is the main one, as it is for the facing. What is kept
that way is the room that later buildings find taken, not a thing the landmark itself has to keep clear, and on a farm it holds as well. Nothing else
that uses the ground before an entrance changes — the plant of a yard, a finding and a check keep their two metres.

### 6.9 What other parts get

- **Objects and edits**: each building has an id from the type (way or relation) and number of its OpenStreetMap element. The user can move, turn, replace and delete it like other objects. The general rule for edits, the same model within
  25 m, does not suit buildings, whose model and place depend on the plan, so theirs are taken out by their preset, as the power stage does, and match by id alone. They are **read by the plan and applied before anything is placed**:
  a moved, turned or replaced building stands exactly where the user put it, first of all, gets its free ground shaped, and is an obstacle for the others; a deleted one is not chosen. So neighbours may make room for it. Its ground is shaped by at most a landmark's 4 m. It is never dropped, so step 4 of 6.8 does not hold for it: where
  no height satisfies the bounds within that, the ground stays as it is and it stands just high enough that no ground shows inside, with a high step or visible foundation if need be, and that is reported like a collision.
- **Bringing one back**: a dropped building is listed in the report. A new edit, "wanted", names its id and makes it count like a landmark in choosing and placing; only its reach stays that of its kind, 60 m where it is no landmark itself. It needs a new form in `edits/objects.toml`, as the edits of today all belong to an object that was built.
- **Power lines** run after the buildings: poles avoid the placed outlines, and a wire keeps 1 m above a roof, as one more row in the table of that design (5.5).
- **Vegetation** keeps off the placed outlines instead of the OpenStreetMap ones, and off the 2 m in front of entrances. The ground of a dropped building is ordinary ground of its area.
- **Ground**: unchanged. Settlement ground stays as it is.
- **Loot**: `mapgrouppos.xml` gets one entry per placed building whose class is in the mission's `mapgroupproto.xml`, with its final position and rotation. Livonia's file knows all classes placed on Chernarus too. The other economy files
  stay Livonia's for now: its `areaflags.map`, whose effect on loot is not known (`docs/formats/areaflags.md`), and its item totals. Loot that works needs economy files for the map: a task of its own, much later (maintainer, 2026-12-25). Until then loot in the game is neither expected nor tested.
- **Navigation mesh**: `naves navmesh` reads the finished world and needs no change; its result is checked in the game.
- **In-game map**: comes with the models.
- **Attribution** of OpenStreetMap is already in the mod.

### 6.10 Settings, report, documentation

- `naves.toml`: `[buildings]` with `enabled` (default on once the constant is), `density` (0.155; 0 to 0.4) and `seed` (0).
- `report.json`, section `buildings`: for each kind of group the numbers read, chosen, placed and dropped by reason; landmarks dropped, by name; covered ground per town;
  moved distance; models used; roads changed by rule; pads and earth moved.
- Findings: a dropped landmark, a building without a free entrance, a pad at its limit, a category without a model, no `mapgroupproto.xml`.
- Checks on the built world: no two outlines overlap, none nearer to a road, a rail, water or a lot than that keeps free by more than the placement's own tolerance (`spread::LEFT_M`, 0.3 m), no ground above a floor, no foundation in the air.
- The manual gets a page on buildings: what is built, why some are missing, how to bring one back.

## 7. Order of work

Each part is useful and can be merged by itself.

1. **Proof in the game, before anything else**: a hand-written map with about ten models. Do doors open, is the rotation right, does a pad look right? The
   object format says nothing of classes, so this is the largest unknown. A "no" changes the plan. The unpacking and `requiredAddons` of 6.2 are needed here already.
2. **Catalogue** with tag file and contact sheet. Does not wait for the railways.
3. **Small streets** (6.6, rule 1). After the railways merge.
4. **Singles, farms and hamlets**: plan, model choice, spreading, heights, objects, loot, report. The first houses on the map.
5. **Villages and towns**: density, street sides, rows, yards, landmarks, service roads and blocks.
6. **Game check**, then switched on together with what else waits for it.

The street rows have not been prototyped, only spreading, the density limit and the road rules were. Part 5 therefore starts with a measurement on the example, before the rest is built: the sizes of the groups (55 m may chain places in a valley into one; the largest has 1132 buildings), how many
buildings find a height beside their street (6.8), and pictures from above for the maintainer.

## 8. Testing

- Catalogue: synthetic models with a door, two doors, an open side, an inner door, a porch, stairs, no entrance; cache is rebuilt when the game version changes; damaged models give errors and not panics; fuzz target for the tag file.
- Plan: group sizes at the borders; corner buildings; a budget that removes from the dense stretch first; nine large houses standing far apart, each with a shed 5 m away, lose none; two streets 14 m apart with full rows become one street without losing the budget of the other; a group under budget loses nothing; a landmark over budget stays.
- Roads: each rule with a case that applies and one that must not; `naves:keep`; the network never falls apart (property test).
- Rows: order kept, distances kept, result equals a brute-force search on small cases (property test); curve; front cut by a landmark; a road that was moved.
- Spreading: no overlap left on random input (property test); a landmark that finds no place of its own crosses any road, also a main one, an ordinary building a
  small one only when every group of the map is placed and never a main one; a house of an early group takes no ground a later group needs, and what stands
  without that rule stands where it stood, field by field; a dropped house keeps the reason its group gave it; the 60 m hold.
- Ground: flat, gentle, steep, beside a street that climbs 8 % and one that climbs 15 %; 4 m and 16 m cells; no road vertex and no vertex the user shaped is changed; the foundation reaches the ground.
- Loot entries match the placed objects in position and rotation, checked against the convention the study verified on 17 432 official entries.
- Models: the town is the same whatever the order in which provisional models are worked out.
- Edits: a house moved to a street that climbs 15 % stands there and is reported; a moved house gets its ground and its neighbours make room; an edit survives a change of the model and of the density; a wanted building comes back; a way and a relation with the same number are not mixed up.
- A street the clean-up drops, merges or moves after the plan; a car park keeps its surface class with and without the stage, also at a farm with untagged `service` aisles.
- Same output twice and with 1 and 8 threads; an added building changes no group that is out of reach.
- Switched off: byte for byte as before.
- In the game: a town street, a farm, a church, a steep site, a mountain hut; walk in, drive through the town with a truck.

**How it is judged** on the example at 1:2: no overlaps; farms and hamlets keep at least 80 % of their buildings; at least 65 % of the landmarks read are placed (the study counted 116, the reader 162, as it also knows hotels and huts by `tourism` and named huts); half of the towns or more cover 14 to 17 % of their ground, measured with the formula of 6.4; in villages and towns at least 80 % of the
main buildings within 25 m of a small street are square to it within 10° and 90 % do not turn their back to it. The maintainer's look at the town of Berchtesgaden decides.

## 9. Left to the builder

Module and type names, the search for free places, the exact weights of scores where only their order is given, the cost function's units, the crates for geometry (after the
review that `AGENTS.md` asks for), the split into plans and commits, and how the contact sheet is made.

## 10. Designer's calls to check

These are proposals, not decisions of the maintainer:

1. The density limit also holds for villages. The official ones cover 11 to 13 %, so villages end up slightly denser than those. Hamlets and farms have no limit.
2. **What the limit costs**: at 1:2 about a quarter of a town's built ground stays, at 1:1 about two thirds. Spreading alone would keep about 38 % at 1:2, with towns denser than the official ones.
3. The farm gravel rule leaves roads to the next place paved (6.6, rule 2).
4. Only the base game's models, no damaged variants.
5. Distances to roads are the real ones, not scaled, held to 2 to 10 m.
6. The entrance may face the side; only the back is avoided. The official maps do this.
7. No fences or gardens in the first version. Villages will look bare until they come.
8. Stations wait for the railway work.
9. A landmark that does not fit gets a smaller model before it is dropped.
10. A house that finds no possible height beside a steep street is dropped, not shown with a hanging foundation, and the road never changes for it. Full alpine streets may get gaps; the pictures of part 5 show how many.
11. The economy files of Livonia are used until the later loot task.
