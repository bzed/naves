<!--
SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>

SPDX-License-Identifier: AGPL-3.0-or-later
-->

# Getting started

You need Náves and the external tools from [Installation](installation.md); `naves fetch` downloads the data for
the area of the project, and you can bring your own files instead.

## 1. Create a project

```sh
naves new berchtesgaden --name Berchtesgaden --center 47.585,12.965 --extent 12800
```

This makes `berchtesgaden/naves.toml`. The area is a 12.8 km square around the centre; the default scale of 0.5
turns it into a 6.4 km map.

## 2. Fetch the inputs

```sh
naves fetch berchtesgaden
```

It downloads every input the project lacks and lists it in `naves.toml`: a bare-earth height model from Mapterhorn
(`dem/mapterhorn_dtm.tif` with `dem/mapterhorn_dtm.attribution.txt`), the ESA WorldCover tiles of the ground, the
measured tree cover (`treecover/eu_tcd_2018.tif` in Europe and `treecover/hansen_gfc_v1.13.tif`,
for the forests of the [vegetation](vegetation.md)), the OpenStreetMap data of the area
from the Overpass API (into `osm/overpass.osm.pbf`, imported into the project's copy `osm/copy.osm.pbf`), one
Sentinel-2 scene, and the real monthly weather of the area from Open-Meteo (into `[weather.real]`, whose free API is
for non-commercial use only). A kind that has a file on disk is left alone, so a project with its own tiles gets only
the rest (tree cover: a file that covers the map). A listed file that is not on disk is reported; when its kind is
fetched anyway (it lists nothing that is on disk), the file the fetch writes takes its place and the gone entry comes
off the list, and a fetch that fails keeps the list as it was. A kind that fails is reported, and the others are
fetched anyway. The editor offers the same as **Get missing data** at the top of the Sources section (`naves gui
berchtesgaden`). See [`naves fetch`](cli.md#naves-fetch) and [`naves weather fetch`](cli.md#naves-weather-fetch).

About 340 MB of elevation tiles for this example; the fine print of where the elevation comes from: where Mapterhorn
has nothing finer than Copernicus GLO-30 — most of the world outside Europe and the US — the fetch refuses and
`sources.dem` keeps whatever it listed; `--force` fetches the 30 m fallback. Tiles that only have the fallback
inside a covered region are counted in the output and in `dem/mapterhorn_dtm.attribution.txt`. On a sharper height
model the report's `earthworks_capped` may rise (real gorge walls, which a smoother model hides); that is expected.
See [`naves dem fetch`](cli.md#naves-dem-fetch).

### Elevation files of your own

Download the Copernicus DEM tiles that cover the area (GeoTIFF, 30 m) into `berchtesgaden/dem/` and list them in
`naves.toml`; `naves fetch` then leaves the elevation alone:

```toml
[sources]
dem = ["dem/Copernicus_DSM_COG_10_N47_00_E012_00_DEM.tif",
       "dem/Copernicus_DSM_COG_10_N47_00_E013_00_DEM.tif"]
```

An area can span several tiles; Náves joins them without a seam. If a spot is not covered, the build stops and
names it.

## 3. Build

If the project lists OpenStreetMap extracts of its own in `sources.osm`, import them once first (see
[Ground from real data](#ground-from-real-data)); the build reads only the project's copy, and `naves fetch` has
made it already for the data it downloaded:

```sh
naves osm import berchtesgaden
naves build berchtesgaden
```

The first build in a new project creates a signing key in `berchtesgaden/secrets/`. When it is done, the last
lines name the two folders you need:

```text
Mod:     berchtesgaden/build/@naves_berchtesgaden
Mission: berchtesgaden/build/missions/dayzOffline.berchtesgaden
```

## 4. Load it on a server

1. Copy (or link) the mod folder next to your DayZ server and put its `keys/*.bikey` into the server's `keys/`.
2. Copy (or link) the mission folder into the server's `mpmissions/` and set
   `template="dayzOffline.berchtesgaden";` in `serverDZ.cfg`.
3. Start the server with `-mod=@naves_berchtesgaden`, and use a port other than the default if another server
   or a game is running.

The server log shows `Loading landscape 'berchtesgaden'` when the map loads. New characters spawn in the middle
of the map. Without land cover or OpenStreetMap data the ground is procedural (grass, and rock on steep slopes and
above 2100 m real altitude); see [Ground from real data](#ground-from-real-data). Roads and paths come from OpenStreetMap, see [Roads](#roads); rivers, streams
and lakes too, see [Water](water.md). There are no houses yet. Forests, hedges, forest objects and rocks are placed; see [Vegetation](vegetation.md). Infected and animals only move once the project
has a [navigation mesh](navmesh.md): `naves navmesh berchtesgaden` makes it, and `naves build berchtesgaden` packs it
into the mod.

## Satellite images from real imagery

By default the satellite image that the game shows from a distance is painted from the ground classes. List
GeoTIFF files in `[[sources.imagery]]` (see [the project file](project-file.md#sourcesimagery)) and `naves build`
paints the satellite images from them instead, without baked shading, because the image holds its own shadows. Where
no file covers the map, the class colours are used, and the build says how much of the map that is.

Several files can overlap. Náves measures their colours against each other where they overlap, evens out
differences in exposure, draws the sharpest image where several cover a spot, and fades one image into the next
over a few land cells. The image with the most coverage keeps its colours; a Sentinel-2 image of the whole map
under aerial photos needs no setting. The colours are made 30 % brighter by default, because satellite images are dark next to the game's own terrain; change `[imagery] brightness` to taste.

Imagery comes with a licence. Náves writes the credits of every file that touches the map into `ATTRIBUTION.txt`
(in the mod and in the mission) and a short note into `mod.cpp`. If a file is marked `non_commercial = true`, the
attribution opens with **NON-COMMERCIAL USE ONLY**, the launcher shows it in the mod's overview and the build
warns. A file that does not touch the map gets neither notice nor credit. This is information, not legal advice:
whether you may publish the map is your responsibility.

## Ground from real data

Add ESA WorldCover tiles and OpenStreetMap extracts to the `[sources]` table
(see [the project file](project-file.md#sources)) and `naves build` paints the ground from them. For every cell
of the map the first answer wins:

1. an OpenStreetMap water area (a lake, a reservoir) or a paved car park;
2. an OpenStreetMap ground area: meadow, grass, scrub, farmland, orchard, a forest floor with its leaf type, snow
   and ice, sand, rock (snow above the snow line), and the ground of a settlement. Where areas overlap, the smallest
   one decides;
3. the WorldCover class: tree cover is a forest floor, grassland and wetland are grass, shrubland is scrub,
   cropland is farmland, built-up land is settlement, water is a water bed, and bare ground, snow and moss are
   rock — bare ground is sand on a map whose climate is `dry`. Above the snow line, bare ground, grassland and moss
   are snow instead, because WorldCover is summer data;
4. the slope and altitude rules of the first version.

OpenStreetMap wins over the land cover: a drawn meadow is a statement about that field, WorldCover a classifier.
Real data is never overridden by the rules: grassland on a steep slope stays grass, and a meadow drawn above the snow
line stays a meadow. If the files do not cover
the whole map, the build says how much of it the rules decided and does not fail. Náves reads only the part of
a WorldCover file that the map needs. [Ground](ground.md) lists every class and the tags that give it.

**Import the OpenStreetMap data once.** The build does not read the extracts in `sources.osm`. It reads the
project's own copy of the OpenStreetMap data of the map's area, which `naves osm import` cuts out of the extracts
(the map plus 1 km on every side, see [the `osm/` folder](project-file.md#the-osm-folder-the-projects-own-copy-of-openstreetmap)):

```sh
naves osm import berchtesgaden
```

Run it once before the first build, and again after you move the map or make it larger: it reads only what the copy
lacks. To bring a new or changed extract in, run `naves osm import --refresh`, which reads the whole area again. Without a copy the build stops and says so; so does a map whose area is no longer
inside the copy. A project made before the copy existed needs this one import. A map with no extract in
`sources.osm` needs nothing. The copy is small and is read once per build; a regional extract is read only
by the import. If an extract in `sources.osm` changes later, the build keeps using the copy and reports
`osm_source_changed` (information); `naves osm import --refresh` brings the change in. To find such changes the build
computes the SHA-256 of every listed extract (seconds per gigabyte); the GUI and the MCP tools do not.

The import prints a line to standard error at the start of every pass over the extracts (a regional extract takes
minutes), and the editor shows the same lines in its log. The memory it needs depends on the extracts: about 1.7 GiB at
its peak for the example (Oberbayern and Austria, 1.07 GB of extracts), growing with the extracts' area data, roughly
8 bytes for every node reference of the area ways in them; a country-sized extract needs correspondingly more. It
warns, and goes on, when the headers of the extracts together do not contain the whole area (there is no data in the
copy where no extract reaches), and when the area is covered but `sources.osm` lists other extracts than the copy was
made from (`--refresh` reads them). Only one import of a project runs at a time (the file `osm/.import.lock`); a lock
left behind by an import that was stopped (Ctrl-C) is taken over at once on Linux, elsewhere after an hour. A build, the GUI or an MCP tool that meets a copy that
is just being replaced waits a moment and looks again before it calls the copy damaged.

`build/report.json` has an `osm` key: `kinds` (for every kind of feature on the map its `count`, and `length_km` for
lines or `area_km2` for areas; area relations are counted without an area; the lengths and areas are those of the
whole features that touch the map, they are not cut at its edge) and `imports` (the replication timestamp or
modification time of the extracts of each import). The mod's `ATTRIBUTION.txt` names the date of the data, or the oldest
and the newest date when the extracts differ.

**Place names.** Every named `place` of the copy on the map (city, town, village, hamlet, isolated dwelling, farm, locality; a place that is an area is placed at its centre; an
area with the same `place` value and name as a place node within 2 km of it is that node's area and gives no second name) becomes a location name in the world's config, so that it shows on the in-game map; names keep their spelling.

**Lots get one surface.** Every lot (car park, camp site and the like, see [Roads](#roads)) that is not excluded is
painted as one area: after the decided ground, before the paths and the road beds.
- **Paved or grass.** The lot's own `surface` tag wins; a camp site is grass unless it is tagged paved; otherwise the
  roads that serve the lot decide (the roads removed inside it, its access roads and the roads that pass through it),
  each metre by its way's `surface` tag and, without one, by its road type (asphalt 1 to 3 and street paved, gravel and
  dirt track grass); a lot with none of its own takes the street beside it within reach of a road's earthwork; a lot
  with nothing is grass.
- **The painted ground.** A lot keeps the class its own `surface` tag gives it: tarmac when it says paved, grass when
  it says unpaved. A lot that only the roads inside it, its access road or a street beside it made paved is painted
  soil, because those tags describe the road and not the lot, and a camp site or a lot that no road serves is grass.
  A tile shows the four materials that have the largest shares of it, so tarmac takes one of the four only where a
  paved lot is a large enough part of the tile, and a lot that does not make it appears as soil beside its neighbours.
  Tarmac as a fifth layer does not show in the game (the client takes the layer from the mask's colour and ignores its
  alpha; tested 2026-11-27, also with Livonia's own mask file). A map keeps four ground layers per tile.
- **Smooth ground.** The ground of a lot and one and a half cells beyond its edge is one plane, or, where the ground is
  curved, a gentle quadratic whose curvature is at most that of the gentlest road (a 600 m vertical radius). Inside a
  lot the ground does not go up and down by more than about 0.1 m over 24 m (a lot whose change had to be scaled down
  keeps part of its own relief); only larger areas differ in height. A road's core keeps its own height inside its
  width, a road through the lot is pulled to the surface, and an access road's end is held to it. A lot whose surface
  would move the ground by more than 3 m is scaled down for the whole lot (`lot_move_limited`); a lot on a slope above
  20 % stays that steep (`lot_steep`). A road over a lot that still differs from the surface at its edge is reported
  (`road_conflict`, see [troubleshooting](troubleshooting.md)).

A map made from OpenStreetMap contains OSM-derived data under the ODbL: if you publish it, keep the attribution
that `naves build` writes to `ATTRIBUTION.txt` in the mod folder, and share the derived database alike. The same
file carries the WorldCover (CC BY 4.0) and Copernicus credits. It lists only the sources the build used. See
[Credits and data licences](credits.md).

## Roads

List OpenStreetMap extracts in `sources.osm` and `naves build` also builds the **roads**: the `highway` ways of the
map become the game's own road pieces (asphalt, streets, gravel and dirt tracks, with junctions, end caps and
bridges), laid along the OSM line, and the terrain is shaped to fit them. The pieces are read from the game: the
DayZ Server install needs its `addons/structures_roads.pbo` (the road pieces, the bridges and the concrete
panels); `sakhal/addons/structures_sakhal.pbo` (the bridges `bridge_wood2` and `bridge_concrete3`, and the grey pieces
of the 7 m road, `asf3sakhal_*`, which you can place by hand) and
`addons/structures_industrial.pbo` (the concrete pipe) are read too, and a build without them says so and goes on
without those parts. The rail archives (`addons/structures_rail.pbo`, `addons/structures_rail_bliss.pbo`) are read
for the railways of the map; a build says when they are missing. Folder names are found
in any case (`Addons` on a client install). Náves lists each archive and takes out only the models it needs, once (the
result is cached per user and rebuilt when one of the archives changes, appears or goes). No model of the game is ever
copied into your mod.

What is built, from the `highway` tag:

| OpenStreetMap | Result |
|---|---|
| `motorway`, `trunk`, `primary` | asphalt, 12 m |
| `secondary` | asphalt, 9 m |
| `tertiary`, `unclassified` | narrow asphalt, 7 m |
| `residential`, `living_street`, `pedestrian`, `service` | street, 10 m |
| `track` with `tracktype` `grade1` or `grade2`, or a hard `surface` | gravel, 6 m |
| `track` otherwise | dirt track, 5 m |
| `track` with `tracktype` `grade4`, `grade5` or a very bad `smoothness` | dirt track that must only be walkable |
| `service` with `service=driveway` or `parking_aisle` | only painted on the ground, 3 m (but see bridges below) |
| `path`, `footway`, `cycleway`, `steps` | only painted on the ground, 1.6 m (paving where it runs over a settlement and its `surface` says paved, see [Ground](ground.md)) |
| `sac_scale=demanding_mountain_hiking` | only painted on the ground, 1 m |
| `sac_scale=alpine_hiking` or harder, `trail_visibility=bad` | nothing |

A `highway=pedestrian` line is a street: a lane where only people walk is built like a `residential` street, with
the same pieces, joins and findings, and a house may front onto it as onto a residential one. Its `surface` tag only
decides the paving of the road, as it does for any other road. Tagged `area=yes` it is no line but a paved place, a lot
like a car park (see *Lots* under [Roads](#roads)).

A `sac_scale` grade of `hiking` or `mountain_hiking` changes nothing: a path is the 1.6 m footpath it is, and a
`track` or a road above it keeps what its other tags make it. In the Alps mappers put the grade of a marked trail on
the forestry road that belongs to it, and that road is built.

`access` and `motor_vehicle` tags do not matter: a forestry road in a national park is still physically a road.

**A driveway with a bridge is a road** where the bridge is the way from one road to another: OpenStreetMap often tags the short
bridge in the middle of a road as a driveway. The driveways that lead to it (up to four on each side) become
streets with it. A driveway bridge stays painted where it leads only to a yard, where it lies in
a car park or another lot, and where the roads join its two ends by a short way themselves (300 m, or three times the way over the
bridge). So does a track with a bridge that a demanding hiking grade (`sac_scale=demanding_mountain_hiking`) makes a
trail. The build
tells them as `bridge_painted`.

The terrain is **held to a slope limit around every road**: a road on a valley side gets a bench, a road across a
valley an embankment, a road through a ridge a cutting. On gentle ground a cutting is 45° and an embankment 34°; on a
steeper hillside both get steeper with the natural slope, up to 63° and 45°. A cutting in a steep hillside can
therefore be too steep to walk up, while the downhill side can always be left on foot. **On steep ground the uphill
side of a road may be a rock face:** where the original ground rises more than 35 % across the road (measured 10 m to
each side of the road, as the median over the pieces within 25 m), the cutting is as steep as the terrain grid allows,
one cell wide, and nobody can walk up it. A player can then no longer always walk off a road on its uphill side. The
ground under a junction without a junction piece lies on the junction's plane (tilted along its through road, see below), in a circle of half the width
of the widest road plus one cell. **Roads close together keep their own ground:** where two roads, or two legs of one
road, at different heights come closer than their level strips, each keeps the terrain inside its own width and the
height difference becomes a face one cell wide between them; the vertices just outside a road's width that both need
go to the road whose edge is nearer, a tie to the road of the higher rank. The ground under a junction patch never
takes a road's own width. Where roads at different heights are less than about three cells apart, more pieces miss the
terrain slightly than before, and both roads can miss; a finer terrain grid lowers this. More footpaths beside such a
rock face are reported as too steep to walk (`path_too_steep`). Only where the widths of two roads at different
heights overlap is it a conflict (`road_conflict`). The earthworks reach only as far as they are connected to the road
(up to 60 m); a cliff beyond stays a cliff. The result is checked on the final terrain: a road that vehicles cannot
drive, a piece that hangs in the air or is buried, a path that is too steep to walk, a road in a lake. Every finding
is a line in the build warnings and an entry in `build/report.json`, with the numbers of the network.

**The heights of all roads are solved as one problem.** Every height of every road, and the height and tilt of every
junction, are found together, not road by road: the build looks for the heights that keep the roads close to the
original ground and smooth, and keep every rule below. A rule that cannot be kept everywhere is broken as little as
possible, and where it is broken it is a finding (see [troubleshooting](troubleshooting.md)). The result does not
depend on the order of the roads, and a build gives the same heights every time.

**Where roads meet, they meet at one plane.** Every junction (a junction piece, a crossing without a junction
piece, a road that ends on another) has one plane: its height at its point starts as the median of the original
ground within 10 m of it, and it tilts along the road that runs through it (below). Every road that reaches the
junction is held to that plane, the through road at the junction piece as much as the side road at its end, so a road
no longer inherits the height error of the road it meets. A junction is pulled to the ground, not fixed to it: where
two junctions are too close together for the difference of their ground heights (the steepest grade the road between
them may have is nine tenths of what vehicles manage), they move toward each other, as far as it takes, and the roads
around them with them. A road is held at one joint where it passes a junction (where the road runs from a bridge deck to its next joint through a patch with no joint in it, at the strip's height between them, nearest the junction; other roads are held at joints only), at its end where it ends there, and a junction piece lies on its plane, which leans along the through road (below) and is level where there is none; roads that merely pass near a junction (a parallel street, a road on a bridge above) are not held to it. The road between two junctions is measured from the joint that holds one height to the joint that holds the other. Joints of a road less than a metre apart (the overlapped straights of a long road put two a few centimetres apart) are one height. What cannot be kept at all is the `junction_too_steep` finding.

**Junctions on a slope lean with the road.** A junction is not level on a hillside: its plane tilts along the road that runs through it (a junction piece's own axis, the road on top at a crossing without a junction piece, the road a chain ends on) by the slope of the original ground under that road (measured along the road over 25 m either side), at most 8 percent, and has no fall across the road. The limit is the fall across that a road is aimed at: the junction's tilt is the fall across every road that meets the through road there, and those roads have no fall across of their own. The tilt, like the height, is pulled toward the ground's and not fixed: where the roads around a junction need it, it is flatter. The joints of a junction piece, the end of a side road and the ground patch under a crossing lie on that plane, so two junctions only a few metres apart on a slope are connected by a road that climbs instead of a step. A crossing where all roads end, and a junction on a roundabout, stay level (a roundabout has its own plane, which the solve does not change).

Between a free end and a junction a road is at most **6 % steep** (asphalt and streets; gravel and dirt tracks keep their
own limit, so a steep track is not lifted out of the ground, and between two junction heights the road's own grade limits
apply). The same 6 % holds on the pieces of a road that pass within 12.5 m beyond its edge of where another road ends on it (that road's end lies on
it, within a metre of its edge); a road that ends beside it without reaching it, such as a dead end a few metres up the
slope or a road that ends at a junction the first road only passes near, does not count. A road is gentler in a tight bend: the inner edge of a bend is
steeper than its centre line, so the bend's grade is lowered to keep that edge within the family's aim.

**A road follows the ground, smoothly, within its limits.** A road keeps to its family's grade (its aim) where the
ground lets it. Where the ground asks for more, the road becomes steeper than its aim, the more the steeper the ground
is, but not steeper than the limit of its family, nine tenths of what vehicles manage, unless nothing else is possible;
it is then amber in the Drivable layer, not red. The grade of a road may not change faster than the vertical radius
of its family allows (600 m on asphalt 1 down to 60 m on a dirt track), and a bridge deck is level, so the road
before and after it bends into it within the same radius. Within 25 m of a junction or the end of a bridge deck a short
ramp is fine: the grade may change by up to 10 % at one joint there (a road that passes through a junction's patch gets
a joint where it enters the patch, held to the junction's plane), so the road closes a small height difference to the
deck or the junction in a ramp inside its grade ceiling, not in a step; both values are estimates, not yet driven in
the game. Where nothing else is possible, the limit is broken as little as possible and `road_grade` says where.

The terrain grid is coarse (a cell is 6.25 m on a 6.4 km map at `terrain_size = 1024`, and never less than 4 m, see [the grid](project-file.md#grid)), and every cell under a road takes the road's height
for a margin of one and a half cells beyond its edge. **Roads closer together than that** (the two legs of a hairpin,
streets side by side) cannot differ in height, so the solve ties them to one height before the terrain is shaped,
side by side: each spot of a road with the nearest spot of the other. Beyond that distance two roads may differ by the
step one cell can hold. **Roads are tied only where the ground lets them:** where the original ground under two
roads side by side differs by more than that step and a metre (a hairpin on a steep flank), they keep their own
heights, and the terrain under one of them is still wrong; those places are the `road_misses_terrain` and
`road_not_drivable` findings that remain. Roads that meet at a junction at an angle are tied only near where they
meet, and roads that leave a junction side by side are tied like any others. Only a bridge and the road it crosses
(within 50 m of the crossing), and the two ends of a road that leaves and re-enters one junction, are never tied to
each other.

**What is not built:** tunnels (they need terrain holes; the road ends in end caps at the portals and the build
says so), except a tunnel of at most 40 m that a bridge crosses: that one is built as an underpass, an ordinary road
below the bridge, which keeps the bridge's clearance over it (`tunnel_made_underpass` says which one). Junctions at an
angle other than 90° are not built either (the game has only right-angle junctions; the side road bends to the OSM
line after the junction), and neither are houses and trees.

**Which junction piece is used.** A T crossing needs the game's T piece for the pair of surfaces. For a crossing of two
roads the game has an X junction for the pair with the roles swapped (the street crossing an asphalt 1 road has only the
asphalt 1 road crossing a street); that piece is used, turned by 90°. A T crossing is never swapped. The game's T
piece for two dirt tracks is not used: it is a white concrete slab, so two dirt tracks always meet overlaid.

**One road through a node.** Two roads of one surface that meet alone at a node (a bridge cut from its way, a way that
only changes bridge, tunnel or layer there) are one road up to a bend of 150°, so a bridge that begins in a bend does not
split the road. Nodes with three or more roads keep a 45° limit for choosing the through road.

**A junction piece only where the roads meet it.** The game's pieces are right-angled: a straight through road 12.5 m
long with one or two side ports at 90°. A piece is used where the side road leaves the through road at 70 to 110
degrees and the through road turns by less than 10 degrees within the piece (6.25 m either side of the crossing).
Anywhere else the roads are overlaid as described next and the build reports a `junction_angle_overlaid` finding with
both angles. A crossing whose angles cannot be measured, because one of its roads is a point there, keeps its piece.

**Where the game has no junction piece for a pair of road types** (most pairs of different surfaces, and gravel with
gravel), one road lies on top of the other. The higher road is the one of the better surface (asphalt 1, asphalt 2,
street, asphalt 3, gravel, dirt track); of two of the same surface the longer one. It runs on unchanged. A lower road
that ends on it stops under it with its end cap there, as the official maps have it: the game's `*_6konec` pieces draw
the road and fade it out, and the build places the cap by the line at which the road is still visible, so that the road
looks connected to the one it ends on. Where the two surfaces look alike (the town street and asphalt 1 have the same
grey), that line goes into the middle of the road that runs on and the two read as one road; where they differ in
colour (the street on asphalt 3, asphalt on gravel), it goes only 0.5 m inside that road's near edge, so that no
half-faded strip shows across it. The cap's fully faded end stops at that road's far edge. How far along a cap its road is visible
differs between the surfaces, because their textures fade at different rates: it is 3.39 m along a motorway cap,
2.30 m along asphalt 2, 1.96 m along asphalt 3 and 1.97 m along a town street, so those caps reach far into the road
they end on; the dirt track's and the gravel road's fade out over their whole length, and the official maps' place for
their faded edge — 0.45 of the half width from the centre line, a little under half a half width past the near edge,
2.1 m past it is the median — reads right for them, so they keep it. The cap's opaque edge is placed by choosing its
depth: the build searches the depths on the road's own line in steps of 0.1 m, fits the part at the best depth and at
the depths within 3 m of it, and keeps the fit whose cap lands nearest that place. Where the cap does not fit (a road
too short before the crossing, or a flat angle at which its 6.25 m cannot put the visible line on the road while the
opaque part stays within it), the end is cut square and both corners lie at least 1 m inside the higher road's edge, as
before, and an end that no depth hides is placed where it shows least and the build reports `overlay_end_shows`. A road
whose surface has no cap keeps the square end throughout, and a road fitted at its other end to a junction piece keeps
the default depth there (because another start would move its pieces off the piece's port). A lower road that crosses it (two higher roads that leave it on opposite sides) is interrupted: it ends under one edge and starts again under
the other; two higher roads that leave it on the same side (a fork) do not interrupt it, they end on it. A road that
ends on a road that runs on lies under it, whatever its surface: the road that runs on is the one on top, without an
end cap on the road that ends there and with its end wholly on the road above. The road that runs on is held on the
junction's plane where it passes the crossing, at every joint of its own that stands in for an entry or an exit of
the junction's patch, so that the two surfaces meet at the depth the rule asks for. Under the higher road the lower
road is 5 cm below its surface, across the higher road's whole width and not only at the end, so the two surfaces do
not flicker and the lower road does not rise through the higher one where it comes down a slope onto it. A road that
ends there is held at the edge of the other road's band whatever earthwork that costs, so that its last metres follow
the plane; a road that only passes is held there only where that costs at most a metre of earthwork, and neither is
held at a crossing whose height is given by a levelled bridge. An end that still rises through the road above there is
reported as `overlay_end_above`, with how far it lies above it. The ground there lies on the junction's plane like under
any junction. A piece of road between two such cuts that is shorter than half its width is left out, and the
build says so. These overlaps are intended; they are not `road_conflict` findings and not `join_without_junction`.
`join_without_junction` is left for crossings where no road runs through (several roads of different surfaces that all
end at one point).

**A road that OpenStreetMap draws twice** (two ways on top of each other)
is placed once. Two roads that run along each other for at least 25 m, with their centre lines
closer than half the width of the narrower road and their directions within 15° of each other, are taken as one road:
the higher one (the rule above: better surface, then the longer, then the lower way id) stays, and the part of the other
that runs along it is not placed. Where the lower road goes on after that part, it ends on the kept road under the
overlay rule above (the kept road is cut there so that the two meet at a crossing). Each dropped part is reported as a
`road_duplicate_dropped` finding in the middle of the part. Only roads are compared; paths (sidewalks, for instance)
stay. A bridge is compared only with bridges and a tunnel only with tunnels, and is never cut: a bridge that runs along
another one for at least 25 m is not placed at all.

**How a row of pieces follows its line.** The pieces are fixed models, the tightest curve has a radius of 10 m, and
OpenStreetMap draws bends tighter than that. A row is chosen for how well it meets what the road ends on, how far it
lies from the line at its worst place and how far the line lies from the row at its worst place (distances beyond 4 m
count against it).
At a bend that no row can follow, the road runs a few metres beside the line or cuts the tip of the bend. Check hairpins
on the map and, if the road matters there, change its line (see [Editing road lines](gui.md#editing-road-lines)). Over
the last metres a row turns towards the heading it has to end at: over 10 m, and over 30 m to the deck of a bridge,
which stands above the ground.

**Junctions move to close a road.** A road that cannot reach the port of a junction piece (it would end more than 0.5 m
from it, a `road_gap` finding) is tried again with that junction moved along its through road, in steps of 6.25 m up to
25 m, first to one side and then to the other. The first position at which the road closes is taken, else the one with
the smallest gap if that is smaller than before. The network is then placed again with the moved junctions and the
result is kept only if it has fewer gaps, loses no junction piece and adds no join without a junction. A through road
never ends further from a junction that was moved than it did before (beyond the 0.5 m): a move after which it does is
taken back and the network is placed once more, and if that does not hold either, nothing is moved. A moved
junction keeps a junction length (12.5 m) from its neighbours on the road and stays off bridges; a junction on a
roundabout ring is never moved. A junction that moved sits up to 25 m from where OpenStreetMap has the crossing. This
makes the placement take about three times as long.

**Roundabouts.** A closed loop of roads tagged `junction=roundabout` (or `junction=circular`) is built as one ring: a
closed loop of the game's arcs and straights, with no junction piece on it, lying on top of every road that joins it
(whatever their surfaces; they end under its edge by the overlay rule above). The ring lies on **one tilted plane** that
follows the slope: the plane is fitted to the original ground under the ring's road (a band as wide as the road, least squares), and its tilt is cut down to
the steepest grade the ring's road may have. The build shapes the ground under the road and one cell beside it to that plane (the ground inside the ring keeps its height), so
a ring on a steep street needs no large flat bench, and the roads that join it end at the plane's height (the lower
5 cm below, as above). A ring whose centre line is tighter than the tightest arc of its surface (10 m for the game's
own roads) cannot be laid out with the game's pieces; it is taken as a **plain crossing**: the ring is left out and the
roads that joined it meet at one point at its centre, with a junction piece where the game has one and the overlay
rule elsewhere. This is the common case on a map at a small scale (a mini roundabout of 9 m radius is 4.6 m at half
scale). A ring is also taken as a plain crossing when its radius is below 10 m on the map (about 20 m in reality at
the usual scale), whatever the pieces allow, so that "small roundabout" is one number: a 9 m ring of a surface whose
tightest arc is 8 m is a plain crossing, a 12 m ring stays. Each ring that is turned into a crossing is the finding
`road_roundabout_collapsed`, at its centre. An open arc of roundabout ways, a loop with a way in it that is not tagged as a roundabout, one that a third
roundabout way leaves, and one with several surfaces are not rings; they stay ordinary roads. A **turning loop**, a road
that ends in a loop through its own node (one stretch that starts and ends at the same point, no roundabout), is held to
the same radius: a smaller one cannot be laid out either, so the loop is left out and the road that led to it runs on to
the loop's centre and ends there, as its continuation (`road_loop_collapsed`, at the centre). A larger one stays.

**The clean-up of the road graph.** After the roads that are drawn twice have been dropped and before anything is
built on the graph, the build cleans it in four steps: sidepaths that run beside a road, short dead ends, junctions
that lie close together, and junctions on the end of a bridge. Each change is a finding of its own (information, at the
place of the change) and nothing is changed that is not reported; no step ever splits the network into more connected
pieces than it had. **Sidepaths:** a road or track of a lower family (asphalt before gravel before mud) that
runs beside a road of a higher family, within 15 m of it and on one side of it, for at least 30 m
(for any length beside a road tagged `foot=use_sidepath`), is removed where it disturbs. The run is the whole part that
stays within 15 m, also where the track bends towards the road to join it; at least 30 m between its first and last metre that heads the way the road
does must be along the road (any length beside a tagged road), so that a road that joins at an angle is no sidepath. It disturbs when, along the part that heads along the road, the two
earthworks (half the road's width and the shoulder ring of one and a half terrain cells on each side) overlap or leave
less than one cell between them, or when it passes a bridge of that road (the bridge's length and one cell at each
end; a bridge of another road does not count). A run that keeps its distance and passes no bridge stays, and the
`road-analysis` example lists it as `clear`. A run that crosses the road is not removed across the crossing, and a run
between two roads is judged against the nearer. Footways, paths and cycleways are painted strokes, not stretches of
the graph, and are not touched. Nothing that met the removed part is lost: a road that joined it goes on along its own
direction to the road (if that is within 30 m), the rest of a track at the end of a removed part meets the road at a
shallow angle ahead of that end, and the road is cut there by a new node. A node of the road within 12.5 m (the length of a junction piece) is used instead
of a new one, two new nodes on one road piece are 12.5 m apart, and no node is made within 12.5 m of the end of a bridge (a road
piece shorter than 25 m between two bridges or tunnels is not joined at all). The road must be within 15 m of the joint
(measured to the nearest point of the road; beside a bridge, to the nearer end of its deck); the connector to the place the joint moved to may be up to 30 m long. The removed run's stretch keeps its id and the pieces
that follow the first are named `<id>/side<n>`. Where a connector would cross a third road (also one that moved onto
another new junction) or be too long, or the road is out of reach, the run next to
the joint stays (the `road-analysis` example lists it, with `crosses` or `would_disconnect`); no removal may cut a connected piece of the road network
off from the rest (`would_split`). A rest of the run's own stretch is never joined back to the junction it started from: such a run stays (`loops_back`), for instance the lower leg of a switchback. A dead-end side street whose short rest at a junction would be left is removed whole instead of being joined to the road. Each removed part is a finding (`road_sidepath_dropped`).
**Dead ends:** a dead-end stretch (a road cut at the edge of the map is not one) shorter than 6 m that is not drivable, or is drivable and
shorter than its own width, is not placed (`road_stub_dropped`); the last of several short pieces that hang on one junction stays; a short stretch that stands alone, a bridge and a
roundabout are left alone, and points of a line closer than 0.5 m to the point before are merged into one (the ends stay; the `road-analysis` example lists each).
**Close junctions:** junctions joined by a stretch shorter than 6 m become one junction (`road_junctions_merged`),
on the node whose roads rank highest (or on the end of a bridge or tunnel, which never moves, or on a junction that is joined to such an end by a stretch shorter than 6 m); the short stretch between
them goes and the roads that met there end at the merged junction, straight for their last 6 m. A group of such junctions
is merged only if they all lie within 12 m of each other and no roundabout, no longer stretch between them and not two bridge ends
are among them, and none of the straightened roads would cross another road; otherwise it is left as it is and reported (`road_junctions_not_merged`, information). Junctions that a merge itself brings closer than 6 m are reported the same way.
**Bridge approaches:** where three or more roads meet on the end of a bridge deck, the junction is moved 8 m off the
deck. If the bridge's road goes on, the other roads are taken off the deck end and joined to the road 8 m beyond it
(the road gets a new node there; its first 8 m are a stretch named `<id>/approach<n>`; this is refused with `no_room` if another deck, tunnel or closed loop ends at that junction); this needs the road to go on for
at least 8 m plus 12.5 m, or exactly 8 m to the next junction (a road of 8 m within 0.5 m counts as exactly 8 m: the
other roads then join its far end, which can be up to 0.5 m less than 8 m from the deck end), and no moved road may
cross a road it did not cross before. That crossing is counted only against roads that touch none of the nodes
involved, so a crossing with a road that meets the deck end, the new node, the far node of the moved road or the far
end of the road is not seen. If the bridge's road ends at the junction (a T), the last 8 m of the bridge become an
ordinary stretch of the same road, but only if the bridge stays at least 24 m long, no other bridge, tunnel or closed
loop ends at that junction (a junction where several decks end stays as it is), and no road passes under the part that
is cut off. Otherwise nothing changes and the place is reported with the reason `no_room`, `bridge_too_short` or
`road_below` (`bridge_end_at_junction`). The findings are `road_sidepath_dropped`, `road_stub_dropped`, `road_junctions_merged`, `road_junctions_not_merged` and
`bridge_approach_made` (information), and `bridge_end_at_junction` (warning: a junction on a bridge's end that could
not be moved off it). A bridge that is plain road — an embankment or a fill, with no part at all — is not reported:
there is no deck whose end a junction could sit on, and the junctions at its ends are what levelling and filling make. The tag `foot=use_sidepath` on a road is read from
OpenStreetMap for the sidepath step. The tag `oneway` is read as well (`yes`, `true`, `1` and `-1`, `reverse`; a roundabout and a motorway are one-way without it) and kept on every road and stretch, for later steps that look for the two carriageways of a divided road; it changes nothing in the build yet. A project's OpenStreetMap copy made before this release has no `oneway` tag: refresh the OSM copy of the project to get it. After the refresh, a `modify` or `delete` edit of a way that has a `oneway` tag reports `edit_original_changed` once (the original's fingerprint now includes the tag); the edit is still applied. The program does not print a severity: "information" means there is nothing to
fix, "warning" means a place worth a look.

**Tight curves can be planned (switched off in this release).** The stage exists but is off (`REROUTE_ENABLED`):
nothing is planned, the roads are left as OpenStreetMap draws them, and `roads.planning` in `build/report.json` says
`{"enabled": false}`. With the stage on, after the clean-up and before bridges are fitted (and before the smoothing,
when that is on), the build looks for curves tighter than the tightest curve piece of their road type and re-routes
them with a curve the pieces can build. A curve zone is the tight run plus two minimum radii of road on each side. The
road keeps its place at junctions, dead ends, the ends of a deck and the cut of a closed loop, and the direction in
which it leaves a junction does not change; inside the zone a node where a road merely continues moves with the line.

What a planned road may do:

- it keeps its road type's minimum radius (the tightest arc piece, times 1.05);
- it is not steeper than the road as drawn (the mean rise between its ends) or, where the drawn line is gentle, than
  the aim of its type (8 % on asphalt 1 up to 25 % on a dirt track). A route that needs more is tried again with the
  limit raised in three steps up to the type's ceiling (27 % on a street, 45 % on a dirt track), and the finding says
  how much steeper than drawn it is;
- it strays at most three minimum radii (about 30 m) from the drawn line and keeps out of another road's earthwork,
  except where the drawn line already runs near it;
- it crosses a stream only as often as the drawn line does (the `waterway=stream`, `river` and `canal` ways), and it
  does not enter water that the drawn line avoids.

A curve that cannot be planned keeps the line OpenStreetMap draws and is reported; nothing else in the graph changes.
With the stage on, roads inside a planned curve move by up to three minimum radii, so edits to the road objects that are
keyed by slot may no longer find their object (`orphaned_edit`). The findings are `road_curve_planned` and
`road_curve_not_planned`; `build/report.json` has `roads.planning` (`zones`, `skipped`, `kept`, `tight_before_m`,
`tight_after_m`, `max_stray_m`, `steeper_than_drawn`, `reverted` and `states`, and every zone with the kinds of its
two anchors, the junction and the partner zone where the bend passes a junction, its radius before, wanted and
after, its grades, relaxation steps, earthwork, outcome, the kept reason and its detail), and the build prints one line with the zones,
the tight length before and after, the largest move and the legs steeper than drawn. The progress output (also the one
the MCP `build` tool returns) has a line `Planning the tight curves (0.4 s)` with the time the stage took.

**Lots: a car park, a camp site or a square gets one surface and smooth ground.** Car parks,
camp sites, places where people walk and similar areas are *lots*: an area tagged `amenity=parking`,
`amenity=tourist_bus_parking`, `highway=rest_area`, `tourism=camp_site` or `tourism=caravan_site`, a `highway=pedestrian`
tagged `area=yes` or drawn as a multipolygon, and a `place=square` whose own `surface` says paved. In short: a lot gets one surface (grass, soil or
tarmac, see above: tarmac only where the lot's own tag says paved or where it is a paved place like a square, because a
tarmac layer of its own does not show in the game), the roads inside it are removed, and an access road is kept and
ends just inside it. A pedestrian area is paved ground by itself: it gets the tarmac even without a `surface` tag, unless
its own tag says something else (`surface=grass` stays grass). A square that is no pedestrian area too needs a `surface` tag that says paved; without
one, or with gravel or grass, it is no lot at all and stays the ground OpenStreetMap draws. Such a place is flattened like a car park, holds footpaths on its surface and has no parking on it. The lot step
runs before every other step of the clean-up:
- The streets inside a lot are not built, whatever their tags: aisles, driveways and yard roads become neither road
  pieces nor painted paths. A footway or cycleway through a lot stays painted, on top of the lot's surface, and a
  bridge or a tunnel of a road in a lot keeps its stretch. The bridge of an aisle or driveway in a lot is only painted.
- A road that only reaches into a lot (a dead end after the removal) is cut where it enters and ends 4 m inside, so
  its last joint stands on the lot's ground; a road whose part inside is shorter than that is left as it is. A road
  that enters, leaves and enters again is cut only at its last entry. Where the cut leaves too little of the road for
  the placement to build (shorter than half a road piece is wide, or ending under other roads), the lot gets no entry
  there: the build's lot line counts it (`1 entry lost`), `roads.lots` counts it in `entries_lost`, and
  `road_in_lot_dropped` names it.
- The entry holds the road's end and those joints inward that lie over the lot and within the entry's reach (its patch
  plus one and a half terrain cells), to the lot's height there. A joint beyond that is not held to the lot: like any
  other road joint, the solve keeps it near its target (the ground there, or the lot's surface where it lies over the
  lot) within the grade limits of its road type.
- A road that passes through a lot stays whole: of the inside stretches, the shortest chain between two places where
  roads leave the lot stays, and aisles, dead ends and longer chains go. Those stretches are counted as through roads
  in the report.
- A lot is not smoothed when it is not on the ground (underground, multi-storey, rooftop, a building, a `layer` other
  than 0) or mostly in water; a street-side strip and a lot with fewer than three terrain vertices inside get a surface
  only.

The ground of a smoothed lot is one surface (see [ground from real data](#ground-from-real-data)); every change is a
finding (see [troubleshooting](troubleshooting.md)) and `roads.lots` in `build/report.json` has the numbers. The
progress output has a line `Assessing the lots (0.4 s)` with the time the stage's own work took: the assessment of the
lots, their groups and the surface decision. The clean-up's lot step runs inside the clean-up and is not in that time,
and neither is the terrain shaping or the painting, which are one pass each with the roads and with the ground.

**Road lines can be smoothed (switched off in this release).** The stage exists but is off: the road planning is being
built first, and it will then be decided whether the stage is still needed; with it on, road placement was about
44 % slower on the example. Nothing below happens in a build of this release; `roads.smoothing` in `build/report.json`
says `{"enabled": false}`. With the stage on, after the clean-up and before bridges are fitted, the build smooths the lines of the
roads. A chain is a run of stretches that merely continue each other (nodes where exactly two stretches meet). Junctions,
dead ends and bridge ends stay where they are, and the direction a road leaves a junction does not change. Between
them each line is fitted by a smooth curve that stays within 2 m of its OpenStreetMap line; a bridge deck is only held
stiffer in the fit, so its inside can still bend a little there, and the widening below leaves it where it is. Where a curve is
tighter than the tightest curve piece of its road type, it is widened outward to the piece's radius; this may move the
line by more than 2 m, and an open corner (a turn of up to 120 degrees) may be cut inward as well. Inside such a curve
zone a node where a road merely continues moves with the line.
Four rules keep the widening from doing harm:

- A curve that cannot be widened to 90 % of the wanted radius (for instance because a junction holds the bend) goes back
  to the line as OpenStreetMap draws it, not to the fitted one, which had made the bend tighter. The two ends of the
  zone are blended over 6 m where the zone meets a held point, so the line has no step. The zone gets the vertices
  OpenStreetMap drew (none is lost or moved by resampling), so a zone that reaches the end of a road is the drawn line
  point for point. It is reported as one that cannot be built as a curve.
- A widened line that would stand in water where the OpenStreetMap line does not (the water of the `road_in_water`
  rule) goes back the same way; the zone is flagged `blocked_by_water` in the report and the curve stays as drawn.
- The approach of a bridge is not widened: samples within 25 m of a bridge end are held where the fit has put them.
- After all this, points of a line that lie within 0.20 m of the line through their neighbours are dropped (a straight
  100 m road is two points), so the placement has less to walk over. The tight-length figures and the zone report are
  those of the line before the drop.

With the stage on it can move roads, so edits to the road objects that are keyed by slot may no longer find their object
(`orphaned_edit`). The findings are `road_curve_widened` and `road_curve_too_tight`; `build/report.json` has
`roads.smoothing` (`chains`, `max_move_m`, `max_outward_m`, `tight_before_m`, `tight_after_m`, `skipped_short`, the
point counts `points_before`, `points_fitted` and `points_after`, `kept` and `widen_failed` as lists of
`{stretch, reason}`, and `zones`), and the build prints one line with the chains, the largest move, the tight length
before and after and the zones reached. The progress output (also the one the MCP `build` tool returns) has a line `Smoothing the road lines (0.4 s)` with the time the stage took.

**Bridges join their road.** A bridge deck lies on its OpenStreetMap line, with the heading of the line. The road before
it is fitted to the deck's start; where the pieces cannot end exactly there, the deck slides at most 2.5 m along its
line (0.25 m steps, the shortest slide first) until the road ends within 0.1 m and 1 degree of the deck's port. The road
behind the deck starts at the deck's end, on the line. Where no such slide exists, or where the road turns into the
bridge (it arrives more than 2.5 degrees off the line's chord, as on a bridge on a curve), the deck keeps its place and
follows the road: it starts where the road ends, with the road's heading. This slide, and the deck that follows the
road, are for a bridge built from a model (the model has ports that the road must reach). A grid of panels is laid on
its line instead, from the panel before the bridge's start to the one past its end, and its approach is fitted as
described under "How a bridge is laid" below.

**A bridge less than 10 m over a road is a level crossing.** Where a road tagged as a bridge crosses another road and its
line stands **less than 10 m** above the original ground of that road at the crossing (the line between the ground at
the bridge's two ends, interpolated along it), the bridge is no overpass: both roads are cut at the crossing point and
meet in one node there, an ordinary junction (an X, or a T where the crossing lies at the end of one of them). The
bridge's road is then built as plain road held to the bridge's own line, with the terrain flattened up to it and the
higher road keeping its height, and the road below meets it level; the report says so with `bridge_levelled`, naming
both roads and the height the bridge stood at. Which road keeps its height there is the order of the junction height
solve: where the bridge's road ranks at or above the road below (asphalt before gravel before mud, and the finer asphalt
before the coarser), every piece of the levelled bridge keeps the line of the whole bridge — the straight line between
the original ground at the bridge's two ends, at each point along it — and the junction at the crossing takes that line
as its plane, so the lower road climbs or falls to the bridge and the terrain is filled or cut to meet it. Where the
road below ranks higher, the pieces follow the original ground at their own ends, as any road does, and the bridge comes
down to the lower road. The **ramp** that brought one road up to the other is not needed at a level crossing any more:
a chain of `highway=*_link` ways whose two ends lie on the two roads of the crossing, and on no other road, and that
lies wholly within 300 m of it, is dropped from the graph and reported with `ramp_dropped` at the middle of its line. Water under the bridge keeps it an overpass whatever its height, and so
does a crossing 10 m or more below its line, which keeps its clearance as described next. OpenStreetMap has many
bridges that no longer stand over anything (a former railway, a filled-in cutting): they are built flat.

**A bridge over a road keeps its clearance.** Where a road tagged as a bridge crosses another road without a shared
node and 10 m or more above it, the underside of the deck keeps **4.5 m** from the surface of the road below. The room is
shared between the two roads: the bridge's road rises and the road below may be lowered into a cutting under the bridge, each as far
as its grade limits and its vertical radius allow, and the terrain under the bridge is shaped for both. The deck's thickness is measured from the bridge model's Geometry LOD (the deepest underside over the longest open stretch between its solid parts, at most 4 m; what reaches lower, such as piers and abutments, is not the deck). Every bridge model has its own thickness (stone, wooden and metal bridges differ). A model whose Geometry LOD cannot be read takes the thickest deck measured among the models of its type (stone, wood, metal), else the thickest of all, and the build warns with the model's name; if no bridge model can be read, the clearance is not checked and the build says so. The deck is held at least that high above the road below in the same calculation as all other road heights, so the bridge, its approaches and the junctions near it rise and the road below dips only as far as the cost of moving each road from its ground shares it out. Where the two together cannot make 4.5 m within their limits, the
finding is `bridge_clearance`, with the clearance reached. A road below that is shorter than a piece of its own surface is
measured by the road it continues, whose pieces cover it (a track of a few metres under a bridge). Crossings that are not
tagged as a bridge (and tunnels) are not treated like this.

**A bridge over a road is built so that the road passes through its opening.** For every road below a bridge (a road
that crosses its line at another height; roads that meet at a node join there, so a crossing within the deck's half
width plus the road's half width of a shared node is none, while a road that leaves the node, loops and crosses the line
further on is a road below at that place), the part must carry the whole of what the road needs along the span: the road's
footprint (its width over the sine of the angle between the two lines), a metre of margin on each side, the skew of
the road's centre line across the part (as wide as what hangs under the deck), and, where the part holds nothing back
(panels, `bridge_wood2`), the run of the cutting's walls under the deck (the clearance plus the deck's thickness, over
the cutting's slope of 2). A road nearly along the bridge asks for a long interval (the sine is never taken below
0.01). The road needs 4.5 m under the deck at its centre line and 3 m over its footprint; standing geometry (end
blocks, arch flanks, posts, the cross walls of `bridge_concrete3`) never passes a road. The first of these that works is
used: the part the table gives, slid along the bridge's line within its room (and the 2 m sideways limit and the posts
of the model); the panel grid, lengthened into the road beside the bridge by what each end lacks (at most 15 m at an end,
as far as that road goes on, keeping a metre before another bridge, a tunnel or a dead end; a grid over a road below is
no model and does not keep a junction's area free, its lengthening is what carries the road's footprint under the deck);
a grid needs
no straight room and follows the bend of the road it grows into, its steps running chord to chord along the line, and
the grid is then computed again for the longer length: it is laid in whole panels, so it may reach a little further
than the length it was computed for). An end where the road's footprint would still lie outside the
deck after that does not grow at all (more deck would not help the road); an end where only the cutting's walls stay
outside grows as far as it can. A bridge of 3 m or less over a road is such a grid, not plain road. Else what is still
missing, the placement that leaves the least of the road's interval
under a solid part or past the end of the deck, with the finding `bridge_blocks_road` and the missing metres. A bridge
that was slid shows it in `build/report.json` (`slid_m`, `part_start_m`, and `below` with the interval each road needs
and what is missing). The clearance of the height solve keeps 4.5 m under the deck's deepest point over the road's centre line (a metre either
side of the crossing) and 3 m over its whole footprint (for the stone arch: its depth where the road passes, not its crown
and not the abutments), not the deck's thickness over its longest opening. A road below is a finding only where a placed
piece of it (or of a part split from it) runs under the placed deck (its centre line inside the deck's outline widened by
the road's half width); a road that the placement laid away from the deck (a bend in its line too tight for the pieces)
has `placed: false` in the report and is not a finding.

**The ground under a bridge is shaped for the bridge.** The bridge wins and the terrain is adapted to it, so that roads
can pass onto, over and under bridges. After the roads are placed, the terrain under every placed part (a model between
its ports, a step of a panel grid, as placed: a grid lengthened over a road, a model slid or grown, a grid that follows
a bend) is cut to a ceiling: the height of the deck, less what hangs under it there (the catalog measures it in slices
of 1 m: the deck, an arch, a truss floor), less 1 m of air (`BRIDGE_AIR_M`). Ground that is higher is cut, and the cut
spreads sideways with the cutting slopes (1:1 to 2:1 by the hillside), from the width of what is below the deck and
one and a half cells, so that the opening is open at both sides. Where something stands (the abutment blocks of the
metal bridge, the flanks of the stone arch, the posts of the wooden bridge, the cross walls of `bridge_concrete3`,
about every 3 m) the bridge's cut is the same: it stops at the ceiling and never goes to the foot of what stands; the
foot (the deck less the model's deepest point) is only the lowest that the cutting of another road may take the ground
under it, and a vertex beside the deck has none. Each vertex takes the lowest ceiling within half a cell along the
span. At an end that holds nothing back (panels, `bridge_wood2`) the ceiling rises to the height of the road at the
port, a metre of height per metre of run; where the part retains the ground there is no such ramp. Within the end
guard of a free end of the bridge (a cell along the deck, `cell * (|ax| + |ay|)` for a deck turned against the grid, so
that the whole of a deck shorter than two guards is in it) the ground is under the deck but not cut for it, because a
terrain cell that straddles the port line would slope the road's last piece down to the cut: it keeps its height and
no level patch claims it. Beyond the guard ground under a deck is never raised above the original ground. Inside the
guard, ground that stands above the deck's surface within the deck's width is cut down to the deck's surface (never
below it, and never raised) unless a road's core holds it (the shoulder ring of any road, the bridge's own included, takes at most the deck's surface there), so that a bank at
a deck's end does not stand in the lane. Inside the
guard the bridge's own road (the strips of the road the bridge is part of, up to the next junction at each end) may hold
or raise ground up to its road height, as the abutment's fill; beyond the guard it holds nothing under the deck. A road
that passes under the deck keeps its core and the ground around it, and its cutting spreads under the open parts of
the deck. A road above the underside of the deck (a junction arm, a road beside the deck end) claims a vertex under the
deck beyond the end guard only within its own width, not with the shoulder ring of its earthwork (inside the guard and the deck's width
its ring takes at most the deck's surface: only a road's core holds ground above the deck there, and it is reported; a road that only runs beside the deck keeps its shoulder outside the deck's width). The core of another road is never
changed. Ground that is in the deck is the finding `bridge_buried`: more than 0.1 m above the underside of the deck
(the deck's height less what hangs under it there, without the metre of air and never the foot of what stands) beyond
the end guard, more than 0.1 m above the deck's surface inside it; whoever holds it (the message names the road or the
level patch, or says that no road holds it: the ground was not cut there). A bridge model on posts (`bridge_wood_25`)
is chosen where the posts reach the original ground; if the shaped ground, under the deck as placed, is more than 0.5 m
below the foot of a post, pier or wall, the finding is `bridge_post_floats`. A `road_conflict` that the cut under a deck
causes says so ("The cut under a bridge's deck and a road want heights ... apart here").

**Bridge findings, and what to do about each.** On the Berchtesgaden example at `terrain_size = 2048` (measured
2026-11-18, `docs/research/2026-11-18-bridges.md`) 79 of the 84 OpenStreetMap bridges are built from a part (the other 5
are at most 3 m and plain road on purpose) and the build reports five kinds of bridge finding. The numbers are what the build
leaves; each is a place to look at, not a failure of the build.

| Finding | On the example | What you do |
|---|---|---|
| `bridge_clearance` | 1 (2.3 m) | A bridge clears the road below by less than 4.5 m although the roads were shaped as far as their limits allow (the room between a bridge and a road below is shared, see above). Straighten the crossing or accept it. |
| `bridge_blocks_road` | 3 | A road below has less room than it needs under the bridge (0.4 to 1.4 m of 12.8 to 21.0 m). Straighten the crossing in the data (the crossing angle and a crossing near the bridge's end ask for the most room), or accept it. |
| `bridge_buried` | 8 (the highest 0.8 m) | Ground that a road holds stands in the deck. The message names the road. If it is another road, move that road in the data (OpenStreetMap). If it is the bridge's own road, or you cannot move the other, nothing in the project sets a road's or a bridge's height (the heights are solved), so the build leaves the ground as it is: look at the place in the game and report it with the way id. |
| `bridge_end_step` | 3 (0.5, 0.6 and 0.6 m) | A level deck ends at another height than the junction or road it joins: the junctions at its two ends want different heights, or the clearance over a road below lifts it. Nothing in the project sets heights: look at the place in the game and report it with the way id, or change the roads in the data (OpenStreetMap), for example by moving a junction away from the bridge's end. |
| `bridge_post_floats` | 0 | Nothing. Where it appears, use a bridge that does not stand on the ground (a panel grid). |

**Bridges.** On a bridge, the span has a level deck (one height; held to a junction at the end that faces it, not at its
middle, and a road that starts at the deck's end takes the deck's height; where its two ends want different heights the
step is the finding `bridge_end_step`) and the ground below is cut to its ceiling (see above), not left
alone; the ground starts to be shaped for the road at the abutments. Gravel and dirt roads get the wooden bridges, the
paved roads the stone and metal ones: asphalt 1 and streets the metal bridge, asphalt 2 the stone bridge, asphalt 3
the stone bridge or `bridge_concrete3`, gravel and dirt tracks `bridge_wood_25` or `bridge_wood2`. A model may be
up to 1 m narrower than the road (wider is always fine); a model more than 1 m narrower is not used. Neither a model
nor a panel is ever scaled. Which of them, or whether a grid of concrete panels, is told below. For each model the
catalog measures, on its collision geometry, what hangs below the deck in slices of 1 m: the deck, the solid ends
(the abutment blocks of the metal bridge, the flanks of the stone arch) and whether they hold the ground back, and
the wooden posts. The thickness used for the clearance over a road below is what hangs under the deck over that road's
own interval (see below); a bridge over a dip, which has no part of its own, takes the thickness over the longest open
stretch between the solid parts.

**What a bridge is built from.** Every OpenStreetMap bridge is built from a part that fits its length (on the map; bridge ways that follow each other
are one bridge, which takes the id of the lower outer way; edits made on the other ways no longer find their objects and are reported as `orphaned_edit`):

- **At most 3 m:** plain road on the terrain, on purpose (no finding), unless the bridge meets other bridges at a node
  where only bridges meet (a fork of bridges): then it is at least one panel; a bridge over a road is a panel grid too (so
  that the road passes), and without panels it is plain road with the finding `bridge_not_built`.
- **Nothing underneath it:** where nothing lies under the bridge in the data — no road below, no water (a stream, river,
  canal, ditch or drain crossing its line, or a water area on it) and no gap of **10 m** or more between its line and the
  original ground under it — it is plain road held to its own line, and the dips stage fills the ground up to it, which
  makes the embankment. No model is tried at all: a bridge that OpenStreetMap draws over nothing is built flat. Water
  keeps a bridge whatever its height, and so does a road that crosses under it 10 m or more below its line (see *Water
  under a bridge* below and *A bridge over a road keeps its clearance*).
- **A model across the whole bridge:** the shortest model of its road's family that is at least as long as the bridge;
  a bridge longer than all of them gets a chain of the longest end to end (`bridge_wood2` is never chained: it is laid
  alone where it is long enough for the whole bridge). Neither a model nor a panel is ever scaled: a model longer than
  its bridge takes the extra length from the road at both ends, so that its ends lie in or under the banks. It needs
  room for that growth, and the road it grows into keeps a metre at its own end and, where that road ends at a junction
  (three or more stretch ends meeting there), the junction's area too (its 4 m hold plus half the widest road there): the
  model stays out of that area, so the junction's ground does not cover the deck's end and the road between the two can be
  fitted. The road under its deck, the bridge's own line and the road it grows into together, may
  stray by at most **2 m** sideways from that straight deck: a road that bends is no reason against a model as long
  as the deck stays near it, and a deck that would leave the road at its own placement is laid with all of its growth
  at the other end where that helps. Its deck must also stay clear of **every other road that stands above it**: no
  other road's ground may lie within half the model's width, half a piece of that road's own surface and **1 m** of
  the deck where that ground is higher than the deck's, since the earthwork the build holds around that road would
  then stand in the deck (the finding `bridge_buried`). A track that runs along the bridge or ends beside its deck is
  such a road, and so is a road that meets the bridge where its deck grew past the junction (a road that only leaves
  the node the deck's end stands on is where the road network is, not beside the deck). Only a road whose ground,
  where it enters that footprint, stands **more than 0.5 m** above the deck's surface keeps the model off: a side
  road that forks off at the deck's own level, or that runs in a cutting below it, passes under the deck's earthwork.
  The heights are the original ground at the other road's points, interpolated where it comes into the footprint,
  against the deck's own line between the ground at the ends of the part (the line the posts of a model are measured
  against); a height that is not a number counts as a conflict. Where the deck would lie under such a road's ground
  the growth goes to the other end, or the next model is tried; a model that every placement of the bridge would put
  under one is left out, and `build/report.json` says so as
  `<model> would lie under the ground of the road <id> beside it, X m above its deck` (or `, at a height that is not a
  number` where the road's ground there is unknown). `bridge_wood_25` stands on posts and is used only where the
  original ground under every post (over the whole post, beside the deck too) is within the posts' reach (2.6 m)
  below the deck and at most 0.5 m above it, the deck taken on the line between the ground at its two ends; else the
  next model.
- **An embankment around a part:** where a part is laid over what passes underneath, the road before and after it is
  plain road held to the bridge's own line, and the dips stage fills the ground up to it, which makes the embankment.
  Underneath means a road below, water under the bridge (a stream, river, canal, ditch or drain that crosses its line,
  or a water area on it, see *Water under a bridge* below) or a gap of more than 10 m below the bridge line. That last
  rule is why no earth dam is ever higher than 10 m, and why a stream keeps an embankment from being filled over it.
- **A model over the crossing:** where no model spans the whole bridge and something does pass underneath, only that
  part is bridged: one model at its own size, centred on the crossing and reaching into the road beyond the bridge as
  far as the room allows, its posts measured against the bridge line; the road around it is an embankment.
- **A chain along a curve:** where no single model keeps the road over the crossing within 2 m of its deck, the part
  over the crossing is a chain of up to **4 models** along the curve. Each one lies at its own size on a straight chord of the line, the next one starting
  where the one before it ends, turned by at most **7.5 degrees** against it: the decks then overlap at the outer edge
  and leave a wedge of at most half a metre open at the inner edge of a 7.6 m deck. Every chord stays within 2 m of the
  line, the chain lies inside the bridge, and the road around it is an embankment. A chain is never used over a road
  below: the openings under a bridge are measured along one straight line, so a bend right over a road is a panel grid.
- **Anything else:** concrete panels (`panel_concrete_1`), laid crosswise as a grid at their own size (3 m from one
  to the next, 6 m from side to side): as many along the bridge's own line as its length needs,
  `ceil(length / 3 m)`, so that they cover it and reach into the road at each end by less than one panel (up to
  1.5 m); each step runs from the line's point at its start to the one at its end, so a grid follows a bend. Side
  by side they are the fewest that make the grid at least as wide as the road, so a grid is never narrower than
  it. An 8.85 m bridge on a 12 m road gets 3 panels along and 2 abreast, 12 m wide.

A panel grid that is not over a road never grows (see the bridge over a road below for the one case where it does). A
model the road beside the bridge takes keeps at least 1 m before a junction, another bridge or a dead end, and where
one side has no room the other takes the rest (and where the road under a deck leaves it, or a road beside the deck
would be under it, the deck's growth moves to the other end); a bridge whose road strays too far from every model's deck, or whose ends give too little room, or whose deck would lie on a road beside it wherever it is laid, is an
embankment, a model or a chain along the curve where something passes underneath, else a panel grid. No bridge is
dropped: the build knows for every OpenStreetMap bridge what it became and why (and why its room ends at each end). If the install has neither panels nor a model that fits, the bridge is plain road and the finding
is `bridge_not_built`.

**Water under a bridge.** A stream, river, canal, ditch or drain that crosses a bridge's line under it, and a water
area (a lake, a riverbank polygon) on its line, count as something underneath: the bridge gets a model (or a chain at
a bend) over the water instead of being filled across it. The water's width is the OpenStreetMap `width` tag where it
reads as metres, else 2 m for a stream, a ditch and a drain, 6 m for a canal and 10 m for a river; the part covers the
crossing and a metre of margin on each side. Several crossings under one bridge (two streams, or a stream and a dry
gap) are covered by one part, from the first start to the last end. A bridge of at most 3 m stays plain road over a
culvert-sized stream, and a ditch or a drain with `tunnel=culvert` is no water at the surface at all.

**A low bridge over a small stream is a fill with a culvert.** Where nothing but streams, ditches and drains of at most
2.5 m (by the `width` tag, 2 m without one) pass under a bridge (no water area, river or canal, no road below, no
deep gap but at the stream itself) and its line stands **less than 6 m** above the original ground at the stream,
however low (a bridge level with the ground counts), the bridge is not built: the road is plain road on an embankment
held to the bridge's line, as for a bridge with nothing under it, with the ground filled up to it, and the concrete
pipe of the game's install carries the stream under it. With the [water](water.md#crossings) on its map, the pipes lie in a row on the
bed of the stream, from one side of the fill to the other, as at every road that crosses a stream.

Without the water (`[water] build = false`) the terrain has no stream beds and is not cut for the pipe. Instead the pipe
is **scaled down** to the room under the road: its diameter is the height of the
line above the stream less 0.5 m of cover, but never narrower than the stream and never larger than the model. The
pipes are placed as objects, end to end along the stream and centred on its crossing with the road, each scaled
uniformly (so a smaller pipe is also shorter). Their top lies 0.5 m under the line, but never above where the pipe
rests on the stream's ground: on a high fill the pipe lies on the stream bed, on a low one it is sunk into the
ground. **A pipe is then placed only where it shows:** its top must stand at least 0.3 m above the stream's ground. Where it
would lie buried (the line level with the ground, or only a little above it, which is almost everywhere) the road still
becomes the fill, but crosses the stream on the ground with no object at all. How many pipes lie end to end along the stream is the
footprint of the fill (the road's width plus, on each side, the fill's run at the gentlest embankment slope of the
earthworks, 0.667) over the scaled pipe's length, rounded up, at least one.

A bridge 6 m or more above the stream, one
over a river, the [upper course of a river](water.md#crossings), a canal, a wider stream or a water area, and any bridge in an install without the concrete pipe keep
their bridge. The report says so with `bridge_culverted`, and `build/report.json` lists the bridge with kind
`culvert`, with each crossing's pipe scale and bottom height.

**The bridge line, and the road split around the part.** A bridge's road would follow the ground down into the gap it
crosses, so the build gives a bridge that is on an embankment a **bridge line**: the straight line in height between
the original ground at the OpenStreetMap bridge's two ends, before any growth. The road of a bridge on an embankment,
and the two ends of a deck over what passes underneath, are held to that line instead of to the ground under them; a
model across the whole bridge keeps the ground hold at its ends, since its ends lie on the banks. Water lines and the
streets below are not bent by a line: only the roads of the bridge's own stretches are held to it, and only within 2 m
of it.

So that the dips stage fills the road around a part, a bridge that has a model over what passes underneath is **split**
into three stretches: `<id>/before` (road), `<id>` (the part over the crossing) and `<id>/after` (road). The road
before and after the part is placed like any other road, held to the bridge line, and the dips stage fills the ground
up to it. The bridge part keeps the stretch id of the OpenStreetMap bridge, so a bridge replacement in
`edits/objects.toml` still finds it and `build/report.json` still reports the bridge under that id (with
`"on_embankment": true`). A piece under 1 micrometre is dropped, so a part that starts at the bridge's own start (a
crossing at the very end of it) leaves no road before it. An embankment without a part stays one stretch: it carries
the same mark and is held to its line.

**How a bridge is laid.** The deck lies node to node on its OpenStreetMap line. Where the road beyond a bridge's end
leaves it turned away (by at least 1 degree), the last stretch of that road before the bridge is made straight on the
bridge's axis, `2 R tan(turn / 2)` metres long (at least 4 m; R is the tightest curve of the road's pieces), so that the
pieces can join the deck; the road leaves its OpenStreetMap line by up to the lead's length near a bridge (measured up to 12 m). At a junction, a node of
bridges or where the road is too short nothing is moved, the road then still reaches the deck's start in position (a miss of
more than 0.5 m is a `road_gap` finding) and arrives on its own heading; where that heading is more than 5 degrees
off the deck's, it is a `road_kink` finding at the bridge's end (only there, not at junctions). A bridge model that
starts right behind a junction, so that there is no room for a road between the junction's port and the bridge, is
turned about that port towards its own line, by 10 degrees at most; where that turn is more than 5 degrees it is a `road_kink` finding
at the port. A model whose road ends at a junction instead, so that there is no room for a road between the deck and
the port, is turned about the start of the deck's line towards the port, by 10 degrees at most. A panel grid is a
real bridge: its panels lie crosswise (the long side across the road), each on the heading of the bridge's line at
its centre, so a grid follows a bend; the panels of a step are centred on
the line. The grid is one level deck for the height solve (as a model is), as thick as one panel, with no
road under it and no solid part; the origin of every panel is 0.12 m below the deck level (measured in
the game: the panels lie flush with the road and carry), so no part of a bridge is scaled. A model lies
the way round its stretch is stored (its first end at the stretch's start); a model shorter than its bridge lies over
the crossing (see above), and the road between its end and the end of the bridge is plain road on an embankment. The
decks of a chain along a curve lie chord by chord the same way: the first one starts at the line's point where the
chain starts, each one on the heading of its own chord, and the next one at the port where the one before it ends, so
the road before the chain is fitted up to the first deck. `build/report.json` has a `bridges`
list with, for every OpenStreetMap bridge, its ways (and the stretch it is reported under, the bridge's own id), its
position, what it was built from (`fill`, `embankment`, `panels 3 x 2 at scale 1.00`, `bridge_wood2 x 1`,
`bridge_concrete3 x 2 on a curve`), whether the road around it is an embankment held to its line (`on_embankment`) and
why it is not the part the table gives first; the build prints the same, one line per bridge. The models of the Sakhal archive (`sakhal/addons/structures_sakhal.pbo`), of the industrial archive (`addons/structures_industrial.pbo`, the concrete pipe), of the rail archives and of the water archives (`addons/water.pbo`, `addons/water_bliss.pbo`) are unpacked for
`binarize` next to the road models when the map uses them, and removed again; so is
`addons/structures_industrial_bliss.pbo` when the map has a model of it, for example a placed one. A build that needs
such an archive that the install does not have stops and names the model.

A road that stands more than 3 m above the original ground over some length is crossing a dip. Where the dip is at
least **8 m deep** and a bridge model fits (the dip is at least half a model long, a whole number of models laid evenly over it stays 1 m clear of junctions,
dead ends, other bridges and a bend right after its stretch, and the road is straight within 2 m over each model; an OpenStreetMap bridge built from its own part gets none) it gets a bridge, or a chain of bridges end to end over
a long dip; the ground below is shaped for it as for any bridge. A bridge of a dip needs straight road before and after it: at each end, every point of the road within 12.5 m outside the bridge (also across a change of surface) must lie within 10 degrees of the direction of the bridge model there (with less than 12.5 m, at least 4 m must be measurable), and the road over 4 m inside the bridge within 20 degrees. When the bridge laid evenly over the dip passes the straightness test over each model but fails this, it is moved along the dip, as far as it still covers it, in 0.5 m steps (the shorter move first, the earlier position on a tie); if no position passes, the dip is filled instead. Otherwise (a dip less than 8 m deep, or no model fits) a dip without water is
filled, as before, and one with a stream
(`waterway=stream`, `river` or `canal` crossing the road), a river or a lake under it is left as it is and reported as
`road_over_water` for you to look at. A ditch (`waterway=ditch`) and a drain (`waterway=drain`) count as water under a
dip as well, so a dip over one is looked at and not filled. Only after the heights are solved is the dips' bridging decided, so **when a dip gets a
bridge the roads are placed a second time and the road part of the build takes about twice as long** (there are no
further rounds). The bridges of a dip are objects like any other and can be changed in `edits/objects.toml`; their
ids are `road/<stretch>/bridge<n>/<slot>`.

The ground under the pieces that were placed (not under the OSM line, which they may leave by some metres) is painted
as soil, 2 m wider than the road.

**Roads in the game.** `binarize` is given the game's road models (the build unpacks `structures_roads.pbo` and puts the models on its `P:` drive for the run, and removes them afterwards), and roads, junctions and bridges have been looked at in the game. The vehicle limits are less tested. If a bridge misbehaves, replace it in `edits/objects.toml`.

Your own changes to what was generated are kept in `edits/objects.toml`
([the project file](project-file.md#editsobjectstoml)).

**The terrain changes where there are roads, so a [navigation mesh](navmesh.md) made earlier no longer fits.**
`naves build` warns about that when the project has one. Run `naves navmesh berchtesgaden` again after such a change,
and `naves build` once more to pack the new mesh.

## Railways

**Railways are built**: the `railway` ways of the OpenStreetMap copy become the game's own track pieces, laid along the
line, beside the roads and solved with them, with the terrain shaped to their bed. The stage is on
(`RAIL_ENABLED`, switched on by the maintainer, spec 5.9) and there is no option that turns it off for a build — a
project without rail ways simply gets none. What is built:

- **Track.** Every railway stretch (between switches, bridge changes and the map's edge) is laid with the game's rail
  pieces, the standard set or, for a narrow-gauge line and for a spur or industrial line the standard set cannot follow,
  the small one. The straights close exactly, end to end, and the pieces of one line join pose to pose, with no gap and
  no kink. A curve tighter than every set turns is left out and reported as `rail_gap`.
- **Switches.** A node where three railway stretches meet (tagged `railway=switch` or not) gets a turnout piece
  (`Rail_TrackE_TurnOutL` or `R`, in the small set `Rail_TrackSmall_TurnOutL` or `R`): the two stretches closest to a
  straight line go through it and the third leaves at its branch end, on the side it lies on. The turnout starts where
  the track arriving at the switch ends, so there is no kink, and the stretches after it start at its ports. The branch
  end's heading is an estimate (the model does not give it). Where the branch leaves at an angle far from the turnout's
  (less than 0.4 or more than 2 times 8 degrees), a stretch is shorter than the turnout, the stretches after it cannot be
  fitted from the turnout's ports (the data bends away from the straight turnout by more than the pieces follow), there
  are four ways at the node or one of them is a bridge or a tunnel, the switch stays plain track, and `rail_switch_plain`
  says why. A stretch that continues the track before it (after a turnout, a bridge or a join of two ways) keeps the pose it
  continues, position and heading, and finds its way back onto its line over the next 30 to 240 m, so the join has no gap and
  no kink; the track may then stay up to 2 m from the line of OpenStreetMap over the length of the lead-in only, and keeps to 1 m of it beyond. A passing loop gets two turnouts and
  ordinary track between them; the game's `Rail_Track_Passing_*` pieces are not used.
- **Bridges, crossings, objects.** Railway bridges are chains of the game's rail bridge models, level crossings get a
  crossing block and barriers (a road bridge just beside a level crossing, over a stream say, ends at least 6 m from the
  track: it gives the metres it needs back to the road and no bridge model grows towards the track), and signals, buffer stops and platforms stand beside the track; a tunnel is left out
  (`rail_tunnel_omitted`). An abandoned railway gets its profile, bed and a gravel path (a trackbed), no track.
- **Terrain.** The ground is shaped to a level bed (5 m, 9.5 m for double track) at the height of the rail's profile, the pieces stand 0.5 m (the small set 0.08 m) below it so that the ballast is half buried, and every piece is tilted to the grade of the profile so that the rails meet at the joints without steps,
  and the roads and rails are solved together. See [`[rail]`](project-file.md#rail) for `max_grade` and the rules for
  crossings, bridges and the objects.

Railways are built by default. `[rail] build = false` in the project file leaves them all out, for a map whose roads the
railways harm; see [`[rail]`](project-file.md#rail).

The checks of the rail stage are findings of their own, listed in [Troubleshooting](troubleshooting.md#railways), whose
[Known limits](troubleshooting.md#known-limits) name what is still open:
`rail_gap`, `rail_stretch_lost`, `rail_kink`, `rail_switch_plain`, `rail_point_lost`, `rail_piece_on_road`, `rail_in_water`, `trackbed_gives_way`, `rail_tunnel_omitted`, `rail_grade`, `rail_grade_change`,
`rail_earthwork_large`, `rail_bridge_not_built`, `rail_clearance`, `rail_level_crossing_step` and `road_rail_conflict`.
No railway object is placed outside the map: what a chain of bridge models would reach past the map's edge is left out
and reported as `rail_gap`.

A build with a railway adds a `rail` section to `build/report.json` (a build without one has none): `track_km` and
`trackbed_km`, `pieces` and `pieces_per_km`, `max_grade` and `max_grade_change` of the solved track, `cut_m3` and
`fill_m3` (the earth moved under the beds, the slopes beside them not counted), the `crossings` (`level`, the
`level_blocks` among them that got a block, and `separated`), the numbers of `bridges`, `signals` and `platforms`, and the
set each stretch was fitted with (`sets` counts them, `stretch_sets` names them).

## Roads beside railways

A railway is the stiffest line on the map, and at a 1:2 scale the land is half as wide: where OpenStreetMap draws a road
2 m from a track, the two cannot both stay where they are. The **corridor step** (on with the rail stage, `CORRIDOR_ENABLED`)
fits the track plainly first, then moves the road aside, and where the roads cannot make the room the railway moves as a
whole, so that the track keeps its 6 m to the road's edge with the road's own verge in between. Without
water on the map it runs only on a map that has a track: one with no railway, or with abandoned trackbeds only, is built as
without the step. What it does:

- **Roads give way first.** A road beside a track is moved off its line by as much as the room needs, at most 20 m
  sideways from its drawn line (the move of a junction can slide a point a little along the line on top); a junction of moved roads moves with them, no further than the road at it with the least move left.
- **Water gives way too** (where the project builds the water). A stream or creek may move up to 10 m and a river
  up to 6 m, whichever of road, railway and water is cheapest to move; streams meeting at a node move it together. A
  lake, a river drawn as an area, a waterfall, weir, dam, lock gate, ford, culvert, a crossing and an end at the map's
  edge or at a lake's shore hold the water where it is, and the step never lets a line leave the map, enter a lake it did
  not touch or cross itself. Two waters ask each other for no room, but a move that would bring two of them into each
  other where they were clear before is given back. Beside water the room a slope takes between the two follows the
  move: a line that would end higher over the water asks more room there. The water levels are worked out afterwards, on the moved lines. With the rail stage off
  the step runs for roads and water alone.
- **With `[water] build = false` water moves nothing.** The rivers and streams OpenStreetMap draws then move, hold and cut
  no road and no track; how close the two run to them is only measured, in `report.json`. A lake or a river drawn as an
  area causes no move either: it only keeps a road that moves for a track out of the water, and a run that stays short
  for that is a `corridor_exception` naming the water.
- **Short links keep their direction** (where the water is built). The two ends of a road of at most 30 m between two
  junctions move at most 15 % of its length against each other, east-west and north-south each: a short piece of road
  whose ends move apart turns round its own middle, no road pieces fit it and the roads at its junctions meet it at
  other angles than drawn (`road_gap`, `join_without_junction`).
- **Then the railway moves as a whole.** Where a group of lines still lacks more than 20 m² of room, the railway of the
  group is solved again with its track free as one line: it bends away from the roads with a taper at its ends, by at most
  8 m, and the stretches joined to it through plain two-way nodes bend with it (a switch ends the chain and stays fixed), and the track is fitted again on the moved line. The move is kept only where that fit leaves out no stretch and
  breaks no join the plain one does not (no new gap between pieces or kink; an end that misses its line by a few
  centimetres can still be added as a `rail_gap`) and the group lacks less in all; otherwise the same is tried once more with the
  retry parameters, and otherwise the plain fit stands. Only the neighbourhood of the track is solved again: the
  railway, the roads next to it and those that share a node with them; the rest of the network stays where the roads' own
  step left it. A track is never moved away from a road before the fit: the room
  between a road and a track is the corridor step's.
- **Held** (nothing of them moves): a bridge or a tunnel and the 25 m of road leading up to it on each side (on into the
  next stretch where the arm is shorter than that), the 10 m each side of a place where two of the lines cross (the block
  and the barriers of a level crossing), a
  roundabout, a road inside a lot, a way tagged `naves:keep=yes` (set in the editor or in `edits/ways.toml`, see
  [Project files](project-file.md); and not `naves:plan=yes`), an end at the map's edge, and the trackbed of an abandoned line (a gravel path on the old line: it stays where it is
  drawn, and a road keeps its side of it with the room of a path, so a moved road does not weave across it; a road
  that still lacks that room is a `corridor_exception` naming the trackbed).
- **Junctions move with their road.** A T junction beside the track moves away with its through road and the side road
  ends earlier or later; the junction piece, the overlay rule and the junction angles are worked out again on the moved
  lines, so a moved junction still gets its piece and a road that ends under another one still ends under it.
- **No knots.** Where the solve pushes one leg of a hairpin onto the other, the tip can turn back on itself in a few metres,
  and no road piece follows such a knot. The part of the road around it (12 m each side) keeps its drawn line and the group
  is solved again, the whole road if that did not help; a knot that is still there after the last round is a
  `corridor_knot` finding.
- **A crossing stays one crossing.** The step may neither make nor remove a place where two of the lines cross. Where the
  solve of a group or of a part of the second pass would, the two members of each such crossing are held at the lines they
  came with for 10 m either side of it (the whole member where a node lies that near, or where that did not mend it) and the
  rest is solved again, up to six times; only a group that still changes a crossing after that keeps the
  lines it is drawn on (a part of the second pass keeps the lines the first pass left it), and the build says so once, with how
  many moves it gave back and the first of them, naming the two members whose crossing changed and the place. A road end that
  lies within half a metre of another line is a contact, counted as one crossing as long as it stays within half a metre. A level crossing keeps its block and its barriers there; a node that a road and a
  railway share stays where the two lines cross now, within 12 m of where it stood, and one whose two lines no longer cross that
  near keeps its place and is counted in a warning; and a signal, a stop or a platform drawn on a track the step moved is found
  on the line it is drawn on and stands beside the moved track.
- **`naves:keep=yes`** (`edits/ways.toml`; the editor gives it to every way you draw or change, see
  [Project files](project-file.md)) keeps the road exactly where it is drawn, whatever the track beside it needs: the track
  then moves as a whole what it can (at most 8 m), and the run it still lacks is reported as a `road_rail_conflict`
  finding, or as a `corridor_exception` naming the cause of what held it where the step knows one.
- **The report.** A build in which two lines run side by side adds a `corridor` section to `build/report.json`: `before`
  and `after` (where the members were short of each other and where they still are, with the id of both — `after` is
  measured again on the lines the step made, so a run it could not close is still listed there), `moved` (the id of
  every moved member, its kind, how far it went — `furthest_m`, the displacement of a point of its line with the slide along it that a junction's move gives it, and `sideways_m`, how far it went sideways from the line it was drawn on over all passes of the step, which the 20 m a road may move bounds — and over what length) and `reverted` (every move the step gave back
  because it would have changed a crossing: `pass`, `first` for a group and `second` for a part of the second pass, the
  ids `a` and `b` of the two members whose crossing changed, and the place `x` and `y`). A build in which nothing runs
  side by side has no such section and is byte for byte what it was. `dropped`, the minor roads cut out beside a track,
  is empty until the step drops any.
- **An object edit on a moved road** keeps the id of the object it was made on and the place it was given, which is an
  absolute x and y and not a place relative to the road; its slot may now name another piece, and the build says so once
  for each moved stretch that has edits in `edits/objects.toml`.

## Fix a road

When the generator got a road wrong, or the map has none, you fix it in the [GUI](gui.md). Every change is saved at
once to `edits/ways.toml` and kept when OpenStreetMap files change. The project needs the elevation data of
[step 2](#2-add-elevation-data); the game's road pieces need the tools of [External tools](settings.md).

```
naves gui <project>
```

1. Press **4** for the Roads level. The roads from OpenStreetMap are drawn as thin grey lines over the map.
2. To add a road, pick its class in the list on the left (for example *Secondary*), press **C** (picking the class
   already does), click the points along the road on the map and press **Space**. The line you drew is a blue line
   with a small square at each end.
3. Press **Ctrl+R**. The roads are built again with your line in them; the status line says when it is done.
4. To change a road, press **Esc** and click it. The properties on the right show its class, surface and whether
   it is a bridge. Press **G** and drag one of its nodes to move it, **R** and a click on a node to cut it, **X** to
   delete it. Press **Ctrl+Z** to take back what you did (and **Ctrl+Shift+Z** to do it again), then **Ctrl+R**
   again.

The road you drew is kept as drawn: the build does not move its nodes. The full list of tools is in
[Editing road lines](gui.md#editing-road-lines).
