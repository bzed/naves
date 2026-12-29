<!--
SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>

SPDX-License-Identifier: AGPL-3.0-or-later
-->

# The first towns: the figures of design 8, at three scales, and what the pictures show

Task 21 of `docs/superpowers/plans/2026-12-24-naves-buildings.md`, steps 1 to 3. `BUILDINGS_ENABLED` is off, and no rule,
constant or library behaviour was changed for this note: a figure that misses is reported with its cause and waits for
the maintainer. Everything comes from `building-check judge`, the tool of
`crates/naves-export/examples/building-check.rs`, on the Berchtesgaden example of `/var/tmp`.

## 1. What was measured and how

`judge <project> [--pictures <dir>]` builds the map once without the building stage (`Stages::NO_PLANTS` with the small
streets and the water), plans it (`plan`) and places it (`place`, design 6.7), and then counts. There is no second build
and no comparison with the stage; what the build would tell of the buildings is worked out with the same `findings`
function the stage calls.

- **No fault and no overlap.** `check_built` for roads, rails, water, lots and the ground, and every pair of placed
  outlines, counted by the tool itself from the corners of the outlines — a second opinion on the check, not a copy of
  it. Touching row houses share nothing: the tolerance is the check's own, a square decimetre.
- **Findings `building_check`**: `findings(FindingsInput)` on the plan, on what stands, on the faults, the pads and the
  shaped terrain, and the count of that one rule, the one that means "a bug of Náves".
- **Farms and hamlets**: of the buildings read in groups of the kind `Farm` and of the kind `Single`, how many stand.
- **Landmarks**: of the sites the plan read as `Role::Landmark`, how many are chosen and how many stand.
- **The ground of a town**: `built_up_m2` of the group (design 6.4 rule 1, with `&|_| false` for the water, as the plan
  measures it for the budget) against the outline areas of the models of the chosen buildings and of the ones that stand.
  That is the unit of the budget: a model is drawn in its own metres at its scaled place, so 15 % here is 15 % of the
  ground the budget is 15 % of.
- **Square to the street**: for every main building of a village or a town that stands (the first part of a palace counts
  as the building), the distance from its walls to the nearest point of the centre line of a small street as built
  (`residential`, `living_street`, `service`, `unclassified`) and the angle between its walls and the line there. A wall
  is square within 10° when one axis of the rectangle is within 10° of the line: a wall along the street and a wall
  across it are one test, and a house of a row may stand either way.
- **Not with its back to it**: `PlacedBuilding::fronts` — the ground kept free two metres before every ground-floor door
  — tells which wall each entrance is in; the wall that faces the street is the one whose own direction is nearest to the
  direction of the street. A house turns its back when no entrance is in that wall and none in a side wall, and one is in
  the wall opposite.
- **The time of `place`**, measured around the call.

The arithmetic — the distance from a rectangle to a line piece, the angle, the wall of an entrance, the names of the
places — is in small functions with five tests in the example file.

## 2. The three runs

| run | project | real metres | map metres | cell | threads | `place` |
|---|---|---:|---:|---:|---|---:|
| 1:2 | the example, `/var/tmp/naves-task16.94TJP2/project` | 16 384 | 8 192 | 4.0 m | default | 15.2 s |
| 1:1 | `1to1` of a `mktemp -d /var/tmp/naves-judge.XXXXXX` | 8 192 | 8 192 | 4.0 m | 2 | 3.7 s |
| 1:3 | `1to3` of the same folder | 24 576 | 8 192 | 4.0 m | 4 | 29.5 s |

The two new folders were made with `mktemp -d /var/tmp/naves-judge.XXXXXX` and held symlinks to `dem`, `landcover`,
`osm`, `imagery`, `edits` and `navmesh` of the example and a `naves.toml` of their own, with only `area.real_extent_m`
and both `scale` values changed. Each run had a cache folder of its own; the example was never written to. The folders
and their caches are deleted at the end, as the brief asks; their output is kept beside the pictures as
`judge-1to1.txt`, `judge-1to2.txt` and `judge-1to3.txt`.

**What differs from what the brief asks.** The 1:3 run needed an OpenStreetMap copy of its own: the example's copy covers
47.4869 to 47.6566 N and 12.8209 to 13.0716 E, the 1:2 map and its margin, and `NotCovering` refuses a 24.5 km map. The
two extracts cover it, so that folder has an `osm/` of its own with symlinks to the two `.osm.pbf` files and a copy
imported with `naves osm import` (469 192 nodes, 47 428 ways, 1 003 relations). The other sources cover the larger area:
the DEM tiles N47 E012 and E013, the WorldCover tile and both imagery rasters.

The machine was shared: a `DayZServer` and the Steam client were running while the 1:2 runs measured 15.2, 16.2 and
16.7 s. The same tool before this task measured 16.1 s (`Task 21a`); the placing itself is unchanged.

## 3. The figures

At 1:2 on the example:

| figure | value | goal | |
|---|---|---:|---|
| faults of the check | 0 | 0 | ok |
| outlines of two buildings on the same ground | 0 | 0 | ok |
| findings `building_check` | 0 | 0 | ok |
| farm groups: buildings standing | 1 248 of 1 440 = 87 % | | |
| single buildings: standing | 734 of 844 = 87 % | | |
| **farms and hamlets: buildings standing** | **1 982 of 2 284 = 87 %** | at least 80 % | **ok** |
| landmarks: chosen | 123 of 124 | | |
| **landmarks: standing** | **102 of 124 = 82 %** | at least 65 % | **ok** |
| **towns whose standing buildings cover 14 to 17 % of their ground** | **3 of 19 = 16 %** | at least 50 % | **misses** |
| villages the same (no goal) | 30 of 89 = 34 % | | |
| **main buildings within 25 m of a small street, a wall square to it within 10°** | **407 of 783 = 52 %** | at least 80 % | **misses** |
| **the same, not with the back to the street** | **739 of 783 = 94 %** | at least 90 % | **ok** |
| **seconds of `place`** | **15.2 s** (16.2 and 16.7 s in two other runs) | at most 20 s | **ok** |

The other findings of that build: `building_no_free_entrance` 487, `building_pad_at_limit` 2, `landmark_dropped` 22.
7 143 sites read, 3 813 chosen, 3 066 standing.

At 1:1 and 1:3 the brief demands no overlap, no fault and no finding; the other figures are printed only:

| figure | 1:1 | 1:3 |
|---|---|---|
| faults of the check | 0 | 0 |
| outlines of two buildings on the same ground | 0 | 0 |
| findings `building_check` | 0 | 0 |
| farms and hamlets: buildings standing | 434 of 455 = 95 % | 3 158 of 4 157 = 76 % |
| landmarks: standing | 37 of 38 = 97 % | 188 of 260 = 72 % |
| towns covered 14 to 17 % | 3 of 4 = 75 % | 2 of 30 = 7 % |
| villages the same | 19 of 29 = 66 % | 16 of 154 = 10 % |
| houses square to a small street | 433 of 565 = 77 % | 277 of 607 = 46 % |
| the same, not with the back | 562 of 565 = 99 % | 555 of 607 = 91 % |
| seconds of `place` | 3.7 s | 29.5 s |
| sites read / chosen / standing | 1 643 / 1 288 / 1 232 | 12 408 / 5 704 / 4 049 |

## 4. What misses, and why

### The towns' ground: 3 of 19

Every town is *planned* at 14.4 to 18.7 % — the choice works on that formula by construction. What *stands* covers 5.0
to 15.2 %: about half of what the choice keeps does not stand. Berchtesgaden 286 chosen and 122 standing (5.8 %),
Mitterbach 53 and 26 (6.1 %), Königssee 22 and 11 (5.0 %), the two Ramsau groups 28 and 18 and 17 and 9. The best are
Hanetz 15.1 %, a town of 71 buildings with 24 standing, and one unnamed group of 61 with 20 standing (15.2 %).

The split the tool prints for the villages and towns: 2 254 buildings left out for the density (that is the plan), then
224 dropped for the room and 70 for the ground; 324 buildings of the whole map stand only through the last resort across
a small road. Of what stands there: 398 beside a street, 40 in a yard, 76 outbuildings, 40 points of interest. They moved
by a median of 10.6 m, 90 % within 46 m; the largest is 127 m, more than the 60 m a building may go — the tool does not
say which building that is, and it is the one figure here whose cause is not yet found.

So the budget of 6.4 holds in the plan and is lost in the placing: a town that keeps a quarter of its buildings covers a
third of the ground it was meant to.

### Square to the street: 52 %

The split the tool prints:

| from the walls to the nearest small street | of how many | square |
|---|---:|---:|
| 0 to 5 m | 34 | 7 |
| 5 to 10 m | 350 | 186 |
| 10 to 15 m | 280 | 178 |
| 15 to 20 m | 68 | 17 |
| 20 to 25 m | 51 | 19 |

and against the street the plan's own foot names (the polyline of the stretch, at the place along it the foot lies at),
which is information and not the figure:

| | count |
|---|---:|
| square to both | 288 |
| square to the nearest small street only | 119 |
| square to the stretch of its foot only | 196 |
| off both | 180 |

Two causes, both real:

1. **The nearest small street is not always the house's own street.** 119 of the 783 are square to the nearest small
   street and not to the stretch their foot names: a corner house, a house in a second row, a house of a village high
   street is near another small street than the one it was placed beside. Under the brief's own words — the nearest
   point of the street as built — they count against the figure.
2. **Houses that stand away from their street.** 337 of the 407 misses are houses whose foot names a street, which the
   row should have made square, and 196 of the 783 are square to neither. Square to the stretch of its own foot the
   figure is 484 of 783, 62 %, still short of 80 %. A row puts its house square to the road at its foot; what is not
   square is what the rows did not place — the yard places, which keep the real direction of the building and may go 60 m
   from its wish, and the last resort. 82 of the 783 are yard houses; the rest of the gap comes from the houses that are
   off the nearest street and off their own stretch as well, and the tool does not tell them apart.

Which street a house is judged against — the nearest small street, or the one its foot names — is a question of the
design's wording and not of the code, so the tool prints both and neither was changed.

### The time at 1:3

`place` takes 29.5 s at 1:3 against 15.2 to 16.7 s at 1:2, on a map of the same 8 192 m with 1.7 times the buildings (12 408
sites against 7 143) and 1.5 times the ones that stand (4 049 against 3 066). The brief's 20 s is a figure of the example
at 1:2 and is met there; at 1:3 no figure is demanded and this one is printed only. The build of the map itself took
353 s at 1:3 against 114 s at 1:2.

## 5. What the pictures show

`/var/tmp/naves-towns.KJ3gVq`: `town-Berchtesgaden`, `town-Schönau-am-Königssee`, `town-Anzenbach--the-best-village-`
(14.3 % standing, the best of the villages with at least 20 chosen buildings) and `town-Wimbachbrücke--the-worst-village-`
(8.7 %), each as SVG and as PNG. 500 map metres a side, 1 600 pixels wide, north up, the scale of the map in the title.
The roads, water, rail and lots as built with their width; the houses filled by the part that placed them, with a tick
across every entrance; the buildings the choice left out as outlines in the colour of the reason; those it never took
light and thin.

**Bischofswiesen has no picture: it is not on the map.** Its place node lies at 47.647 N, 12.968 E, about 100 m outside
the northern edge of the 16.4 km example. The tool says so and writes the other four.

What is wrong in them, seen one by one:

- **Berchtesgaden.** The rows along the streets are sparse and in places empty — of 1 123 buildings read the choice kept
  286 and 122 stand, so the picture is dominated by the 556 thin outlines of what the density left out. A third of the
  square, the north-west, has no house at all; the buildings of the group are spread over more than the 500 m, and the
  middle of the group is not the middle of the town. Several houses stand at 20 to 40° to the street they are nearest to,
  and some stand well away from any street. The railway is the dashed line at the north-east, and at this size its dashes
  are easy to take for a drawn road.
- **Schönau am Königssee.** The best of the four: the row along the main street is closed, the water, the lots and the
  church square are readable, and the ticks of the doors sit outside the walls. Where two streets meet the row has a
  hole, and a second row stands 10 to 15 m behind the first in several places.
- **Anzenbach, the best village.** The houses are centred now, but the village is smaller than the square: the top half
  is empty. The main road through the picture has only a few houses beside it, and a group of houses stands in the
  meadow, 30 to 60 m from any street, at odd angles — yard places.
- **Wimbachbrücke, the worst village.** 7 houses beside a street and 28 in a yard: the rows are all but empty and the
  houses are scattered over the fields at 20 to 50 m from the road, most of them turned against it. This is the picture
  that shows what the two misses mean.

Nothing in the four was repaired: the drawing shows the placing as it is.

## 6. What is open

- **The towns' ground** is lost in the placing, not in the choice: where the 224 drops for the room and the 70 for the
  ground come from is the next question, and the last resort (324 buildings) is part of it.
- **Which street a house is judged against** is a decision of wording; the figure as written is 52 % and as "its own
  street" 62 %.
- **A move of 127 m** against a reach of 60 m is unexplained.
- The **`building_no_free_entrance` 487** findings of the same build are not part of design 8's figures, but they come
  from the same placing.
- `place` at 1:3 takes 29.5 s; nothing demands 20 s there.
