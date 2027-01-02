<!--
SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>

SPDX-License-Identifier: AGPL-3.0-or-later
-->

# Water

Náves builds the rivers, streams and lakes of OpenStreetMap: it digs their beds into the terrain, lays the game's own water
pieces in them and fits roads and railways to them. This page says what is read and what is built.

> **It takes longer.** Generating the Berchtesgaden example (`terrain_size` 2048, four cores) takes about two minutes with the
> water and about one without it. This holds for the editor too: Ctrl+R, and the roads after each
> terrain edit. Switch the water off while you shape the terrain: **Water and railways** in the [project
> settings](gui.md#project-settings-level-0-left) of the editor.
>
> **A map without water:** the same switch, or `[water] build = false` in the [project file](project-file.md#water).

## What is read from OpenStreetMap

| Tags | What is built |
|---|---|
| `waterway=river`, `waterway=canal` | a river: a bed 15 m wide and 2 m deep below the bank top, banks of 1:1.5, about 1.1 m of water |
| `waterway=stream`, `waterway=brook` | a stream: a V cut into the ground, bed 3 m wide, 0.75 m deep below its bank top, with about 0.45 m of water |
| the same with `intermittent` or `seasonal` set to any value but `no` (`yes`, `spring`, ...), `waterway=ditch`, `waterway=drain` | a creek: the same V, bed 1.5 m wide and 0.65 m deep, dry except on flat stretches |
| `width` on a waterway (`4.5`, `3m`, `3 m`) | the width of the bed, up to 200 m |
| `tunnel=culvert` | the water runs under what crosses it |
| any other `tunnel=*` | left out (`waterway_tunnel_omitted`) |
| `water=river` area | a waterway that lies mostly in it is a river as wide as the area |
| `water=lake`, `water=pond`, `water=reservoir`, `natural=water`, `landuse=reservoir` | a lake |
| `natural=wetland` | no water surface |
| `ford=*` other than `no` on a road, or a `ford` node | a ford |

Ways that continue each other are read as one waterway. If it rises more than 2 m from its start to its end, it is read
the other way round, unless water both runs into it and out of it: a stretch between two junctions or lakes keeps its
direction, and its bed is cut through the rise. A loop with no way out is cut open. An intermittent lake gets no bed and
no water.

## What is built

- **Streams across a spur.** A line that OpenStreetMap draws over a rise would be trenched through it, as the water never
  rises downstream. Where the ground of a waterway stands more than 5 m above its bank, Náves moves that stretch, with
  96 m before and after it, up to 20 m to the side into lower ground, before the corridor step. The ends of a waterway,
  confluences, lake ends, culvert runs, steps and the crossings of roads tagged `ford` stay. The stretch moves only where
  it is a real gain: less height above the bank and less to dig (at least a quarter less where it stays over 5 m), and the
  water at the end no more than 0.25 m lower. It gets no new place over 5 m unless the length over 5 m at least halves and
  a quarter less is dug. It does not move where that would add or lose a crossing with a road or a railway, bring it into
  a lake, a river area or the channel of another waterway, or give it a new hairpin; from a road or railway it does not
  cross it keeps the room the corridor step would give the two. A window of more than 1 km (rises that follow each other
  closely) is moved rise by rise, and a single rise longer than that stays, as does a waterway of more than 20 000 points.
  What cannot move keeps its trench. Rivers drawn as areas are not moved. Everything that reads the water afterwards reads
  the moved line, and power lines and vegetation keep off it there.
- **Levels.** The water follows the ground of the line and never rises downstream. A lake takes its level from the
  ground along its outline and from the water that arrives at it.
- **Beds.** Every reach and lake is dug into the terrain, also where that takes a deep cutting; banks are built up by at
  most 1 m, except where a lake backs the water up. The water of a river or a stream 8 m wide or more stands no higher than
  the ground on its lower side. The banks of a river more than 6.6 m wide rise evenly with the distance from its line, so that its shore
  runs smoothly also where it lies aslant to the terrain's grid; some of the 4 m steps of the grid are still to be seen. A **narrower stream or a creek lies in the ground**: its bed is a V, the water at least 0.6 m
  below the lowest ground within 6 m of its line, and no bank is built up for it (but where a lake backs it up). Roads and railways are shaped on top and may not fill a bed again, but no bed is dug under them.
  A waterway that starts or stops with no other water there does not do so at a wall: its bed runs out over 12 m for each
  metre of its depth, at most over half its length, and its water ends under the ground there. Where a stream or creek meets
  a lake, its bed rises to a sill just above the lake over the last 6 m, so that the shore is closed.
  The water of the stream is led over that sill, 15 cm deep, into the lake. Its last piece ends in the ground before the shore or
  under the bed of the lake: hardly any of it shows in the lake.
  Where a waterway starts (no other one leads into it) or simply stops, outside any lake, no bank is cut behind that
  end: only the channel itself is rounded off there, and the slope behind a source stays as it is. The map's edge is no
  such end.
- **Roads beside water.** A road next to a river or stream is raised towards the top of its bank where it would lie
  lower, and lowered where it hangs above the slope to it, as far as the road stays drivable (the joint height solve).
  Beside a creek, ditch or drain, which is dry, it keeps its own height.
  No verge is shaped up to the bank top. Where the road stays lower than the water, the water comes down
  ([below](#beside-roads-tracks-and-lots)); a road that is still under water is reported, and so is one that hangs more
  than 2 m above its slope. A railway is never moved: where one stands under or far above the bank it is reported. A `tunnel=culvert` run has no water beside
  the road or the railway, so none of this holds along it; along the open rest of the same waterway it does.
- **Water.** Streams and creeks with a bed under 8 m get the streambed pieces of the game, straight ones and in bends a short, narrow one: stones with shallow water
  over them, about 3 to 7 m of it to be seen, with the sides and ends of the pieces in the banks. They are of moss under conifers, of
  leaves under broadleaved trees and of sand elsewhere, one kind for each 96 m. On steep ground they lie in the plane of the
  ground, along the stream and sideways, down slopes of up to 66°. Only a wall has none: the water ends at its lip and goes on at its foot.
  Where a streambed would lie on a road there is none, and plain sheets of water lie in small streams only at fords. Where the
  water stops, at a wall, a culvert or a road, its last piece is tilted into the ground; if its end would still stand more
  than 30 cm in the air it is left out. Only where a stream falls into other water does its end stay, as a small cascade.
- Rivers and wide streams are laid with the straight water pieces (`river_24`, `stream_14`), lakes with
  the square planes (`lake_50x50`). The pieces are tilted with the bed, a wide stream up to 35°. The water of a river lies 0.6 m
  lower in its channel than the bank would allow, so that the banks hide the straight edges of the pieces, but not at a
  ford. Where a river falls and bends, its pieces are fitted to each other: tilted, moved by up to 3 m and narrowed until
  their edges lie in the ground or on the water below, never over a road. Where two pieces of different tilt pass through each
  other, the game shows the ground along that line, as a thin line some metres long. What would still show an edge there gets a small extra
  piece that goes on in its plane or falls from its edge to the next water, as a short rapid. Ahead
  of a fall or weir the water of a river comes down before it, so that it runs no steeper than 8° or, for a higher one,
  15°; where that does not do, it is a rapid of up to 30°. **A
  steeper bed of a river or wide stream has no water**: it is a dry rocky gully with groups of boulders, and the water above and below ends under
  the bed. A step over 0.3 m between two pieces is a `water_step`. Creeks get stone groups, and water only where their bed falls less than 2 % over
  more than 20 m. A dry creek is the normal case: on the Berchtesgaden example 55 of 57 km of creeks have no water, and
  a stretch with stone groups only counts as dry bed.
- **Stones.** They lie as the ground under them is tilted. Flat slabs lie only on ground that falls less than 15 % and is
  neither rock nor snow, elsewhere there are boulders, and none where the ground falls more than 120 %. A stone you move
  in the editor stands level on the ground of its new place.
- **Lakes.** The bed lies `[water] lake_depth_m` (3 m by default, [project file](project-file.md#water)) below the
  level. The shore runs 1:5 for its first 5 m and then 1:2. The shore you see is the line where the ground meets the
  water: the edges of the planes lie under ground everywhere, and no corner stands more than 5 cm out of it. For that the
  lake first comes down, by at most 1 m; then ground beside it is raised, by at most 30 cm. A part of the lake beside
  lower ground, such as a valley or a road, stays dry, and no bed is dug there. A small hollow closed in by
  the lake is filled with water as it is. A lake that gets no shore of its own shape this way, mostly a pond of less than
  100 m² or one on a slope, gets neither water nor bed (`lake_left_out`). A pond of less
  than 1000 m² on the map whose shore is opened by more than 50 cm by the bed of a stream or a road beside it stays
  dry, and a stream that meets it ends in the ground before it; a larger lake keeps its water and `water_leak` tells the place.
- **Islands.** Thin land in a river is dug under the water: each height of the grid that stands at most 1.5 m over the water
  and has river water next to it on two opposite sides, along the grid or diagonally. So a ridge one height wide goes, and a wider
  island loses its corners. Nothing is dug beside a road, a track or a lot, where the edge of a water would show for it, or
  on ground you shaped by hand, before or after the roads.

## Beside roads, tracks and lots

A road, a track and a lot keep the ground they stand on and one terrain cell on either side. A channel drawn closer than
that ends at the shoulder: it is narrower there, and a waterway drawn under a road for a stretch shows no water along it
(`hidden` in the [measures](#measures)). Over the carriageway of a road that is neither a ford nor a bridge, and over a
track or lot, no piece of a river or stream is laid: the water ends under the bank. Stones keep 1 m off them.

Once the roads are built, the water comes down under them: where a road, track or lot lies lower than the river, stream or
lake that reaches it, the water is taken down to 10 cm under it, a river or stream by at most 2 m and a lake by at most
1 m. Where a river or stream goes under a road or track in a culvert the limit is 4 m in all instead of 2 m: it comes down until
a pipe of 1 m with half a metre of ground over it has room there. Before the crossing the bed then slopes down at no more than 20 degrees (where the
stream falls about that fast itself, a little steeper than the stream), so the water does not fall over a wall. It is not taken under the lake or the
larger water it flows into, which keep their level. The water below such a place stays that low until the ground falls to it. For a road that lies further under a lake,
the lake keeps its level and loses its water around the road instead: the ground there is not dug. What still stands on a
road is a `road_in_water`.

Where a river or stream would then still stand more than 0.5 m above a road right beside it or past its end, with no bank
between them, it is left out along that stretch, as in a culvert, and told as `water_above_road`: the terrain has a height every few metres
only (4 m on the example), so there is no room for a bank between the two. The road is not changed for it. Where a stream
would then end more than 1 m over the ground, there or at a culvert, up to 20 m more of it are left out.

All this is fitted to the joint height solve. The experimental grid height solve
([`height_solve = "grid"`](project-file.md)) is not fitted to the water yet.

## Crossings

A road or railway that crosses the water gets a bridge from OpenStreetMap, a bridge that Náves adds (a river) or a
culvert (a stream or creek; a `tunnel=culvert` run); a road, but never a railway, may also go through a ford. The road leading up to a low bridge built as a fill over culvert pipes is
not held down to the water beside it, so that the fill stands high enough for the pipes. A river that needs a bridge and has no room for one is crossed on a
**causeway**: the line keeps its own ground, and bed and water stop beside it. Ways and limits of each are in
[Troubleshooting](troubleshooting.md#water), with the table that decides which one is made.

The terrain has no holes, so at a culvert the ground of the road closes the bed. **The water goes on through a row of
concrete pipes**, under every road, track and railway that crosses a stream or a creek, with or without a bridge in
OpenStreetMap. The row lies on the bed from one side to the other and shows half a metre at each mouth. It is 1 to 2.5 m wide, as wide
as half a metre of ground under the road allows. Up to 24 m it is straight, a longer one follows the water. Where a road lies
so low that a straight row would end in the ground, the row bends under it. Of one longer than 80 m only 20 m
behind each mouth are laid, since nobody sees the rest. Where another road beside the water keeps it closed, the row goes on through that too, up to 40 m.
Between two roads close together the stream is open where at least 6 m of its bed are; where less is, one row leads it under both. A stream that
joins another one under a road gets a row of its own. Where the bed lies too close under the road, or falls so much
right beside it that a pipe would have to stand nearly upright, there is no pipe and `water_crossing_closed` tells it.

**The main stream of a valley keeps its bridges.** OpenStreetMap often gives a river its name only further down and draws it as
a stream above that. The longest way of the water to the place where a river begins is the *upper course* of that river, up to its
source or the edge of the map. A bridge OpenStreetMap has over it stays a bridge, however low or short: it does not become a fill
over pipes, as one over a side stream may. Where its deck stands too low, the water comes down under it, by at most 4 m, until half a metre of air is
left, and only then does the road rise. A bridge model whose deck is so thick that the water would have to come down more than 2 m for it
is not taken; concrete panels are laid instead. Where the ground beside a short deck closes the stream, it is opened as for a river (below), or, where
there is no way for that, the stream goes through a row of pipes under the bridge.

Where the ground closes a river, or a `tunnel=culvert` run has no road on it, a pipe 0.8 to 1.6 m wide sticks out of the fill on either side if
the fill is high and steep enough, up to four one behind the other at a river where the bank covers them.

The bed under a bridge goes up to its deck. Where that takes the ground from under the road at the end of the deck, the
ground is raised to the road again, but not over another road. What stays open is a `bridge_end_hole`.

Where a bridge is shorter than the river is wide, or roads run close beside each other, their ground can close the
river. It is opened again: from the open water on one side to that on the other a way is dug over the heights of the terrain, up to 10 m beside
the river's line, through ground that no track, lot or shape of yours stands on. Under a road it goes only so far that the ground lies at most
30 cm under the carriageway. Where the deck itself is too short for that, up to three more slabs carry the road before it.
Where all this finds no way the river stays closed, with a pipe on either side where the bank has room for one, and `river_closed` tells the place.
A finer terrain has fewer of them.

The pipes and the slabs can be moved, turned, replaced and deleted like any object
([Changing what the build made](gui.md#changing-what-the-build-made)). They keep the height they were laid at, and a pipe its slope. The ground is dug
all the same: without its slab the road has a hole there, which `bridge_end_hole` tells.

## Room for roads and railways

Before the levels are solved, the corridor step may move a stream, creek or river sideways (at most 10 m, a river at most
6 m) where a road or railway lacks room to its channel, sharing the move with the road by what each costs. Lakes, rivers
drawn as areas and places held by a waterfall, weir, dam, lock gate, ford, culvert or crossing do not move; a crossing
holds 10 m either side on both lines. Where the widening of a railway's curve already cuts a road, a move for
water does not take that road on across the line OpenStreetMap draws for the railway, and no level crossing is made
where the road as drawn does not cross it: the places stay `road_rail_conflict`. Bridges, culvert pipes and dips are made for the water
where the step built it, and power lines and vegetation keep off a moved channel where it now lies, at the width of its
banks. A run that
stays short is a `corridor_exception` (the cause is known) or a `road_water_conflict` / `rail_water_conflict` (it is not).
See [Roads beside railways](getting-started.md#roads-beside-railways) and [Troubleshooting](troubleshooting.md).

Once the pieces of the roads and tracks are laid, the water makes room a second time, alone: where a road or track (with
its terrain cell on either side) or the edge of a lot leaves no bed, the river or stream moves up to 10 m to the side,
into lower ground rather than higher, and is cut into the ground where it is higher: its level does not rise by the move.
A river gets no further than 10 m from the line it had before the corridor step, a stream 20 m. It does not cross to the
other side of a road, a track or other water, it stays under bridges, at weirs, falls, confluences and lakes. A
`tunnel=culvert` way is not moved, the pipes of a bridge that is built as a culvert hold it as a bridge does, and a river
drawn as an area stays whole: what room it lacks is a `road_water_conflict`. A map without any road gets no second move, and no
trackbed gives way on it. The build log says how much was moved and how much still lacks room. An abandoned railway gives way to a
river: its trackbed is interrupted where the bed needs the ground, told as `trackbed_gives_way`.

## Findings

All are explained in [Troubleshooting](troubleshooting.md).

| Finding | What it tells |
|---|---|
| `waterway_reversed` | the direction in OpenStreetMap was turned round |
| `waterway_loop_cut` | a loop with no way out was cut open |
| `waterway_tunnel_omitted` | a waterway in a tunnel was left out |
| `waterway_uphill` | the water stands above its ground, or ends under its lake |
| `lake_too_shallow` | no place of the lake is deep enough to swim in |
| `lake_left_out` | a small lake, or one on a slope, got neither water nor bed |
| `river_wider_than_pieces` | part of a wide river has no water piece |
| `water_leak` | a water surface can be seen hanging over dry ground, or ending in the air |
| `water_step` | a step over 0.3 m between two pieces of a river or stream |
| `water_corner` | a corner of a water piece stands more than 5 cm over the ground |
| `water_clearance` | a bridge deck is less than 2 m over the water |
| `water_above_road` | water beside a road and above it was left out, or still stands there |
| `bridge_end_hole` | the road at the end of a bridge has neither deck nor ground under it |
| `water_crossing_closed` | a stream or creek ends at a road or track because no pipe fits under it, with the height that is missing or what else is in the way |
| `river_closed` | a river has no water over more than 2 m, mostly because the ground of roads closes it |
| `road_in_water`, `rail_in_water` | water lies on a road, lot or track (more than 5 cm over the finished ground), or a track is below the bank beside it |
| `trackbed_gives_way` | the trackbed of an abandoned railway is interrupted, because a river across it or beside it needs the ground for its bed |
| `road_over_water`, `rail_bridge_not_built` | a causeway, with the reason no bridge was built |
| `road_water_conflict`, `rail_water_conflict` | a road or track still lacks room to a channel and the corridor step has no cause for it |

The editor and the MCP tools dig the same beds and list the same findings. With the water turned off, `road_in_water` means a
road in a water area of OpenStreetMap, and `road_over_water` a road left standing over water in a low spot without a bridge.

## Measures

A build with water on its map writes them to `water` in `build/report.json` and as `Water measures:`
lines in its log. Without water they are absent.

| Field | What it is |
|---|---|
| `rivers`, `streams`, `creeks` | kilometres with water pieces (`water_km`), dug without one, dry steep beds included (`streambed_km`) and taken by a road, railway or `tunnel=culvert` (`culvert_km`); for rivers and streams also the kilometres outside those where no water is to be seen over the whole width of the channel (`hidden_km`) |
| `hidden` | the ten longest of those stretches: `water`, `river` (a river, else a stream), `x`, `y`, `length_m` |
| `lakes`, `lakes_with_plane` | the lakes, ponds and reservoirs, and those that got water |
| `moved_m3` | earth dug away (`cut_m3`) and built up (`fill_m3`) by the beds of `river`, `stream`, `creek` and `lake`; a terrain vertex counts for one terrain cell |
| `deep_cut_vertices`, `deep_cut_waters` | terrain vertices cut deeper than 5 m, and the reaches and lakes they belong to |
| `deepest_cuts` | the deepest place of each of the ten reaches or lakes that cut deepest: `x`, `y`, `depth_m`, `water`, `kind` |
| `crossings` | for `road` and `rail`: `bridge` (from OpenStreetMap, with a deck laid over the water), `no_bridge` (from OpenStreetMap, but no deck was laid), `added_bridge`, `causeway`, `culvert`, `ford` |
| `spans` | stretches of reaches that culverts and `tunnel=culvert` runs leave out and fords raise |
| `spur_moves` | waterways moved off spurs (`reaches`), over how many metres (`metres`) in how many places (`moved`), and the places that stay because of a crossing (`left_crossing`) or because no line within reach gains (`left_no_gain`) |

A reach is named by its OpenStreetMap way, the number of the way's piece and, where a junction cut that again, a second
number (`123456#0`, `123456#0/1`). A lake is named `osm/way/<id>` or `osm/relation/<id>/<part>`.
