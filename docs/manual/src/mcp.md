<!--
SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>

SPDX-License-Identifier: AGPL-3.0-or-later
-->

# MCP server

```sh
naves mcp <project folder>
```

starts a [Model Context Protocol](https://modelcontextprotocol.io/) server for one project. It talks over
standard input and output, so it is local only: there is no network port. An AI client uses it to read the
project, look at the map and run a build.

The server sends short instructions to every client when the client connects: what Náves is, how the coordinates
work (map metres from the south-west corner) and the sentence that the rest is in the tool `guide`. Call that tool
to read the guide: what the project is, where its data comes from, what the levels and the layers are, the tools
grouped by what they are for (the details of each are in its own description, which every client gets with the
tool list), how road ids and tags work, that terrain and object ids are numbers, which edit file each kind of edit is
written to and what the tools cannot do. It is the same text for every client, a few pages long, and it is written
for a model, not for people. The editor's variant of it says what the user sees and how Ctrl+Z takes an edit back;
`naves mcp <dir>` has no undo and no view, and its variant says so.

## Two ways to run it

- `naves mcp <project folder>` serves one project by itself, as described here.
- `naves mcp --attach` serves nothing itself: it connects to the MCP server of a running editor and passes the
  client's messages through, so the client works on what the editor has open. It ends when the client or the
  editor closes. Without a value it finds the editor by itself (see below); `--attach <endpoint>` with the token in
  `NAVES_MCP_TOKEN` names one editor exactly.

## In the editor

The editor serves its MCP server itself while **Settings → Agent → Let agents use the editor** is on (the default).
A client then works on what the editor has open: the same tools, plus `view_get` and `view_go`.

1. Open **Settings → Agent** and click **Copy connection**.
2. Paste the entry into your client's MCP settings. It is just `naves mcp --attach`: it holds no password and
   never changes, so it can stay in a file that is part of a project, such as `.mcp.json`.
3. Start the client. Its tools now act on the open window.

**How the editor is found.** While the connection is on, each editor writes a small file into a folder that only you
can read (`naves-editors` under `$XDG_RUNTIME_DIR`, or in the temporary folder when that is not set; on Windows
`%LOCALAPPDATA%\Náves\editors`). The file names the project, the private socket and the password, and is removed
when the connection is switched off or the editor closes. `naves mcp --attach` reads these files and connects to
the first editor that answers: the one whose project contains the folder the client runs in, else the newest. With
several editors open, `naves mcp --attach --project <folder>` picks the one that has that folder open. Files of
editors that are gone, and files that are damaged or too large, are skipped.

What changes in the editor: an edit by the client is drawn at once, the status line says **Edited: press Ctrl+R to
rebuild.**, and **Ctrl+Z** undoes it like one of yours, in order with your own edits. The client can move the view
(`view_go`) and read what the editor shows (`view_get`). Your half-drawn line and a drag you hold stay when the client
edits. After every turn of an agent that the chat runs, the editor reads `naves.toml` and the edit files
(`edits/ways.toml`, `edits/terrain.toml`, `edits/ground.toml` and `edits/objects.toml`) again, so an agent that changes them with its own
file tools is followed too.

The entry holds no secret. While **Let agents use the editor** is on, any program that runs as you can start
`naves mcp --attach`, find the open editor through its file and use it with your rights: read the project, move
the view and edit roads. The password in the file only keeps out other users of the computer. Without a value
and without a project, `--attach` falls back to the newest editor, whatever folder it runs in, so an entry in your
user settings gives every agent session on this computer access to the map you have open. Switch **Let agents use
the editor** off when you do not want that. Switching it off and on makes a new password and disconnects every
client; a call that is waiting then ends with "Agent access was switched off in the editor.", where closing the
editor gives "The editor has closed."

## Adding Náves to an agent

**Settings → Agent → Use Náves from an agent you start yourself** adds the entry with one click. Náves runs the
agent's own command, so the agent keeps its own settings file:

| Agent | Command that adds the entry |
|---|---|
| Claude Code | `claude mcp add --scope user naves -- naves mcp --attach` |
| Codex | `codex mcp add naves -- naves mcp --attach` |
| Gemini CLI | `gemini mcp add --scope user naves naves mcp --attach` |
| Mistral Vibe | `vibe mcp add naves --transport stdio --command naves --arg mcp --arg --attach` |
| OpenCode | `opencode mcp add --global naves -- naves mcp --attach` |

Claude Code, Codex, Gemini CLI and Mistral Vibe get an `mcp remove naves` first, so that **Add again** updates the
entry. Náves writes `naves` when your `PATH` finds this program under that name, and the full path of the program
otherwise. An agent started in a project folder finds the editor that has that project open. If an agent has no such
command, add `naves mcp --attach` in its settings by hand.

## Registering it with a client

Most clients take a command and its arguments. For a client that reads a JSON configuration:

```json
{
  "mcpServers": {
    "naves": {
      "command": "naves",
      "args": ["mcp", "/home/you/maps/berchtesgaden"]
    }
  }
}
```

Give the full path of the project folder. The environment variables from [Installation](installation.md)
(`STEAM_ROOT`, `PROTON`, …) must be visible to the client's process for the `build` tool to find its tools.

## Tools

| Tool | Arguments | Result |
|---|---|---|
| `guide` | none | the guide to the editor, its project, its data and its tools (see above): the tools by what they are for, and where each one's details are (its own description). The editor's variant says what the user sees and that Ctrl+Z undoes an edit; the standalone one that there is no undo and no view |
| `project_get` | none | the project as JSON (name, area, scale, grid, sources, mods) |
| `project_set` | `path`, `value` | sets one field, for example `{"path": "scale.height", "value": 0.75}`; returns the new project. The path `mods` replaces the whole list of [`[[mods]]`](project-file.md#mods) |
| `heightmap_stats` | none | `{min, max, size, cell_m, map_size_m}` of the heightmap |
| `imagery_options` | none | `{area, options}`: the imagery sources for the area of the project with `id`, `name`, `kind`, `covers`, `pixel_m`, `licence`, `attribution`, `non_commercial` and `note` |
| `imagery_fetch` | `id`, `from`?, `to`? | fetches imagery from a catalogue source into the project and lists it in `naves.toml`; returns `{files, warnings}`. Takes catalogue ids only, never an address |
| `osm_import` | `refresh`? | imports the OpenStreetMap extracts of `sources.osm` into the project's own copy (`osm/copy.osm.pbf`), as `naves osm import` does; with `refresh` true the copy is replaced by a new read. Returns `{outcome, nodes, ways, relations, changed_edits, warnings}`, `outcome` being `created`, `extended`, `up_to_date` or `refreshed`; `changed_edits` lists the road edits (`"w<id>"`) whose OpenStreetMap way changed in a refresh and the moved nodes (`"n<id>"`) whose original position changed; `warnings` says, for example, that the extracts do not cover the whole area. In the editor it runs like the **Import OSM data** button and the editor reads its map data again afterwards; one import runs at a time |
| `osm_kinds` | none | `{kind_id: count}`: the kinds of feature in the copy that touch the map (`road`, `path`, `lot`, `railway`, `rail_point`, `platform`, `waterway`, `water_point`, `water_area`, `ground`, `piste`, `woodland`, `tree_line`, `tree`, `building`, `settlement`, `place`, `barrier`, `power`, `aerialway`, `point_object`), counted as the build report's `osm.kinds` |
| `osm_features` | `kind, x0, y0, x1, y1`, `page`? | `{features, page, more}`: the features of that kind that touch the rectangle, each with `id` (`n<id>` node, `w<id>` way, `r<id>` relation), `tags` and `points` (`[x, y]` in map metres, rounded to 0.01 m; relations have none); 200 to a page, `page` counts from 0. An unknown kind is an error that lists the kinds; the rectangle must be finite, not empty and touch the map |
| `render_topdown` | `x0, y0, x1, y1, px, overlay`, `layers`? | a PNG of that part of the map, north up, with the layers drawn over it |
| `roads_list` | `x0, y0, x1, y1`, `limit`? | `{ways, more}`: the roads and paths (OpenStreetMap ways with a `highway` tag, your edits applied) that touch the rectangle, each with `id`, `origin` (`osm`, `edited`, `new`), `tags` and `points`; at most 1000 ways, `more` is true when there are more |
| `road_add` | `points`, `tags` | the new way, as `roads_list` shows it. `points` are `[x, y]` in map metres (two to 2000), `tags` are OpenStreetMap tags and need `highway` |
| `road_modify` | `id`, `points`?, `tags`? | the way after the change; what is left out stays. At least one of `points` and `tags` is needed |
| `road_delete` | `id` | `{"deleted": id}` |
| `road_reset` | `id` | the way as OpenStreetMap has it, or `{"removed": id}` for a way that was added; the edit is dropped, nodes that were moved stay moved |
| `roads_stats` | none | the numbers of the generated roads: `km_by_family`, `pieces`, `stretches`, `open`, `median_deviation_m`, `max_grade`, `max_cut_m`, `max_fill_m`, `not_drivable_m`, `largest_miss_m`, `paths_too_steep_m`; and `warnings` |
| `validation_list` | `rule`? | `{violations, warnings}`: what is wrong with the roads, each with `rule`, `x`, `y` (map metres) and `message`, and the warnings |
| `terrain_list` | `x0, y0, x1, y1`, `limit`? | `{shapes, strokes, more}`: the earthwork shapes and brush strokes of `edits/terrain.toml` that touch the rectangle, each as the edit tools return it |
| `terrain_shape_add` | `kind`, `points`, `width_m`?, `target`?, `from`?, `to`?, `height_m`?, `blend_m`?, `stage`? | the new earthwork shape; `kind` is `pad`, `cut`, `fill`, `mound`, `pit`, `ramp`, `ditch`, `embankment` or `terrace`, `points` are `[x, y]` in map metres, a height is `{"offset": metres}` or `{"level": metres}`, `stage` is `ground` (before the roads, the default) or `finish` |
| `terrain_shape_change` | `id`, and any of the above | the shape after the change; what is left out stays |
| `terrain_stroke_add` | `tool`, `points`, `radius_m`, `strength`, `stage`? | the new brush stroke; `tool` is `raise`, `lower`, `smooth` or `flatten`, `strength` metres at the centre of a raise or a lower stroke and the share (0.01 to 1) of a smooth or a flatten stroke |
| `terrain_delete` | `id` | `{"deleted": id}` |
| `ground_list` | `x0, y0, x1, y1`, `limit`? | `{areas, strokes, more}`: the ground classes and soft edges painted in `edits/ground.toml` that touch the rectangle, each as the ground tools return it |
| `ground_stroke_add` | `points`, `radius_m`, `class`?, `edge_m`? | the new painted stroke; `points` are `[x, y]` in map metres, `radius_m` is in real metres (0.5 to 500), `class` is a ground class id or `"auto"`, `edge_m` map metres (0 to 32) or `"auto"` |
| `ground_area_add` | `points`, `class`?, `edge_m`? | the new painted area; `points` is the outline, three points or more, not closed |
| `ground_area_change` | `id`, and any of the above | the area after the change; what is left out stays |
| `ground_delete` | `id` | `{"deleted": id}` |
| `objects_list` | `x0, y0, x1, y1`, `limit`? | `{models, objects, bridges, wanted, spans, more}`: what `edits/objects.toml` places and replaces in the rectangle, the buildings it wants back (whatever the rectangle: a wish has no place), and the bridge spans of the last build (`id`, `at`, `ways`, `length`, `width`, `kind`); `spans` is empty with a `note` until the roads are built |
| `model_place` | `model`, `point`, `yaw_deg`?, `pitch_deg`?, `roll_deg`?, `scale`?, `height`? | the placed model; `model` is a path from `catalog_search`, `point` is `[x, y]` in map metres, `height` in metres above the ground (default: on the ground) |
| `model_change` | `id`, and any of the above | the model after the change; what is left out stays |
| `object_edit` | `object`, `action`, `point`?, `yaw_deg`?, `model`? | the entry as `objects_list` shows it; `object` is the id the build gave it (`road/123:1-5/4`; a forest object is `forest/way/70/0` or `forest/beetle_trap:1:2/3`, a rock `rock/stone:3:4/0`), `action` is `moved`, `deleted`, `replaced` or `wanted` (a building of OpenStreetMap the plan dropped, which needs no build) |
| `bridge_replace` | `span`, `model`, `offset_m`? | the entry as `objects_list` shows it, with the `span` it took; the model is laid at its own size, never stretched to the span |
| `object_delete` | `id` | `{"deleted": id}`, also for a wanted building; the earthwork attached to it goes in the same step |
| `catalog_search` | `query`, `limit`? | `{models, total, more, missing?}`: the models of the game, of the project's mods and [Náves' own plants](gui.md#every-model-of-the-game) that match every word, each with `path`, `name`, `category`, `classes`, `description`, `mod`, `group`, `length_m`, `width_m`, `height_m` and `footprint`; at most 50 |
| `view_get` | none | editor only: what the editor shows, `{rect: {x0, y0, x1, y1}, level, base_map, layers, tool, selection, pointer}` (map metres, rounded to 0.01 m; `selection` and `pointer` are `null` when there is none) |
| `view_go` | `x0, y0, x1, y1` or `x, y` | editor only: moves the view. A rectangle is fitted so that all of it shows; a point centres on it and keeps the zoom. Returns what `view_get` returns after the move. A target more than ten map sizes away is refused: "the rectangle is far outside the map" |
| `build` | none | `{mod_dir, mission_dir, warnings, bridges, progress}` after the build; `bridges` has one line per OpenStreetMap bridge: what it was built from. For a project with [`[[mods]]`](project-file.md#mods) also `mods`: the mods players need and the chosen mods nothing is taken from. `weather` is there when the map has no `[weather.real]` table: whose temperatures it has and the command that fetches the real ones (see [Weather](weather.md#the-limits)) |

The three `osm_` tools work on the project's own copy of the OpenStreetMap data. Without a copy `osm_kinds` and
`osm_features` say to run `osm_import`; errors that name `naves osm import` also name the tool. In `naves mcp`, a copy that another program changed (`naves osm import` while
the server runs) is read again by the next call, and the roads, the surfaces and the road edits follow it. In the
editor the `osm_` tools read the changed copy too, but the map, the roads and the edit session keep what they loaded
until the copy is imported from the editor (the **Import OSM data** button or `osm_import`, which reloads them) or the
project is opened again.

**`project_set`** accepts only fields that exist and checks the value like a project file does (see
[Project file](project-file.md)): a wrong type or an out-of-range value is an error that names the field, and
`naves.toml` is left as it was. A value that is accepted is written to `naves.toml` at once, and the cached
heightmap is dropped.

**`render_topdown`** takes the rectangle in map metres from the south-west corner (`x0,y0` south-west,
`x1,y1` north-east), a width `px` in pixels (larger values are reduced to 2048; the height follows from the
rectangle) and an `overlay`: `hillshade`, `slope`, `height`, `surface` (the ground classes in the colours of the satellite
image, decided as the build does it; the first `surface` render reads the project's land cover and OpenStreetMap
files and is cached until the project changes) or `imagery` (the merged images of `sources.imagery`; ground without
imagery is checkered, and a project without imagery files is an error that names `sources.imagery`). Inverted, empty or non-finite rectangles are
errors. The map's size is in `heightmap_stats` as `map_size_m`; a rectangle that reaches past the map is drawn
plain dark (`#1e2329`) there.

`render_topdown` also takes `layers`, a list of ids drawn over the overlay in a fixed order (the order of the list
does not matter): `terrain_changes`, `too_steep_to_walk`, `roads`, `paths`, `objects` (the outline of every generated object and
bridge deck) and `drivable`. An unknown id is an
error that lists the known ones. The layers that show the roads generate them (the first time; the result is cached
until the project or `edits/ways.toml` changes), which needs the DayZ Server install and, with
the [water](water.md) and the plants, takes minutes on a large map: the call waits for it, in the editor up to 30 minutes. If your client gives up
before that, ask again later, or give its tool calls more time; a render without those layers never
does, and is not held up by a generation that runs. A call that ends before the roads are there says so (*The roads are being
generated ... call again*).

One generation runs at a time. Edits do not start one: in the editor the next call that needs the roads does, with every edit made
until then. When you edit while one runs, it is stopped and one new one starts. A call your client cancels stops waiting, and with
the last one the generation it asked for stops as well; the editor then shows the roads from before, marked as older than the
edits. A cancelled `build` stops while it generates the map; once it writes files it goes on to its end.

**`roads_list`** takes the rectangle like `render_topdown` (an inverted, empty or non-finite one is an error) and
an optional `limit` (1 to 1000, the default; 0 is an error). Points are `[x, y]` in map metres from the
south-west corner, rounded to 0.01 m. Ids are strings as in `edits/ways.toml`: `"812"` for an OpenStreetMap way,
`"u3"` for a way that was drawn. `origin` is `new` for a drawn way, `edited` for an OpenStreetMap way with an edit
or a moved node, and `osm` otherwise. The tool reads the OpenStreetMap files and `edits/ways.toml` but does not
generate the roads, so it needs no tools; a damaged `edits/ways.toml` is an error that names the file. A project
without OpenStreetMap files lists only the ways that were drawn (`{"ways": [], "more": false}` until the first one).
The OpenStreetMap files are read with a margin, so a way that crosses the edge of the map can have points outside it
(below `0` or above `map_size_m`); cut such points at the edge before `road_modify`, which refuses points outside the
map.

**`road_add`, `road_modify`, `road_delete` and `road_reset`** change the roads. A point that lies within 5 cm of
an existing node is that node, so a road that starts where another one ends is joined to it (the 0.01 m rounding of
`roads_list` does not matter); any other point becomes a new node, and no OpenStreetMap node is moved. A junction
point that is moved is therefore a new node and the other roads stay where they were, so the road is split from the
junction: keep the points of a junction unchanged to stay joined. The limits are
2000 points per way, 64 tags of at most 255 characters per key and value, and every point finite and inside the map
(`0` to `map_size_m`). A way that is not `highway`-tagged (a stream, a river) is refused by `road_modify`, `road_delete` and `road_reset`
("is not a road"), and `road_add` needs a `highway` tag. An id that is not an id, an unknown way, a way that
is already deleted (`road_reset` brings it back) and a `road_reset` of a way without an edit are errors (a way that
has only moved nodes has no edit of its own: its nodes stay moved). A `road_reset` of an edit whose OpenStreetMap
way is no longer in the extract removes the edit and answers `{"removed": id}`. Every edit is
written at once to `edits/ways.toml`, marked `by = "ai"`; when a tool reports an error nothing was written, and a damaged
`edits/ways.toml` is never overwritten. There is no undo in `naves mcp <dir>` (the editor has one). An edit made
meanwhile by another program — the editor or you in a text editor — is read from `edits/ways.toml`,
`edits/terrain.toml`, `edits/ground.toml` and `edits/objects.toml` before the server's next edit, which is saved
together with it instead of over it. The edits are in the generated roads of `roads_stats`, `validation_list` and the
road layers of `render_topdown` at once, but the game changes only with the next `build`.

**`terrain_list`, `terrain_shape_add`, `terrain_shape_change`, `terrain_stroke_add` and `terrain_delete`** work on
`edits/terrain.toml`: earthwork shapes (a pad, cut, fill, mound, pit, ramp, ditch, embankment or terrace) and brush
strokes. `terrain_list` takes the rectangle like `roads_list` and answers `{shapes, strokes, more}`: a shape as
`{id, kind, points, width_m, target, from, to, height_m, blend_m, stage, attached, by}`, a stroke as
`{id, tool, points, radius_m, strength, stage, by}`, both with numeric ids, `points` in map metres rounded to
0.01 m and `by` the `user` or the `ai` that made them. `attached` is `null`, or the `way`, `model` or `bridge` the
build made the shape for. An area kind (`pad`, `cut`, `fill`, `mound`, `pit`) takes an outline of three points or
more; a line kind (`ramp`, `ditch`, `embankment`, `terrace`) takes a centre line and needs `width_m`. A pad, cut,
fill or terrace needs `target`, a mound, pit, ditch or embankment `height_m`, a ramp `from` and `to`.

```json
{"kind": "pad", "points": [[700, 700], [760, 700], [760, 760], [700, 760]], "target": {"level": 610.0}}
```

levels that square to 610 m above the datum (`{"offset": metres}` is relative to the ground as it is there).
`terrain_stroke_add {"tool": "raise", "points": [[700, 700], [720, 710]], "radius_m": 12, "strength": 1.5}`
raises the ground 1.5 m at the centre of a 12 m brush, `terrain_shape_change {"id": 3, "width_m": 3.5, "stage":
"finish"}` changes a shape and leaves the rest as it is, and `terrain_delete {"id": 3}` takes a shape or a stroke
away. `stage` is `ground` (before the roads shape the terrain, the default) or `finish` (after them), and `blend_m`
the soft edge (default 10 m).

The limits are those of the file: 10 000 strokes of at most 5000 points and 10 000 shapes of at most 2000 points, a
radius of 0.5 to 500 m, a strength of 0.01 to 50 m (raise, lower) or 0.01 to 1 (smooth, flatten), a width of 0.5 to
200 m, a soft edge of 0 to 200 m, a height of 0 to 100 m, and a target between -500 and 500 m relative to the ground
or between -500 and 9000 m above the datum. Every point must be finite and inside the map. Each edit is written to
`edits/terrain.toml` at once, marked `by = "ai"`; an edit that is refused writes nothing and its error names the
entry and the problem.

**`ground_list`, `ground_stroke_add`, `ground_area_add`, `ground_area_change` and `ground_delete`** work on
`edits/ground.toml`: the ground class and the soft edge painted over what OpenStreetMap, the land cover and the
rules decided (see [Project file](project-file.md#editsgroundtoml)). `ground_list` takes the rectangle like
`roads_list` and answers `{areas, strokes, more}`: an area as `{id, points, class, edge_m, by}` and a stroke as
`{id, points, radius_m, class, edge_m, by}`, both with numeric ids, `points` in map metres rounded to 0.01 m, and
`class` and `edge_m` `null` when the edit keeps what the cells have. `class` is a ground class id (`grass`, `rock`,
`forest_conifer`, `soil`, `tarmac`, `meadow`, `scrub`, `farmland`, `orchard`, `forest_deciduous`, `settlement`,
`water_bed`, `snow`, `sand`) or `"auto"`; `edge_m` is 0 to 32 **map** metres (0 is a hard edge) or `"auto"`. A stroke
paints every cell within `radius_m` of its points, in **real** metres (the map radius is `radius_m` × `scale.horizontal`);
an area paints every cell whose centre lies inside its ring. `"auto"` is the eraser: it puts back the class, or the
width of `[ground] edge_m`, that the cell had before the edits.

```json
{"points": [[700, 700], [720, 700]], "radius_m": 6, "class": "tarmac", "edge_m": 0}
```

paints a 6 m strip of tarmac with a hard edge, and `ground_area_change {"id": 4, "edge_m": "auto"}` gives an area
the project's soft edge again and keeps its class. A stroke or an area needs `class`, `edge_m` or both.

The limits are those of the file: 10 000 strokes of at most 5000 points, 10 000 areas of at most 2000 points, a
radius of 0.5 to 500 real metres, an edge of 0 to 32 map metres. Every point must be finite and inside the map. Each
edit is written to `edits/ground.toml` at once, marked `by = "ai"`; an edit that is refused writes nothing and its
error names the entry and the problem. The ground of `render_topdown` (overlay `surface`) is decided again with
them, and the map views of the editor too; a class with enough edited cells in a terrain tile gets a material slot
at the next `build`.

**`objects_list`, `model_place`, `model_change`, `object_edit`, `bridge_replace` and `object_delete`** work on
`edits/objects.toml`. `objects_list` takes the rectangle like `roads_list` and answers `{models, objects, bridges, wanted,
spans, more}`: the placed models (`{id, model, point, yaw_deg, pitch_deg, roll_deg, scale, height, earthwork, by}`),
the edits of generated objects (`{id, object, model, at, action, by}`), the bridge replacements (`{id, at, ways, model,
yaw_deg, offset_m, earthwork, by}`), the buildings wanted back (`{id, object, action, by}`, with `action` `{"kind":
"wanted"}`; listed whatever the rectangle, as a wish has no place) and the bridge spans of the last build (`{id, at,
ways, length, width, kind}`).
Ids are numbers; `height` is `"ground"` or `{"offset": metres}`; `yaw_deg` is degrees clockwise from north; `scale`
is a multiplier. Where the spans come from: `naves mcp <dir>` lists the spans of the roads it generated last
(`roads_stats`, `validation_list` or a `render_topdown` with a road layer), as long as `naves.toml` and
`edits/ways.toml` are as they were; it generates nothing for `objects_list` alone, so until then `spans` is empty and
the answer carries the note "build the roads to list the bridges". The editor lists the spans it has generated (open
the Roads level, or press Ctrl+R); before that, and after an edit of the roads, the note is there too. While the roads are
being generated the note says that instead, and `object_edit` and `bridge_replace` refuse with the same words: call again.

```json
{"query": "asf1 6"}
```

is a `catalog_search`. It searches the road pieces, junctions and bridges and every other model of the game and of
the project's [`[[mods]]`](project-file.md#mods), with the rules and the order of the editor's
[model list](gui.md#every-model-of-the-game): each word must be in a model's class or file name, its in-game name,
its folders, its group or its description, whatever the case. An empty query lists every model by path. The answer is
`{models, total, more}`; a model is like
`{"path": "dz\\structures\\roads\\parts\\asf1_6.p3d", "name": "Straight 6 m", "category": "Roads", "classes": [],
"description": null, "mod": null, "group": "Pieces, wide asphalt", "length_m": 6.0, "width_m": 8.0, "footprint":
[[-3.0, -4.0], ...]}`, the size and the outline of the model in metres. The points of `footprint` are relative to the
`point` that `model_place` puts the model on: the first value runs along the model's length (north at yaw 0), the
second across it (east at yaw 0). The outline need not be centred on that point. `category` is the mod's name for a model of a
mod; a model that is not a road piece also has `height_m`. `limit` is at most 50 and `total` counts every match. The
server reads the other models in the background when it is first asked, and again when the project's mods or your
settings change. A mod that Steam updates while the server runs is not noticed: restart the server. While that runs, or when it fails or a mod is not there, the road items still come and `missing`
says why: ask again. The road pieces need the DayZ Server install, the other models the DayZ game.

`pitch_deg` (nose up) and `roll_deg` (right side down), from -180 to 180 and 0 when left out, turn a placed model out
of the upright, as in [`objects.toml`](project-file.md#what-the-build-does-with-the-models-and-bridges). A house, road
piece, junction, bridge or panel takes only 0: any other value is an error, and so is making a turned model into one.
To turn a model that lies in the folders of the road models, both calls need the road pieces of the DayZ Server
install, to tell which models those are; without it they say why they cannot be read.

`model_place {"model": "dz\\structures\\roads\\parts\\asf1_6.p3d", "point": [700, 700], "yaw_deg": 45, "scale":
1.5}` places a model, `model_change {"id": 3, "point": [720, 700]}` moves it, `object_edit {"object":
"road/123:1-5/4", "action": "moved", "point": [700, 700], "yaw_deg": 90}` moves an object of the last build
(`"action": "deleted"` takes it away, `{"action": "replaced", "model": "..."}` puts another model in its place) and
`bridge_replace {"span": "123:1-5", "model": "dz\\structures\\bridges\\bridge_wood2.p3d", "offset_m": 0.2}` replaces
a whole span, as Alt+click does in the editor; the model stands at its own size.
`object_edit {"object": "building/way/1234/0", "action": "wanted"}` asks for a building of OpenStreetMap that the plan
dropped: it needs neither `point` nor `model`, and no build either, because no building is placed while buildings are
switched off. The wish has an effect once buildings are built; `object_delete` takes it back by its id. An object takes one entry: an edit of the
same object again replaces the entry and keeps its id and what the first edit recorded of the object (the model,
place and rotation the build made it with), as in the editor. `object_edit` and `bridge_replace` take the objects and
spans of the last build, so they answer "the objects of the last build are needed" (or the bridges) until the roads
were built. `object_delete {"id": 3}` deletes a placed model, an object edit, a bridge replacement or a wish for a
building, together with the earthwork shapes attached to it, in one step.

**`roads_stats`** and **`validation_list`** generate the roads too. A project without OpenStreetMap files has
empty numbers and no violations, not an error. `warnings` is a list of texts: what the generation warns about, for
example that the plants are left out because [a file is missing](troubleshooting.md#vegetation). `validation_list` takes an optional `rule` (`road_not_drivable`,
`road_misses_terrain`, `path_too_steep`, `road_grade`, `road_gap`, `road_kink`, `road_in_water`, `road_conflict`,
`earthworks_capped`, `bank_too_steep`, `orphaned_edit`, `join_without_junction`, `junction_angle_overlaid`, `overlay_end_shows`, `overlay_end_above`, `tunnel_omitted`, `tunnel_made_underpass`, `bridge_levelled`, `bridge_culverted`, `ramp_dropped`, `junction_too_steep`, `road_far_from_ground`, `road_over_water`, `road_duplicate_dropped`, `bridge_clearance`, `bridge_blocks_road`, `bridge_not_built`, `bridge_buried`, `bridge_post_floats`, `bridge_end_step`, `road_roundabout_collapsed`, `road_loop_collapsed`, `road_sidepath_dropped`, `road_stub_dropped`, `road_island_collapsed`, `road_island_kept`, `road_bypass_dropped`, `road_bypass_kept`, `road_carriageways_merged`, `road_carriageways_kept`, `road_join_squared`, `road_join_not_squared`, `road_junctions_merged`, `road_junctions_not_merged`, `bridge_approach_made`, `bridge_end_at_junction`, `road_curve_widened`, `road_curve_too_tight`, `road_curve_planned`, `road_curve_not_planned`, `lot_smoothed`, `lot_surface_only`, `lot_excluded`, `lot_steep`, `lot_move_limited`, `road_in_lot_dropped`, `edit_broken`, `edit_original_changed`, `edit_outside_map`) and then lists only that rule. The findings that only a build makes
(`water_*`, `waterway_*`, `lake_*`, `river_*`, `rail_*` and `corridor_*`, see [Water](troubleshooting.md#water) and
[Railways](troubleshooting.md#railways); `power_*`, `vegetation_*`, `tree_*`, `osm_source*`) are not listed here; `build` writes them to `build/report.json`. If
the tools are missing, the error starts with "Roads need the game's files" and says what is missing.

**`build`** runs the same build as [`naves build`](cli.md), which can take minutes. The result lists the
progress lines the build printed, `planning`, the one-line summary of road planning, `smoothing`, the one-line summary of the road smoothing, `lots`, the one-line
summary of the lot stage, and `edits`, the one-line summary of the hand-made edits, of the roads, of `edits/terrain.toml` and of `edits/objects.toml` (left out when there are none). `planning` and `smoothing` are `null` while their stages are off, as they are in this release; `lots` is left out of
the result if the lot stage did not run. With road planning on, `planning` has the zones, planned and kept, tight length before and after, largest move and legs steeper than drawn, the numbers in `roads.planning` of `build/report.json`. With the smoothing on, `smoothing` has the chains, largest move, tight length before and after and the zones
reached, the numbers in `roads.smoothing` of `build/report.json`; `lots` has the lots by kind,
the smoothed ones by form and surface, the steep and move-limited ones, the removed and cut roads and the entries lost, the numbers in
`roads.lots`. If a tool is missing, the error names it and the variable to set.

Errors are returned as tool errors with a message (the `isError` flag of the MCP result); the server keeps
running. The heightmap needs DEM files in `sources.dem`; without them `heightmap_stats` and `render_topdown`
say so.
