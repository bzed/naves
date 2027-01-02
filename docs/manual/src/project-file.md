<!--
SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>

SPDX-License-Identifier: AGPL-3.0-or-later
-->

# Project file (naves.toml)

A Náves project is a folder with a `naves.toml` in it. `naves new` creates the file; you can edit it by
hand or in the GUI. Náves checks every value when it loads the file and names the field that is out of
range. It also rejects options it does not know (a typo, or an option of a newer Náves) and names them, instead of
reading the file and dropping them when it saves it again. It saves the file atomically, so a crash never leaves half a file behind.

```toml
name = "Berchtesgaden"
world = "berchtesgaden"

[area]
center_lat = 47.585
center_lon = 12.965
real_extent_m = 12800.0

[scale]
horizontal = 0.5
height = 0.5

[grid]
terrain_size = 2048
land_size = 256

[sources]
dem = ["dem/Copernicus_DSM_COG_10_N47_00_E012_00_DEM.tif"]
```

## Top level

| Field | Default | Valid values |
|---|---|---|
| `name` | given to `naves new` | any text; shown in the GUI and as the map's name in the game |
| `world` | derived from `name` | ASCII identifier, `^[a-z][a-z0-9_]*$`; used for the config class, the PBO prefix and file names |
| `climate` | `"temperate"` | `"temperate"`, `"cold"` or `"dry"`; the world class the map inherits (`Enoch`, `Sakhal`, `Nasdara`), the material of every ground class, and the weather and temperatures the map's own script picks ([Ground](ground.md)) |

The default `world` is the name with accents removed, lowercased, and every run of other characters
replaced by one `_`: *Königssee Test* becomes `konigssee_test`, *3 Gipfel* becomes `w3_gipfel`.

## `[area]`

The real-world square that the map is cut from.

| Field | Default | Valid values |
|---|---|---|
| `center_lat` | given to `naves new` | -90 to 90 (degrees, WGS84) |
| `center_lon` | given to `naves new` | -180 to 180 (degrees, WGS84) |
| `real_extent_m` | given to `naves new` | greater than 0; side length of the square in real metres |

## `[scale]`

| Field | Default | Valid values |
|---|---|---|
| `horizontal` | 0.5 | greater than 0 and at most 1; map metres per real metre |
| `height` | 0.5 | greater than 0 and at most 2; multiplier for all heights |

The map is `real_extent_m × horizontal` metres wide. With the defaults, a 12 800 m area becomes a
6 400 m map.

## `[grid]`

| Field | Default | Valid values |
|---|---|---|
| `terrain_size` | see below | power of two from 256 to 8192; heightmap vertices per side |
| `land_size` | `terrain_size / 8` | exactly `terrain_size / 8`; surface material cells per side |

The distance between heightmap vertices (the terrain cell) is the map width divided by `terrain_size`.

**The terrain cell must be 4 to 16 m long**, or the DayZ client crashes a few seconds after the player enters the
world. `naves build` refuses such a grid before it starts and names a `terrain_size` that fits the map. The limits per
grid:

| `terrain_size` | Map width |
|---|---|
| 512 | 2 048 to 8 192 m |
| 1024 | 4 096 to 16 384 m |
| 2048 | 8 192 to 32 768 m |
| 4096 | 16 384 to 65 536 m |

So a 6 400 m map (the default scale of a 12 800 m area) is built at 1024 (6.25 m cells, as Livonia); 2048 needs a
map of at least 8 192 m. The reason: the client takes a surface tile (8 × 8 material cells) as its unit of terrain
detail only when the tile is 256 to 1024 m long; with smaller tiles it picks a larger unit from the view distance,
asks for a terrain level that the unit cannot have, and reads a texture that was never made. Vanilla and modded
worlds all have terrain cells of 4 m or more.

A new project gets the finest grid that keeps the cells at 4 m or more (1024 on a 6.4 km map). A project file that
names a size keeps it, and changing the grid is a choice, not an update. `land_size` has no default in the file: a
file that names only `terrain_size` is refused with a message that names the missing `land_size`. A finer grid costs
build time and disk (see the table of costs in `examples/berchtesgaden/README.md`, which has the figures with
roads).

`land_size` is not a free choice: the game needs 8 heightmap cells per material cell, as on Livonia and
Chernarus, and the game client crashes on other ratios. Náves rejects any other value and names the right one;
the GUI and `project_set` of `grid.terrain_size` set it for you.

The surface images are cut into tiles of 8 × 8 material cells, so a map has `land_size / 8` tiles per side
(16 with the defaults). Each tile gets a satellite image and a surface mask of 512 × 512 pixels with 60 pixels per
material cell; a larger `terrain_size` therefore means a sharper surface and a longer build.

## `[sources]`

| Field | Default | Valid values |
|---|---|---|
| `dem` | empty | list of paths relative to the project folder |
| `land_cover` | empty | list of paths relative to the project folder |
| `osm` | empty | list of paths relative to the project folder |

`dem` lists the elevation files; where files overlap the first one that covers a point wins. `naves dem fetch`
adds `dem/mapterhorn_dtm.tif` at the front, so it is used ahead of 1° Copernicus tiles listed after it.
`land_cover` the [ESA WorldCover](https://esa-worldcover.org/) GeoTIFF
tiles and `osm` the OpenStreetMap extracts (`.osm.pbf`) that decide the ground surfaces. Both are optional;
Náves downloads them only when you ask it to: `naves landcover fetch` gets the tiles the map needs and adds them to
`land_cover`, `naves dem fetch` does the same for the elevation, and `naves osm fetch` downloads the OpenStreetMap
data of the area (from the Overpass API) and adds it to `osm` when the project has no extract of its own. Otherwise
fetch by hand, for example:

```sh
# land cover, a 3° × 3° tile (here N45 E012); folder landcover/
curl -fO https://esa-worldcover.s3.eu-central-1.amazonaws.com/v200/2021/map/ESA_WorldCover_10m_2021_v200_N45E012_Map.tif
# OpenStreetMap, a regional extract; folder osm/
curl -fLO https://download.geofabrik.de/europe/germany/bayern/oberbayern-latest.osm.pbf
```

Absolute paths and paths with `..` are rejected in all three lists, so a project folder can be moved or
shared.

Náves reads single-band Float32 GeoTIFF files in EPSG:4326 (latitude and longitude on WGS84), tiled or in
strips, uncompressed or DEFLATE-compressed, such as the Copernicus GLO-30 tiles. Anything else is
rejected with a message that says why. Files may be neighbouring tiles; heights are interpolated
across the border between them. A spot that no file covers is an error when you build, not a hole in
the map. The data licence is in [Credits and data licences](credits.md).

### The `osm/` folder: the project's own copy of OpenStreetMap

The extracts listed in `osm` are what an import reads from. The import cuts the part a map needs out of them,
the map's area plus 1 km (real-world) on every side, and keeps it in two files of the project:

| File | Content |
|---|---|
| `osm/copy.osm.pbf` | the elements of the area (all tags kept; user, changeset and timestamp dropped), written the same way every time |
| `osm/copy.toml` | what the copy is made of: one `[[import]]` for every import |

`copy.toml` starts with `format = 1` and `pbf_sha256`, the SHA-256 of `copy.osm.pbf`: a copy whose data
is not the data the manifest describes (an import that was interrupted between the two files) is reported as damaged.
An `[[import]]` has the `window` it read (south, west, north, east in degrees), the `sources` (path as written in
`naves.toml`, the extract's `replication_timestamp` from its header or else its modification time as `modified`,
and its `sha256`), how many nodes, ways and relations it `added`, and whether it was a `refresh`. The windows of all
imports together are the area the copy covers.

Importing a map that moved or grew reads only what the copy lacks; an element that is already in the copy is never
changed, so a map built before and after differs only near the new parts. If an extract has changed since it was
imported (its `sha256` differs), extending stops and asks you to restore the old file or to refresh. A refresh reads
the whole area again and replaces the copy. Both files are written together; a copy with only one of them is
reported as damaged; `--refresh` repairs it. An extract that has no data in the import window is an error that
names the file. Keep both files in version control or back them up with the project. While an import runs, the file `osm/.import.lock`
exists (leave it out of version control); a second import stops with a message naming it, and one whose import is not running any more
(on Linux at once, elsewhere after an hour) is taken over. A manifest with more than 256 `[[import]]` entries is reported as damaged.

### `[[sources.imagery]]`

Satellite or aerial images that become the satellite images of the terrain. One block per file, in priority
order: among equally sharp images the first one listed is drawn on top.

```toml
[[sources.imagery]]
path = "imagery/sentinel2-S2C_T33TUN_20250919T101514_L2A.tif"
attribution = "Contains modified Copernicus Sentinel data 2025"
licence = "Copernicus Sentinel data, free and open"

[[sources.imagery]]
path = "imagery/eox-cloudless-2024.tif"
attribution = "EOxCloudless https://cloudless.eox.at by EOX IT Services GmbH (Contains modified Copernicus Sentinel data 2024)"
licence = "CC BY-NC-SA 4.0"
non_commercial = true
```

| Field | Default | Valid values |
|---|---|---|
| `path` | required | relative path inside the project folder |
| `attribution` | required | one line of at most 500 characters, without control characters; written into the finished map |
| `licence` | required | one line of at most 500 characters, for example `CC BY 4.0` |
| `non_commercial` | `false` | must be `true` when the licence contains the word `NC` (for example `CC BY-NC-SA 4.0`) |

### `[[sources.tree_cover]]`

Measured tree cover density: how much of the ground is under tree crowns. One block per file, in order of
preference: at a place, the first file that has a measurement there counts.
[`naves treecover fetch`](cli.md#naves-treecover-fetch) gets a file from Hansen for places between 80° N and 60° S,
and one from Copernicus for Europe. `naves fetch` and **Get missing data** leave a project alone whose listed file
covers the map plus 1 km of real ground on every side. The forests of
the [vegetation stage](vegetation.md#measured-tree-cover) use these files. Every listed file is credited, used or not, a
`non_commercial` one makes the map non-commercial as with imagery, and a listed file that is missing or cannot be read
stops the build (see [Troubleshooting](troubleshooting.md#vegetation)). When
[all the densities are 0](vegetation.md#turning-them-off), such a file is only a warning, and it is still credited.

```toml
[[sources.tree_cover]]
path = "treecover/eu_tcd_2018.tif"
attribution = "Generated using European Union's Copernicus Land Monitoring Service information, https://doi.org/10.2909/486f77da-d605-423e-93a9-680760ab6791; © European Union, Copernicus Land Monitoring Service 2018, European Environment Agency (EEA); changed by Náves"
licence = "Copernicus Land Monitoring Service data policy: full, open and free access (https://land.copernicus.eu/en/data-policy)"
low_growth = true

[[sources.tree_cover]]
path = "treecover/hansen_gfc_v1.13.tif"
attribution = "Hansen/UMD/Google/USGS/NASA, Global Forest Change v1.13, https://glad.earthengine.app/view/global-forest-change; changed by Náves"
licence = "CC BY 4.0"
```

| Field | Default | Valid values |
|---|---|---|
| `path` | required | relative path inside the project folder |
| `attribution` | required | one line of at most 500 characters, without control characters |
| `licence` | required | one line of at most 500 characters, for example `CC BY 4.0` |
| `non_commercial` | `false` | must be `true` when the licence contains the word `NC` (for example `CC BY-NC 4.0`) |
| `low_growth` | `false` | the data also counts growth under 5 m |

A file is a GeoTIFF with one 8-bit band in EPSG:4326 (latitude and longitude on WGS84): 0 to 100 is the share of the
ground under crowns in percent, everything above 100 means **no measurement** (Náves writes 255). You can list a file
of your own, for example from a national forest survey, in front of the others.

A **sparse** GeoTIFF, one that leaves out strips or tiles (GDAL's `SPARSE_OK=TRUE`), is refused: the missing parts
would read as 0 % tree cover. First make sure that the file has a NoData value above 100, which GDAL fills the gaps
with (`gdal_edit.py -a_nodata 255 in.tif` sets one; without it the gaps are filled with 0, no trees). Then rewrite it
with `gdal_translate -co SPARSE_OK=FALSE in.tif out.tif`.

## `[imagery]`

| Field | Default | Valid values |
|---|---|---|
| `brightness` | 1.3 | 0.25 to 4; factor on the colours of the imagery (Sentinel-2 images are dark for a terrain) |

## `[ground]`

How the ground is decided where neither OpenStreetMap nor the land cover says anything ([Ground](ground.md)). The
two lines are real metres and are multiplied by `scale.height` like every other height; `edge_m` is map metres.

| Field | Default | Valid values |
|---|---|---|
| `edge_m` | 8 | 0 to 32; width of the soft band between two ground classes, in metres of the map; 0 is a hard edge; paths and road beds are always hard |
| `grass_line_m` | 2100 | greater than 0; above this real altitude bare ground takes over from grass |
| `snow_line_m` | the climate's line | greater than 0, or left out; above this real altitude snow covers the ground, also where the land cover calls it bare ground, grassland or moss and where OpenStreetMap draws rock (other drawn OpenStreetMap areas keep their class). Real metres, multiplied by `scale.height`. The climate's line is 2900 m (`temperate`), 1200 m (`cold`) and 4500 m (`dry`) |

## `[roads]`

How the terrain is fitted to the roads.

| Field | Default | Valid values |
|---|---|---|
| `height_solve` | `"joints"` | `"joints"` or `"grid"` |

`"joints"` is the solve the build has always done: one height per road joint, and the terrain shaped towards the
roads afterwards. `"grid"` is experimental and solves the heights of the terrain grid vertices around the roads in one
problem, so what it returns is the terrain the game gets. The findings `road_grade`, `road_not_drivable`,
`bridge_clearance`, `bridge_end_step`, `bank_too_steep`, `bridge_buried` and `bridge_post_floats` say where a rule of
the roads had to give way in that solve, or what its terrain leaves in a bridge's deck. It is slower and uses more
memory than `"joints"`, it is not fitted to the water yet, and the default may change once the two solves have been compared and driven; until then
`"joints"` stays the default.

## `[rail]`

How railways are built (they are built by default, and a project without rail ways gets none).

| Field | Default | Valid values |
|---|---|---|
| `build` | `true` | `true` or `false`; `false` turns railways off: no track, trackbed, platform, level crossing or rail bridge, and no road gives way to a railway. The build is the one of a map without them and warns when the map has railways |
| `max_grade` | 0.04 | 0.005 to 0.10; the steepest grade of a railway, rise over run (0.04 is 4 %), in map metres after both scales |

The height solve keeps the track at or below `max_grade` everywhere the ground lets it, with a change of grade of at most
0.5 % from one piece to the next and no tilt across; where the ground is steeper over a long stretch than the limit
allows, the profile takes the limit and the terrain is cut or filled to it. A railway and the roads of a map are solved
together. `rail_grade` and `rail_grade_change` say where the limits could not be kept.

A railway curve tighter than the tightest arc of its track set (about 115 m for the standard set, as the game's curve pieces give it) is widened toward the outside of the bend to that radius before the track is laid; the ends of a stretch stay where OpenStreetMap has them, and the bed and the earthwork follow the widened line. `build/report.json` (`rail`) tells how many curves were widened (`widened_curves`) and how far the line moved at most (`widen_max_move_m`). The room a railway keeps beside the roads is reported there too: `clearance_before` and `clearance_after`, the runs closer to a road than the clearance (6 m from the track's centre to the road's edge on level ground, more where the ground falls between them) on the line of OpenStreetMap and on the line as it was built (both measured against the room fixed on the line of OpenStreetMap; the runs after the move on the
lines as they were laid, with the crossing zones of the lines of OpenStreetMap, so that a laid line that cuts a road it did not
cross is short along it), each with its stretch, road, place, distance, worst shortfall, length and `summed_m2`, the shortfall
times the length summed over the run. The widening goes outward; only where that cannot reach the radius may an open corner be cut inward as well (as the roads' widening does). A curve may end up widened to a little less than the arc's radius: at least 0.97 times the radius of the tightest arc, the rest being taken by the 1 m the fitted track may stray from the line. The ends of a stretch keep their position, and where a stretch joins the next one in a line also their heading, so that the stretches still join pose to pose; where that is not possible for a stretch, it is widened with a different end heading rather than left out; the next stretch then takes up the turn, or the join is reported as `rail_kink`. A curve too close to an end cannot be widened. Every later step (signals, platforms, level crossings, bridges over roads, the height solve) works on the widened line, not on the OpenStreetMap one. A curve that cannot be widened that far is laid with the small set where that is allowed, or left out and reported as `rail_gap`.

A track whose line runs on into plain track may end up to 0.5 m short of or beyond its OpenStreetMap node when that takes fewer pieces; the next stretch starts where it ends. The same holds for a stretch that goes on through a switch (the turnout, or the stretch after it, starts where the stretch really ends; at a switch that stays plain the diverging stretch starts there too, with the heading of its own line). The end of a line at a cut of the data at the edge of the map needs no closure and is not reported. The end of a line (a buffer stop, the edge of the map, the end of a branch at the branch end of a turnout), a stretch before a bridge or tunnel, a bridge and a node of a level crossing or of a crossing with a road close to 2 cm, so that a piece set that cannot add up to the length is reported as `rail_gap`.

A stretch that continues the track before it keeps that track's end pose (position and heading): after a turnout it starts at the turnout's through port or branch end, after a bridge at the end of the bridge's models. Where the line does not leave that pose the way the pieces can follow (a turnout's through route is straight; the pieces turn by 5 degrees over 25 m at the least), the track leaves the pose with its heading and finds its way onto the line over the next 30 to 240 m, and may stay up to 2 m from the line of OpenStreetMap over the length of that lead-in only (measured against the line of OpenStreetMap, not against the lead-in curve; beyond the lead-in, and at the end, the track keeps to 1 m of the line; a stretch is tried with leads of 30, 60, 120 and 240 m, and last with its whole length, which keeps to 1 m everywhere, before it is given up); A pose that lies off the line by `d` m (a bridge model that ends beside its line, a stretch end that used its slack) gives the stretch after it 1 m + `d` (at most 2 m) at the pose, falling to 1 m by 240 m along the stretch (or by its end, where it is shorter), never over the whole stretch. Only where even that does not fit, the stretch starts again on its own line at the foot of where the track before it ends, with the line's heading there (never under a bridge's deck or inside a turnout behind that point), and the join is reported as `rail_gap` and `rail_kink`. A stretch that no turnout of the switch's ports can follow, or one that is shorter than the turnout, leaves the switch plain track (`rail_switch_plain`). A stretch that does not fit with the heading of its first segment is tried again with the heading of the line over its first 8 and 20 m.

Where a road and a railway cross, the crossing is **level** when OpenStreetMap tags it (`railway=level_crossing` or
`railway=crossing` on a node the two share) or when the ground under the two lines differs by at most 1.5 m (the mean
height within 20 m on each side of the crossing); both are then held at one height, the railway keeping its grade limit and
the road a hump only within its own, and a crossing block (`Rail_Crossing_Block_10` or `_25`, by the width of the road;
`Rail_Crossing_Block_Small` on a narrow-gauge line) lies on the track, with a barrier (`Rail_Crossing_Barrier`) on each
side on roads of class tertiary and above (not on a road that is `highway=unclassified` all along between two junctions;
a tertiary road that goes on as an unclassified one keeps them). A bridge or a junction piece of the road at the crossing means there is no level
crossing: the bridge passes over (a level-crossing tag on a bridge is ignored); a junction piece covers the crossing, with no
block, and the road's surface is held at the rail heads there (in both height solves), so the rails do not stand above it. An untagged crossing over more difference
in height makes a bridge of the road on the higher ground, which keeps 5.5 m over the rail (a railway bridge over a road
keeps 4.5 m); `rail_clearance` reports a clearance that could not be kept.

A piece of track is rigid: it is pitched along the chord of the rail's profile from its one end to the other, so a crossing
never bends it. At a level crossing the road, not the track, rises to the top of the crossing block (0.56 m above the
rail's profile, 0.19 m on a narrow-gauge line) over the width of the bed, with ramps at the road's own grade limit, and
the bed under the block is raised to the road and falls back to the rail's profile just beyond it. The joint height solve
ties the road to the block's top; the grid height solve, which has one ground for both, solves them at one height and then
gives the road its hump and shapes the ground around the crossing again.

A railway that OpenStreetMap marks as a bridge (`bridge=*`), and an untagged railway that passes over a road on higher
ground, gets a chain of the game's rail bridge models in place of track: a `Rail_Bridge_15_End` at each end (the ramp end
outward), `Rail_Bridge_40` as many as fit and `Rail_Bridge_15` to fill, end to end by the models' own end points. The
bridge models are not scaled, so the chain is as long as a sum of them: Náves takes one that covers the line (at most one
short model longer, so an end may stand in the terrain). Where none reaches the line's end, the next piece of track starts
at the bridge's end and the miss is reported as `rail_gap`, at the end of a line or in the middle of it. A bridge shorter
than two ends gets one end or a single model. The chain follows the rail's profile as a straight deck, tilted with it. A
bridge curves only as far as the chords of its models follow the line: where a curve is too tight even for the short
models, no bridge is built, no track is laid over the gap and `rail_bridge_not_built` says so. A double-track line gets
the single-track bridge (the game has no double-track rail bridge), so the second track has no bridge of its own. A
narrow-gauge line has no bridge models and keeps its track over the bridge. An abandoned railway (a trackbed) that is a
bridge gets no bridge: its trackbed ends at the gap on both sides, and `rail_bridge_not_built` says so once for the gap.

Beside the track stand the objects of its points. A `railway=signal` node gets a `Rail_Signals` 1.5 m beyond the edge of
the bed, on the side `railway:signal:position` names (`left` or `right`, seen along the way; anything else, such as
`bridge` or `overhead`, or nothing, goes to the right); `railway:signal:direction=backward` makes it a signal for the
opposite direction (the side is seen from there and it faces against the way). A `railway=buffer_stop` gets a
`Rail_LineBreak_Concrete` (`Rail_LineBreak_Small` on a narrow-gauge line) across the track with its far face at the node.
A `railway=platform` way is a platform: `Rail_Platform_Start`, `Rail_Platform_Segment`s and a turned `Start`, laid along the
way on the side of the nearest railway that the way is on, following the curve of the track at the height of its profile (a
way that encloses the track is no platform). A `railway=station`, `halt` or `stop` node with no platform way within 40 m
gets a 60 m platform of game size (not scaled with the map) centred on it, on both sides of the track for a station and on
the right for a halt or stop; beside a double track the platforms stand outside its bed. The objects are laid only where the
track has a solved profile (not in a tunnel); an abandoned line (a trackbed) gets none, and no platform is laid beside a railway bridge.

## `[water]`

How the [water](water.md) of the map is built. It is built by default, also for a project without this section or from an
older version of Náves.

| Field | Default | Valid values |
|---|---|---|
| `build` | `true` | `true` or `false`; `false` turns rivers, streams and lakes off: no bed, no water, no bridge or culvert that only the water asks for, and nothing makes room for it. The build is the one of a map without them, takes less time, and warns when the map has water |
| `lake_depth_m` | 3.0 | 1.5 to 30, finite; how far a lake's bed lies below its level, in metres |

A reach's level follows the ground it runs on, and it follows the **lower** of its two bank tops as well as its centre
line: a stream on a hillside therefore comes down the slope instead of a bank being built up beside it (a stream or creek under 8 m
wide lies wholly in the ground, see [water](water.md#what-is-built)), and a bank that is
still built is at most a metre above the ground it stands on, wherever its crest really stands on the terrain grid, and falls
away outside at its class's slope; only where a lake backs the reach up may a bank stand higher. A level can come down this
way, never up. The limit has a price on steep ground: the bank on the
downhill side is built a metre high at most and falls away at its class's slope, so where the ground falls faster than
that across the reach, the water can stand over the ground beside the foot of its lower bank; the level is not taken
further down for that. The bed, the banks within the channel's own top width and every vertex in a lake's water are held against
the earthworks of roads and tracks, but not dug under a road, a track or a lot itself (their ground and one terrain cell
on either side); the crest ring outside that width is dug but not held, so a road may shape it, and where a
track ends under the water's surface there that is reported as `rail_in_water`; for a road, `road_in_water` tells the water
that lies on it. The cut beyond a bank
starts at its crest, so no ditch is left behind a bank on a fine grid. Where a reach falls fast, the bed is dug deeper
than its depth under the bank top, so that the ground the game reads on the centre line (by the bilinear reading and by
the triangles of either diagonal) is nowhere higher than the bed's depth under the bank top, and the water keeps its
depth there.

`lake_depth_m` is the depth of every lake's bed below the lake's level: the bed is dug inside the outline and the shore
runs down to it — at 1:5 for its first 5 m from the outline, then at 1:2 — and a lake whose water cannot reach 1.5 m — the
depth a player swims in — is reported ([`lake_too_shallow`](troubleshooting.md)). 1.5 is the
shallowest value; a deeper bed is a longer shore, since the shore's run grows with the depth (a 3 m bed is reached 9 m
inside the outline, a 30 m one at 63 m).

## `[vegetation]`

The seed and the overall density of the vegetation fills; [Vegetation](vegetation.md) says what the stage places. `naves new` writes the section with the defaults, so the
seed of a map is visible in its file.

| Field | Default | Valid values |
|---|---|---|
| `seed` | 0 | 0 to 9223372036854775807; every random choice of the fills starts from it, so the same seed and the same inputs give the same trees |
| `density` | 1.0 | 0 to 4; factor on the density of every fill, 0 plants nothing. The forest and the tree groups are spaced by their crowns: `density` divides the closeness `k` by its square root, so 2 packs the trees closer and 0.5 spreads them. A cold or dry climate thins them in the same way by 0.8 or 0.48 |
| `density_variation` | 0.5 | 0 to 1; how much the density varies across the map. In the forest and the tree groups it makes the stands looser: the closeness `k` of a stand lies between 0.65 and 0.65 + 0.4 times `density_variation` (at most 0.85), and 0 gives every stand the closest `k`. The forest edge, the undergrowth and the scrub get a factor between `1 - density_variation` and 1 on their density (`density` is the upper end), and so does a `[[fill]]` of the forest or the tree groups |
| `belt_pine_sink_m` | `[2.5, 2.9]` | two numbers, `0 <= smallest <= largest <= 20`; how deep, in metres below the terrain, the small Scots pines of the dwarf-pine belt stand (a belt with Náves' own *Pinus mugo* has them only among the small trees of its lowest 100 m), on top of the sink by the slope. Each pine gets a depth in the range, from the seed and its place, so a build repeats. `[0, 0]` sinks nothing. The depth is in metres whatever `belt_pine_scale` is. The belt's pines are the forest model `t_pinussylvestris_1f` (4.85 m box, about 2 m of crown show); where the model catalogue has no such model the belt takes every small Scots pine. Other plants are never sunk. A plant you move or replace in the editor is sunk by what it is and where it stands now: a small Scots pine (size 1) standing in the belt gets the depth of that place, anywhere else, and any other plant, it does not |
| `belt_pine_scale` | `[1.0, 1.0]` | two numbers, `0 < smallest <= largest <= 10`; the scale of the belt's small Scots pines. It applies to the generated belt pines only, not to plants you place or replace in the editor |
| `tree_line_profile` | from the climate | `"alpine"`, `"boreal"` or `"dry"`; how the tree line wanders, thins out and ends, and how dense its stands are (the Vegetation chapter has the table). Without it a temperate climate uses `alpine`, a cold one `boreal` and a dry one `dry` |

### `[[vegetation.band]]`: altitude bands

Which trees grow at which height. Without any `[[vegetation.band]]` the bands of the climate are used (for a
temperate climate: beech, oak, ash, maple, birch, spruce and pine below 800 m, mostly spruce and beech to 1400 m,
spruce and larch to 1800 m, a sparse larch and spruce tree line to 2000 m, a belt of dwarf pines to 2300 m, nothing
above; a cold climate has birch and spruce to 1200 m and a belt to 1350 m, a dry one pine and olive to 1500 m and a belt
to 1700 m). The tree line of these default bands moves to that of the map where tree cover data or the drawn forest
shows one ([Vegetation](vegetation.md)). One or more `[[vegetation.band]]` entries replace that whole table.

```toml
[[vegetation.band]]
below_m = 800.0
broadleaved = 0.6
trees = { fagus = 25, quercus = 12, picea = 30, pinus = 10 }

[[vegetation.band]]
below_m = 1800.0
density = 0.3
trees = { picea = 70, larix = 30 }
bushes = { betula = 1 }
```

| Field | Default | Valid values |
|---|---|---|
| `below_m` | required | the band reaches up to this height in real metres; each band must be higher than the one before; above the last band there is nothing |
| `broadleaved` | 0 | 0 to 1; the deciduous forest floor where this is 0.5 or more, only where no stand decides the floor (see the Ground chapter) |
| `density` | 1 | 0 to 1; factor on the density of the forest in the band |
| `trees` | none | species prefixes and their shares (not negative; only the proportions count); a band needs `trees` or `bushes` with a share above 0; with `bushes` only it is a belt of bushes (the dwarf pines above the tree line, see the Vegetation chapter), with neither it is refused; a prefix matches the start of the species of a model in the tag file, without regard to case |
| `bushes` | none | the same, for the bushes of the band |

The forest floor of a forest cell is the deciduous one where OpenStreetMap says `leaf_type=broadleaved` (or
`wood=deciduous`) for the forest area and the conifer one for `needleleaved`. For an area without a leaf type or a
mixed one the trees of the stand at the cell decide, and the band of the cell's effective height only where they do
not (see the Ground chapter).

### `[[fill]]`: vegetation presets

The vegetation is placed by fourteen presets: `forest`, `forest_edge`, `undergrowth`, `scrub`, `corridor_scrub`,
`orchard`, `vineyard`, `park`, `tree_row`, `hedge`, `tree_group`, `single_tree`, `riparian` and `dwarf_pine` (the bushes of a belt of bushes; without `models` the default temperate belt keeps Náves' own *Pinus mugo*, whose number and scale follow `density_per_ha` and `scale`, see the [Vegetation](vegetation.md) chapter). A `[[fill]]` entry
replaces the default preset with the same `id` as a whole (a field you leave out gets the default of the entry, not
the default of the preset), so write down the figures you want to keep. Spacings and densities are map metres; the
defaults of the temperate climate are a `forest` and a `tree_group` spaced by their crowns (at least 3 m apart; a `[[fill]]` of either gives that up and uses its own `spacing_m` and `density_per_ha`, e.g. 250 per hectare at least 4.5 m apart), an `orchard` in
rows 8 m apart and 6 m in the row, a `hedge` plant every 1.5 m, a `tree_row` tree every 8 m and a `park` tree per
600 m².

```toml
[[fill]]
id = "forest"
form = "tree"
spacing_m = 4.5
density_per_ha = 180.0
```

| Field | Default | Valid values |
|---|---|---|
| `id` | required | one of the fourteen presets; a preset may be replaced once |
| `form` | required | `tree` or `bush`; it decides how far the object keeps from roads, buildings and the like |
| `spacing_m` | required | 0.5 to 1000; no two objects of the preset are nearer than this; along a row (`orchard`, `vineyard`, `tree_row`, `hedge`) the distance between the objects. The spacing limits the density: it cannot exceed about 0.6 objects per square spacing |
| `density_per_ha` | required | 0 to 1000000; objects per hectare of map at `[vegetation] density = 1`; rows and single trees do not use it |
| `max_slope_deg` | 45 | 0 to 90; steeper ground gets nothing (without a `[[fill]]` the forest, its edge and its undergrowth grow up to 60, see [Vegetation](vegetation.md)) |
| `half_density_from_deg` | 35 | 0 to 90; from this slope the density halves |
| `scale` | `[0.9, 1.1]` | smallest and largest scale of a model, `0 < smallest <= largest <= 10` |
| `tilt_deg` | 0 | 0 to 90; the largest tilt of a bush |
| `models` | none | model names (with `\` or `/`) and weights; without any the preset picks from the tag file (species of the altitude band, leaf type of the forest, stand, size, climate). A model that is neither in the game's plant archives of your install nor one of Náves' own (`naves\plants\...`, see [Vegetation](vegetation.md)) is left out and reported (`vegetation_model_missing`). In the dwarf-pine belt any small Scots pine you name here, such as `t_pinussylvestris_1s`, is planted as `t_pinussylvestris_1f` |

Under a cold or dry climate the default `forest` and `tree_group` are thinner (about 80 % and 50 % of the temperate
number of trees). Trees and bushes of the dry climate that need water (date palms, figs, oleander) stand only within 200 m of water or settlement ground.

### `vegetation-tags.toml`

Náves knows what each of the game's plant models is (species, leaf type, size class, stand, climate, and whether it
suits a hedge, an orchard or a river bank) from a tag file shipped with it. A `vegetation-tags.toml` beside
`naves.toml` replaces or adds entries for the game's own models in that file, for example to call a model a different size or species. Only models of the
game's own plant archives (`plants.pbo` and the Bliss, Sakhal and Nasdara ones) and Náves' own can be used: the trees of a mod are
not placed, because the world file would need the mod's addon. It is optional.

One line is one model. A line replaces the whole line of the same model in the shipped file, and there is no way to
remove one: a model that your file does not list keeps its shipped tags (for Náves' own *Pinus mugo* see
[Taking the two models out of the belt](vegetation.md#taking-the-two-models-out-of-the-belt)). The key is the model's
path in the game, in lower case, with the archive prefix and backslashes, as a TOML literal string (single quotes, so
the backslashes need no escaping). Names that differ only in case are the same model; listing a model twice is an error
that names both lines.

```toml
'dz\plants\tree\t_piceaabies_2f.p3d' = { species = 'piceaabies', leaf = 'needleleaved', kind = 'tree', size = 2, stand = 'forest', climate = ['temperate', 'cold'] }
'dz\plants\tree\t_piceaabies_1f.p3d' = { species = 'piceaabies', leaf = 'needleleaved', kind = 'tree', size = 2, stand = 'forest', climate = ['temperate', 'cold'], riparian = true }
```

| Field | Valid values |
|---|---|
| `species` | 1 to 64 characters; the Latin name in lower case |
| `leaf` | `broadleaved` or `needleleaved` |
| `kind` | `tree`, `bush`, `dead` (dead tree, fallen wood) or `stump` |
| `size` | 1, 2 or 3; a size class, not a height |
| `stand` | `forest` or `solitary` |
| `climate` | a list of `temperate`, `cold`, `dry` |
| `variant` | optional: `winter`, `frozen`, `late_fall`, `dark`, `trail_marker`, `summer`, `spring`, `christmas`; a model with a variant is never chosen by default (winter and frozen only in a cold climate) |
| `hedge`, `fruit`, `riparian` | optional, `false` by default: the model can be a hedge plant, is a fruit tree, belongs along water |
| `belt` | optional, `false` by default: chosen by the dwarf-pine belt only, nowhere else automatically. The shipped file marks Náves' own two *Pinus mugo* (`naves\plants\pinus_mugo\...`), which the build packs with the world. The belt takes a marked bush of the species `pinusmugo` of size 1 (the flat one) and one of size 2 (the full-grown one), and only both together. A `[[fill]]` or a tree edit that names a marked model uses it anywhere |

A name longer than 256 characters, a file with more than 100 000 models or a size outside 1 to 3 is an error that
names the file and the line. Models of the game that the file does not tag are never used (see
[`vegetation_model_untagged`](troubleshooting.md)); a tagged model that the installed game does not have is skipped
(`vegetation_model_missing`).

## `[forest_objects]`

How many [forest objects](vegetation.md#forest-objects) the map gets: hunting stands, feeding places, beetle traps,
anthills and wood piles. They need the [vegetation](vegetation.md), which has the forest outline.

Each value is a density per km² of forest, 0 to 50, and counts the random ones; 0 places none of them. Forest is the
forest outline without the dwarf-pine belt and the tree groups. What OpenStreetMap maps (`amenity=hunting_stand`,
`amenity=game_feeding`) is placed anyway and taken off the number. A map with too few good places gets fewer. The seed is
`[vegetation] seed`.

An edit of a forest object is kept in `edits/objects.toml` with an id of the preset `forest`, as
`forest/way/70/0` (a mapped one) or `forest/beetle_trap:1:2/3` (a random one). While the stage is off such edits wait
there, and the build warns. An edited object stays where you put it, also when the build would no longer choose that
place. A model of yours that replaces one stands with its zero on the ground.

A road counts as unpaved when its `surface` tag says so. Without that tag a gravel or dirt road is unpaved.

| Field | Default | Valid values |
|---|---|---|
| `hunting_stand` | 2.0 | 0 to 50; hunting stands, at clearings and forest lines, at least 300 m apart |
| `feed_shack` | 1.2 | 0 to 50; big feeding shacks, 10 m or more inside the forest, 10 to 100 m from a road or path, the ladder towards it, at least 400 m apart |
| `feed_rack` | 3.0 | 0 to 50; small feeding racks, 5 m or more inside the forest, 10 m or more from a road or path, at least 150 m apart |
| `beetle_trap` | 1.7 | 0 to 50; beetle traps, 5 m or more inside the forest, in stands that are at least half conifers, at least 100 m apart |
| `anthill` | 10.0 | 0 to 50; anthills, in conifer stands, in groups of 1 to 3 within 25 m |
| `wood_piles` | 2.0 | 0 to 50; rows of 2 to 5 wood piles (mostly 3) beside an unpaved road or a track with forest on both sides, 1 m from it, up to 2.5 m where something is in the way and up to 4 m on a bend, at least 150 m apart |

## `[rocks]`

How many [rocks](vegetation.md#rocks) the map gets: big rocks, and stones between the trees. They need the [vegetation](vegetation.md).

```toml
[rocks]
density = 1.0
colour = "grey"
```

`density` is a factor on the number of rocks, 0 to 4; 0 places none. The default is 1. The Berchtesgaden example gets
about 78 000 rocks at density 1; a high density on a large alpine map can reach several hundred thousand.

`colour` is the colour of the rocks: `"grey"` (default) or `"bright"`, the bright grey of limestone. Náves does not
know the geology. On a bright map the big rocks are two of the game's wall rocks, and the bare stones are the grey ones
only. Forests keep their mossy stones. Under snow the snow models are used, as the game has no snow version of the wall
rocks. The seed is `[vegetation] seed`.

## `[crosses]`

Whether the [summit crosses, wayside crosses and shrines](crosses.md) of OpenStreetMap are built. They are on by default.

```toml
[crosses]
build = true
```

| Field | Default | Valid values |
|---|---|---|
| `build` | `true` | `true` or `false`; with `false` the map has no cross, and the edits of crosses wait in `edits/objects.toml` |

The table changes nothing else of the build: with it off, the map is the one Náves built before the stage existed, byte
for byte. The seed of what a cross looks like and of its size is `[vegetation] seed`, and the stones at the feet of a
cross need the [rocks](project-file.md#rocks).

## `[buildings]`

How the buildings of OpenStreetMap are built. The building stage is in the code and switched off in this release
(`BUILDINGS_ENABLED` in `crates/naves-core/src/buildings.rs`), so no map gets buildings and the table changes nothing
yet. A project without it has the defaults.

```toml
[buildings]
enabled = true
density = 0.155
seed = 0
```

| Field | Default | Valid values |
|---|---|---|
| `enabled` | `true` | `true` or `false`; whether the map gets buildings |
| `density` | 0.155 | 0 to 0.4; the share of the built-up ground of a village or town that its buildings may cover |
| `seed` | 0 | 0 to 9223372036854775807; the same seed and the same inputs give the same buildings |

## `[weather]`

The weather of the map: the temperature limits the base temperature is clamped into, and the real monthly weather of
the project's place. Without the section a map has the weather and the temperatures of its climate. A new project has
no section; `naves fetch` writes `[weather.real]` along with the other missing inputs, `naves weather fetch` writes it
and nothing else, and a table written by hand needs no fetch at all.

| Field | Default | Valid values |
|---|---|---|
| `min_temp_c` | -20 | a finite number; the lowest temperature of the map in °C, below `max_temp_c` |
| `max_temp_c` | 30 | a finite number; the highest temperature of the map in °C, above `min_temp_c` |
| `real` | absent | the real monthly weather, written by `naves weather fetch` (below) |

### `[weather.real]`

The real weather of the project's place: the mean daily maximum and minimum temperature, the probability of a wet day,
the share of the precipitation that falls as snow, the cloud cover, the relative humidity, the mean wind direction, and the mean
of the daily maximum wind speed, for every month of the year. `naves weather fetch` asks [Open-Meteo](https://open-meteo.com/) for the area of the
project (the reference period 1991 to 2020) and writes the table; the script brings a hot month down towards
`max_temp_c` (a month up to 5 °C under it keeps its value, see [Weather](weather.md#the-limits)), clamps it,
height term included, into `min_temp_c` to `max_temp_c`, and gives the game one weather per month. The table can also be
written by hand or taken from another source: only the rules below are checked, and its `source` becomes the weather
credit of the map.

```toml
[weather]
min_temp_c = -20.0
max_temp_c = 30.0

[weather.real]
source = "Open-Meteo ERA5-Land / ERA5, 1991-2020"
fetched_year = 2026
lat = 47.585
lon = 12.965
ref_elevation_m = 610.0
t_max_c = [2.4, 4.1, 8.6, 13.2, 17.6, 20.9, 22.8, 22.3, 18.4, 13.5, 7.3, 3.4]
t_min_c = [-5.9, -5.1, -1.8, 2.1, 6.3, 9.8, 11.8, 11.3, 8.1, 3.8, -0.6, -4.6]
wet_days = [0.42, 0.38, 0.42, 0.41, 0.45, 0.48, 0.49, 0.46, 0.41, 0.40, 0.41, 0.44]
snow_share = [0.55, 0.48, 0.28, 0.06, 0.0, 0.0, 0.0, 0.0, 0.0, 0.03, 0.18, 0.45]
cloud_cover = [0.70, 0.66, 0.61, 0.59, 0.60, 0.56, 0.52, 0.52, 0.56, 0.62, 0.69, 0.71]
rel_humidity = [0.82, 0.79, 0.75, 0.72, 0.72, 0.73, 0.73, 0.75, 0.79, 0.81, 0.83, 0.83]
wind_dir_deg = [255.0, 250.0, 240.0, 230.0, 225.0, 230.0, 240.0, 245.0, 250.0, 250.0, 255.0, 260.0]
wind_speed_ms = [3.4, 3.5, 3.6, 3.4, 3.1, 3.0, 2.9, 2.8, 2.9, 3.0, 3.2, 3.4]
```

| Field | Valid values |
|---|---|
| `source` | one line of at most 500 characters without control characters and without `*/`; where the values come from. The map writes it as the weather credit of `ATTRIBUTION.txt` and of the mission script, unless it is the source of `naves weather fetch`, which keeps that service's two notices |
| `fetched_year` | the year of the fetch, for the notice the finished map carries |
| `lat` | the latitude of the point, -90 to 90 degrees |
| `lon` | the longitude of the point, -180 to 180 degrees |
| `ref_elevation_m` | a finite number; the real height above sea level the temperatures are downscaled to, which is the height of the point |
| `t_max_c` | 12 numbers in °C from -80 to 60; the mean daily maximum of the month |
| `t_min_c` | 12 numbers in °C from -80 to 60; the mean daily minimum of the month, never above `t_max_c` of the same month |
| `wet_days` | 12 numbers from 0 to 1; the share of the days of the month with at least 1 mm of precipitation |
| `snow_share` | 12 numbers from 0 to 1; the share of the precipitation that falls as snow (water equivalent) |
| `cloud_cover` | 12 numbers from 0 to 1; the mean cloud cover of the month |
| `rel_humidity` | 12 numbers from 0 to 1; the mean relative humidity of the month |
| `wind_dir_deg` | 12 numbers from 0 up to 360; the mean direction the wind comes from (0 is north, 90 east) |
| `wind_speed_ms` | 12 numbers in metres per second from 0 to 100; the mean of the daily maximum wind speed of the month, which is what `naves weather fetch` aggregates, not the mean wind of the month |

Every table has exactly 12 values, January first; a table of 11 or 13 values is refused. A month whose minimum is
above its maximum, a temperature outside -80 to 60 °C, a share outside 0 to 1, a wind direction of 360 degrees or more
and a wind speed above 100 m/s are refused by the field name. The temperatures stay in that range because the script
computes the moist lapse rate from them; the game's own weather stays far below the wind limit.

A table from `naves weather fetch` comes with two notices, which the finished map carries: `Weather data by Open-Meteo.com
(https://open-meteo.com/), CC BY 4.0` and `Generated using Copernicus Climate Change Service information <year>`, with
the year of `fetched_year`. The free Open-Meteo API is for non-commercial use only.

These sections (`[[sources.imagery]]`, `[[sources.tree_cover]]`, `[imagery]`, `[roads]`, `[rail]`, `[ground]`) and the
`climate` line are left out of the file while they are empty or default, so a project of before them loads and saves as
it did. So is `[[mods]]` while the project chooses no mod. `[weather]` is left out only while the project has none; once it is written, it is saved back, also when it only
holds the default limits.

## `[[mods]]`

The mods the [models](gui.md#every-model-of-the-game) may come from besides the game's, in load order. The editor
writes them ([level 0, Mods](gui.md#mods)); you can also edit the file. A project stores what finds a mod on any
computer, never an absolute path.

```toml
[[mods]]
workshop_id = 1559212036
name = "Community Framework"

[[mods]]
folder = "@tents"      # a folder below the mods folder of your settings
name = "Tents"
```

| Field | Valid values |
|---|---|
| `workshop_id` | the Steam Workshop id, above 0; the mod is looked for in `steamapps/workshop/content/221100` |
| `folder` | the name of one folder, without `/`, `\` or `:`, not `.` or `..`, at most 255 bytes; looked for, in any case, below the [mods folder](settings.md#models) of your settings |
| `name` | 1 to 200 characters without control characters; shown in the editor, also when the mod is not found |

Each entry has exactly one of `workshop_id` and `folder`, no mod is listed twice, and there are at most 256. A project
with a mod that is not on your computer opens all the same: the mod is marked as missing, and the models placed from it
stay in `edits/objects.toml` as they are.

`naves build` (and the Build button and the MCP `build` tool) finds the mods the same way and declares them:

- `requiredAddons` of the world's `config.cpp` gets the `CfgPatches` classes of every archive that a placed model is
  taken from, after the addons every world has, the game's first and then the mods' in the order of `[[mods]]`. An
  archive of a mod without `CfgPatches` is a warning.
- `build/mods.json` lists the mods players need, in the order of `[[mods]]`, and notes every chosen mod that nothing is
  taken from. It is written only while the project chooses mods, and holds no path of your computer:

  ```json
  {
    "mods": [{ "workshop_id": 1559212036, "name": "Community Framework" }],
    "notes": ["the mod Tents is chosen but no model of it is used"]
  }
  ```

  A mod from a folder has `folder` in place of `workshop_id`. The build prints the same list.
- For `binarize` the build unpacks some archives of the DayZ Server whole: the roads, the plants, the industrial
  buildings, the Sakhal structures, rail and water, when the map uses a model of theirs. A mod that replaces a file at a
  path of one of these archives is not used there: `binarize` reads the game's file.
- A placed model that nothing holds stops the build when a chosen mod is missing or gives no models (see
  [Troubleshooting](troubleshooting.md#mods)). A missing mod that nothing needs is only a note.

## `edits/overrides.toml`

The old file of `edits/objects.toml` below: it is still read, so an existing project keeps working, and an entry of
`edits/objects.toml` for the same object wins over one here. The editor moves the entries over the first time you
change an object, and keeps the old file as `overrides.toml.migrated` (`overrides.toml.migrated.1`, `.2`, … when that
name is taken). Undoing that first change takes back only what you did, not the entries the editor moved over: they
stay in `edits/objects.toml`, and the old file stays renamed. New edits are written to `edits/objects.toml`. A missing
file means no edits.

Every object that Náves generates has a name that says where it comes from, such as `road/123:1-5/4` (the fifth
object along the road stretch `123:1-5`; the numbers are OpenStreetMap way and node ids). An edit is pinned to that
name, so a build that generates the map again **keeps your edits**.

```toml
[[edits]]
id = "road/123:1-5/4"
generated_model = "dz\\structures\\roads\\parts\\asf3_25.p3d"
generated_at = [10.5, 20.25]
generated_yaw = 0.5

[edits.edit]
kind = "moved"
x = 12.0
y = 21.0
yaw = 0.5
```

| Field | Valid values |
|---|---|
| `id` | the name of the object |
| `generated_model` | the model the object had when you edited it |
| `generated_at` | `[east, north]` in map metres where it was |
| `generated_yaw` | the rotation the object had, in radians clockwise from north; optional (files without it read as 0). It is where a `replaced` edit stands when its object is gone |
| `edit.kind` | `moved` (with `x`, `y`, `yaw` in map metres and radians clockwise from north), `deleted`, or `replaced` (with `model`) |

Every number must be finite (TOML also allows `nan` and `inf`, which are rejected) and every model name must be
non-empty and ASCII. A file that breaks this is refused when it is read, with a message that names the object and the
field.

How an edit finds its object is the same for both files; see *How an edit finds its object* under
`edits/objects.toml` below.

## `edits/objects.toml`

Not part of `naves.toml` either: the models you placed yourself, the changes you made to objects Náves generates,
the bridges you replaced by a model, and the buildings you want back. A missing file means no edits. Positions are
`[lat, lon]` in WGS84 degrees,
rotations are degrees clockwise from north as the editor shows them, and scales are multipliers. Moving the centre,
the extent or the scale of the project keeps everything where it was in the world.

```toml
format = 1
next_id = 4

# a model you placed: a rock, 2.5 times its size, turned by 90 degrees, 1.5 m above the ground
[[model]]
id = 1
model = "dz\\rocks\\rock_big.p3d"
at = [47.5500, 12.9700]
yaw_deg = 90.0
pitch_deg = 10.0
roll_deg = -5.0
scale = 2.5
height = { offset = 1.5 }
earthwork = "none"
by = "user"

# an object Náves generated, moved and turned a little
[[object]]
id = 2
object = "road/123:1-5/4"
generated_model = "dz\\structures\\roads\\parts\\asf3_25.p3d"
generated_at = [47.5500, 12.9700]
generated_yaw_deg = 0.0

[object.edit]
kind = "moved"
at = [47.5501, 12.9702]
yaw_deg = 270.0

# a bridge replaced by another model, at the model's own size
[[bridge]]
id = 3
at = [47.5600, 12.9800]
ways = [9, "u2"]
model = "dz\\bridges\\bridge_stone_25.p3d"
offset_m = -1.25

# a building of OpenStreetMap that the plan dropped, asked for again
[[wanted]]
id = 4
object = "building/way/1234/0"
by = "user"
```

| Field | Valid values |
|---|---|
| `format` | `1` |
| `next_id` | the id the next entry gets; greater than every `id` in the file, and the four lists share the numbering |
| `model.model` | a model path: relative, `/` or `\\` between its parts, 1 to 256 bytes of printable ASCII, no empty part, no `..`, no drive letter |
| `model.at` | `[lat, lon]`, where it stands |
| `model.yaw_deg` | degrees clockwise from north, -360 to 720; the editor writes 0 to 360 |
| `model.pitch_deg` | nose up, -180 to 180, default 0; left out of the file when 0 |
| `model.roll_deg` | right side down, -180 to 180, default 0; left out of the file when 0 |
| `model.scale` | 0.1 to 10, default 1 |
| `model.height` | `"ground"` (default) or `{ offset = metres }`, -100 to 100, above (or below) the ground |
| `model.earthwork` | `"fit"` or `"none"`; left out for the default of the kind |
| `object.object` | the name of the generated object, such as `road/123:1-5/4` |
| `object.generated_model`, `generated_at`, `generated_yaw_deg` | the model, the position `[lat, lon]` in WGS84 degrees and the rotation in degrees that object had when you edited it; they tell whether the object is still the one the edit was made for |
| `object.edit.kind` | `moved` (with `at` in `[lat, lon]` and `yaw_deg`), `deleted`, or `replaced` (with `model`) |
| `bridge.at` | `[lat, lon]` near the middle of the span |
| `bridge.ways` | 1 to 16 way ids of the span: `9` for an OpenStreetMap way, `"u2"` for one you drew |
| `bridge.model` | the model that replaces the bridge |
| `bridge.scale` | ignored: the model is laid at its own size, and a scale an older file has is dropped when the file is saved. 0.5 to 2.0 is still checked, so that a value that never was a scale is an error |
| `bridge.yaw_deg` | degrees clockwise from north; left out to follow the span |
| `bridge.offset_m` | -100 to 100, default 0: above (or below) the deck, in real metres |
| `bridge.earthwork` | `"fit"` (default) or `"none"` |
| `wanted.object` | the building: `building/way/<number>/0` or `building/relation/<number>/0`, the number from its address on openstreetmap.org. One wish per building |
| `by` | `user` (default) or `ai`: who made the entry |

At most 20 000 placed models, 20 000 object edits, 2 000 bridge replacements and 20 000 wanted buildings. Every
number must be finite (TOML also allows `nan` and `inf`, which are rejected) and a model path that is absolute, has a
drive letter, holds `..` or an empty part, or is not printable ASCII is refused when the file is read, with a message
that names the entry.

There is one edit per generated object and one replacement per span: writing a second edit of the same object replaces
the first, and a second replacement within a metre of the first that shares a way replaces it too. A wish for a building
that is wanted already keeps its entry and takes the newer `by`; an id that is not that of a building, and the same
building wanted twice, are refused when the file is read.

**Wanted buildings** are the counterpart of an edit: `naves` drops buildings that do not fit their place, and the
report of the build lists them. A wish names one of them and asks for it again, where the plan would place it, which
counts like a landmark. It has no model and no place of its own, so an edit of the same building (`[[object]]`) is what
counts, and the wish has no effect then. A wish for a building that OpenStreetMap no longer has is a warning of the
build. **Nothing changes yet:** buildings are switched off in this release (`BUILDINGS_ENABLED`), so a wish waits in the
file until they are built.

### How an edit finds its object

A build looks for the object an edit names, still with the model the edit recorded and within 25 m of where it was;
the edit is applied to that one. When the name is gone, because the road was redrawn or the stretch was numbered
differently, the edit follows its object by place: it takes the nearest generated object of the same model that no
other edit took, when that one lies within 25 m of where the edit's object was. An object takes at most one edit.

An edit that finds no object at all was made for something that is gone: it is **kept exactly as it is** in the file,
stands as an object of its own and is reported as `orphaned_edit`. A deletion with no object left to delete is dropped
without a warning.

The same rules apply to the entries of `edits/overrides.toml`, which is the old form of the same edits.

The concrete pipes (`culvert/`) and the slabs that carry a road before a short deck (`apron/`) stay at the height the build laid
them at when you move, turn or replace them, as bridges do; for a pipe at quite another height delete it and place the model there.
Their numbers run on along a bridge or a river: when a build lays one more pipe before the one you edited, the edit goes with
the number, so look at your edits there after a change of the roads.

The poles and towers of [power lines](power-lines.md#editing-poles-and-towers) (names that start with `power/`) are different: their edits
match by name only, whatever the model and however far they have moved, and an edit whose pole is gone places
nothing. While the power line stage is off, as it is now, these edits wait in the file.

A terrain shape can be attached to either: `attached = { model = 1 }` in `edits/terrain.toml` goes with the placed
model 1, `attached = { bridge = 2 }` with the bridge replacement 2, and deleting the entry deletes its shapes.

### What the build does with the models and bridges

A **placed model** stands where its `at` is, turned by its `yaw_deg` and scaled by its `scale`, on the finished terrain
at that point; `height = { offset = m }` lifts it by real metres, so with a height scale of 0.5 an offset of 2 m lifts it
1 map metre. "On the terrain" is the height the game reads there, from the two triangles of a terrain cell. The placed
models come after the objects the build generates in the world file, in the order of their ids.

`pitch_deg` and `roll_deg` turn a model out of the upright. The roll is made first, about the axis the model faces
along, then the pitch, then the yaw. The model turns about its origin, which stays where the upright model has it.
Houses, road pieces, junctions, bridges and panels are built upright: a value set for one of them is ignored and
`naves build` warns, naming the entry. Náves tells a house by the names of its model file and folder (house, barn, shed,
garage, church, barracks and the like), so that also holds for the models of a mod. On a map without roads Náves reads
the road models only to tell whether such a model is one of them; when it cannot read them, it generates the map with
the values as they are set and warns, naming the entry and the reason. The editor's 2D map draws the outline of the
upright model, and its earthwork is made for that outline.

What stands at `at` is the model's origin, the point its author built it around (for a house the floor level at its
door or middle). The world file holds the model's bounding centre, which `naves build` computes from the model. Road
pieces, junctions, bridges and panels keep their own rule, also when you place them: what stands at `at` is their middle
(the centre of the box around the model), as in the game's own maps. That goes for the grey pieces of the 7 m road
(`asf3sakhal_*`) as for the brown ones (`asf3_*`), so one can take the place of the other without moving. So do the poles, towers, culvert
pipes, wires, rails and water that the build generates; one that you place from the list, or put in the place of a road
object, stands at its origin like any other model. A
generated pole that you replace by another pole model keeps the generated rule.

A placed building is listed for loot. The server spawns loot in a building only when the mission's `mapgrouppos.xml` lists it,
so `naves build` writes an entry for every object of the map whose class (`Land_` and the model's file name) is a group
of `mapgroupproto.xml` in the server's `dayzOffline.enoch`. A model the file does not know, such as a building of a
mod, gets none, and without the file no entry is written. The entry alone is not enough: how much loot appears, and
which, comes from the mission's economy files. Those are still Livonia's, so do not count on loot yet.

Any model of the game can be placed. `naves build` takes the models that `binarize` needs from the DayZ game install
(`DAYZ`; the road, pole and plant archives from the DayZ Server as before), only the `.p3d` files it uses, and
removes them again after `binarize`. A model that no archive holds stops the build with its name.

A **bridge replacement** takes a whole span — a bridge OpenStreetMap drew, or one the build put over a dip: the span
whose middle is nearest to `at` within 25 m, and of two such spans the one that shares a way with `ways`. Every object
the span was built from is removed, and the model stands at the middle of the span, turned with it unless `yaw_deg`
says otherwise. The model is laid at its own size, whatever the span's length: it is never stretched or shrunk to the
span, and its ends may reach past the span and lie in the ground. It stands at the deck level, less the deck height of
the model, and `offset_m` above or below that.

An entry that finds no bridge within 25 m is reported as `edit_broken` and the bridge stays as the build makes it; an
entry that lies outside the map is reported as `edit_outside_map` and is not built. Both are kept in the file exactly
as they are, as is a placed model outside the map. `build/report.json` counts what happened in `edits`.

### Earthwork of placed models

The build shapes the ground to what it places there. This earthwork is made by the build on every build and never
stored: it is not in any edit file, and it is not counted in the report as one of your edits.

A placed **road part** — a road piece, a junction or a concrete panel, the models the catalog has an outline for — gets
a pad under that outline, at the ground at its origin: the outline is levelled to the height the ground has where the
model stands, with a 3 m soft edge, so the piece does not stand on a slope with one end in the air. The pad is turned
with `yaw_deg` and scaled by `scale`; the outline itself is the size the game's model has, and a game metre is a map
metre, so `[scale] horizontal` does not change it.

A **replaced bridge** gets a pad at each of its ports: as wide as the deck and 6 m long, at the deck surface there, with
a 10 m soft edge, so the ground meets the end of the deck.

`earthwork = "none"` switches either off. Left out, a road part is fitted and any other model is not; `earthwork =
"fit"` on a model the catalog knows (a bridge model placed as a model, for example) uses the catalog's outline. Any
other model (a house, a plant, a prop, a model of a mod) has no outline in the catalog: the ground is not shaped to it,
and with `earthwork = "fit"` the build warns about each such model, with the number of times it is placed. Shape the
ground under it with an [earthwork shape](gui.md#earthwork) of your own. The catalog has an outline for the pieces of track, the
turnouts, the ramps and the bridges of a railway too (the piece's length by the 4.5 m of the track), so `earthwork = "fit"`
on a placed rail model levels the ground under it like it does under a road part, where the model lies: its origin need
not be in its middle (a 25 m piece of track starts near it); a signal, a barrier, a platform and a
crossing block have none.

## `edits/ways.toml`

Not part of `naves.toml` either: the roads you drew or changed, in the way OpenStreetMap itself stores them (nodes and
ways). A map without OpenStreetMap files is a map whose roads are all in this file. A missing file means no edits. The
editor writes it; you can also edit it by hand or let an AI client write it through MCP.

```toml
format = 1
next_id = 4

# a node you drew: the program writes `u1` as a user id
[[nodes]]
id = "u1"
lat = 47.5500
lon = 12.9700

[[nodes]]
id = "u2"
lat = 47.5510
lon = 12.9720

# an OpenStreetMap node you moved (`base` is where OpenStreetMap has it)
[[nodes]]
id = 3141592
lat = 47.5502
lon = 12.9710
base = [47.5501, 12.9710]

# a road you drew
[[ways]]
id = "u3"
action = "add"
nodes = ["u1", "u2"]
by = "user"

[ways.tags]
highway = "track"
tracktype = "grade2"
"naves:keep" = "yes"

# an OpenStreetMap road you removed
[[ways]]
id = 8421
action = "delete"
base = "0123456789abcdef"
```

| Field | Valid values |
|---|---|
| `format` | `1` |
| `next_id` | the number the next element you draw gets; greater than every `u<n>` in the file, so ids are never reused |
| `nodes.id` | `u<n>` for a node you drew, an OpenStreetMap node id (an integer) for one you moved |
| `nodes.lat`, `nodes.lon` | WGS84 degrees, never map metres |
| `nodes.base` | `[lat, lon]`, where OpenStreetMap has a moved node; left out for a node you drew |
| `ways.id` | `u<n>` for `add`, the OpenStreetMap way id (an integer) for `modify` and `delete` |
| `ways.action` | `add`, `modify` (the tags and nodes replace the original's) or `delete` |
| `ways.tags` | OpenStreetMap tags of the way after the edit, as for any road (`highway`, `bridge`, `layer`, `surface`, ...); none for `delete` |
| `ways.nodes` | the node ids of the way after the edit, in order; a closed way repeats its first node at the end; none for `delete` |
| `ways.base` | a fingerprint of the OpenStreetMap original (`modify` and `delete`), which the program writes |
| `by` | `user` (default) or `ai`: who made the edit |

**Ids.** An integer is an OpenStreetMap id; `u<n>` (`n` of 1 or more) is an element you drew. A drawn way builds as
`user/way/<n>/<part>`. Every position is a latitude and longitude, so moving the centre or changing the extent or the
scale of the project keeps every edit where it was in the world.

**Edits always win.** The build applies the file to what the OpenStreetMap files hold: moved nodes replace the
positions of that node in every way, `delete` removes a way, `modify` replaces its tags and nodes, `add` inserts a way.
If the OpenStreetMap original of a `modify` or `delete` has changed or is gone since you made the edit, the edit is
still applied and the build reports `edit_original_changed` (see [Troubleshooting](troubleshooting.md)).

**`naves:keep` and `naves:plan`.** `naves:keep=yes` means Náves keeps the line as drawn; the editor gives it to every way you draw or change (write it yourself when you edit the file by hand).
The network clean-up does not remove it or move its nodes, the smoothing and the junction merge leave it alone, and
no lot removes or cuts it. It still gets pieces, heights, junction pieces and earthwork like any road, and a bend that
is too tight for the pieces is reported, not rebuilt. `naves:keep=no` hands the way back to the generator, and
road planning keeps it too: a tight-curve zone that touches the way is kept with reason `held`, detail `drawn`. `naves:plan=yes`
lets road planning re-route the way anyway (draw it roughly and let Náves route it); the clean-up, the smoothing and
the lots still keep it. Road planning is switched off in this release, so today `naves:plan` changes nothing.

**`naves:earthwork=no`.** A way tagged `naves:earthwork=no` gets no earthwork: the ground is not cut or filled to it. The
road still gets pieces and heights, and where it then misses the ground the build reports `road_misses_terrain`. Absent or
`yes` means the road gets earthwork. A road that runs on without a break into a way with earthwork keeps its earthwork as a
whole. Ground you shaped by hand with a terrain stroke or shape is kept in every case: where a road wants another height
there, the build reports `road_conflict` ("A road meets ground you shaped by hand ..."), and where a lot wants one there,
it reports the same rule for the lot ("A lot meets ground you shaped by hand ...").

**Lots.** A closed way whose tags make a lot (`amenity=parking`, `amenity=tourist_bus_parking`, `highway=rest_area`,
`tourism=camp_site`, `tourism=caravan_site`, and the places where people walk: `highway=pedestrian` tagged `area=yes`
and `place=square` with a paved `surface`) is a lot, not a road: `add` draws a car park or camp site, `modify`
replaces the outline of the lot with that way id, `delete` removes it. Give the way a node edit for **every node** of
its outline (a lot's corners are not stored as nodes, so the build cannot find them elsewhere); a node without a
position leaves the way out and the build reports `edit_broken`. A `modify` whose tags are no lot any more removes the
lot. The edited lot has no holes; lots that are relations cannot be edited yet. Lots exist only while the lot stage is
on; a map without OpenStreetMap files has the lots drawn in this file alone. The lot stage never removes or cuts a way
with `naves:keep=yes`: a held road inside a lot, or a held access road, stays as drawn.

Every number must be finite, the counts and lengths are limited, and ids must be as above. A file that breaks this
stops the build with a message that names the file and the element.


## `edits/terrain.toml`

Not part of `naves.toml` either: the terrain brush strokes and earthwork shapes you made. A missing file means no
edits. Positions are `[lat, lon]` in WGS84 degrees and every height and size is in **real metres**; the build projects
the positions and multiplies heights and sizes by the project's scale, so the edits keep their meaning when you change
the scale, the centre or the extent.

```toml
format = 1
next_id = 4

# a brush stroke: raise the ground by 1.5 m at the centre of a 12 m brush
[[stroke]]
id = 1
tool = "raise"
points = [[47.5500, 12.9700], [47.5504, 12.9708]]
radius_m = 12.0
strength = 1.5
stage = "ground"
by = "user"

# an area: level it to 612 m above sea level
[[shape]]
id = 2
kind = "pad"
ring = [[47.5500, 12.9700], [47.5500, 12.9710], [47.5508, 12.9710]]
target = { level = 612.0 }
blend_m = 12.0

# a line: a ramp from the ground as it is to 3 m above it, 5 m wide, for the way u3
[[shape]]
id = 3
kind = "ramp"
line = [[47.5500, 12.9700], [47.5510, 12.9700]]
width_m = 5.0
from = { offset = 0.0 }
to = { offset = 3.0 }
attached = { way = "u3" }
```

| Field | Valid values |
|---|---|
| `format` | `1` |
| `next_id` | greater than every `id` in the file; strokes and shapes share the numbering |
| `stroke.tool` | `raise`, `lower`, `smooth`, `flatten` |
| `stroke.points` | 1 to 5 000 `[lat, lon]` points |
| `stroke.radius_m` | 0.5 to 500 |
| `stroke.strength` | `raise`, `lower`: metres at the centre, 0.01 to 50; `smooth`, `flatten`: a share, 0.01 to 1 |
| `shape.kind` | `pad`, `cut`, `fill`, `mound`, `pit` (areas); `ramp`, `ditch`, `embankment`, `terrace` (lines) |
| `shape.ring` | areas only: 3 to 2 000 different points, the last not repeating the first |
| `shape.line` | lines only: 2 to 2 000 points |
| `shape.width_m` | lines only, required: 0.5 to 200 |
| `shape.target` | `pad`, `cut`, `fill`, `terrace`, required, and no other kind: a height |
| `shape.from`, `shape.to` | `ramp`, both required, and no other kind: a height |
| `shape.height_m` | `mound`, `pit`, `ditch`, `embankment`, required, and no other kind: 0 to 100 |
| `shape.blend_m` | the soft edge, 0 to 200, default 10 |
| `shape.attached` | `{ way = "u3" }`: the shape goes with that way of `edits/ways.toml`; `{ model = 1 }` or `{ bridge = 2 }`: with that entry of `edits/objects.toml` |
| `stage` | `ground` (default: before the roads are placed, the roads follow it) or `finish` (after them) |
| `by` | `user` (default) or `ai` |

A **height** is `{ offset = metres }` (-500 to 500, relative to the elevation data at the shape's reference point, not
to anything edited) or `{ level = metres }` (-500 to 9000, absolute). At most 10 000 strokes and 10 000 shapes. Within a
stage the edits apply in ascending `id` order. An edit outside the map is kept and reported.

### What the build does with the edits

An edit has a `stage`, `ground` (the default) or `finish`. A build applies them in this order, each stage in the
order of the ids:

1. The DEM is sampled. `offset` heights are relative to this ground, never to an edited one.
2. The `ground` edits shape it. This is the ground the roads are fitted on, and `terrain_changes` in the GUI and in
   `render` shows what the edits and the roads did to it.
3. The roads are placed and the ground is shaped to them. The core of a `ground` shape is held: a road does not
   change its height, the earthwork does not cross it, and where a road wants another height than the shape has the
   build reports `road_conflict` ("A road meets ground you shaped by hand ..."). A lot does not change it either: where a
   lot covers the shape and wants another height there, the build reports `road_conflict` for the lot ("A lot meets
   ground you shaped by hand ...").
4. The `finish` edits shape the finished terrain. The roads keep their pieces and heights, so where a `finish` edit
   moves the ground away from a road the build reports `road_misses_terrain`.

An edit with nothing on the map is kept in the file and reported as `edit_outside_map`; a shape of a way that is gone
is reported as `edit_broken`. `build/report.json` counts them in `edits` as `terrain_applied`, `terrain_broken` and
`terrain_outside`.

## `edits/ground.toml`

The ground cover you painted on top of what OpenStreetMap, the land cover and the rules decided: a different class
(tarmac over a track, soil on a field), a different soft edge, or both. A missing file means no edits. Positions are
`[lat, lon]` in WGS84 degrees, like in every edit file; `radius_m` is in **real metres** (the map radius is
`radius_m` × `scale.horizontal`, as a brush stroke of `edits/terrain.toml` is) and `edge_m` is in **map metres**, the
unit of `[ground] edge_m`.

```toml
format = 1
next_id = 4

# a stroke: a 6 m brush of tarmac along a track
[[stroke]]
id = 1
points = [[47.5500, 12.9700], [47.5504, 12.9708]]
radius_m = 6.0
class = "tarmac"

# an area: sand ground whose own cells have a hard edge (the cells around it keep their width, see below),
# the ring not closed
[[area]]
id = 2
ring = [[47.5500, 12.9700], [47.5500, 12.9710], [47.5508, 12.9710], [47.5508, 12.9700]]
class = "sand"
edge_m = 0.0

# the eraser: put back the class and the width the map had before the edits
[[area]]
id = 3
ring = [[47.5510, 12.9720], [47.5510, 12.9726], [47.5515, 12.9726]]
class = "auto"
edge_m = "auto"
```

| Field | Valid values |
|---|---|
| `format` | `1` |
| `next_id` | greater than every `id` in the file; strokes and areas share the numbering |
| `stroke.points` | 1 to 5 000 `[lat, lon]` points |
| `stroke.radius_m` | 0.5 to 500, real metres |
| `area.ring` | 3 to 2 000 different points, the last not repeating the first |
| `class` | a ground class id (`grass`, `rock`, `forest_conifer`, `soil`, `tarmac`, `meadow`, `scrub`, `farmland`, `orchard`, `forest_deciduous`, `settlement`, `water_bed`, `snow`, `sand`) or `"auto"` |
| `edge_m` | 0 to 32 map metres, or `"auto"` |
| `by` | `user` (default) or `ai` |

`edge_m` is the width of the band **within the cells it paints**: the band of a pixel is governed by the edge width of
the cell under that pixel. An area painted with `edge_m = 0` is therefore hard on its own side, but the neighbouring
cells keep their (soft) width and still dither toward the area's class on their side of the border. To harden the
whole border, also paint a strip of `edge_m = 0` around the area, or a brush stroke across the border, which hardens
both sides.

Every stroke and area needs `class`, `edge_m` or both; a field that is left out keeps what the cell has. At most
10 000 strokes and 10 000 areas. The edits apply in ascending `id` order, so a later one wins over an earlier one.

### What the build does with the edits

The build applies them to the ground it decided, in this order, each in the order of the ids:

1. The ground is decided from OpenStreetMap, the land cover and the rules ([Ground](ground.md)).
2. The lots are painted (largest first) and then the paths, on top of that ground.
3. **The ground edits** are applied: after the lots and the paths, so what you painted wins over both, and before the
   road beds.
4. The road beds are painted under the placed pieces, which therefore always end up soil with a hard edge.

A class edit marks the cells as edited, which is what the ground palette of a terrain tile weighs (a class with
enough edited cells in a tile gets a material slot). An edit that only sets `edge_m` changes neither the class nor that
mark. `class = "auto"` restores the class that the cell had before the first edit and `edge_m = "auto"` sets the width of
`[ground] edge_m` (not the width the cell had: a path cell stays soft), and `class = "auto"` also clears the mark: overlapping edits are erased in reverse.

The map views of the editor and of `naves mcp` show the edits, so a change to the file is visible without a build.

An edit that covers no cell of the map (also an area too small to contain a cell centre) is kept in the file and the
build warns `N ground edit(s) in edits/ground.toml cover no cell of this map; they are kept in the file and apply again
when the map covers them`; an edit a position of which cannot be projected changes nothing and is warned about as
well. `build/report.json` counts them in `edits` as `ground_applied`, `ground_off_map` and `ground_unprojected`.
