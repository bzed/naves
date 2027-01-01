<!--
SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>

SPDX-License-Identifier: AGPL-3.0-or-later
-->

# The street net of a town, grown up from its main roads: a study, and what it says

Task 21e of `docs/superpowers/plans/2026-12-24-naves-buildings.md`, the idea of the maintainer of 2026-12-29: *"remove all
roads except for the main roads, place houses with distance, add roads again. or plan houses together with their roads,
ensuring that the roads are connected to the main roads"*. This note measures that idea the other way round from rule 6
of 6.6, which takes streets away from the full net.

**Sections 1 to 5 are the study as it was** (commits `0777d2f0` and `8a740749`): its code, `grown.rs` and `building-check
street-net`, is gone, and two of its conclusions rested on a wrong measurement (section 6.1). **Section 6 is what was
built instead** in Task 21f. The figures of the study come from the Berchtesgaden example at 1:2, its pictures from
`/var/tmp/naves-towns.eIJzxg`.

## 1. What the study does

For every village and town, in six steps (`grown.rs`, whose module doc is the contract):

1. **The start net**: the roads no rule may touch (a way the user holds, a bridge, a tunnel, a roundabout, a main road),
   the roads at a level crossing, and the streets that lead through the place to somewhere else. Everything else is out
   — **the roads at a lot too**, which rule 6 of 6.6 may not take and which cost it 166 streets.
2. **The points of interest and the lots**: every landmark and every lot of the place is joined to the net by the
   cheapest way over the real streets that are out; a lot holds one street, not all of its roads.
3. **The streets, one after the other**: always the candidate — a real street stretch, or the cheapest chain of them from
   the net — that carries the most ground of unserved houses per metre, packed as a row of 6.7 packs them. A candidate
   that leaves less free ground to a street already in than design 6.1's 30 m is not taken, except within 30 m of the
   junction it hangs on, where every street stands close to the one it joins.
4. **A loop**, where the way along the net between two of its ends is a detour (4× their distance, at least 300 m): a
   real street closes it. Closed: 1, of 35 m.
5. **The paths**: only those that leave the place, those that are the only way between two parts of the net, and those
   that are a dead end to a point of interest; then the same limit as the streets.
6. **The houses**, by the choice of design 6.4 itself (`choose` + `settle`): all the houses of the place, those beside a
   street of the net with the side they stand on, and those whose street is out in the yard of their block.

The hard limit of the streets of a place is 1.25 times the street metres per hectare it has in reality, measured the way
`judge` measures the map's (metres within 40 map metres of a house, the same reach in reality where the metres are
real). It stops the growth; it does not bound the net, because the start net, the joins of the landmarks and the access
of the lots come before it — 49 of the 108 places end over their own limit, Berchtesgaden at 7698 m of 6607.

## 2. The figures

Whole map, 7143 buildings read, 1:2:

| | before (rule 6 of 6.6) | this study |
|---|---|---|
| streets of a town, metres per hectare (mean of 19, reality 146.9) | 359.5 | **160.0** |
| streets of a village, the same (mean of 89, reality 152.5) | 484.5 | **261.0** |
| buildings standing | 3062 | 3020 |
| of those chosen | 3813 | 3762 |
| faults, overlaps, findings | 0, 0, 0 | 0, 0, 0 |
| square to the nearest small street | 395 of 778 = 51 % | 314 of 714 = 44 % |
| not with the back to it | 94 % | 94 % |
| towns whose standing buildings cover 14 to 17 % of their ground | 3 of 19 | 3 of 19 |
| landmarks standing | 104 of 124 | 104 of 124 |
| farms and hamlets standing | 87 % | 87 % |
| seconds of `place` | 13.8 | 13.8 |

Berchtesgaden alone: streets 378.9 → 259.0 metres per hectare against reality's 166.0; 1123 houses read, **283 chosen,
113 standing** (before 286 and 122); 918 of its houses have a street of the net within the reach of one.

What ended the growth: no house 79 places, nothing to add 8, the street metres 21; the net reaches 46 landmarks and 131
lots.

## 3. What the pictures show

`/var/tmp/naves-towns.eIJzxg`, the same four places in the same style as Task 21c's, the legend in a band beside the map:
Berchtesgaden, Schönau am Königssee, the best village (Anzenbach) and the worst.

- **The streets are there and much emptier.** In Berchtesgaden the dark net is the main roads with the streets the
  houses needed; the pale lines are the 755 streets left out. It is a town one still recognises, and the density is
  within a tenth of reality's.
- **The houses are not of the net.** 222 of the 714 houses beside a small street stand "in a yard", against 40 before:
  they are houses whose own street was left out, and design 6.4 keeps them anyway, so they stand in the middle of a block
  or in the field, 20 to 40 m from the nearest street, facing nothing. In Schönau am Königssee 68 of 98 stand that way;
  in the best village 49 of 56. **That is the picture's real fault**, not the emptiness of the streets.
- **Quarters are lost whole.** Where a quarter hangs on one small street that brings few houses per metre, the street
  goes and the quarters' houses go with it as candidates of a density that is spent elsewhere: in Berchtesgaden 106
  chosen houses found no room and 548 were left out for the density.
- **The shortfall is small, the shape is not.** 113 houses stand in Berchtesgaden against the before's 122, and 3020
  against 3066 on the map: the count nearly holds, the town does not.

## 4. Why the houses cannot hold

Two rules of the design fight the idea, and neither may be changed by a study:

- **The choice is the place's, not the net's.** Design 6.4's budget is the density times the built-up ground of the
  place, so it keeps the same houses whatever the net is. Of Berchtesgaden's 283 chosen houses, only 113 can stand; the
  rest are dropped by the placing (density, no room), exactly as before. A net that serves fewer houses therefore cannot
  show *more* standing houses, only about as many.
- **A house beside no street still stands.** Rule 6.4 keeps it "in the yard of its block", and that is what makes the
  yards above. Restricted to the houses of the net — the study's first variant, kept in the record below — Berchtesgaden
  chose 144 and stood 95, every one of them on a street: a coherent town with a fifth fewer houses than before.

## 5. Recommendation

1. **Do not adopt the study as a rule.** Rule 6 of 6.6 stays what takes streets away: it reaches 4 % less street metres
   per hectare than the map has, keeps every house of a place in the choice, and its faults are the design's, not a
   fixture's. The study reaches reality's density in towns, and it pays for it with houses that have no street.
2. **If the idea is to be taken further, take step 6 with it.** The net and the choice must be one decision: a house
   whose street the study leaves out must not be chosen, or its street must come back. The first variant of this study
   (95 standing in Berchtesgaden, all on a street, 144 chosen) is the honest shape of that, and it is 27 houses short of
   the before in that one town.
3. **A lot is a road's ground, not a rule of a study** — the brief's own lesson holds: the roads at the lots were 15 779 m
   of the start net before the study was allowed to take them, by far the biggest protection of rule 6.

## 6. The result (Task 21f): streets and houses are one decision

`buildings/network/net.rs`, design 6.4 and 6.6 rule 6. What stays anyway stays; it is joined; farms and points of
interest get a connection each; then the street whose houses bring the most ground per metre comes in, again and again,
until the place has 1.15 times the street metres per hectare **of its own reality**. Only then are the houses chosen, and
only at streets that stay. Everything below is switched off and acts only at a scale under 1:1.

### 6.1 What was wrong in the study

- **The map it was measured on.** `judge` built the map with the building stage off, and the changes of the roads belong
  to that stage. So every house was placed on, and checked against, a map with **all** roads, and the pictures drew the
  lines of the data. Both are repaired: the map is built with the roads of the plan, and the roads are checked as built.
  On its own roads the study has 3126 buildings standing (not 3020) and Berchtesgaden 132 (not 113), and the state
  before it 3077 and 127 (not 3062 and 122).
- **Loose streets** were real. In the data 103 parts of the road network have no main road in them; the study left 177.
  370 stretches, 23.3 km, lay in 82 parts that had been joined to a main road before. An isolated piece that was kept
  counted as "the net", so a chain that reached it counted as connected, and the property test accepted the same.
- **Buildings on streets** were not. The one house stood on a track the clean-up had dropped, the other lay over a
  tunnel, which the picture drew like a street. No building is nearer than 1.2 m to the strip of a road as built.
- **Uneven places**: a house counted as served by *any* street within 40 m, so the growth ended for want of houses in 79
  places, and the main roads, 46 joins of landmarks and 131 lots came before the limit, so 49 places ended over it.

### 6.2 The figures

The example at 1:2, each state on a map with its own roads; metres per hectare as towns / villages / Berchtesgaden:

| | reality | before (21c) | the study (21e) | now |
|---|---|---|---|---|
| streets | 152.8 / 152.4 / 166.0 | 345.9 / 448.6 / 373.2 | 185.4 / 232.3 / 259.0 | **192.5 / 265.7 / 193.0** |
| paths | 108.2 / 76.8 / 195.6 | 224.8 / 214.1 / 404.5 | 195.3 / 211.8 / 334.7 | **135.3 / 106.6 / 247.9** |
| chosen / standing | | 3813 / 3077 | 3762 / 3126 | 3783 / **3189** |
| standing in towns / villages | | 560 / 533 | 588 / 543 | **711 / 474** |
| Berchtesgaden, standing | | 127 | 132 | **200** |
| points of interest standing, of 124 | | 103 | 103 | **108** |
| ordinary houses in a yard | | 83 | 508 | **0** |
| square to the street, goal 80 % | | 52 % | 46 % | **69 %** |
| towns with 14 to 17 % of their ground covered, of 19 | | 3 | 8 | **5** |
| villages the same, of 89 | | 31 | 32 | **20** |
| parts of the network as built without a main road | 103 | 103 | 173 | |
| streets of a place as built that no road leads to | | | | **0** |
| buildings over a road as built | | 0 | 0 | **0** |
| findings of the build for a door with no free way | | | | **0** (was 505 with the roads of the map counted as models of the user) |
| seconds of `place` | | 16.3 | 13.7 | 17.7 |

**The spread**, as times of the place's own reality: towns 1.16 at the median, 0.95 at 10 %, 1.59 at 90 %, over 1.25 in 7
of 19; villages 1.83, 0.93, 3.05, over in 61 of 89. What alone is too much there: in villages the roads that stay anyway
(36), the farms (12), the joining (11), the streets of the houses (2); in towns the farms (3), the points of interest (2),
the joining and the through roads (1 each).

### Another region and other scales

| | example 1:2 | second region 1:2 | example 1:3 | example 1:1.5 |
|---|---|---|---|---|
| buildings read / chosen / standing | 7143 / 3783 / 3186 | 33 864 / 12 938 / 11 733 | 12 408 / 5732 / 4360 | 4226 / 2761 / 2473 |
| streets of towns, m/ha (reality) | 192.0 (152.8) | 214.7 (185.2) | 234.4 (129.5) | 196.6 (175.2) |
| streets of villages, m/ha (reality) | 261.6 (152.4) | 289.0 (178.8) | 351.4 (106.3) | 244.0 (197.8) |
| towns: median, 10 %, 90 %, over 1.25 | 1.15, 0.98, 1.62, 7 of 19 | 1.14, 1.09, 1.26, 11 of 72 | 1.84, 1.12, 2.96, 25 of 30 | 1.10, 1.04, 1.15, 1 of 15 |
| villages: the same | 1.82, 0.93, 2.95, 60 of 89 | 1.45, 0.95, 2.86, 177 of 285 | 3.39, 1.24, 7.04, 138 of 154 | 1.13, 0.93, 1.98, 23 of 59 |
| over by the roads that stay anyway alone, towns + villages | 1 + 36 | 2 + 95 | 7 + 105 | 0 + 10 |
| no street for their houses, towns / villages | 5 / 59 | 9 / 197 | 23 / 147 | 2 / 33 |
| towns with 14 to 17 % covered | 5 of 19 | 24 of 72 | 4 of 30 | 7 of 15 |
| square to the street | 69 % | 74 % | 59 % | 72 % |
| points of interest standing | 87 % | 91 % | 83 % | 93 % |
| farms and hamlets standing | 88 % | 97 % | 79 % | 92 % |
| loose streets, buildings over a road, faults, overlaps | 0 | 0 | 0 | 0 |
| seconds of `place` | 16.4 | 17.1 | 26.4 | 10.7 |

The second region is the foreland at Traunstein, flat and dense; its pictures were first looked at when everything was built. The smaller the
scale, the more of a place its through roads take: at 1:3 three times their real share. 1:3 reads a larger part of the
country, so its figures are of other places.

**A third region, run in the review** and seen by nobody before: the dry south-east of Gran Canaria (16.4 km around Arinaga and
Ingenio, 1:2, 21 towns and 159 villages; towns on a grid, terraced houses wall to wall). Towns have 1.14 times the
streets of their reality at the median (1.07 to 1.22 between 10 % and 90 %, 2 of 21 over 1.25), villages 1.23 times
(over 1.25 in 75 of 159); 85 % of the farms and hamlets and 113 of 121 points of interest stand, 76 % of the houses are
square to their street, 8 of 21 towns cover 14 to 17 %, no fault, no overlap, no building over a road, `place` 11.1 s. It had one loose street:
the lane of a car park that the data join to a footway only. It stayed as the only street of its place although a road
runs through it, and is repaired.

### 6.3 What is still wrong

- **Villages with one through road.** At 1:2 a place has a quarter of the ground and half of the road, so a through road
  alone is twice its real share. The limit then leaves nothing: 59 of 89 villages and 5 of 19 towns get no street for
  their houses, and a quarter that hung on a side street goes with it. In the worst village about 40 houses on a slope
  are gone that way, and 4.5 % of the ground is covered. Another limit for such places, e.g. one street of houses beside
  the through road, is a decision and not a repair. Tried in the review: one street of at most half the metres of reality
  for every place that got none brings 8 more standing buildings in all villages together (472 to 480) and puts 9 more
  villages over 1.25 times reality (60 to 69 of 89), so the limit stays.
- **The ground decides more than the room.** Berchtesgaden is to cover 15.5 % and covers 9.2 %: slopes at 1:2 are as
  steep as in reality under houses of full size, and the reserve falls to the same slopes.
- **Square to the street 69 %.** Of the 198 that are not, 109 stand square to the street they belong to and nearer to
  another one (corners), 89 stand at a bend and are square to neither.
- **Paths** are 1.24 times reality in towns and 1.28 in villages: aisles of car parks and what the user may hold are not
  counted against the limit.

### 6.4 The constants

One constant shapes the result, the share of reality a place grows to. A quarter smaller or larger, plans only, on both regions and at the other scales:

| region | `GROWN_SHARE` | towns: m/ha / median × / over 1.25 | villages: the same | chosen | loose |
|---|---|---|---|---|---|
| example 1:2, 19 + 89 places | × 0.75 | 178.1 / 1.06 / 7 | 256.6 / 1.82 / 58 | 3785 | 0 |
| example 1:2, 19 + 89 places | × 1 | 192.0 / 1.15 / 7 | 261.6 / 1.82 / 60 | 3783 | 0 |
| example 1:2, 19 + 89 places | × 1.25 | 225.0 / 1.44 / 19 | 275.9 / 1.82 / 75 | 3822 | 0 |
| second region 1:2, 72 + 285 | × 0.75 | 180.1 / 0.99 / 10 | 281.5 / 1.44 / 171 | 12909 | 0 |
| second region 1:2, 72 + 285 | × 1 | 214.7 / 1.14 / 11 | 289.0 / 1.45 / 177 | 12938 | 0 |
| second region 1:2, 72 + 285 | × 1.25 | 264.3 / 1.41 / 71 | 309.6 / 1.55 / 235 | 12799 | 0 |
| example 1:3, 30 + 154 | × 0.75 | 230.8 / 1.84 / 24 | 350.3 / 3.39 / 138 | 5744 | 0 |
| example 1:3, 30 + 154 | × 1 | 234.4 / 1.84 / 25 | 351.4 / 3.39 / 138 | 5732 | 0 |
| example 1:3, 30 + 154 | × 1.25 | 242.7 / 1.96 / 30 | 356.0 / 3.39 / 143 | 5746 | 0 |
| example 1:1.5, 15 + 59 | × 0.75 | 174.4 / 0.98 / 1 | 235.5 / 1.10 / 23 | 2768 | 0 |
| example 1:1.5, 15 + 59 | × 1 | 196.6 / 1.10 / 1 | 244.0 / 1.13 / 23 | 2761 | 0 |
| example 1:1.5, 15 + 59 | × 1.25 | 239.2 / 1.37 / 13 | 271.4 / 1.36 / 38 | 2749 | 0 |

The other nine tried constants (`FAR_WORTH`, `ROW_M2`, `JUNCTION_M`, `SAVES_M2`, `SAVES_MAX`, `APART_M`, `CLOSE_SHARE`, `LOT_M2`,
`BEGIN_M`), each a quarter smaller and larger on all four: the street metres of the towns change by at most 0.9 %, those of the
villages by at most 0.7 %, the chosen houses by at most 0.6 %, and no street is loose. None of them is tuned to a place.
