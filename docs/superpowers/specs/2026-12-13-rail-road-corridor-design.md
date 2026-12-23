<!--
SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>

SPDX-License-Identifier: AGPL-3.0-or-later
-->

# Náves: room for roads, railways and water side by side (the corridor step)

Date: 2026-12-13, changed 2026-12-14 with the maintainer's answers (section 12). Status: design, waiting for the
maintainer's approval. Decisions marked **(maintainer)** are the maintainer's, **[my call]** marks the assistant's, to
be checked.

It builds on `2026-11-28-rail-and-water-design.md` (railways 5.2, 5.3; water 5.4 to 5.7), the railway results
(`docs/research/2026-12-12-railways-results.md`, rulings R1 to R65 of the railway work) and the water plan
(`docs/superpowers/plans/2026-12-05-naves-water.md`, not started). Where this document and those disagree, this one
wins. It withdraws ruling R39's "the roads never move" and replaces the push of rulings R46, R51, R53, R59 and R61 (the
measuring of R51 and R61 stays). All figures are the Berchtesgaden example at `terrain_size` 2048 (scale 1:2 horizontal
and height), run `b12d9`, joints solve, rail stage on.

Names: "corridor" here is the strip of land that a road, a railway and a waterway share where they run side by side.
It is not `gridsolve::corridor` (the height band around a road in the grid solve) and not `smooth::CORRIDOR_M`.

## 1. Why

At 1:2 the land is halved and everything built on it keeps its size (rail and water design, section 3). A real valley
floor of 40 m is 20 m on the map; a 6 m road, a single track and a small stream need 21.7 m on level ground (section
4.2). OpenStreetMap draws the three lines where they are in reality, so on the map they lie on top of each other.

The railway work tried to solve this by moving only the railway, and only where that broke nothing:

| | before the move | after |
|---|---|---|
| track short of its 6 m to a road | 1642 m in 41 runs | 1606 m in 42 runs |
| `road_rail_conflict` | | 53 |
| `rail_piece_on_road` | | 14 (24 pieces, 369 m of main line 1343869452 kept on roads 73987756 and 46911144) |
| furthest move | | 7.75 m |

Why so little: a railway is the stiffest thing on the map. Its tightest arc is 115 m, its straights close to the
millimetre, and a stretch ends in a join to the next one. A local push bends it where the pieces cannot follow, so
the fit gets a gap or a kink, and ruling R53 then drops the push. The main line and the station loops were not moved
at all. The road beside it, which bends at 12 m radius and is fitted with overlapping pieces, was not allowed to move.

**Decisions of 2026-12-13 (maintainer):**

1. **Roads can move** sideways to make room, with earthwork.
2. **Railways are switched on** (`RAIL_ENABLED = true`) so that the problems show in builds.
3. **Water is part of it.** Rivers, streams, canals and ditches take part in the same step. Water can move too: a
   stream or river may be moved sideways like a road. Its channel is always cut into the terrain, with banks; it is
   never draped on the ground. Who gives way is decided on merit.

## 2. Goals, non-goals, anti-goals

**Goals**
- A railway keeps its clearance to the roads beside it almost everywhere (section 9 has the numbers), and no track
  piece lies on a road outside a level crossing.
- A channel (the bed of a river, stream or ditch with its banks) has its room beside roads and railways.
- The room is made by moving lines sideways before anything is fitted, and by earthwork between them.
- Moved roads keep every connection: junctions, level crossings, bridges, overlays, culverts. Roads stay drivable.
- One model and one step for the three kinds. Railways and roads use it first, water when its stage exists.

**Non-goals**
- Building the water stage (flow network, levels, beds, pieces): that is the water plan. This design fixes what the
  water plan gets from the corridor step and what it must hand to it (section 8).
- Yard track spacing at 1:2 (ruling R32, no turnouts): its own item.
- Retaining walls, tunnels, new bridges to stack lines above each other.
- A project setting. `naves:keep=yes` on a way already keeps a road where it is drawn.

**Anti-goals**
- A move that changes which side of a railway or stream a road is on, or adds or removes a crossing.
- A road that is moved and then cannot be driven, or a junction that loses an arm.
- A railway with a new gap or kink because it was moved.
- A build that differs where nothing runs side by side.

## 3. Constraints

- `AGENTS.md` in full. Sizes are map metres at game size and are not scaled; positions are.
- Builds are reproducible: the solve is the `clarabel` interior point solver through `naves_core::qp` (one thread,
  fixed iteration limit), as the road smoothing uses it.
- The rail limits and fit rules of the railway work stay (grade 4 %, exact closure, tolerance 1 m, rulings R18 to R38,
  R62 to R65).
- The terrain grid is 4 m. A slope narrower than a cell cannot be shaped exactly.

## 4. The corridor model

### 4.1 Members

Everything that takes part is a **member**: a line with a kind, a cross-section and rules for moving.

| | road | rail | water |
|---|---|---|---|
| line | the stretch of the road graph after clean-up, planning and smoothing | the stretch of `Rails` as the plain fit chose it (with widened curves, R18) | the reach of the flow network (until the water stage exists: the `WaterLine`) |
| half width | half the family's width | half the bed: 2.5 m, double track 4.75 m; on a platform's side its far edge plus 0.5 m over the platform's length (R43, R54) | half the channel's top width (4.3) |
| flat strip beside it (`margin`) | 1.5 m verge | 2.0 m ditch and shoulder | 1.0 m bank berm |
| slope it sets towards a neighbour | the neighbour's | cut 1:1.5, fill 1:2 | bank 1:1.5 river, 1:1 stream and creek |
| tightest bend after a move | the family's tightest arc | the set's tightest arc (115 m standard) | 2 × top width |
| furthest move | 20 m | 8 m | stream and creek 10 m, river 6 m |
| weight (4.4) | width / 6 | 16 | river 8, stream 2, creek 1 |

All values **[my call]** except the road's 20 m **(maintainer)**, tuned on the example (plan Task 16); 8 m is today's `MAX_PUSH_M`, on which the reach for the
points of a moved line depends (`railgraph::MOVED_REACH_M`).

### 4.2 The room two members need

The least distance between the centre lines of two members `a` and `b` that run side by side, on level ground:

```
room(a, b) = half(a) + margin(a) + margin(b) + half(b)
```

Rail and road: 2.5 + 2.0 + 1.5 = **6.0 m** from the track's centre to the road's edge. That is today's
`RAIL_ROAD_CLEARANCE_M`; it is not changed, so the numbers of section 1 stay comparable.

Where the two stand at different heights, the ground between them is one slope, and the room grows by the width of
that slope: `|z(a) − z(b)| / slope`, capped at **6 m** **[my call]**. Beyond the cap, the heights are brought together
instead (section 6): room is made sideways where that is cheap and by earthwork where it is not.

### 4.3 The channel

A waterway's cross-section is a **channel**: a level bed `bed` wide, `depth` below the bank, banks at `slope`. Its top
width is `bed + 2 × depth / slope`. From the classes of the rail and water design, 5.4:

| class | bed | depth | bank | top width | centre to a road's edge | centre to a track's centre |
|---|---|---|---|---|---|---|
| river | 15 m (or its `width`, or its area) | 2.0 m | 1:1.5 | 21.0 m | 13.0 m | 16.0 m |
| stream | 3 m (or `width`) | 0.6 m | 1:1 | 4.2 m | 4.6 m | 7.6 m |
| creek, ditch, drain | 1.5 m | 0.4 m | 1:1 | 2.3 m | 3.65 m | 6.65 m |

A 6 m road, a single track and a stream side by side, on level ground, from the road's outer edge to the stream's far
bank: 6 + 1.5 + 2.0 + 5.0 + 2.0 + 1.0 + 4.2 = **21.7 m**. With a river instead: 38.5 m. That is the room a stream
needs at 1:2: the same as at 1:1, in a valley half as wide.

The channel is not scaled across (it is game size, as beds and roads are). A stream narrower than the 4 m grid is a V
of one cell (rail and water design 5.4); its room in the corridor is still the table's, because the water pieces and
the banks need it.

**A lake, a pond and a river that has an area in OpenStreetMap do not move** **(maintainer)**; only waterways drawn
as a line do: their outline is their
footprint. They are obstacles with the river's or the berm's margin, not members with a line that bends.

### 4.4 Who gives way

Decided on merit, by what a move costs:

- **Rail has priority.** It is the stiffest (tightest arc 115 m, exact fit, grade change 0.5 % per piece), and every
  move of it risks a gap. It moves last and only as a whole (5.3).
- **Road and water share the move by cost.** A road bends easily and follows the ground. A channel has to be dug
  wherever it goes, and it has to keep falling: moved up a valley side, its cut gets as deep as the ground rises.
  So on a flat valley floor a ditch and a road move about equally, a stream half as far as the road, a river an eighth;
  on a slope the one that would climb stays and the other moves.

The cost of moving sample `i` of member `m` sideways by `o`:

```
weight(m) × o²  +  EARTH(m) × width(m) × (g_i × o)²
```

`g_i` is the slope of the ground across the line at the sample, so `g_i × o` is how far the ground rises or falls
under the moved line: the depth of the cut or fill the move costs. It is the larger of the two one-sided slopes 4 m
out along the normal on each side, not the central difference: that one sees no slope at the foot of a hill, and a road
standing there would be pushed into it.

`EARTH(m)` is the weight of the earthwork, and it depends on the kind: **20 for water**, whose channel has to be dug
wherever it goes and has to keep falling, and **1 for roads, rails and extras**, whose profile follows the ground. So a
channel that would climb stays and the road beside it moves, while a road on a side slope still weighs little more than
its own weight — the term is left in for the road so that it is not pushed up a rock face when the other member is on the
flat. A rock face is ground steeper than about 1:1: up to that a road cut into the bank is cheaper than moving a river
(a 6 m road's earth matches a river's weight 8 at a slope of about 1.08), so beside a river on the flat the road moves
into a 1:1 bank further than the river moves; beside a stream or a ditch the road still gives way less than they do.

With two members sharing a shortfall `s` on level ground, the moves split as `o(a) : o(b) = weight(b) : weight(a)`.

A sample that moves with a junction (5.4) takes the earthwork of its move **across** the line only,
`EARTH(m) × width × (n · d)²` with `n` its normal: the part of the junction's displacement along the arm respaces the
arm and digs nothing.

## 5. The step

### 5.1 Where it runs

```
OSM copy → features + edits
  → road network clean-up, planning, smoothing        (roads)
  → plain rail fit: widened curves chosen (R18)        (rails, moved here from the placing of the track)
  → corridor step                                      new
  → bridges fitted, roads placed, rails placed (the fit of the corridor step is reused)
  → water: flow network, levels (on the moved reaches)
  → crossings, one height solve (with bank ties, section 6)
  → earthwork: channels, rails, between members, roads
  → surfaces, checks, export
```

**On the lines, before any fit.** The three approaches:

- **A. Before the road fit, on the lines (chosen).** A moved line is fitted once, by the fit that exists. Junctions,
  bridges, overlays and the height solve see a network that was always there. Cost: the corridor step judges lines,
  not placed pieces, so it leaves the fit's 1 m of tolerance as slack (the 0.75 m inside the 6 m).
- **B. After the fit, moving placed pieces.** Exact, but every moved piece breaks its joins; this is the push that
  failed for rails, now also for roads.
- **C. Inside the fit, as a cost.** The beam search would keep away from the other lines. It cannot move a junction,
  and a road on the track has no fit within its tolerance that is off the track.

It runs **after** the clean-up, planning and smoothing, because those remove and reshape roads (a sidepath that is
dropped needs no room), and **before** the bridges are fitted, because the bridge fit grows a bridge along the road
as it finds it.

### 5.2 Groups, samples and what is held

- Members are sampled every 4 m. Two members are **neighbours** at a sample where the other's centre line is within
  `room + 20 m` and the lines run along each other (at a crossing they do not: the crossing zone of rulings R59 and
  R61, its length from the crossing angle, is no neighbourhood).
- A **group** is a set of members connected by neighbourhoods and by shared free nodes. Each group is solved alone.
  A member is free only in the part within the group plus 60 m on each side **[my call]**; the rest of it is not a
  variable. A build without any neighbourhood has no group and is byte-for-byte what it was.
- **Held** (offset 0): bridge and tunnel stretches and 25 m before and after them (`PLAN_BRIDGE_HOLD_M`); 10 m each
  side of a crossing of two members (`PLAN_CROSSING_END_M`: the level crossing's block, the culvert, the bridge);
  roundabouts; roads tagged `naves:keep=yes`; roads inside a lot; an end at the map's edge; an abandoned trackbed.
- **An abandoned trackbed is a member** (maintainer's decision of 2026-12-19, results note point 14, which replaces the part of
  ruling R25 that said it asks for no room). The build lays it as a gravel path on the old line; the step takes that path
  as a held member: offset 0 over its whole length, never moved and never dropped, with the width of the painted path
  (`TRACKBED_PATH_M`, 3 m) and a road's verge. It asks **roads and nothing else** for room (ruling of 2026-12-20: the build's
  track placement keeps no clearance from a trackbed): the room of a path as a neighbour (4.2: the two half widths and the two
  verges, the formula of two roads), so the room rows of 5.3 keep a road on its side of it and the distance between them
  cannot go below zero, so no crossing with a trackbed appears or disappears. A track, a waterway or another trackbed asks it
  no room and gets none; their crossings are held as before. A crossing of a road with a trackbed is a crossing like any other
  (R59, R61: 10 m held each side). Where a row cannot be met the road gives way as for any held member: slack, and a
  `corridor_exception` of cause `Trackbed` that names the trackbed as the holder. A trackbed in a tunnel or on a bridge is no member (no path is built on a bridge, `rail_bridge_not_built`; its crossings are held all the same). **Known limit:** the parts of a trackbed that the build cuts out afterwards (`Rails::interrupted`: in water, or needing a large cut or fill) are not known when the step runs, so a road is held off them as off the rest of the line. The height
  solves make no bank tie for it (they lay it as a path from the start).

### 5.3 The solve

One convex quadratic program per group (`naves_core::qp`). Unknowns: the sideways offset of every free sample, the
displacement of every free node (two numbers), and one slack per neighbour pair and sample.

- **Cost:** the move cost of 4.4, a small cost on the change of the offset between samples (so a move is a long, even
  shift, not a dent), and 10⁴ on each slack (so room is given up last).
- **Room rows:** for neighbours `a`, `b` at a sample, with `n` the unit vector from `a` to `b` there:
  `distance + n · (move(b) − move(a)) + slack ≥ room(a, b)`, and `slack ≤ room`. The last bound is what keeps a road on
  its side: the distance cannot go below zero, so two members never swap and no crossing appears or disappears.
- **Bend rows:** the curvature of a moved line (its own plus the second difference of the offset) stays within the
  member's tightest bend wherever the line was within it before. The fit can follow the moved line. This is what the
  push lacked.
- **Bounds:** the furthest move per kind; held samples at 0.
- **Node rows** (section 5.4).

**Two passes, rail last:**

1. Rails are held. Roads and water make the room. This is the whole step for most groups, and the track is not
   fitted again.
2. Only for a group that still lacks more than 20 m² (summed shortfall × length) **[my call]** and has a rail member:
   the rail is freed as a whole (every rail stretch of the group, joined through its degree-2 joins and switches by
   their nodes), with a change of offset of at most 1 m in 25 m. The track is fitted again on the moved lines. The move
   is kept when the fit has no new or worse gap, kink or left-out stretch than the plain fit (the test of ruling R53,
   now per group) and the group lacks less. Else one retry with the bend limit at 1.5 × the tightest arc and 1 m in
   50 m; else the result of pass 1 stands.

So the answer to "if railways do earthwork, why not everywhere": the rail was the only thing allowed to move and
could not. Now the room comes from the road (and the water) first, everywhere, and the rail moves where that is not
enough, as a line and not as a dent, with one refit that either holds or is not used.

### 5.4 How a moved road keeps its connections

- **Junctions.** A node where three or more roads meet, or two that are not held, is free: it has one displacement, and
  the end of every arm goes with it. The end of an arm may slide along the arm (the arm gets longer or shorter), so a
  T junction beside a track moves away with its through road and the side road simply ends earlier or later. A node
  with a held arm is held. Stretch ids do not change (an id is not its end positions; `roadnet::Stretch::id`), so
  the object ids `road/<stretch>/<slot>` stay with their stretch. Junction pieces, the T rule (70 to 110 degrees) and
  the overlay rule are applied afterwards by the code that exists, on the moved network; the 6.25 m at a junction's
  arms keep their heading relative to the node (a soft row), so an angle that fitted a T piece still does.
- **Level crossings.** A crossing is held 10 m each side on both lines, so the block, the barriers and the tie of the
  height solve stand where they did. Beyond it the road is free again; a road that crosses and then runs along the
  track leaves it at the angle the zone allows.
- **Bridges, underpasses, levelled crossings.** Held with 25 m of road on each side; the bridge fit is unchanged.
- **Rail points.** Signals, stops and platforms of a moved track are found on its moved line (`rail_points_moved`),
  as today. The shared nodes of roads and rails (`Rails::shared`) get the position of the crossing as it is after
  the step.
- **What reads the OSM lines of roads after the graph is made** (the road lines the rail widening checks against, the
  painting of paths) reads the moved graph instead. The plan lists and tests them.
- **Overrides** of objects on a moved stretch (`edits/objects.toml`) keep their id; the slot numbers may now name
  other pieces. The build warns once per moved stretch that has overrides.

### 5.5 Limits, and what happens when the room cannot be made

In this order:

1. The move stops at the member's limit (4.1). Past 20 m a road is no longer the road of the map.
2. **A minor road is dropped** along the run **(maintainer)**, in line with "drop parallel paths": a path, a track or a
   service road (families `Mud` and `Grav`, and anything not drivable) that after the solve still lies with its surface
   in a railway's bed or a channel over a run of 30 m or more (`SIDEPATH_MIN_RUN_M`). The run is cut out at its two
   ends. It is not dropped when that would split the network (`netclean::components` grows) or leave a building's
   only access cut off; then it stays and is reported. Asphalt roads are moved, never dropped.
3. What is still short is reported **with its cause** (maintainer: "a named, reported finding with its cause, not a
   silent miss"). The step knows why a run could not get its room, because it set the hold or hit the limit itself:
   a bridge, a tunnel, a crossing, `naves:keep=yes`, a lot, a roundabout, the map's edge, a member on both sides, the
   move limit, a road that cannot be dropped (it would split the network, it is an only access), a rail refit that
   breaks the track, a platform. Such a run is a `corridor_exception`. A run that is short for no cause the step can
   name stays a `road_rail_conflict`, and that is a defect.

Findings (stable rule ids):

| rule | new | meaning |
|---|---|---|
| `corridor_exception` | yes | a run that still lacks its room, with the cause, the id of what holds it, and what to do |
| `road_rail_conflict` | no | a run where a track lacks its room to a road and the step has no cause for it; accepted: none |
| `rail_piece_on_road` | no | as today (R65); accepted: none (a kept run with a cause is a `corridor_exception`) |
| `corridor_road_dropped` | yes | a minor road was cut out beside a railway or channel: stretch, from, to, length |
| `corridor_earthwork_large` | yes | a moved road's cut or fill is over 6 m, or a moved channel's cut over 6 m (a railway's own stays `rail_earthwork_large`, 10 m) |
| `road_water_conflict` | yes | a road lacks its room to a channel for no named cause (with the water stage) |
| `rail_water_conflict` | yes | a track lacks its room to a channel for no named cause (with the water stage) |

A move is not a finding. Every moved member is listed in the report (`report.json`, section `corridor`: id, kind,
furthest move, length moved) and in `road-analysis` (`CORRIDOR` lines).

## 6. Earthwork

Three things, in the order the room runs out.

1. **Sideways room** (section 4.2) leaves a slope within the limits between two members on ground that differs by up
   to `6 m × slope` (rail fill to a road: 3 m).
2. **Bank ties in the height solve.** For each pair of neighbours and sample, a row in the joint solve and in the grid
   solve: `|z(a) − z(b)| ≤ slope(a, b) × (gap − margin(a) − margin(b))`, where `gap` is the distance between their
   edges as placed. The row stands after each line's own limits, as the level ties of crossings do, so a rail's grade
   wins and the road is the one that is raised or lowered to the track's bench; a water level is fixed (rail and water
   design 5.1), so the road and the rail come to the channel. This is the earthwork that makes room where the valley
   side is steep: the road is cut into the hill at the track's height instead of standing above it on a slope that has
   no room. Where a road cannot take it within its own grade limits, the solve's slack shows it and
   `road_rail_conflict` names it.
3. **The ground between two members** is one slope from one's edge to the other's
   (`railclear::earthwork_between`, ruling R52, made general for any pair): strips no wider than 1 m, no more than
   0.25 m apart in height, ranked below both members. Between a road and a channel there are no such strips (ruling of
   2026-12-23): measured, strips narrower than the 4 m terrain cell added road conflicts and misses of the terrain and
   gained nothing; the ground there is what the road's own conform and the channel's banks make (rail and water design
   5.4). Road and water are tied in height only (point 2's ties): **roads only** (a track's height is not changed for
   water), **in the joint height solve only**, softly, to the bank top beside them.

Outside the corridor each member keeps its own slopes (the road's conform, the rail's 1:1.5 and 1:2, the channel's
banks). Order where they overlap stays: channels, then rails, then roads.

A moved road is new road on ground that was not a road's. `corridor_earthwork_large` reports where that costs more
than 6 m of cut or fill, so the maintainer sees the places where a move was the wrong answer.

## 7. Water crossing a road or a railway

The corridor step does not make or remove crossings; it keeps them where the lines cross after the move.

- **OSM bridge** (road or rail): both lines are held there. The bridge is built as today (`bridgekind`).
- **Small stream under a road** (stream, ditch, drain up to 2.5 m wide, `CULVERT_WATER_MAX_M`): the culvert of
  `bridgekind::BridgeKind::Culvert` and the pipes of `naves_core::culvert`, as today, at the crossing of the moved
  lines. The water lines given to the bridge fit and to the dips (`bridge_water`) are the moved ones.
- **Untagged crossings** follow the rail and water design 5.6 (river: bridge added; stream: culvert; ford where
  tagged) when the water stage is built.
- A stream that crosses a road at a flat angle gets a long culvert. The step does not turn crossings square; the
  crossing zone (R59) keeps the two apart again as soon as the angle allows.

## 8. Water: what is built when

The model, the room table and the measuring take all three kinds from the first task. What water does in the solve
depends on the water stage:

- **Now (no water stage):** water members come from the `WaterLine`s the build already reads (river, canal → river;
  stream → stream; ditch, drain → creek). They are **measured only**: `road-analysis` prints how many metres of road
  and track lack their room to a channel. Nothing moves for water, because a moved stream without a dug channel is
  only a moved culvert, and a road moved for a channel that is not there is a road moved for nothing.
- **With the water stage** (water plan Tasks 2 to 5: features, flow network, levels, beds): water members come from
  the reaches, with their class and width; they are free in pass 1. The moved reaches go back into the flow network
  **before** the levels are solved, so the monotone level, the cut and the banks are those of the moved line. The
  levels stay fixed in the height solve.

**Order (maintainer, 2026-12-14):** the water stage is the next work after the open pull requests. The water plan
(`docs/superpowers/plans/2026-12-05-naves-water.md`) is changed for this design: its classes and channel are this
model's (`corridor::WaterClass`, `corridor::Channel`), its network takes moved lines back, its levels are solved after
the corridor step, and every channel is dug (cut, or built with banks where the level stands above the ground), never
draped. The corridor plan's rail and road tasks come first, then the water plan, then the corridor plan's water tasks.

This changes one sentence of the rail and water design (5.1, "a river does not move to suit a road"): a water **level**
does not move for a road; a water **line** may, before its level is solved.

## 9. Measures

On the example at 2048, joints solve, with `road-analysis` (`RAIL clearance_before/after` as today, measured against
the room fixed on the OSM lines, R51 and R61; `CORRIDOR` lines new). The targets are the maintainer's (2026-12-14):
strict on quality, no limit on time.

| measure | today (b12d9) | accepted **(maintainer)** |
|---|---|---|
| track short of its room to a road | 1606 m (940 m of it in runs with the road's surface under the track) | **0 m** |
| `road_rail_conflict` | 53 | **0** |
| `rail_piece_on_road` / track on a road | 14 / 369 m of main line | **0 / 0 m** |
| `corridor_exception` | | each one named with its cause and looked at; the three rows above are counted without them, and nothing else may stand against a zero |
| `rail_gap` / `rail_kink` | 10 / 2 | not more |
| track km / pieces left out | 2.938 / 11 | not less / not more |
| `road_not_drivable` | 185 (rail off 179) | ≤ 185 |
| every other road rule (`road_gap`, `road_grade`, refused junction pieces, …) | the run's counts | each ≤ today + the larger of 2 and 2 % |
| components of the road network | the run's | equal, except by `corridor_road_dropped` |
| crossings of members (road × rail, road × water, rail × water) | the run's | equal |
| roads moved: count, metres, furthest | 0 | reported |
| roads dropped: count, metres | 0 | reported, each one looked at |
| time | 1225 s | measured and recorded per stage and function, no limit (section 10) |

Water, measured from the first build (before figures are not known yet; plan Task 7 records them): metres of road and
of track short of a channel's room, by class. With the water stage the same zeros hold: 0 m short, 0
`road_water_conflict`, 0 `rail_water_conflict` outside named exceptions; and metres of water moved with the furthest
move, the cut volume of moved channels, `road_in_water` and `road_over_water` not above today's.

And in the game (the last task of the plan): the worst sites of today's list and every exception, looked at.

## 10. Speed, and switching railways on

Both come before the corridor work: the railways so that the problems show **(maintainer)**, the speed so that the
many map runs of the corridor work are not 1100 s and more each **(maintainer)**. There is no time limit to meet;
there is work to do, in this order:

1. **Measure first.** The build prints stage times today. Finer: `tracing` spans around the stages and the functions
   that can be slow (the fits, the table, the widening, planning, smoothing, the bridge fit, the solves, the conform,
   the painting), summed per name by a small layer into a table (`naves build --timings`, `road-analysis`), and one
   run under a profiler. The numbers go into `docs/research/2026-12-14-build-performance.md` and every later
   performance task adds its row. Times never reach build output.
2. **The fit's table once.** The exact fit builds a table of up to 3 000 001 `u32` for every call of `fit_line_with`;
   placing the track takes about 1135 s against 840 s for a whole build without rails. The table is built once per
   straight set and shared; a call reads it up to its own reach, so the result is the same byte for byte.
3. **Several cores.** Independent work runs in parallel with `rayon`: the rail fit per chain of joined stretches and
   per widening candidate, the road fit per chain, and what the measurement shows next; later the corridor's groups.
   Every parallel loop collects in input order and takes "the first that passes" in list order, so the output is the
   same bytes for any number of threads; a test builds with 1 and with 4. The build runs in a pool of its own with a
   cap (`--threads`, `NAVES_THREADS`, default half the cores); the maintainer builds with 4.
4. **Do not compute again what did not change.** Results per stretch (a rail stretch's fit, a road chain's fit, and
   the next most expensive pure per-item result) are kept on disk under the cache folder, keyed by a SHA-256 over
   everything the function reads: the lines, the poses, the rules, the piece set, the neighbours within reach, the DEM
   window, and an epoch constant that every change to a cached algorithm bumps. A rebuild after a local edit fits only
   what reads the edit. The output is the same bytes cold, warm and with the cache off (tested); a cache file is
   untrusted input and a damaged one is a miss; `--no-cache` switches it off. Crates looked at first: `cacache`,
   `cached`, `moka`, `postcard`, `bincode` (section 11).

Then the switch:

- `RAIL_ENABLED = true`. `Stages { rail: false, .. }` still builds without railways (tests use it).
- The test `with_rail_off_the_build_is_unchanged` stays, with the stage switched off by hand; a **rail-on golden** is
  added: the objects, findings and warnings of the rail fixture as a text file in the repo. It changes with every task
  that changes rail output, and the diff is reviewed.
- The manual (`getting-started.md`, `troubleshooting.md`: "off in this release"), `CHANGELOG.md`, the results note
  (its section 5) and `road-analysis` (rails on by default, `NAVES_RAIL=off` to compare).
- Open items of the results note that stay open and are named in the manual as known limits: no turnouts at 1:2 (R32),
  the narrow-gauge fallback, the grid solve's 0.13 m crossing steps, grid rows for rail bridges.

## 11. Reuse before writing

- **The solve:** `clarabel` through `naves_core::qp`, already in the tree and reviewed. Nothing new.
- **Offsetting a polyline** (`cavalier_contours` 0.9, `offroad` 0.5, `geo-offset` 0.4, `geo-buffer` 0.2): not needed.
  They offset a whole line by one distance; here every sample gets its own offset from the solve, and the moved line is
  the samples plus `smooth::simplify_line`, which exists.
- **Finding neighbours** (`rstar` 0.14, an R*-tree): the candidate for the neighbour search, to be reviewed by the
  task that needs it (plan Task 7). The code today compares all pairs; on the example that is 14 rail stretches against
  the roads and is fast enough, but water adds every stream. If `rstar` fails the review, a uniform grid of buckets
  over the samples (about 40 lines) is written, and the commit says so.
- **Line simplification, resampling, radius:** `smooth::simplify_line`, `smooth::resample`, `smooth::radius_at`.
- **Crossing zones and measuring:** `railclear` (`Surroundings`, `Targets`, `shortfalls_against`), kept as the measure.
- **Monotone water levels** are the water plan's (isotonic fit); not part of this design.
- **The cache** (section 10): `sha2`, `serde_json` and `tempfile` are in the tree and are enough for a folder of
  files named by their key. `cacache`, `cached` and `moka` are reviewed by the task before anything is written; one
  is taken only if it passes the review and does more than that folder.
- **Timing:** `tracing` is in the tree; the layer needs `tracing-subscriber`. The profiler (`samply`, `perf`) is a
  tool, not a dependency.
- **Threads:** `rayon`, in the tree and used by the planning, the smoothing and the painting.

## 12. The maintainer's answers (2026-12-14)

1. **Dropping roads:** only paths, tracks and service roads may be dropped; asphalt is moved, never dropped. The
   20 m limit for roads stays.
2. **Water areas:** lakes and rivers drawn as areas stay where they are; only line waterways move.
3. **Order:** the water stage is the next work after the open pull requests; the water plan is changed for the
   corridor model (section 8), and the corridor plan's water tasks run after the water plan's tasks.
4. **Targets:** 0 m of track short of its room, 0 `road_rail_conflict`, 0 track on a road, road findings not worse;
   every remaining exception a named finding with its cause. No time limit; performance is work of its own
   (section 10).

## 13. Designer's calls to check

1. The step runs on the lines, after smoothing and before the bridge fit (5.1).
2. One quadratic program per group; rails held in the first pass, moved as a whole in a second pass with a refit (5.3).
3. Weights road width/6, creek 1, stream 2, river 8, rail 16; limits road 20 m, rail 8 m, stream 10 m, river 6 m (4.1).
4. Room = half widths + margins (rail 2.0, road 1.5, water 1.0), plus the slope's width up to 6 m (4.2).
5. Bank ties in the height solve bring a road to the track's or the channel's height where the room is short (6).
6. Junction nodes move with their roads; crossings and bridges are held (5.4).
7. Which causes make a run an exception rather than a defect (5.5).
8. Water is measured from the start and moves only with the water stage (8).
9. The rail-on golden is a text file of the fixture's output (10).
