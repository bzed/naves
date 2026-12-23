<!--
SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>

SPDX-License-Identifier: AGPL-3.0-or-later
-->

# Water

**The water stage is off.** It is built and tested behind a switch (`WATER_ENABLED` in
`crates/naves-core/src/water.rs`), and a build with it off makes no beds, water objects or water findings. There is no
project setting or command line option for it. It will be switched on by changing that constant once maps built with it
have been checked in the game. This page describes what the stage does with the switch on.

## What is read from OpenStreetMap

| Tags | What is built |
|---|---|
| `waterway=river`, `waterway=canal` | a river: a bed 15 m wide and 2 m deep below the bank top, banks of 1:1.5, about 1.7 m of water |
| `waterway=stream`, `waterway=brook` | a stream: 3 m wide, 0.6 m deep, banks of 1:1, about 0.3 m of water |
| the same with `intermittent=yes` or `seasonal=yes`, `waterway=ditch`, `waterway=drain` | a creek: 1.5 m wide, 0.4 m deep, banks of 1:1, dry except on flat stretches |
| `width` on a waterway (`4.5`, `3m`, `3 m`) | the width of the bed, up to 200 m |
| `tunnel=culvert` | the water runs under what crosses it |
| any other `tunnel=*` | left out (`waterway_tunnel_omitted`) |
| `water=river` area | a waterway that lies mostly in it is a river as wide as the area |
| `water=lake`, `water=pond`, `water=reservoir`, `natural=water`, `landuse=reservoir` | a lake |
| `natural=wetland` | no water surface |
| `ford=*` other than `no` on a road, or a `ford` node | a ford |

A waterway drawn uphill along its whole length is read the other way round, and a loop with no way out is cut. An
intermittent lake gets no bed and no water.

## What is built

- **Levels.** The water follows the ground of the line and never rises downstream. A lake takes its level from the
  ground along its outline and from the water that arrives at it.
- **Beds.** Every reach and lake is dug into the terrain, also where that takes a deep cutting; banks are built up by at
  most 1 m, except where a lake backs the water up. Roads and railways are shaped on top and may not fill a bed again.
  Where a river or stream starts (no other one leads into it) or simply stops, no bank is cut behind that end: only the
  channel itself is rounded off there, and the slope behind a source stays as it is.
- **Water.** Rivers and streams are laid with the straight water pieces of the game (`river_24`, `stream_14`), lakes with
  its square planes (`lake_50x50`). Creeks get stone groups, and water only where their bed falls less than 2 % over
  more than 20 m.
- **Lakes.** The bed lies `[water] lake_depth_m` (3 m by default, [project file](project-file.md#water)) below the
  level. The shore runs 1:5 for its first 5 m and then 1:2.

## Crossings

A road or railway that crosses the water gets a bridge from OpenStreetMap, a bridge that Náves adds (a river), a culvert
(a stream or creek; a `tunnel=culvert` run) or a ford. A river that needs a bridge and has no room for one is crossed on a
**causeway**: the line keeps its own ground, and bed and water stop beside it. Ways and limits of each are in
[Troubleshooting](troubleshooting.md#water), with the table that decides which one is made.

## Findings

All are explained in [Troubleshooting](troubleshooting.md).

| Finding | What it tells |
|---|---|
| `waterway_reversed`, `waterway_loop_cut` | the direction in OpenStreetMap was corrected |
| `waterway_tunnel_omitted` | a waterway in a tunnel was left out |
| `waterway_uphill` | the water stands above its ground, or ends under its lake |
| `lake_too_shallow` | no place of the lake is deep enough to swim in |
| `river_wider_than_pieces` | part of a wide river has no water piece |
| `water_leak` | a water surface can be seen hanging over dry ground, or ending in the air |
| `water_clearance` | a bridge deck is less than 2 m over the water |
| `road_in_water`, `rail_in_water` | a road or track stands in a bed or a bank could not be kept |
| `road_over_water`, `rail_bridge_not_built` | a causeway, with the reason no bridge was built |

The waterway, lake, river, leak and clearance findings come from the build alone. `road_in_water` is also listed by the
GUI and the MCP tools, which do not dig the beds: there it means a road in a water area of OpenStreetMap only.

## Measures

A build with the stage on and water on its map writes them to `water` in `build/report.json` and as `Water measures:`
lines in its log. Without water they are absent.

| Field | What it is |
|---|---|
| `rivers`, `streams`, `creeks` | kilometres with water pieces (`water_km`), dug without one (`streambed_km`) and taken by a road, railway or `tunnel=culvert` (`culvert_km`) |
| `lakes`, `lakes_with_plane` | the lakes, ponds and reservoirs, and those that got water |
| `moved_m3` | earth dug away (`cut_m3`) and built up (`fill_m3`) by the beds of `river`, `stream`, `creek` and `lake`; a terrain vertex counts for one terrain cell |
| `deep_cut_vertices`, `deep_cut_waters` | terrain vertices cut deeper than 5 m, and the reaches and lakes they belong to |
| `deepest_cuts` | the deepest place of each of the ten reaches or lakes that cut deepest: `x`, `y`, `depth_m`, `water`, `kind` |
| `crossings` | for `road` and `rail`: `bridge` (from OpenStreetMap), `added_bridge`, `causeway`, `culvert`, `ford` |
| `spans` | stretches of reaches that culverts and `tunnel=culvert` runs leave out and fords raise |

A reach is named by its OpenStreetMap way and the number of its piece (`123456#0`), a lake as `osm/way/<id>`.
