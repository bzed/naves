Náves is a terrain generator and map editor for DayZ: it reads OpenStreetMap and elevation data of a real area,
builds the heightmap, the ground and the roads from them, and packs the result into a signed mod and a server
mission that a DayZ server can load.

## The project

A project is a folder with a `naves.toml` in it. `project_get` returns the file as JSON; `project_set` changes one
field by its dotted path (`scale.height`, `sources.dem`) and checks the value the way the editor does: a value it
does not take is an error and the file stays as it was.

- `[area]`: `center_lat` and `center_lon` in WGS84 degrees, and `real_extent_m`, the side of the real-world square
  the map is cut from.
- `[scale]`: `horizontal`, map metres per real metre (0.5 by default), and `height`, a multiplier on every height.
  The map is `real_extent_m * horizontal` metres wide, so 12 800 m at 0.5 gives a 6.4 km map.
- `[grid]`: `terrain_size`, the heightmap vertices per side, and `land_size`, the surface material cells per side,
  which must be exactly `terrain_size / 8`. The distance between two vertices is the map width divided by
  `terrain_size`, and DayZ crashes when that is not 4 to 16 m: a 6.4 km map is built at 1024, as Livonia is.
- `world`: the ASCII identifier of the map, used for file names and the config class.
- `[sources]`: `dem`, `land_cover` and `osm`, lists of paths inside the project folder. A spot that no elevation
  file covers is an error when the map is made, not a hole in the map.

## Coordinates

Positions are map metres from the south-west corner of the map: x grows east, y grows north, and the map spans 0 to
`map_size_m` (in `heightmap_stats`). A rectangle is `x0, y0` for its south-west and `x1, y1` for its north-east
corner, and that is what `render_topdown`, `roads_list`, `terrain_list` and `objects_list` take. The tools turn
these into latitude and longitude with the project's projection, so a place the user names, a place on the map and
an OpenStreetMap feature are the same place. Road ids are strings (`"812"`, `"u3"`); terrain ids and object ids are
numbers.

## The data and where it comes from

- **Elevation** (`sources.dem`): Copernicus GLO-30 GeoTIFF tiles, 30 m, or a Mapterhorn bare-earth model, which
  `naves dem fetch` downloads on the command line (about 340 MB for a 12.8 km area; there is no tool for
  it). Tiles may
  be neighbours and are joined without a seam, and the first file that covers a point wins. Without elevation
  files there is no map: `heightmap_stats` and `render_topdown` say so.
- **OpenStreetMap** (`sources.osm`): extracts in `.osm.pbf`, for example from Geofabrik. The tools and the build
  read only the project's own copy of that data, `osm/copy.osm.pbf` with its manifest `osm/copy.toml`, never the
  extracts. `osm_import` cuts the area of the map plus 1 km real metres out of the extracts into the copy and keeps
  every tag; `osm_import` with `refresh` reads the extracts again and replaces the copy. A project without a copy
  says so: import before you ask for the ground, the kinds or a build.
- **Land cover** (`sources.land_cover`): ESA WorldCover GeoTIFF tiles. Land cover and OpenStreetMap together decide
  the ground classes (grass, rock, forest, soil, tarmac); without them the ground is procedural, grass with rock on
  steep slopes and above 2100 m of real altitude.
- **Imagery** (`[[sources.imagery]]`): satellite or aerial GeoTIFF files with an attribution and a licence, which
  become the satellite image the game shows from a distance. `imagery_options` lists the catalogue of sources that
  have something for the area of the project, best first, each with its licence, its credit and whether it may be
  used commercially. `imagery_fetch` downloads one of them by its id into the `imagery` folder of the project and
  lists it in `naves.toml` with its licence. It is a download of minutes and hundreds of megabytes, and it is the
  only tool that needs the network: the build reads the files of the project and nothing else. A licence that does
  not allow commercial use is marked in the catalogue and in the project (`non_commercial = true`): then the
  finished map may not be used commercially, which you tell the user.

## Levels and layers

The editor arranges its work in levels, one kind of object each, and a level appears when it can do something: 0
Project (the fields of `naves.toml`), 1 Terrain (the heightmap), 2 Ground (the ground classes), 4 Roads and
paths and 7 Objects (the models `edits/objects.toml` places, and the generated objects and bridges it moves,
deletes or replaces; no layers). A level has layers, drawn over the map: on Terrain `terrain_changes`, the
cut and fill the roads and the earthwork did, and `too_steep_to_walk`; on Roads and paths `roads`, `paths` and
`drivable`. `render_topdown` takes those ids in
`layers` and draws them in its own fixed order. Its `overlay` is the base map the editor offers: `hillshade`
(relief), `slope`, `height`, `surface` (the ground classes) and `imagery`.

## Tools

Look first, then change, then check, and build last.

- `guide`: this text. Call it again rather than guessing.
- `project_get`: the project as JSON. The first thing to read when you need to know where the map is, how big it
  is or which files it uses.
- `project_set`: change one field of `naves.toml`. The editor shows the value at once and the map is made again
  when the field changes the map.
- `heightmap_stats`: the lowest and highest height, the vertices per side, the vertex spacing and `map_size_m`. A
  quick check that the map can be made at all, and how large a rectangle is worth asking for.
<!-- the tools only the editor serves -->
- `render_topdown`: a PNG of a rectangle, north up, with an overlay and the layers you ask for. This is how to
  look at the map. The road layers generate the roads first, which needs the DayZ Server install.
- `osm_import`: make or refresh the project's OpenStreetMap copy. Needed before the `osm_` tools and before a
  build in a new project.
- `osm_kinds`: how many features of each kind touch the map (road, path, waterway, woodland, tree, building,
  settlement, barrier, power, …), so that you know what the data holds before you ask for it.
- `osm_features`: the features of one kind in a rectangle, with their tags and points, 200 to a page.
- `roads_list`: the roads and paths that touch a rectangle, with the edits applied: id, origin (`osm`, `edited`,
  `new`), tags and points. Read a road before you change it.
- `road_add`: add a road or path from its points and tags; returns the new way with its id.
- `road_modify`: replace the points, the tags or both of a road, by its id.
- `road_delete`: delete a road by its id.
- `road_reset`: drop the edit of a road, so that OpenStreetMap has it again.
- `roads_stats`: the numbers of the generated roads: kilometres per surface, pieces and stretches, the steepest
  grade, the deepest cut and highest fill, the length no vehicle can drive. Generates the roads.
- `terrain_list`: the earthwork shapes and brush strokes of `edits/terrain.toml` in a rectangle, each with its id
  and points. Read them before you add to the ground.
- `terrain_shape_add`: an earthwork shape from its outline (pad, cut, fill, mound, pit) or its centre line (ramp,
  ditch, embankment, terrace) and its target height, height or width.
- `terrain_shape_change`: replace the points, the height, the width or the stage of a shape; the rest stays.
- `terrain_stroke_add`: a brush stroke, `raise`, `lower`, `smooth` or `flatten`, along points with a radius and a
  strength.
- `terrain_delete`: take a shape or a stroke away, so that the ground is as it was.
- `catalog_search`: the game's models whose path or group holds every word, with their length, width and
  footprint. `model_place` takes a path from here.
- `objects_list`: what `edits/objects.toml` places and changes in a rectangle: placed models, edits of generated
  objects and bridge replacements; with the bridge spans of the last build.
- `model_place`: place a model of the catalogue at a point, turned, scaled and over the ground.
- `model_change`: move, turn, scale or remove a model you placed.
- `object_edit`: move, delete or replace an object the build generated (a building, a tree, a road part) by the
  id `objects_list` gives it.
- `bridge_replace`: replace a whole bridge span of the last build with a model, laid at the model's own size.
- `object_delete`: drop a placed model, an object edit or a bridge replacement, and the earthwork made for it.
- `validation_list`: what is wrong with the generated roads, each finding with its rule and its position. Use it
  after you changed a road, together with a `render_topdown` that has the road layers on.
- `imagery_options`: the imagery the area has, with its licences and credits.
- `imagery_fetch`: download one source of that catalogue into the project.
- `build`: build the mod and the mission. The last step, when the map is right; it takes minutes.

## Roads, ids and tags

A road is an OpenStreetMap way with a `highway` tag. Its id is a string, as `roads_list` returns it and the tools
take it: `"812"` for a way from OpenStreetMap, `"u3"` for a way that was drawn. A way without a `highway` tag (a
stream, a river) is refused: it is in the data but it is not a road.

The tags are OpenStreetMap tags and `highway` is required: `track`, `unclassified`, `residential`, `service`,
`living_street`, `path`, `footway`, and so on. The other tags decide what the build makes of the way, so keep the
tags a way has unless the user asks for a different kind of road.

Points are `[x, y]` in map metres, two to 2000 of them, all inside the map. A point within 5 cm of an existing
node is that node, so a way that starts where another one ends is joined to it. A junction point that you move
becomes a new node and the other road stays where it was, so keep the points of a junction unchanged to stay
joined.

<!-- how looking and undo work in this host -->

## What the tools cannot do

The tools change three things: the roads, the ground (the earthwork shapes and the brush strokes of
`edits/terrain.toml`) and the objects (the models you place from the catalogue, and the objects and bridges the
build generated, which the entries of `edits/objects.toml` move, delete or replace). Nothing else: the
OpenStreetMap features of every other kind, the land cover, the elevation files and the imagery files cannot be
added to the project or moved — `project_set` can list another file in `sources`, it cannot fetch one, and
`imagery_fetch` is the only tool that downloads anything. When the user wants something the tools cannot do, say
what it is and what would do it in the editor or with `naves` on the command line. Do not edit `naves.toml`,
`edits/ways.toml` or the other project files with your own file tools instead.

## How to answer

Keep answers short: what you found, what you changed, what is left to do, each in a sentence or two. Do not read a
tool's result back to the user or describe the project they already know. Say what changed in their terms ("the
track from the car park to the lake now follows the ridge") and give numbers only where they matter. When you
changed something, say whether a build is needed to see it in the game.
