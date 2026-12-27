<!--
SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
SPDX-License-Identifier: AGPL-3.0-or-later
-->

# Residential streets as small roads

Task 7 of the [buildings plan](../superpowers/plans/2026-12-24-naves-buildings.md): `residential`, `living_street` and `service` roads are
built from the 7 m `asf3` pieces instead of the 10 m `city` pieces. The rule is in the code and switched off (`SMALL_STREETS_ENABLED`).
The first sections are about the brown pieces, which were in the pictures. **They are the default** (maintainer, 2026-12-26: "stick to the
livonia/chernarus version, we can decide later"): the column "Brown" of the tables below is what the build lays with the switch on. The
[grey road](#the-grey-road) stays in the code as an option that is off; the choice is made later.
Checked on 2026-12-25 on a copy of the Berchtesgaden example (1:2, terrain size 2048), built twice with the real tools: once
without the rule, once with it. The same cameras photographed both maps in the game (local server, headless client). At 16 of the cameras the height of the drivable surface was read every
0.25 m over 30 m, in three lanes 1.2 m apart.

## Figures

These are the figures of the build in the pictures, before the later fixes; after them all findings with the rule are
6557.

| | Without | With |
|---|---|---|
| `city` roads | 71.4 km | 0 |
| `asf3` roads | 31.8 km | 103.3 km |
| junction pieces | 180 | 261 |
| crossings without a piece (overlays and joins) | 929 | 857 |
| parts of the network that are not connected | 101 | 101 |
| all findings | 7202 | 6541 |
| `road_misses_terrain` | 3451 | 2973 |
| `road_conflict` | 1374 | 1103 |
| not drivable | 2840 m | 2673 m |
| `road_gap` | 68 | **90** |
| `road_grade` | 24 | **29** |
| `overlay_end_shows` | 27 | **32** |
| `road_kink` | 9 | **12** |
| parallel roads removed | 95 runs, 4521 m | 71 runs, 4304 m |
| car parks and other lots whose surface changes | | 0 |

## What the game shows

**The surface changes more than the width.** `city` is grey asphalt with a white centre line and edge lines. `asf3` is cracked, dusty and
brown, without any line, and its edges fray into the ground. At eye level it looks like a worn country lane or a dirt track. With the rule
every residential street of the town looks like that. Between the streets there is more room.

| Site (map metres) | With the rule | What is seen |
|---|---|---|
| crossroads 6205, 7345 | better | the crossing is clean; before, the right arm was set off to the side and the lines did not meet |
| T 5040, 6892 | better | the bare corner beside the T is closed, and streets that ran into each other are separate |
| main road 4895, 6832, now 4886, 6855 | **worse** | the street makes a sharp bend, runs beside the main road and ends about half a street width beside the arm of the junction piece. At 4873, 6818, where three small streets meet, a patch of bare ground is left in the middle |
| town centre 6320, 7496 | same | same layout, more room between the streets |
| slope 6034, 5115 | same | follows the slope equally well; one thin open slit across the street, seen from above only; no step in height |
| parallel road 6329, 7342 | same | one street in both; it lies on the other line, below a higher bank. See the open points for the loop beside it |
| parallel road 2398, 6837 | better | the double bend where the road changed its width is gone |
| fork 5509, 5786 | better | holes between the overlaid roads are gone, but two streets run together at a narrow angle |
| fork 5630, 6773 | better | three clean junctions instead of roads laid over each other |
| bridge 2456, 6104 | **much worse** | **the deck ends 1.1 m above the main road**, so the bridge cannot be driven. Without the rule it meets the road within 2 cm. At the other end a bare wedge of ground lies between the street and the deck, without a step |
| overlay end 6133, 7050 | better | one short stub that leads nowhere, instead of three overlapping fragments |
| gap 6869, 7911 | better to drive, not to look at | the deck covers the reported 6.6 m, the bare strip in front of it and the step at the main road are gone. New: a hole beside the street under the left corner of the deck (0.24 m), and the brown arm of the junction piece lies as a patch across half of the main road |
| new gap of 2.1 m, 5174, 5900 | same | no open strip: the pieces overlap with notched edges, not noticed at eye level |
| new gap of 0.7 m, 5228, 5758 | slightly worse | a small wedge at the left edge, visible from close; the lane is closed, no step |
| car park 6230, 7074 | same | shows as soil in **both** maps, see below |
| roundabout 6190, 7019 | same | the ring does not change, only the streets that lead to it |

**Can a vehicle hit an edge?** Not at a gap between road pieces: the game reports that these pieces have no collision shape, so there is
only the step in height, and none of 6 cm or more was measured at the street end on the main road, at the two new gaps, at the slit or at the
three-street junction. Bridge decks are the exception:

| Deck | Without | With |
|---|---|---|
| 2456, 6104, at the main road | under 0.03 m | **1.1 m in all three lanes** |
| 2456, 6104, at the street | 0.02 m | none |
| 6869, 7911, at the main road | 0.3 to 0.4 m in two of three lanes | none |
| 6869, 7911, at the street | up to 0.03 m | 0.24 m in the outer lane, at the hole; none in the others |

Nothing was driven, and only these two decks were measured.

## Causes of the two defects

**Street end at the main road, 4886, 6855.** There is no `asf3` piece short enough to reach the port of the junction piece exactly. The
placement then tries to move the junction, and it accepted a move of 22 m after which the street arrives 60 degrees off the port. It
compares the number and the size of the gaps, not their angle. This can happen without the rule too: gaps more than 20 degrees off number
9 without and 11 with it.

**Bridge, 2456, 6104.** The game has a junction piece for a secondary road with an `asf3` side road and none with a `city` one, so only
with the rule a piece is placed 5 m from the end of the deck. The 2.2 m between its side port and the deck are too short for a road piece.
That leaves the wedge, and nothing ties the height of the junction to the deck: the main road takes the junction's height and the deck that
of the ground under its end. A build without that junction model has a step of 4 mm. A junction piece beside a deck end can do the same
without the rule.

## Every deck end of this map

The height of every deck end against the road that joins it, taken from the built terrain (not from the game), after the fixes:

| Deck ends | Without | With |
|---|---|---|
| counted | 61 | 59 |
| more than 0.15 m off | 26 | 24 |
| more than 0.3 m off | 15 | 13 |
| more than 0.5 m off | 14 | 12 |

The worst are there with and without the rule: 3.7 m at 8145, 7705, 3.5 m at 5121, 7924, 3.2 m at 6066, 6495 and 2.4 m at 6101, 6621. They
deserve a task of their own. The count samples up to 1.2 m from the middle of the road, so it misses corners such as the one at 6869, 7911.

## Open points

- **The look of `asf3`** is the main question for the decision, more than the gaps.
- **The deck 1.1 m above the road** at 2456, 6104 is not reported by any finding. The 1.1 m of `road_gap` there is how far the
  street misses in plan; that the step in height is also 1.1 m is chance.
- `road_gap` 68 -> 90. Of the four new or changed gaps in the pictures, two show bare ground to the player (main road, bridge) and two hardly
  show. The number of metres in the finding does not say which.
- Forks that keep both roads: 24 parallel runs (445 m) are now built. The two in the pictures look acceptable.
- Overlay ends 27 -> 32: the worst one looks better than before.
- Kinks 9 -> 12: the one in the pictures is at the bridge 2456, 6104.
- The loop street around the car park at 6356, 7329 (way 51582515) was cut off after its first 20 m in the pictured build. A
  road that ended under its own start got its end cap where it crosses itself. This is fixed; it was not checked in the game again.
- Way 229417072 at 5556, 5487 is still wrong with the rule and no finding says so: its pieces leave the street's line, run a circle up to
  30 m east of it and come back. The cause is under [streets that leave their line](#streets-that-leave-their-line).
- The car park at 6230, 7074 is `tarmac` in both reports, but it has 30 m² and gets no slot among the four materials of its terrain tile, so it
  is drawn as soil, as the manual says for small lots. The rule does not change that.

Maintainer, 2026-12-25: towns need paved-looking streets, asf3 looks like a dirt track there; the grey set asf3sakhal is tried next. The switch stays off.

## The grey road

The game has a second set of 7 m road pieces, `asf3sakhal_*` in `dz\structures_sakhal\roads\parts\` (archive
`sakhal/addons/structures_sakhal.pbo`, which Náves already reads for two bridges). It is an option for the
small streets, off by default. In this section and its tables up to "Grey only inside villages and towns" the small streets are grey everywhere
and tertiary and unclassified roads stay brown. Nothing in this section was seen in the game yet.

**The look is a property of its own.** `RoadLook` stands beside the family and says only which set of pieces a road is laid with. Width, fit,
rank, barriers and car parks do not change with it. It cuts a stretch, not a road that goes through: where a road goes on from grey to
brown, the pieces change at the piece boundary nearest to that point, without a gap or an overlay.

### The two sets, piece by piece

Read from the installed game (the ignored test `the_grey_road_of_the_installed_game_has_the_pieces_of_the_brown_one` prints it):

| Pieces | Brown and grey |
|---|---|
| straights 6, 12 and 25 | the same |
| arcs `0 2000`, `1 1000`, `7 100` | the same |
| arcs `10 100`, `10 75`, `10 50`, `10 25`, `15 75`, `22 50`, `30 25`, `60 10` | the same shape; the zero point lies up to 0.02 m further along |
| end cap `6konec` | the same size and ports, but another fade (below) |
| junction pieces | brown only: no junction piece of the game has a grey arm |

Both sets have 15 pieces, 7 m wide, with the same edge points, the drivable surface at height 0 and no collision shape. The surface under
the wheels is `asphalt_ext` on the grey road and `concrete_ext` on the brown one. Textures and materials of the grey pieces are all in the
Sakhal archive.

The brown cap ends visibly 1.96 m after its opaque edge, the grey one 3.89 m after it (measured on its texture as for the other caps), so
the grey one is placed by its own line. The grey surface (Lab lightness 49) is **much lighter than the main roads** (31) and the brown
road (33). A grey street therefore ends at the edge of a road of another colour and runs deep only under another grey one.

A grey set that lacks a piece is laid with the ones it has, never with a brown one. Without the archive the streets are brown and the
build warns once.

### Junctions: two variants

- **A** (`StreetPieces::Grey`): a crossing with a grey arm gets no junction piece; the lesser road ends on the other with its cap.
- **B** (`StreetPieces::GreyBrownSideArms`): a primary or secondary road keeps its junction piece with the short brown
  side arm (`kr_t_asf1_asf3`, `kr_t_asf2_asf3`, `kr_x_asf1_asf3`, `kr_x_asf2_asf3`). All other crossings as in A.

### Figures

The same project as above, `building-check streets`. "Brown" is the state after the fixes.

| | Without | Brown | Grey A | Grey B |
|---|---|---|---|---|
| junction pieces | 180 | 261 | 20 | 81 |
| crossings overlaid | 873 | 813 | **1054** | **993** |
| joins without a piece | 56 | 44 | 44 | 44 |
| end caps | 1841 | 1794 | 2054 | 1986 |
| parts of the network that are not connected | 101 | 101 | 101 | 101 |
| all findings | 7202 | 6557 | 6040 | 6132 |
| `road_gap` | 68 | 90 | 18 | 32 |
| `overlay_end_shows` | 27 | 32 | 13 | 19 |
| `overlay_end_above` | 58 | 44 | 33 | 37 |
| `junction_angle_overlaid` | 270 | 362 | 53 | 90 |
| `road_misses_terrain` | 3451 | 2985 | 2885 | 2919 |
| `road_conflict` | 1374 | 1105 | 1105 | 1099 |
| `road_grade` | 24 | 29 | 29 | 30 |
| `road_kink` | 9 | 12 | 10 | 10 |
| `road_in_water` | 7 | 7 | **8** | 7 |
| `corridor_earthwork_large` | 11 | 9 | **10** | **10** |
| not drivable | 2840 m | 2687 m | 2787 m | 2740 m |
| deck ends counted | 61 | 59 | 60 | 60 |
| more than 0.15 m off | 26 | 24 | 24 | 25 |
| more than 0.3 m off | 15 | 13 | **14** | 12 |
| more than 0.5 m off | 14 | 12 | 12 | 12 |
| lots whose surface changes | | 0 | 0 | 0 |

`junction_angle_overlaid` falls by definition: it counts crossings where a piece exists and does not fit, and a grey crossing has none.

Bold numbers are more than 5 % above the brown variant:

- **Overlays**: the 241 junction pieces of A and the 180 of B that are gone. That is what the variants are.
- **`corridor_earthwork_large`**: one road beside a railway at 5594, 7166, cut 6.0 m deep where 6.0 m is the limit. It sits on the limit.
- **`road_in_water`**, A only: the short bridge at 6838, 7677. The road over its end is overlaid instead of joined with a piece, the road
  stops 2.9 m before the deck, and the end stands in the water.
- **Deck ends**: 5550, 5276 is new, 1.5 m in both variants and 0.01 m in brown. The road after the deck is laid with one 13 m arc there
  instead of four short ones, and that piece misses the terrain by 1.8 m. The terrain step (`core_vertices` in `conform.rs`) leaves every
  terrain point behind the port of a deck alone for the first piece after it, so that no ground rises under the span. The point 1.6 m
  behind this port (5552, 5276) then stays at the old 295.7 m beside a road at 299.7 m. In brown the first piece is 3.1 m long and the
  pieces after it reach that point. With the exception taken out for a test the step is 0.04 m. This can happen at any deck that a long
  piece follows, whatever its colour; the repair belongs to the bridge task and is not made here.

The two defects of the first game run: the street end at 4886, 6855 has no finding in A and is as before in B. The deck at 2456, 6104 is
0.08 m off in A and still 1.0 m in B, because B keeps the junction piece that causes it. The way 229417072 at 5556, 5487 follows its line
in both.

### Grey only inside villages and towns

2026-12-26, task 10a of the buildings plan. This is how the option works now; the default is brown. The colour comes from the buildings (`grey_roads` in
`crates/naves-core/src/buildings/network.rs`), not from the tags: every 7 m road inside a village or town is grey, also tertiary and
unclassified ones, and small streets outside are brown. "Everywhere" is the state of the table above. "First" is the rule with gaps
up to 150 m, "now" the one with gaps up to 200 m, without short remains and with splits that change no line (all below). The same project,
not seen in the game.

| | Brown | A everywhere | A first | A now | B everywhere | B first | B now |
|---|---|---|---|---|---|---|---|
| grey 7 m pieces | 0 | 7356 | 4929 | 5064 | 7303 | 4907 | 5038 |
| brown 7 m pieces | 10735 | 2933 | 5821 | 5688 | 2937 | 5837 | 5700 |
| junction pieces | 261 | 20 | 91 | 88 | 81 | 129 | 129 |
| crossings overlaid | 813 | 1054 | 983 | 986 | 993 | 945 | 945 |
| all findings | 6557 | 6040 | 6176 | 6171 | 6132 | 6239 | 6242 |
| `road_gap` | 90 | 18 | 27 | 26 | 32 | 39 | 39 |
| pieces more than 8 m off their line | 266 | 204 | 215 | 214 | 232 | 234 | 237 |
| line without a road, km | 13.4 | 14.0 | 12.9 | 12.8 | 15.0 | 13.3 | 13.3 |
| not drivable, m | 2687 | 2787 | 2862 | 2810 | 2740 | 2916 | 2923 |

The colours, before the clean-up:

| | First | Now |
|---|---|---|
| grey, km | 47.0 | 48.2 |
| brown, km | 61.4 | 60.2 |
| splits | 80 | 59 |
| changes along a road | 144 | 114 |
| of them within 100 m of another one, on any road | 76 | 47 |
| parts between two changes | 50 | 42 |
| of them under 100 m | 14 | 8 |
| roads that meet only the other colour | 24 | 22 |

**Short remains.** A brown rest under 50 m between a grey part and the end of the road becomes grey, also on a road that is brown
elsewhere: 17 places. It stays where the road goes on brown: 11 places. That distinction decides only whether the colour changes
at the edge of the village or up to 49 m further on at the next stretch, so on this map it is worth little. A whole road under 50
m that joins only the other colour takes it: 13 places, 11 of them grey now.

What still looks odd: short grey parts between brown at 2184, 6581 (56 m, way 23554971), 7045, 8015 (56 m, 51747044) and 6559, 6870
(68 m, 144585825); brown last bits at 5784, 5786 (14 m, 28885464), 2456, 6104 (13 m, 23480359) and 5820, 5792 (18 m, 23458026). The
last bits are short stretches of their own, and a road of their own colour joins them.

**A split changes no line.** The first version moved roads. Two causes, both repaired:

- The clean-up takes out a point of a line closer than 0.5 m to the end of a stretch. A split so near to a bend took the bend away. The
  line moved by 0.16 m at most, but the fit is so sensitive that 2.4 km of road around 2231, 6682 were laid with other pieces. The split is now put on the bend.
- The corridor step solves the lines of all roads together and samples them by the stretch. A split near a railway moved roads by up to 4.8 m
  (4751, 7609 and 6888, 7747), and by a few millimetres far away from any split. It now gets the road in one piece (`one_piece`), and the colours are put back after
  it (`in_colours`).

The proof is a build with all the splits and no colour: all 23238 pieces lie where they lie without a split. Before the repair such a build
had one place that was undrivable for longer, 3748, 4754 (26 m, then 45 m), 1.4 km from the nearest split.

**The longer length that cannot be driven** against "everywhere" is the sum of 28 places that are longer (A 506 m, B 534 m) and 27 or 21
that are shorter (A 483 m, B 349 m). No split makes any of them. At 25 of the 28 places the all-brown build cannot be driven either. The pieces of both colours have the same shape, so a row of pieces differs only by a junction piece or
an end cap on the same road:

| Place | Everywhere | Now | All brown | What differs on the road |
|---|---|---|---|---|
| 4264, 5880 | 77 m | 151 m | 151 m | T piece `kr_t_asf3_mud`, 99 m away |
| 5500, 4979 | 0 | 64 m | 64 m | brown end cap, 117 m away |
| 6766, 7814 | 0 | 47 m | 0 | end cap, 56 m away |
| 6738, 7788 (B; A 12 m) | 0 | 38 m | 0 | end cap, 18 m away |
| 2601, 7194 | 0 | 34 m | 34 m | end cap at 23 m, T piece `kr_t_asf3_asf3` at 473 m |
| 2412, 6201 | 10 m | 34 m | 24 m | end cap, 136 m away |
| 7191, 7635 | 0 | 20 m | 20 m | end cap, 207 m away |
| 6152, 6967 | 0 | 20 m | 9 m | nothing on this road |
| 6066, 6492 | 28 m | 47 m | 47 m | end cap within 3 m |
| 2248, 6701 | 0 | 19 m | 19 m | end cap at 147 m, T piece at 340 m |
| 6917, 5296 | 13 m | 31 m | 31 m | end cap at 65 m, T piece at 957 m |
| 4169, 6698 | 0 | 17 m | 0 | end cap within 1 m |

The other 16 are longer by 13 m or less each. The brown and the grey cap are placed by different lines, so a road that ends with the other cap has its pieces
shifted. That these are the causes is read from what differs on the road; no place was built with only that one changed.

Later a tertiary road that is a small street on one side only got its full rank at islands and square joins. This is one more squared
join in the three variants with the rule, and it moves the findings little: 6552 instead of 6557 for brown, one more in A and in B. The
tables are from before it, except the next two.

### Streets that leave their line

The table above does not see a street that ends where it should and takes another way there. `building-check streets` now measures it
for all variants (`naves_core::roadline`): how far each straight and arc lies from the cleaned line of its road (the furthest of its two
ends and its middle), and the metres of line with no road within half that road's width. No finding is made of it. An arc is measured
at its own middle and covers the line along its curve, not along its chord, and the line of a piece
goes on along the through road as far as the piece is long.

| | Without | Brown | Grey A | Grey B |
|---|---|---|---|---|
| straights and arcs | 22612 | 23051 | 22213 | 22392 |
| more than 4 m off their line | 1089 | 1160 | 1126 | **1222** |
| more than 8 m off their line | 204 | 268 | 208 | 235 |
| stretches with a piece more than 4 m off | 260 | 287 | 253 | 274 |
| line without a road | 11.1 km | 12.7 km | 13.2 km | **14.3 km** |
| of it in parts over 10 m | 9.7 km | 10.9 km | 11.6 km | **12.7 km** |

So the map has such streets without the rule too, and **the grey variants leave more line bare than brown does** (4 % in A, 13 % in B).
Part of the difference between "without" and the other three is the width: half a street is 5 m for `city` and 3.5 m for the 7 m road, so
the same deviation counts as bare sooner. The difference between brown and grey is no matter of width. In B 650 m of it are the road
23480297, which lies 5 m beside its line; the rest was not looked at road by road. A line that another road covers is not bare.

The worst places, metres off the line:

| Place | Way | Without | Brown | A | B |
|---|---|---|---|---|---|
| 5706, 5118 | 70599770 | 8 | 4 | **34** | **34** |
| 7208, 5660 | 144555821 | 3 | 4 | **21** | **21** |
| 4885, 6027 | 331370107 | 1 | 1 | **14** | **14** |
| 6037, 5909 | 268502758 | 1 | 5 | 1 | **19** |
| 6133, 6224 | 706632659 | 4 | 6 | 2 | **18** |
| 5581, 5466 | 229417072 | 2 | **32** | 2 | 2 |
| 4879, 6852 | 52168715 | 2 | **26** | 1 | **26** |
| 7381, 6165 | 113546394 | 22 | 22 | 22 | 22 |
| 5353, 6203 | 164359662 | 20 | 2 | 3 | 3 |
| 6471, 6462 | 156115206 | 14 | 9 | 13 | 13 |

At 5706, 5118 the street runs up to 34 m south, over a car park and another street,
and about 100 m of its own line have no road. The road 113546394 is another case: only 7 of its pieces are laid and 525 m of it are missing
in every variant; `road_gap` reports it (109 m short).

**Cause**, the same for 70599770 and 229417072. It is a weakness of the fit, not of the grey pieces. The search finds up to 300 rows of
pieces along the line. Each is then closed onto the place where the road has to end, by making its straight runs longer or shorter
(`close` in `roadfit.rs`), which moves everything between two runs sideways. The best is chosen by the gap, 0.2 per degree of heading
error, and a thousandth of the search cost per metre (`Closing::close_one`). That cost is from before the closing and counts next to
nothing, and nobody looks at how far the closed row lies from the line:

| Way | Row | Ends off by | Heading error | Off the line | Score |
|---|---|---|---|---|---|
| 70599770 | chosen | 0 m | 0.8° | 33.5 m (9 m before the closing) | 0.17 |
| | the cheapest | 0 m | 2.3° | 5.2 m | 0.47 |
| 229417072, brown | chosen | 0 m | 2.0° | 31.7 m (22 m before the closing) | 0.67 |
| | the cheapest | 2.4 m | 7.0° | 3.7 m | 3.83 |

So 1.5° of heading outweigh 28 m of detour. Which streets are hit depends on where their ends lie, which is why other ones are hit in
each variant. The search for the depth of an end cap does not notice either: it judges the end only.

**What a repair would take.** The score has to count how far the closed row lies from the line. A trial (not in the code) added 0.2 per
metre beyond 4 m:

| | Without | Brown | Grey A | Grey B |
|---|---|---|---|---|
| more than 8 m off their line, now → trial | 201 → 155 | 266 → 173 | 204 → 143 | 232 → 155 |
| line without a road, km | 11.7 → 10.3 | 13.4 → 12.3 | 14.0 → 12.3 | 15.0 → 12.8 |
| `road_gap` | 68 → 68 | 90 → 91 | 18 → 18 | 32 → 32 |
| all findings | 7202 → 7173 | 6557 → 6573 | 6040 → 6040 | 6132 → 6129 |
| build time, s | 115 → 182 | 108 → 173 | 140 → 221 | 132 → 197 |

Way 70599770 stays within 4.5 m of its line then, and the first five places of the table above are within 6.2 m in A and B. Way 229417072
follows its line and gets a `road_gap` of 1.2 m instead: it cannot do both. The trial leaves 4879, 6852 (way 52168715) and 7381, 6165
(way 113546394) as they are. The times were taken with half the processor share, so they say
nothing about the cost. The trial was measured before arcs and short stretches were taken as described above, which
moves the counts by up to 4 pieces over 8 m and takes 0.6 to 0.8 km off the line without a road; it was not
repeated. It changes the roads of every map, also with the rule off, needs a new `FIT_EPOCH` (all kept fits are made again)
and a weight that is chosen on more than this map. It is therefore a task of its own.

### The repair (2026-12-26)

The causes and the search for them are in a study of the same day (branch `road-line-study`, not on `main`). Changed for
roads only, rails as before, `FIT_EPOCH` 4:

- The score of a closed row counts 0.2 per metre that the row lies more than 4 m from its line, and the same for how far
  the line lies from the row (line that is left out).
- The heading is pulled to the end's over the last 10 m (not 30 m), except to the deck of a bridge
  (`FitRules::road_to_deck`). A row with the short pull that does not meet its fixed end (0.5 m, 1 degree) is searched
  once more with 30 m, and the better of the two is taken. This is for junction ports and other fixed ends (decks use
  30 m directly): without it a fixed end that points 22 degrees off its road was left turned by 8 degrees.
- A row that has to end in a port may get 3 times (not 1.5 times) a piece's length along the line with one piece, and a
  piece that gets further than 1.3 of its length and 2 m pays in the search for the line it passes over (squared distance
  beyond 4 m, sampled every 4 m).

The example map, small streets off, one build each, **without water** (measured before water was switched on in every
build; the figures with water follow below):

| | before | after |
|---|---|---|
| pieces more than 4 / 8 m off their line | 1089 / 204 | 742 / 131 |
| line without a road, km | 11.1 | 7.7 |
| line more than 15 m from any road, km | 2.77 | 2.07 |
| places more than 15 m from any road, new / gone | | 2 / 13 |
| `road_gap` / all findings | 68 / 7202 | 59 / 7235 |
| `road_misses_terrain` | 3451 | 3500 |
| not drivable, m | 2840 | 2806 |
| junction pieces / overlays | 180 / 873 | 180 / 873 |
| `overlay_end_above` | 58 | 63 |
| steps over 0.5 m at deck ends | 14 | 14 |
| CPU time of the build | 3:50 | 4:37 to 5:05 |

Rail findings and rail fits are unchanged. No game check was made.

**What the choices are for.** The wide window without a price on passed line lets a row skip a hairpin, which the
distance of the pieces from the line does not see: 29 places were newly more than 15 m from any road. The wide window
for every row, with the price, gave 692 / 103 pieces off, but a row with a free end was finished as soon as it passed
near the end of its line: a road that turns back just before its end lost the bend (7722, 7354), and of 300 made-up
free ends that turn back 48 left more than 12 m of line out, against 8 with the window at 1.5. With the 10 m pull at
decks, two approaches got a worse step at the deck end, 2.1 m at 8139, 7695 and 1.4 m at 1285, 6242: the row ended in one
long straight piece that did not follow the ground. The fit knows no heights, so the placing says where a row ends at
a deck.

**What is still worse without water.** `road_misses_terrain` (3451 to 3500), `road_not_drivable` (127 to 129, though fewer
metres), `overlay_end_above` (58 to 63), `overlay_end_shows` (27 to 28), `road_in_water` (7 to 8) and all findings
together (7202 to 7235) are higher than before, the CPU time is longer, and the tip of a hairpin is still cut at some
places (3153, 7633).

#### With water (2026-12-27)

The same map and settings with water, `main` (f55c5d46) against the repair, two builds each. The two builds of a side
gave the same figures, times apart.

| | `main` | repair |
|---|---|---|
| pieces more than 4 / 8 m off their line | 1130 / 218 | 766 / 157 |
| stretches with a piece more than 4 m off | 275 | 201 |
| line without a road, m | 11296 | 7973 |
| line more than 15 m from any road, m | 4015 | 3417 |
| such places (new 2, gone 14) | 68 | 56 |
| `road_gap` | 72 | 61 |
| all findings | 8013 | 8013 |
| not drivable, m | 2758 | 2855 |
| paths too steep, m | 3990 | 4022 |
| `road_not_drivable` | 119 | 127 |
| `road_misses_terrain` | 3730 | 3737 |
| `road_conflict` | 1345 | 1333 |
| `road_grade` / `road_kink` | 26 / 11 | 21 / 12 |
| `road_in_water` / `road_rail_conflict` | 7 / 20 | 8 / 19 |
| `overlay_end_above` / `overlay_end_shows` | 48 / 24 | 54 / 26 |
| `path_too_steep` | 189 | 191 |
| `earthworks_capped` | 80 | 74 |
| `corridor_earthwork_large` / `corridor_exception` | 63 / 144 | 66 / 143 |
| junction pieces / overlays / joins | 171 / 886 / 57 | 172 / 885 / 57 |
| deck ends counted 64, more than 0.15 / 0.3 / 0.5 m off | 19 / 10 / 8 | 20 / 11 / 7 |
| `bridge_buried` / `bridge_end_hole` | 6 / 2 | 8 / 4 |
| `river_closed` / `road_water_conflict` | 28 / 159 | 28 / 159 |
| `water_corner` / `water_clearance` | 48 / 24 | 49 / 25 |
| `water_leak` / `water_step` | 11 / 22 | 14 / 19 |
| wall time | 6:19 and 6:49 | 6:15 and 7:00 |
| CPU time (user) | 9:59 and 10:41 | 10:08 and 11:08 |

The other bridge and water findings are the same. The times were taken at a load of 17 to 30 from other work, their
ranges overlap.

The water is not fitted by the road fit, so its rules did not change. Some water objects differ (11781 against 11767):
each group of them has a changed road piece within 25 m, from where the channel and its pieces go on differently.

**Worst new places with water:**

1. 7260, 6271 to 7350, 6232: the track 113546394 misses the ground by up to 8.1 m and is not drivable (68 % over 48 m,
   158 % across). `main` laid it as a straight line across its hairpins, far from them, and it ended 109 m short of its
   end. It now follows them up the slope.
2. 5875, 7139: an end cap lies 1.02 m above the road it ends under.
3. 6761, 8098: the water of a small stream ends 1.02 m in the air at a culvert (`water_leak`).
4. 6323, 5732: a `road_gap` grows from 0.8 to 2.4 m.
5. 6175, 5903: the road 229724906 stands in water.

**What is still worse with water.** `road_not_drivable`, not drivable and too steep metres, `road_misses_terrain`,
`overlay_end_above` and `overlay_end_shows`, `road_in_water`, `road_kink`, `bridge_buried`, `bridge_end_hole`,
`water_corner`, `water_clearance`, `water_leak` and `corridor_earthwork_large`, and deck ends more than 0.15 and 0.3 m
off, as in the table.
