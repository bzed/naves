<!--
SPDX-FileCopyrightText: 2027 Bernd Zeimetz <bernd@bzed.de>

SPDX-License-Identifier: AGPL-3.0-or-later
-->

# Náves: streams keep flowing at roads, and their pieces join (#123, #144)

Date: 2027-01-02. Ordered by the maintainer ("fix all the collected bugs"). **(maintainer)** marks their decisions,
**[my call]** the assistant's.

## Intent

On the test drives streams ended at a road and began again behind it, or were gone for 60 m. On the Berchtesgaden example
27 of 28 bridges that became a culvert have no pipe. "Best option would be some earth movement and keep the river
flowing." **(maintainer)** And the pieces of a stream stand out of the water where the slope changes: "stream parts need
to be aligned better".

**Goals**
- Water goes under every road, track and railway it crosses, and both mouths are seen.
- The main stream of a valley keeps the bridge the map has for it.
- No end of a streambed piece stands more than 0.2 m over its neighbour's water, except at a built waterfall.

**Non-goals:** banks between a road and water running along it (#126), ends of removed roads (#126, #127), the fit of
bridge ends and railings (#133), rivers as areas.

**Anti-goals:** a trench through a valley below a crossing; a road with a hump that cannot be driven; rules for one place.

## What exists

- Water levels are solved on the terrain, then the road heights, then the water again with `Caps` (`water/stands.rs`):
  it goes down under roads lying lower, by 2 m at most (`lower_under_roads` in `generate.rs`).
- A crossing of a stream is a `Culvert` (`water/crossings.rs`): bed and water stop 2 m before the road
  (`CULVERT_CLEAR_M`). Only bridges of OpenStreetMap turned into a fill get pipes, and only when the road stands at least
  0.8 m over the *terrain*. The water level is not asked, and nothing lowers it. That is the bug.
- Under bridges both height solves keep the deck over the water (`WATER_CLEARANCE_ROW_M`, a soft row).

## Approaches

- **A. Water down first, road up for the rest (chosen).** The existing second solve gets caps from the crossings; the
  road solve gets a soft row for what the water cannot give. Small, uses what is there, and the terrain follows both.
- **B. Always raise the road.** Keeps the water, but makes humps on flat roads and ramps at junctions.
- **C. A bridge at every crossing.** Hundreds of small bridges whose ends do not meet the road yet (#133).

## Design

### 1. Room for a pipe

At a culvert crossing the bed has to lie `COVER_M + PIPE_MIN_M` under the road as built, `PIPE_MIN_M = 1.0` **[my
call]**. An ordinary stream's bed lies 0.9 m under the ground, so most crossings need about 0.6 m.

1. **Cap.** Every culvert crossing puts a cap on the bank top of its reach over the whole span the road takes:
   road height − cover − pipe + channel depth. The water may go down `CROSSING_LOWER_MAX_M = 4.0` **[my call]** for it,
   not only 2 m, because a mapped crossing is where the water really passes. Road and bed are read place by place:
   a road that falls beside the water asks at each place for its own height, not everywhere for its lowest. What is built
   over the water beside the span counts as well, as far as it goes on without a gap (at most 40 m): the pipe lies under it.
   It does not go under the lake or the larger water the stream flows into: a level never rises on its way, so a side
   stream taken under its river would pull the river down with it.
2. **Upstream** the bed stays as low for 4 m from the span's edge, where the road's own slope comes down, and then the
   cap rises at no more than 20° **[my call]**, so the stream comes down a slope
   cut back into the hill and not over a wall at the road. Where the stream falls nearly as fast or faster itself, a
   slope of 20° would never meet it and the cut would run to its source: there the cap rises with the stream's own
   fall and 1 in 10 more. **Downstream** the running minimum goes on as today until the
   ground lies as low.
3. **Road row.** Where the first levels show that 4 m will not do, both height solves get a soft row: road ≥ lowest
   possible bed + pipe + cover. It is a tie of the water like those that hold a road over the bank top (one list, which
   both solves read), and weighs as they do: a road's own grade limits stay before it. It matters where a lake or a
   river holds the water up. A railway gets none, its height is fixed.
4. What is still short is a finding (`water_crossing_closed`, new) with the height that is missing. Accepted on the
   example: 0 for streams, except where a fixed thing (bridge, platform, lake) is named as the cause.

### 2. A pipe at every culvert

Every culvert crossing of a class with visible water, and every creek crossing that shows a bed, gets pipes, with or
without a bridge in OpenStreetMap; rails as well. They are made after the second water solve from the road and bed as
built, no more from the terrain under the bridge line:

- bottom on the bed, top at least `COVER_M` under the road, diameter from `PIPE_MIN_M` to the model's own, as large as fits;
- along the water's line through the crossing, from bed to bed: the row of pipes covers the whole left-out span and
  shows 0.5 m at each mouth. A row of at most 24 m is one chord, a longer one goes in straight legs that stay within 1 m of
  the line. Where a road leaves no room for the smallest pipe, the upper end of the row goes down for it as long as its mouth shows.
  Where it would not, the row sags like a string between its mouths: it gets a corner under the road and is straight between
  those. What still gets no row is a `water_crossing_closed` with what is in the way. Of a row longer than 80 m only 20 m
  behind each mouth are laid.
  Ruling: a short row is not always one chord - a road that lies low over a steep bed leaves no room for a straight pipe with two
  open mouths, and a pipe that ends in the ground leads nothing - if wrong, a few short rows have a bend where a straight one was
  wanted;
- a mouth is where the finished ground has come down to the middle of the smallest pipe. Where a road beside the water keeps
  the ground closed, the row goes on for up to 40 m outside the span, also over a node into the next reach, and ends
  before a road that leaves it no room. Each arm that joins under a road has a row of its own;
- the ground at the mouths is the bed (the pipe lies on the ground where that was dug lower), and the vertices over the
  pipe belong to the road and its slope;
- the water piece reaches into the mouth, so no gap shows between water and pipe.

The span is as short as the road allows: the road's half width, its shoulder and the slope down to the bed.
Two crossings closer than 12 m to each other share one pipe row only when no open bed of at least 6 m fits between;
**otherwise the stream is open between them** (the 60 m hole at 5260/5100). That is decided twice: by the spans before the
ground is made, and by the finished ground, since the slopes of two high fills can meet over a bed that had 6 m on the plan.
At 5260/5100 they do (two roads 33 m apart, 5 to 10 m over the bed), so one row goes under both.

The mouth pipes that were there before stay where the ground closes a river and at a `tunnel=culvert` run without a road.

### 3. The main stream keeps its bridge **(maintainer)**

A stream counts as the **upper course of a river** when it is the longest arm arriving where a reach of class river
begins; the same arm is followed upstream to its source or the edge of the map. Where OpenStreetMap has a bridge over it, the bridge stays a bridge: the culvert rule
(`bridgekind::culvert`) refuses it, and when it stands too low the water takes caps from the deck's underside less
`WATER_CLEARANCE_ROW_M` with the same 4 m, before the road is raised. A side stream may still get a pipe.

Measuring it on the example showed what else such a bridge needs:

- It takes no model so thick that the water would have to come down more than `REACH_LOWER_MAX_M` for it (one of 4.3 m was
  chosen for a deck 2 m over the water); concrete panels are the next choice.
- A bridge scaled to a few metres leaves the ground of its road in the stream. That ground is opened as at a river, up to
  20 m to either side of the bridge and no deeper than the stream's own bed.
- Where the deck is too short even for that, a row of pipes as in section 2 runs under the bridge, which stays. So that it
  fits, the water under a thin deck also leaves the room of a pipe under the road beside it, with 0.1 m in reserve because the grid solve
  may lay that road a little lower than the joint one.
- The upper course is not followed through a lake.

### 4. Joints of streambed pieces (#144)

1. **Smooth bed.** The profile of a small stream, after all caps, is eased so that the slope changes by at most 10°
   over one piece length, only by digging, and by at most 1 m.
2. **The chain judges the joint**: a cost for the height an end stands over the neighbour's water, from up- and
   downstream, over the width of the bed. It weighs more than the fit to the line within its tolerance.
3. **A real step** (a joint that stays over 0.5 m) becomes a small waterfall: the upper piece ends at the edge, rocks
   cover the whole front, the lower piece starts at its foot.
4. **Stones by need** at joints that still show more than 0.1 m, over the visible width.
5. Finding `stream_joint_open` over 0.2 m without cover.

### 5. Steep streams

A sheet of water is no wider than the bed at its place, and where its corners stand over the ground it is laid
as level steps. `water_corner` findings above 0.3 m: accepted 0.

## Measures (Berchtesgaden example)

| | before | accepted |
|---|---|---|
| culvert crossings with no pipe | 27 of 28 bridges; untagged ones all | 0 without a named cause |
| reach metres with no water at crossings, outside the spans | to be measured | 0 |
| joints over 0.2 m | 17 % | under 2 %, none without cover or finding |
| `water_corner` over 0.3 m | 13 | 0 |
| `road_not_drivable`, `road_grade`, `road_gap` | the run's | not more |

Both examples are measured (Berchtesgaden and Gran Canaria). A map without water is built byte for byte as before.

## Left to the builder

Names, how the crossing's span is cut, the weight of the joint cost (from the measure), the shape of the rocks at a step.
