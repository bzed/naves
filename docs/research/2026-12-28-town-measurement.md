<!--
SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>

SPDX-License-Identifier: AGPL-3.0-or-later
-->

# Towns: how big their groups are and whether houses find a height beside the street

Design 6.7 rule 2 puts the houses of a village or a town in rows along the streets, and 6.8 gives each of them a height.
Neither has been tried. This note measures both before the rules are written: how the groups of 6.3 come out at the group
distances in question, and how many houses of villages and towns would find a height beside a street as built. Nothing is
switched on; no rule was touched.

Everything is the Berchtesgaden example of the project's own copy, map 8192 m at scale 1:2, 2048 cells, reference
terrain as the builds have it. The figures come from the tool of `crates/naves-export/examples/building-check.rs`, from
`groups` and `town-heights`; the raw output and the pictures are named in section 7.

## 1. What was measured, and how

`groups` reads the OpenStreetMap copy of the project and nothing else: 7143 buildings and 151 place nodes, no build and no
DayZ tools. It groups the buildings at a distance given from outside and prints, for 40, 45, 50, 55 and 60 m real, how
many groups of each kind there are, how many buildings they hold, the ten largest with the places inside or within 100 m
real of them and their extent in real metres. Then it lists, for the 55 m groups that hold more than one place, the
distance below which each pair would part, and what that distance does to the whole map.

`town-heights` builds the map as the building stage does (small streets, water, no plants) and takes every main building of
a village or a town — `roles`, `Role::Main` — whose wall is within 40 m real of a small street as built (`residential`,
`living_street`, `service`, `unclassified`, 7 m wide). For each of them:

- the model `choices` would give it, as the plan gives models while no choice exists (`category` plus `provisional`);
- the foot point on the nearest small street as built, the side the building really stands on, and the wall there;
- the door to the street as `best_yaw` decides — the tool's own rule, not the "better of the two ways along the street"
  the brief allowed as a simplification;
- a seat at 2, 3, 4, 6, 8 and 10 map metres from the edge of the street to the wall, with `Ground::seat` against the
  ground the roads hold (`held_ground`), the building alone, no neighbours.

The outcome per building and setting is a seat that leaves the ground as it is, a seat that shapes the ground (`Shaped`),
`Fixed` or `TooMuchEarth`. A building whose outline lies on another road, a rail bed, water or a lot is counted apart: its
outline *overlaps* an obstacle by more than the distance that obstacle keeps free, so this is a matter of room, not of
height.

Two slopes are measured at the foot point: the grade of the street along 20 map metres of it, and the slope of the ground
across the street over ±10 map metres (the line the walls of a house on each side would stand on). The brief's classes
(0-5, 5-8, 8-10, 10-15, over 15 % along; 0-10, 10-20, 20-30, over 30 % across) are the ones printed.

Checked by hand against the dump of every building (`town-heights.tsv`): all 1176 buildings that find a seat at some
setting have their wall exactly at the half width of the street (3.5 m) plus that setting plus half their own side, within
5 cm — no building sits closer to the street than asked, nor further; the grade measured here and the grade of the built
piece the house stands beside have a correlation of 0.93, the cross slope and the slope of that piece 0.70. Of the 913
seats that leave the ground as it is, `check` faults none on the terrain as built.

## 2. The size of the groups (design 6.3)

`groups` at the five distances; "buildings" is how many the groups of that kind hold.

| distance | groups | Single | Farm | Village | Town |
|---|---|---|---|---|---|
| 40 m | 1571 | 1059 / 1329 | 396 / 1697 | 104 / 2063 | 12 / 2054 |
| 45 m | 1311 | 840 / 1051 | 356 / 1512 | 104 / 2197 | 11 / 2383 |
| 50 m | 1144 | 705 / 889 | 329 / 1434 | 92 / 1804 | 18 / 3016 |
| 55 m (the constant) | 1003 | 598 / 764 | 302 / 1338 | 84 / 1639 | 19 / 3402 |
| 60 m | 912 | 522 / 669 | 285 / 1257 | 84 / 1524 | 21 / 3693 |

The ten largest groups at 55 m, with the places of OpenStreetMap in them:

| buildings | extent (real m) | places |
|---|---|---|
| 1132 | 1926 × 1691 | Berchtesgaden (town) and 2 others |
| 352 | 955 × 1238 | Schönau am Königssee (village), Unterschönau (village) |
| 253 | 443 × 1178 | Mitterbach (village) |
| 190 | 586 × 437 | no place |
| 184 | 851 × 743 | Stanggaß (quarter) |
| 157 | 793 × 457 | no place |
| 140 | 826 × 446 | Ramsau bei Berchtesgaden (village) |
| 126 | 838 × 478 | Dankl, Lösler, Simon, Standler (hamlets) |
| 122 | 368 × 563 | no place |
| 95 | 599 × 359 | Schwöb (village) |

## 3. Joined places

**Yes.** At 55 m one group holds two different villages: **Schönau am Königssee** and **Unterschönau**, in a group of
352 buildings over 955 × 1238 m real. It is the second largest group of the map. At 40 and 45 m the same two are still
apart; at 60 m the largest group of the map names Kranzbichl (neighbourhood), Untersalzberg II (quarter) and
Berchtesgaden (town) and two places more.

**The largest distance that parts two places is 51.35 m**, and it is this pair: below it, Schönau am Königssee and
Unterschönau fall apart. The next pairs part far sooner — the 15 of the 17 that part first:

| distance | buildings | the pair |
|---|---|---|
| 51.35 m | 352 | Schönau am Königssee (village), Unterschönau (village) |
| 49.13 m | 126 | Dankl, Simon (hamlets) — and Simon with Lösler and Standler |
| 49.04 m | 126 | Dankl with Lösler and with Standler |
| 44.45 m | 7 | Hinterschönau, Schneider (hamlets) |
| 42.49 m | 4 | Hinterschönau, Schneider (hamlets) |
| 36.01 m | 6 | Hanetz, Unteröd (hamlets) |
| 35.46 m | 8 | Berghof, Schapbach (hamlets) |
| 33.33 m | 23 | Kranzbichl (neighbourhood), Untersalzberg II (quarter) |
| 30.41 m | 126 | Lösler, Standler (hamlets) |
| 25.15 m | 4 | Berghof with Frechen and with Schapbach (hamlets) |
| 24.85 m | 72 | Hanetz, Storchen (hamlets) |

Of the 1003 groups at 55 m, 10 hold more than one place: 17 pairs in all. **At 51.25 m**, just below the deciding one,
that group becomes six parts (18 buildings with no place, 67 Schönau am Königssee, 225 Unterschönau, 18 with no place, 15
with no place, 9 Unterschönau), the map has 1101 groups instead of 1003, and 16 of the 17 pairs have parted, in 9 groups.
By kind, 55 m gives Single 598, Farm 302, Village 84, Town 19; 51.25 m gives Single 666, Farm 326, Village 90, Town 19.
The village and town groups hardly move; the single houses and farms are what splits.

The maintainer chose **51 m** for the constant (2026-12-28, "up to 51 m"), so the figures above stay the ones of the
measurement at 55 m and the map is grouped a little finer than the table says: `GROUP_M` is 51.0.

## 4. Heights beside the streets (design 6.7 rule 2 and 6.8)

Of 4265 main buildings of villages and towns, 3777 stand beside a small street (488 do not; none lacks a model). 1498 of
those have no room — 39.7 %: their outline lies on a small road (1098), water (285), a main road (206), a lot (197) or a
rail bed (2). 2279 have room, and of those **1908 stand beside a street of up to 10 % grade**.

**The deciding number: of those 1908, 838 get no height at any setting — 43.9 %.** Over 20 %, so the brief's rule
applies: the work on towns stops for a talk before the rule is written.

What fails: `Fixed` at some setting 397, `TooMuchEarth` at some setting 209, both 232; at the nearest setting (2 m from
the edge of the street) `Fixed` 589 and `TooMuchEarth` 249.

The 1103 refused buildings that have room stand on ground they cannot have: the earth they would need has a median of
4.15 m and a 90 % value of 8.62 m, and 293 would need more than 2.5 m. 810 have no zero at all under their outline.
224 would stand at 2 m with a smaller model that may stand in for the one they got, 192 on the other side of the street,
130 up to 10 m further along it.

Share with a seat at 2, 3, 4, 6, 8 and 10 m from the edge of the street to the wall, then at any setting, by the grade
of the street at the foot point — all buildings beside a street, and the ones with room alone:

| grade | buildings | 2 m | 3 m | 4 m | 6 m | 8 m | 10 m | any |
|---|---|---|---|---|---|---|---|---|
| 0-5 % | 2388 | 46 % | 44 % | 44 % | 44 % | 47 % | 51 % | 57 % |
| 5-8 % | 612 | 21 % | 21 % | 21 % | 23 % | 28 % | 36 % | 39 % |
| 8-10 % | 239 | 11 % | 12 % | 12 % | 13 % | 17 % | 25 % | 28 % |
| 10-15 % | 348 | 9 % | 8 % | 9 % | 14 % | 21 % | 27 % | 30 % |
| over 15 % | 190 | 1 % | 1 % | 1 % | 1 % | 8 % | 16 % | 18 % |

| grade, with room | buildings | 2 m | 3 m | 4 m | 6 m | 8 m | 10 m | any |
|---|---|---|---|---|---|---|---|---|
| 0-5 % | 1359 | 50 % | 49 % | 48 % | 49 % | 52 % | 57 % | 63 % |
| 5-8 % | 388 | 24 % | 23 % | 23 % | 24 % | 30 % | 40 % | 43 % |
| 8-10 % | 161 | 14 % | 15 % | 14 % | 14 % | 18 % | 25 % | 28 % |
| 10-15 % | 237 | 10 % | 8 % | 8 % | 16 % | 25 % | 32 % | 35 % |
| over 15 % | 134 | 0 % | 0 % | 0 % | 1 % | 9 % | 15 % | 17 % |

The same, by the slope of the ground across the street, the ones with room:

| across | buildings | 2 m | 3 m | 4 m | 6 m | 8 m | 10 m | any |
|---|---|---|---|---|---|---|---|---|
| 0-10 % | 1817 | 42 % | 41 % | 41 % | 43 % | 48 % | 53 % | 59 % |
| 10-20 % | 365 | 14 % | 13 % | 11 % | 11 % | 13 % | 22 % | 26 % |
| 20-30 % | 70 | 3 % | 3 % | 3 % | 6 % | 10 % | 10 % | 10 % |
| over 30 % | 27 | 0 % | 0 % | 0 % | 0 % | 0 % | 7 % | 7 % |

The distance from the street hardly matters: between 2 and 10 m the share with a seat rises by 7 points at 0-5 % grade and
by 15 at over 15 %.

### 4.1 What refuses them, and what the design already allows

The number above is for one spot and one model: every house at its own foot point, with the first model of the plan. Step 4
of 6.8 goes on from there, to another place and to the models that may stand in. A throwaway program (a copy of the tool
with one more function, same map, same 1908 buildings, every house alone) changed one thing at a time:

| changed | refused |
|---|---|
| nothing | 838 = 43.9 % |
| no ground held by anything | 407 = 21.3 % |
| 4 m of earth instead of 2.5 m | 736 = 38.6 % |
| a step of 0.8 m at the door instead of 0.4 m | 788 = 41.3 % |
| any step at the door | 728 = 38.2 % |
| every foundation at least 3 m deep | 669 = 35.1 % |
| any step and 3 m of foundation | 450 = 23.6 % |

And what the design allows as it is, each place also free of roads, rail, water and lots:

| tried | refused |
|---|---|
| foot point, first model | 838 = 43.9 % |
| up to 10 m along the street | 637 = 33.4 % |
| up to 20 m along the street | 577 = 30.2 % |
| foot point, the models that may stand in | 595 = 31.2 % |
| up to 10 m along, stand-ins | 440 = 23.1 % |
| up to 20 m along, stand-ins | 395 = 20.7 % |
| up to 20 m along, stand-ins, back to the street allowed | 381 = 20.0 % |

It depends on the model: of the ones used often, `house_1w10` is refused in 14 % of its places, `house_2b01` in 18 %,
`house_1w11`, `house_1w12` and `house_2b03` in about 30 %, but `house_1w07` (0.97 m of foundation, floor at 0.14 m) and
`house_2b02` (floor at 0.18 m) in 60 % and `houseblock_1f2` in 91 %. A shallow foundation or a low floor leaves little
room between the bounds of 6.8.

## 5. What this means

The facts:

- A group constant of 55 m joins two villages of the map; below 51.35 m no group of the map holds two places that are
  different villages or towns, and 16 of the 17 multi-place pairs part there too.
- 39.7 % of the main buildings of villages and towns that stand beside a small street have no room beside it at all, and
  44 % of those that have room get no height at any setting up to 10 m from the edge of the street.
- The class that would carry a row of houses along a street — up to 5 % grade — still refuses 37 % of its houses with
  room, and the refusals are `Fixed` far more often than `TooMuchEarth` (589 against 249 at the nearest setting).
- A larger distance from the street is no cure, but another spot along it and another model are: with both, 20.7 % are
  left without a height instead of 43.9 %. Neighbours are not counted, so in a row it will be more.

Proposals, apart from the facts and not decided here:

- Keep 6.8 as it is, and build the fallbacks of its step 4 into the rows from the start: along the street and other
  models. Prefer the models with a deep foundation and a high enough floor where the ground slopes, instead of finding
  them only after the first one was refused.
- A strip of level ground along the street for a whole row is not needed for that. It would be a larger change: the
  ground held by the roads stays, and it would reach into yards and neighbouring streets.
- With 39.7 % without room, a rule that only places houses beside streets leaves more than a third of a village out.
  Either those buildings are dropped early (and the count of villages is honest about fewer buildings), or a rule for the
  second row is needed.
- The group constant can stay at 55 m for towns and drop to 51 m for the rest, if joining two villages is worse than
  splitting single houses: the village and town groups are 84/19 at both distances, the singles go from 598 to 666.

## 6. What is not measured

- No neighbours: every house was seated alone. Rows will compete for the same ground, and nothing here says how many of a
  row can be built together.
- Only villages and towns, only small streets, only the main buildings; farms and single houses are task 15's, and the
  driveways of 6.7 rule 4 are not part of this run.
- The picture of what a refused house would look like in the game is not taken; no game client ran.
- Only the Berchtesgaden example. A flat map would find seats for nearly all of them and say nothing about the Alps.

## 7. Commands, output and pictures

```sh
T=/var/tmp/naves-task16.94TJP2           # a copy of the project and of the cache, left in place
cargo run --release -p naves-export --example building-check groups "$T/project"
XDG_CACHE_HOME=$T/cache \
  cargo run --release -p naves-export --example building-check town-heights "$T/project" "$T/pictures"
```

Both were run with

```sh
env -u LD_LIBRARY_PATH systemd-run --user --scope -q -p MemoryMax=24G -p CPUQuota=400% nice -n 19 ionice -c3 \
  env CARGO_BUILD_JOBS=4 CARGO_PROFILE_DEV_DEBUG=0 CARGO_PROFILE_TEST_DEBUG=0 CARGO_INCREMENTAL=0 <command>
```

`groups` needs no build and takes 0.01 s per distance. `town-heights` builds the map in 98 s and prints its progress.
Two runs of the final code gave the same figures to the last building, so the numbers below are repeatable.
The raw output is `$T/groups.txt` and `$T/town-heights.txt`; next to them are `$T/pictures/town-heights.tsv`, one line per
building with its setting, seat, grade and cross slope, and three pictures from above, 700 map metres a side:
`heights-Berchtesgaden`, `heights-Schönau-am-Königssee` and `heights-Anzenbach`, each as SVG and PNG. Houses with a seat
that leaves the ground as it is are dark green, shaped ones light green, refused ones red with a cross, the ones without
room light grey; the contours of the ground, the streets as built with their width, a legend and a 100 m bar are behind
and beside them.

Two things the tool does that the brief did not ask for, both needed to answer it: `naves_core::buildings::groups_at`
takes the group distance from outside (`groups` calls it with the constant), and `apart_m` gives the distance below which
two members of a group part — the group's own bottleneck may be a spur that has nothing to do with the two places in
question. `GROUP_M` became `pub` for the tool.
