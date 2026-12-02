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
to read the guide: what the project is, where its data comes from, what the levels and the layers are, which tool to
use when, how road ids and tags work and what the tools cannot do. It is the same text for every client, a few pages
long, and it is written for a model, not for people. The editor's variant of it says what the user sees and how
Ctrl+Z takes an edit back; `naves mcp <dir>` has no undo and no view, and its variant says so.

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
edits. After every turn of an agent that the chat runs, the editor reads `naves.toml` and both edit files
(`edits/ways.toml` and `edits/terrain.toml`) again, so an agent that changes them with its own file tools is followed
too.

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
(`DAYZMAKE`, `STEAM_ROOT`, …) must be visible to the client's process for the `build` tool to find its tools.

## Tools

| Tool | Arguments | Result |
|---|---|---|
| `guide` | none | the guide to the editor, its project, its data and its tools (see above): one line per tool with what it is for and when to use it. The editor's variant says what the user sees and that Ctrl+Z undoes an edit; the standalone one that there is no undo and no view |
| `project_get` | none | the project as JSON (name, area, scale, grid, sources) |
| `project_set` | `path`, `value` | sets one field, for example `{"path": "scale.height", "value": 0.75}`; returns the new project |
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
| `roads_stats` | none | the numbers of the generated roads: `km_by_family`, `pieces`, `stretches`, `open`, `median_deviation_m`, `max_grade`, `max_cut_m`, `max_fill_m`, `not_drivable_m`, `largest_miss_m`, `paths_too_steep_m` |
| `validation_list` | `rule`? | `{violations}`: what is wrong with the roads, each with `rule`, `x`, `y` (map metres) and `message` |
| `view_get` | none | editor only: what the editor shows, `{rect: {x0, y0, x1, y1}, level, base_map, layers, tool, selection, pointer}` (map metres, rounded to 0.01 m; `selection` and `pointer` are `null` when there is none) |
| `view_go` | `x0, y0, x1, y1` or `x, y` | editor only: moves the view. A rectangle is fitted so that all of it shows; a point centres on it and keeps the zoom. Returns what `view_get` returns after the move. A target more than ten map sizes away is refused: "the rectangle is far outside the map" |
| `build` | none | `{mod_dir, mission_dir, warnings, bridges, progress}` after the build; `bridges` has one line per OpenStreetMap bridge: what it was built from |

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
errors. The map's size is in `heightmap_stats` as `map_size_m`.

`render_topdown` also takes `layers`, a list of ids drawn over the overlay in a fixed order (the order of the list
does not matter): `terrain_changes`, `too_steep_to_walk`, `roads`, `paths` and `drivable`. An unknown id is an
error that lists the known ones. The layers that show the roads generate them (the first time; the result is cached
until the project or `edits/ways.toml` changes), which needs `dayzmake` and the DayZ Server install; a render without those layers never
does.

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
`edits/ways.toml` is never overwritten. There is no undo in `naves mcp <dir>` (the editor has one). The edits are
in the generated roads of `roads_stats`, `validation_list` and the road layers of `render_topdown` at once, but the
game changes only with the next `build`.

**`roads_stats`** and **`validation_list`** generate the roads too. A project without OpenStreetMap files has
empty numbers and no violations, not an error. `validation_list` takes an optional `rule` (`road_not_drivable`,
`road_misses_terrain`, `path_too_steep`, `road_grade`, `road_gap`, `road_kink`, `road_in_water`, `road_conflict`,
`earthworks_capped`, `orphaned_edit`, `join_without_junction`, `tunnel_omitted`, `junction_too_steep`, `road_far_from_ground`, `road_over_water`, `road_duplicate_dropped`, `bridge_clearance`, `bridge_blocks_road`, `bridge_not_built`, `bridge_buried`, `bridge_post_floats`, `bridge_end_step`, `road_roundabout_collapsed`, `road_sidepath_dropped`, `road_stub_dropped`, `road_junctions_merged`, `road_junctions_not_merged`, `bridge_approach_made`, `bridge_end_at_junction`, `road_curve_widened`, `road_curve_too_tight`, `road_curve_planned`, `road_curve_not_planned`, `lot_smoothed`, `lot_surface_only`, `lot_excluded`, `lot_steep`, `lot_move_limited`, `road_in_lot_dropped`, `edit_broken`, `edit_original_changed`, `edit_outside_map`) and then lists only that rule. If
the tools are missing, the error starts with "Roads need dayzmake" and says what is missing.

**`build`** runs the same build as [`naves build`](cli.md), which can take minutes. The result lists the
progress lines the build printed, `planning`, the one-line summary of road planning, `smoothing`, the one-line summary of the road smoothing, `lots`, the one-line
summary of the lot stage, and `edits`, the one-line summary of the hand-made road edits (left out when there are none). `planning` and `smoothing` are `null` while their stages are off, as they are in this release; `lots` is left out of
the result if the lot stage did not run. With road planning on, `planning` has the zones, planned and kept, tight length before and after, largest move and legs steeper than drawn, the numbers in `roads.planning` of `build/report.json`. With the smoothing on, `smoothing` has the chains, largest move, tight length before and after and the zones
reached, the numbers in `roads.smoothing` of `build/report.json`; `lots` has the lots by kind,
the smoothed ones by form and surface, the steep and move-limited ones, the removed and cut roads and the entries lost, the numbers in
`roads.lots`. If a tool is missing, the error names it and the variable to set.

Errors are returned as tool errors with a message (the `isError` flag of the MCP result); the server keeps
running. The heightmap needs DEM files in `sources.dem`; without them `heightmap_stats` and `render_topdown`
say so.
