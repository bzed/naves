<!--
SPDX-FileCopyrightText: 2027 Bernd Zeimetz <bernd@bzed.de>

SPDX-License-Identifier: AGPL-3.0-or-later
-->

# Náves: houses that fit their place, each other and their door (#131, #132, #128, #129)

Date: 2027-01-02. Ordered by the maintainer ("fix all the collected bugs"). **(maintainer)** marks their words, everything
else is the assistant's call. It changes the buildings design (`2026-12-24-buildings-design.md`) where the two disagree.
Buildings stay switched off on main until the maintainer decides.

## Intent

"Random houses messed together." "We need to find groups that fit together." City houses "can be attached to each other for
a nice house front", "villages should have some common style" **(maintainer)**. And a house is of use only when one can
reach its door, a garage only when a car gets in **(maintainer)**.

**Anti-goals:** a village of one repeated model; a landmark lost for a style; rules for one region; game pictures or data
in the repository.

## Approaches

- **A. Looks, places and climates as tags in `data/buildings.toml`, general rules in the code (chosen).** Judged from
  pictures once, readable, a user can change them.
- **B. Derive the look from the model's name or texture.** No list to keep, but names do not tell (`2w04` and `2w04_yellow`).
- **C. Ready-made groups of houses placed as one.** Good looks, but they ignore where the real houses stand.

## Part 1: the place decides the model (#131)

New tags per model: `set` (the look, below), `places` (any of `town`, `village`, `farm`, `forest`, `mountain`, `camp`,
`industry`; none = all), `climate` (`dry`, `temperate`; none = all), `purpose` (a name; such a model is taken only for a
building whose tags name that purpose, never to fill a gap).

1. `camp_house_*`: forest, mountain, camp. A hut inside a village or town gets a shed or a small timber house. `slum_house*`
   stay as sheds **(maintainer)**. Forest and mountain are only where a building is alone: in no village or town, and with
   fewer than four others within 130 m on the map (100 m and what the placing moves them). The mountains are where the
   ground within 500 m in reality rises or falls by 150 m, and around every hut for hikers.
2. Purposes: `radio`, `fuel`, `fire`, `police`, `hospital`, `quarry`, `mine`, `cement`, `coal`, `power`, `station`. They
   need the matching tag on the building, on something inside it or on the area around it (`landuse=quarry`, `man_made=mineshaft|works`, `industrial=*`, `product=*`, `power=plant`, ...).
3. **A tag that names one special thing wins** over one that names a shape (`yes`, `detached`, `house`) or a side use
   (restaurant, shop): `tourism=alpine_hut|wilderness_hut`, `railway=station`, `historic=railway_station`, places of worship.
4. Uses read in addition: `nursing_home`, `social_facility`, `childcare`, `historic=railway_station`. A large building of a
   social use without a model that fits is a large house of the place's set.
5. Mountain huts: up to 120 m² `camp_house_*`, above a large timber house. Never a town house, shop or fuel station.
6. Stations standing in OpenStreetMap as buildings get `rail_station_big` or `_small` by size (a building out of use too).
   The two are the only models of the railway's folders in the catalogue, because our tags name them.
7. **Storeys are a limit.** At most one more than `building:levels`; without it the median of the tagged buildings within
   200 m (three at least), else two in a village (a farm, a single) and three in a town. The median and the two numbers are
   the limit themselves, only a tag of its own gets one more. Height limits for halls and barns without such tags: 9 m in a
   village, 12 m in a town, none on a farm or alone; with a tag 4 m a storey (9 m at least), on a farm
   and alone too. Nine and not eight, because the plain halls and
   cowsheds of the game are 8.2 to 8.6 m high and one barn alone is lower. Where nothing is low enough the lowest is taken.
   What stands in for a model later is no higher than that, or than two storeys and 9 m. Churches, castles, schools, clinics,
   stations and the plant of a works have no limit: one can tell them only by their own model, and their size is held to the
   building's already.
8. A large lone building without a use is a barn only within 100 m of farmland or a farmyard, else a large house.
9. Large models on a slope cost by the fall of the ground under them, so that a smaller one wins: each metre beyond the first,
   or beyond the depth of the foundation, costs a point of the score (the size counts four), and models down to half the sides
   of the building are in the choice.
10. Climate: in `dry` the flat-roofed Nasdara houses (set D) and plain plastered ones (set C only where D has no size);
    everywhere else nothing of `structures_takistan`. A dry map needs that DLC already. Blocks of flats of five and more
    storeys may be `tenement_high_*` in `dry`: its two models have about fifteen storeys and are tagged with six, so that the
    limit of point 7 lets them stand for a building of five storeys and more and for none lower.
    The houses `1c1`, `2c1` to `2c4` and `3c1` of Nasdara belong to set D, and so do those on a cellar (`1s1` to `3s2`, for
    slopes) and those of mud brick (`1m1` to `2m2`, farms and mountains only). The catalogue takes of `structures_takistan`
    what our tags name and nothing else, and an archive missing in the install is told only for a dry map. Sheds, barns,
    shops and churches without a climate stand in both.
11. Markets **(maintainer)**: in `dry` a marketplace is filled with rows of stalls inside its real outline, aisles 3.5 m,
    paved; elsewhere a mapped market hall is a large plain building and an open market stays a paved square.
12. Masts: `man_made=mast|tower` of communication get `tower_tc1`, `tc3_*`, `tc5`, `tc6` or `transmitter_small*` by
    `height` (none: 25 m in a settlement, 45 m on a hill); `radio_building` only beside a broadcast mast.

## Part 2: the houses of a place fit together (#132)

**Sets** (from pictures of all models; names without `house_`, `houseblock_`):

| set | models |
|---|---|
| `timber` | 1w03, 1w04, 1w08_brown, 1w10, 1w10_brown, 1w11, 1w12, 1w12_brown, 2w02, 2w03, 2w03_brown |
| `painted` | 1w01, 1w02, 1w05, 1w05_yellow, 1w08, 1w09, 1w09_yellow, 2w04, 2w04_yellow |
| `red_roof` | 1w06, 1w07, 2w01 |
| `masonry` | 1b01_pub, 2b01, 2b02, 2b03, 2b04 |
| `town_a` orange cornice | 1f2, 1f3, 1f4, 2f2, 2f8, 2f9 |
| `town_b` dark stone base | 2f3 to 2f7, 2f_corner |
| `town_c` plain, shops | 1f1, 2f1, 3f1, 3f2, 5f, 1f_corner, 3f_corner1, 3f_corner2 |
| `town_d` flat roofs, dry | 2c1, 2c2, 3c1 to 3c4, 4c1, 2c_corner*, 3c_corner*; the houses 1c1, 2c1 to 2c4, 3c1, 1s1 to 3s2, 1m1 to 2m2 |

Ten more colours of these houses (1w01_red, 1w02_blue, 1w03_yellow, 1w04_yellow, 1w06_blue, 1w07_green, 1w08_blue, 1w11_blue,
2w01_yellow, 2w04_blue) are only in the archives of Sakhal. They are left out: a map of a temperate country must not need that
DLC.

**Villages and quarters.** A group of buildings is divided into quarters of about 60 houses (nearest neighbours, never
across a large road or river). Each has a main set and one guest set for at most a quarter of its houses. The main set comes
from `building:material` and `roof:colour` where a fifth of its houses have them, else from the seed, with `timber` the most
likely above 600 m of real height and in forest. Neighbouring quarters of one village share the main set. `masonry` is the
guest of every set and the set of shops, inns and large houses. Size still has to fit: the nearest size in the set comes
before another set. Variety works inside the set.

How it is built:
- A village has one main set as a whole. A town has one for each district of about 240 buildings that hang together, and
  what a road or a river cuts off with fewer than 60 takes that of the nearest district: with a set for every quarter the
  houses at the seams of a town would be of three sets, which is what this part is against.
- Farms and singles have the set of the nearest village or town.
- The draw weighs each set with the share of the houses that it has a fitting model for. A set named by tags counts only
  when it fits half of them. Roofs say only `red_roof` (reds and browns); brick, stone, plaster and concrete say `masonry`.
- The guests of a quarter are its inns and shops, then its largest houses, of the ones that a model of `masonry` fits. In
  the same quarters a building that is much further off the sizes of the main set than off those of `masonry` gets one of
  these too, beyond the quarter. Where row houses stand in a quarter, `town_*` is its guest and `masonry` is not. Farms and
  singles have no guests but inns and shops.
- "Nearest size in the set": a building never gets a house of a third set, also where none of its own fits. What stands in for
  a house without room is of its set or of the main set as well; only landmarks take any, because a landmark must not be
  lost for a style. On the example that costs about 70 of 3370 standing houses, and without it 21 % and not 7 % of the dwellings
  have three sets around them.
- Variety takes every house of the set that fits the building, not only those of the same size, because a set has few of one
  size. A building that is larger than every house varies among those that are not much smaller than the largest: on the
  dry example one model made up to 97 % of a village.
- Row houses have the sets `town_a` to `town_c` in an order drawn for the district, `town_d` and then `town_c` in `dry`.
- A large road is one that the street rules call a main road, a river a `waterway=river`; a bridge and a tunnel part nothing.

**Town fronts.**
1. A row runs along one side of a block, corner to corner or to a real gap, where the real houses stand close (gaps under
   3 m, or `row_house`/`terrace`, three or more). `houseblock_*` stand only in rows of two or more; single ones get another set.
2. The **front** faces the street, never the longer side by itself. All fronts of a row lie on one line; on a curve the
   row breaks at a joint.
3. Neighbours touch (overlap up to 0.05 m). The rest of a row is one passage of at least 3 m or none.
4. One model stands for as many narrow plots as its front is wide.
5. Steps between neighbours at most 0.5 m; more ends the row.
6. One set per side of a block, one main set and at most one second per quarter; A and B go together, C with both, D
   alone. Storeys of neighbours differ by at most one, the same model is never twice in a row, `5f` once per block.
7. Corners get a corner house of the set; without one the larger street's row runs to the corner.
8. Rows back to back stand together without a gap, or at least 6 m apart. Otherwise the inside of a block stays free.

## Part 3: the door can be reached (#128)

"Most houses have a cellar so you can place them higher if the entrance is reachable" **(maintainer)**: a foundation that
shows is no fault.

1. Stairs count down to their lowest step, read from the model; below that, and for doors without stairs, the step is at
   most 0.4 m.
2. For the main door the cheapest of these is taken: turn the house (the front still fits its street; a row never turns),
   raise the ground before the door to a terrace as wide as the stairs plus 1 m that runs out at 1:3 at most, sink the
   house as far as its walls take (ground at most 0.3 m over the base), or a mix. Cost: earth moved.
3. Other doors are served the same way when that costs no more than half the main door's earth; else they may stay high.
4. No way to do it: a smaller model, another place at the road, else the house is left out (landmarks stay, reported).

## Part 4: a car gets in (#129)

1. Garages, workshops, fire and fuel stations and barns with a gate of 2.2 m or wider have a **gate that is reached from the
   road**: towards it or sideways, never away; the floor at most 0.3 m off the ground before it.
2. A **drive** is part of the placing: gate's width, straight or one bend of 6 m radius, at most 30 m, at most 12 %, gravel
   in villages, paved in towns. It keeps 7 m before the gate free of buildings, trees, poles and fences. Kept or dropped
   together with the building.
3. Shops and fuel stations stand at their road with a paved yard before the door.
4. Else another place, a smaller model, a model without a gate, or nothing.

## Measures (`building-check`, both examples and a dry 1:1 town)

| | now (Berchtesgaden) | wanted |
|---|---|---|
| purpose models without their purpose | 9 radio, 41 heavy | 0 |
| huts of the mountains with a fitting model | 5 of 11 | 11 |
| `camp_house_*` with four or more buildings within 100 m | 26 | 0 |
| dwellings whose 5 nearest are of 3 or more sets | 1203 of 2356 | under 10 % |
| `houseblock_*` that touch no other | 84 of 100 | 0 |
| row houses with a slot of 0.3 to 3 m beside them (dry 1:1) | 3177 of 6713 | under 2 % |
| row houses with the blind side to the street | 65 % | 0 |
| houses whose every door is 0.5 m or more off the ground | 743 | 0 |
| gates without a way for a car | 127 of 137 | 0 |
| buildings placed | 3111 of 3783 | not under 2800 |

## Order

Part 1, part 2 villages, part 2 rows, part 3, part 4: each its own commits and review. Gardens (#134) and fences (#130)
come after part 4, because they depend on doors and drives.
