<!--
SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>

SPDX-License-Identifier: AGPL-3.0-or-later
-->

# The street net of a town, grown up from its main roads: a study, and what it says

Task 21e of `docs/superpowers/plans/2026-12-24-naves-buildings.md`, the idea of the maintainer of 2026-12-29: *"remove all
roads except for the main roads, place houses with distance, add roads again. or plan houses together with their roads,
ensuring that the roads are connected to the main roads"*. This note measures that idea the other way round from rule 6
of 6.6, which takes streets away from the full net. **Nothing here is a rule of the plan**: `crates/naves-core/src/
buildings/network/grown.rs` is called by nothing but `building-check street-net`, and no constant of the design was
changed. Every figure comes from `building-check street-net` and `building-check judge` on the Berchtesgaden example at
1:2, in `/var/tmp/naves-task16.94TJP2/project`, with the pictures in `/var/tmp/naves-towns.eIJzxg`.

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
