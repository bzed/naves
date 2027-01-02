<!--
SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>

SPDX-License-Identifier: AGPL-3.0-or-later
-->

# Command line

```text
naves <COMMAND>
```

`naves --help` and `naves <command> --help` print the same information. `naves --version` prints the version.

## `naves new`

```text
naves new <DIR> --name <NAME> --center <LAT>,<LON> --extent <METRES>
```

Creates the project folder `<DIR>` with a [`naves.toml`](project-file.md) and a `.gitignore` that excludes
`build/` and `secrets/`. It stops with an error if `<DIR>/naves.toml` exists already, and never changes an
existing project.

| Option | Meaning |
|---|---|
| `<DIR>` | the folder to create |
| `--name <NAME>` | display name of the map; the identifier used in file names and config classes (`world`) is derived from it |
| `--center <LAT>,<LON>` | centre of the real-world area in degrees, for example `47.585,12.965` (a negative latitude is written `-33.9,18.4`) |
| `--extent <METRES>` | side length of the real-world square in metres |

The new project has no elevation data yet: `naves fetch` gets every input it lacks (see below), or add DEM files
to `sources.dem` before you build.

## `naves build`

```text
naves build <DIR> [--timings] [--threads <N>] [--no-cache]
```

| Option | Meaning |
|---|---|
| `<DIR>` | the project folder (the one with `naves.toml`) |
| `--timings` | print a `TIME` table (`TIME <name> calls <n> total <s> max <s>`) of where the build spent its time to standard error, sorted by total time; writes nothing into `build/` |
| `--threads <N>` | how many threads the build may use (1–1024; default: `NAVES_THREADS`, else half the cores, at least 1); the output is byte-for-byte the same for any number |
| `--no-cache` | make every fit again instead of reusing the fits of earlier builds (see below); the output is byte-for-byte the same either way |

Builds the mod and the server mission of the project in `<DIR>`:

1. reads the project and the DEM files;
2. samples the scaled heightmap (an area that the DEM files do not cover is an error that names the position);
3. reads the land cover and OpenStreetMap files of the project, if any (a missing or unreadable file is an error
   that names it; a map that they only partly cover is a warning), and decides the ground of every map cell;
4. paints the satellite image, the surface mask and the tile materials;
5. converts the images, runs `binarize.exe` on the world, packs and signs the PBO together with the map's mission
   script (`scripts/5_Mission/naves_climate.c`, which gives the map the weather and the temperatures of its climate);
   a map with [Náves' own plants](vegetation.md) gets them as a second, signed PBO in the same mod;
6. assembles the server mission from the installed `dayzOffline.enoch`, and writes `ATTRIBUTION.txt` into the mod
   folder.

With [`[[mods]]`](project-file.md#mods) in the project the build also writes `build/mods.json`, the mods players need,
and prints it with the chosen mods that nothing is taken from.

Progress goes to standard error, and so do the warnings and one line per OpenStreetMap bridge that says what it was built
from (`bridge 11:2-3 at (x, y), 9.0 m: panels 3 x 1 at scale 1.00`; the same is in `build/report.json`), one line on
whose temperatures a map without `[weather.real]` has (*The map has the temperatures of Nasdara; `naves weather fetch`
fetches the real ones of its place*, see [Weather](weather.md#the-limits)), and, when the road
planning is on (it is off in this release), one line on it (zones, planned and kept, tight length before and after, largest
move, legs steeper than drawn; the numbers are in `roads.planning` of `build/report.json`, which says
`{"enabled": false}` while it is off), and, when the road smoothing is on (it is off in this release), one line on it (chains,
largest move, tight length before and after, curve zones reached; the numbers are in `roads.smoothing` of
`build/report.json`, which says `{"enabled": false}` while it is off), and one line on the lots (the lots by kind, the smoothed ones by form and surface, the steep and move-limited ones, the roads removed and cut, and the entries lost; the numbers are in `roads.lots`). a line on the hand-made edits when there are any (`Edits: ...`, with `; N terrain edits applied, ...` for `edits/terrain.toml`, `; N ground edits applied, N off the map, N not placeable` for `edits/ground.toml` and `; N models placed, N bridges replaced, N object edits applied, ...` for `edits/objects.toml`; `edits` in `build/report.json` has `applied`, `broken`, `changed`, `outside` for the road edits, `terrain_applied`, `terrain_broken`, `terrain_outside` for the terrain edits, `ground_applied`, `ground_off_map`, `ground_unprojected` for the ground edits, and `models_placed`, `bridges_replaced` for the models and bridges it built, `objects_edited` for the object edits it applied to a generated object and `objects_broken`, `objects_outside` for the entries it kept in the file without building them). The last two lines on standard output are the folders to use:

```text
Mod:     <DIR>/build/@naves_<world>
Mission: <DIR>/build/missions/dayzOffline.<world>
```

Everything below `<DIR>/build/` is rebuilt from scratch each time. The signing key is created once in
`<DIR>/secrets/` (`naves_<world>.biprivatekey` and `.bikey`) and reused; **keep the private key out of version
control and do not share it**. The tools the build needs, and the variables that locate them, are listed in
[Installation](installation.md); [Troubleshooting](troubleshooting.md) explains the error messages.

| Variable | Meaning |
|---|---|
| `DAYZ_SERVER` | the DayZ Server install that provides `dayzOffline.enoch` (default: `<Steam>/steamapps/common/DayZServer`) |
| `NAVES_THREADS` | maximum threads `naves build` may use when `--threads` is not given (default: half the available cores, at least 1) |
| `NAVES_CACHE` | `off` builds without the fits of earlier builds, like `--no-cache` |

### The fits of earlier builds

Fitting road and rail pieces to a line is the slowest step of a build, and most of it repeats: the
second build of a project, or a build after a small edit, asks for fits the earlier build already
made. Every fit is therefore kept in `$XDG_CACHE_HOME/naves/fit` (else `~/.cache/naves/fit`; with
neither variable set, the fallback in the system's temporary folder is not used and a build keeps no
fits), one small JSON file per fit, named after a SHA-256 over everything the fit depends on: the
line, its start and goal, the pieces the catalog read from the game, the rules of the family, the
version of Náves and the epoch of the fit code. A build that follows
another with the same input makes no fit at all; a build after a moved road makes only the fits that
read the moved line.

The folder is trimmed to 2 GiB after every build, the least recently used files first, and a file
that is damaged, of another fit or larger than 16 MiB is a miss: the fit is made again. What a
build removes is only what this code wrote: the folders of other epochs (whose names are all digits)
and, over the limit, the oldest `<64 hex>.json` files of the epoch's folder and its own temp files.
A folder of the cache that is a symbolic link is neither removed nor trimmed, and a file of another
name or in another folder is left alone. **Deleting the folder is always safe**, it only makes the
next build slow again. `--no-cache` and `NAVES_CACHE=off` build without it; the output of a build is
byte-for-byte the same either way, so a fit that would change the result cannot be reused: a change
of the fit code is named by the epoch, which puts it in a folder of its own (and the folders of other
epochs are removed).

## `naves fetch`

```sh
naves fetch [DIR]
```

Fetches every input the project in `DIR` (default: the current folder) lacks, and leaves the kinds that have a
file on disk alone. The five kinds, in this order, each with the command that fetches it on its own:

| Kind | `naves.toml` | Fetched with | From |
|---|---|---|---|
| elevation | `sources.dem` | `naves dem fetch` | Mapterhorn, a bare-earth height model |
| land cover | `sources.land_cover` | `naves landcover fetch` | ESA WorldCover tiles |
| tree cover | `sources.tree_cover` | `naves treecover fetch` | Copernicus Tree Cover Density (Europe) and Hansen Global Forest Change |
| OpenStreetMap | `sources.osm` | `naves osm fetch` | the Overpass API |
| imagery | `sources.imagery` | `naves imagery fetch sentinel2-scenes` | one Sentinel-2 scene |

A kind that has at least one listed file on disk is left alone, so a project that brings its own Copernicus tiles
keeps them and gets the rest.

Tree cover is the exception: it needs a listed file that covers the map, so it is also fetched when the listed files
are for another area (for example after the area was moved) or cannot be read. A file covers the map when it holds
the map plus 1 km of real ground on every side. Those files stay listed, and the fetched ones are added (the
[Copernicus one before the Hansen one](#naves-treecover-fetch)). A project that already lists a file that covers the
map is left alone, also when it is only the Hansen file (fetched with `--source hansen`): `naves treecover fetch` adds
the Copernicus data. Where no tree cover is measured anywhere on the map, no file is written, the report says `tree
cover: nothing measured here, no file written`, and every later run asks again. The files are for the forests of the
[vegetation](vegetation.md#measured-tree-cover).

A listed file that is **not** on disk is reported by name with the command that writes a new one (except for tree
cover where nothing is measured: there is nothing to write, so no command is named), and a run never writes over the
file of a user, who may have moved it somewhere else. When the kind of a gone file is fetched anyway
— it lists nothing that is on disk — the file that the fetch writes takes its place and the gone entry comes off the
list, and the report says so per kind (`elevation: replaced dem/Copernicus_E012_00_DEM.tif (not on disk)`); that way
a later `naves build` does not stop on a line that points at nothing. A kind that fails is reported with its reason,
keeps its list as it was, and the other kinds are fetched anyway; the command then ends with an error naming them.

The last input has no file: the real monthly weather of the area, `[weather.real]`. A project that has the table is
left alone; one without it gets it after the kinds, from Open-Meteo, exactly as [`naves weather
fetch`](#naves-weather-fetch) writes it, with the API key from `NAVES_OPEN_METEO_API_KEY` and the current year in the
Copernicus notice. A failed weather fetch is reported as `weather: failed: …` and, like a kind, ends the command with
an error naming it. A project whose five kinds are all there and that has its weather table is not touched at all.

The files and their licences are the ones the single commands write; the map credits them when it is built. See
[Getting started](getting-started.md), [`naves dem fetch`](#naves-dem-fetch), [`naves landcover fetch`](#naves-landcover-fetch),
[`naves treecover fetch`](#naves-treecover-fetch),
[`naves osm fetch`](#naves-osm-fetch), [`naves imagery fetch`](#naves-imagery-fetch) and
[`naves weather fetch`](#naves-weather-fetch).

## `naves navmesh`

```sh
naves navmesh <DIR> [--server <HOST[:PORT]>] [--capture <FILE>] [--threads <N>] [--start-timeout <SECS>]
```

Builds the navigation mesh of the project's world into `<DIR>/navmesh/<world>.nm`, from a `DayZDiag` it starts, from
a data server you name, or from a capture. `naves build` packs the mesh once it exists, so the order is `naves
build`, then `naves navmesh`, then `naves build` again. See [Navigation mesh](navmesh.md).

| Option | Meaning |
|---|---|
| `<DIR>` | the project folder |
| `--server <HOST[:PORT]>` | use this navmesh data server instead of starting `DayZDiag` (port 36533 by default); cannot be combined with `--capture` |
| `--capture <FILE>` | build the mesh from a `.dzgeo` capture instead of from a server; cannot be combined with `--server` |
| `--threads <N>` | how many tiles to build at once (default: the cores minus one); the mesh is the same for any number |
| `--start-timeout <SECS>` | how many seconds to wait for the data server of the `DayZDiag` it starts (default: 300) |

Progress goes to standard error (`navmesh: 32/163 tiles`, at most once a second). The last line on standard output
names the file, with the tiles that have walkable surface and the ones without:

```text
wrote <DIR>/navmesh/<world>.nm (161 tiles, 2 empty, 12.4 s)
```

Starting `DayZDiag` needs the DayZ client, *Proton* and a Steam folder, and links the mod into the DayZ install while
the game runs (see [Navigation mesh](navmesh.md) for what the run does and what to do when it fails). On Windows, use
`--server`.

## `naves dem fetch`

```sh
naves dem fetch [DIR] [--zoom Z] [--pixel-m M] [--force]
```

Fetches a bare-earth height model from [Mapterhorn](https://mapterhorn.com) for the area of the project in `DIR`
(default: the current folder) plus a margin of 1 km, and puts it first in `sources.dem` of `naves.toml`. It first
prints the credit, the zoom it found, the number of tiles and the expected download (about 340 MB for the
Berchtesgaden example), then downloads with four requests at a time.

| Option | Meaning |
|---|---|
| `DIR` | the project folder |
| `--zoom Z` | fetch at this zoom level (12 to 18) instead of the finest zoom that the pixel needs (twice the resolution of `--pixel-m`) and Mapterhorn has for the area; skips the check for the 30 m fallback |
| `--pixel-m M` | the pixel size of the raster in real metres (default 2.5; it grows until the raster fits the limits of the build) |
| `--force` | write the 30 m fallback where Mapterhorn has nothing finer |

It writes, inside the project:

- `dem/mapterhorn/`, the cache of the tiles (a tile that does not exist is remembered, too; a second run does not ask
  the server again);
- `dem/mapterhorn_dtm.tif`, the height model as a GeoTIFF;
- `dem/mapterhorn_dtm.attribution.txt`, the credit and the tiles that only have the fallback inside a covered region;
- the entry `dem/mapterhorn_dtm.tif` at the front of `sources.dem` (an existing entry moves to the front; nothing else
  is changed).

Where Mapterhorn has nothing finer than Copernicus GLO-30 (most of the world outside Europe and the US) the command
refuses, says so and leaves `naves.toml` as it is; `--force` fetches the 30 m fallback anyway. Any other error also
leaves `naves.toml` unchanged. See [Getting started](getting-started.md#2-add-elevation-data).

## `naves landcover fetch`

```sh
naves landcover fetch [DIR]
```

Fetches the [ESA WorldCover](https://esa-worldcover.org/) land cover tiles for the area of the project in `DIR`
(default: the current folder) plus a margin, from
`https://esa-worldcover.s3.eu-central-1.amazonaws.com/v200/2021/map/`, and lists them in `sources.land_cover` of
`naves.toml`. A tile covers 3° of latitude and longitude (about 330 km) and about 85 MB; which tiles the area needs
follows from its position and is printed with each download.

It writes, inside the project:

- `landcover/ESA_WorldCover_10m_2021_v200_<TILE>_Map.tif`, one file per tile, under the name the mosaic uses
  (`N45E012` is the tile whose south-west corner is 45 °N, 12 °E);
- the entry of every tile at the end of `sources.land_cover` (a file that is listed already is not added again).

A tile whose file is already in `landcover/` is not downloaded again, so a second run only fetches what is missing.
An error leaves the files that were written in place and `naves.toml` as it was. The files are © ESA WorldCover
project 2021, CC BY 4.0, which the built map credits. See [Getting started](getting-started.md#ground-from-real-data)
and [Project file](project-file.md).

## `naves treecover fetch`

```sh
naves treecover fetch [DIR] [--source eu|hansen] [--refresh]
```

Fetches the measured tree cover (the share of the ground under crowns) of the area of the project in `DIR` (default: the
current folder) plus a margin of 2 km, and lists the files in `sources.tree_cover` of `naves.toml`.
[`naves fetch`](#naves-fetch) does the same when no listed file covers the map. **The forests of the
[vegetation](vegetation.md#measured-tree-cover) use the files.**

There are two sources, and by default both are fetched, the more detailed one first in the list:

- `eu`: the [Copernicus Tree Cover Density 2018](https://land.copernicus.eu/) of the European Environment Agency, at
  10 m, for Europe (asked only for maps that touch 27° to 72.4° N and 32° W to 46.3° E). It comes from the image
  service of the agency at `https://image.discomap.eea.europa.eu/`, as pictures of at most 4000 x 4000 pixels, the
  area plus 1 km more; for a map of 16 km that is one request and about 4 MB.
- `hansen`: the worldwide [Hansen Global Forest Change](https://glad.earthengine.app/view/global-forest-change) data
  version 1.13, at 30 m, the cover of the year 2000. Only the rows of the map are downloaded from its 10° tiles (about
  400 MB each), by range requests from `https://storage.googleapis.com/earthenginepartners-hansen/GFC-2025-v1.13/`;
  for a map of 16 km that is about 17 MB. One fetch downloads at most 1 GiB.

A default run goes on when the EU service does not answer: it fetches the Hansen data, which covers the whole world,
and says in one warning what failed, that the map has the Hansen data instead, and that `--source eu` fetches the
Copernicus data once the service answers again. A file the EU wrote earlier stays, and so does its entry in
`sources.tree_cover`. When both sources fail, the error names both.

`--source eu` or `--source hansen` fetches only that one. It never takes the other source instead: if that source
cannot be reached, the command fails, names the source and the `--source` that goes around it, and leaves
`naves.toml` as it was. A file that was already written whole stays.

It writes, inside the project:

- `treecover/eu_tcd_2018.tif` and `treecover/hansen_gfc_v1.13.tif`: 0 to 100 percent of the ground under crowns, 255
  for **no measurement**;
- the entry of each file in `sources.tree_cover`, with its credit and licence (and `low_growth = true` for the
  Copernicus file). An entry with the same path is replaced where it stands, a new one is added at the end, and a new
  Copernicus entry goes before the Hansen one. Files of your own keep their place.

No measurement means: the value is 0 and there is no tree cover within 1 km; for Hansen also forest lost after 2000
(up to 2025) or no tile (sea, beyond 80° N or 60° S); for Copernicus also a place without a satellite image or outside
the area. If a source measures nothing in the whole area, its file is not written, and a line says so (an older file
that no longer covers the map stays listed).

A file that is there and covers the map is not fetched again; `--refresh` fetches it again. After the area was moved or
grown the file no longer covers it and is fetched again. A file is judged by the area it covers: one that was damaged
inside is kept until `--refresh`. An error leaves `naves.toml` as it was.

## `naves mcp`

```sh
naves mcp <DIR>
naves mcp --attach [ENDPOINT] [--project DIR]
```

Runs the [MCP server](mcp.md) on standard input and output, for an AI client that starts it. With a project folder
`DIR` it serves that project by itself. With `--attach` it is only a bridge: it connects to the MCP server of a running editor and copies standard input
and output to it until either side closes.

- `--attach` alone finds the editor by itself, through the small private file every running editor writes (see
  [the MCP server](mcp.md#in-the-editor)). It tries the editor whose project contains the working folder first
  (the deepest project first), then the others, the newest first, and uses the first that answers. `--project DIR`
  connects only to the editor that has exactly the project folder `DIR` open.
- `--attach ENDPOINT` connects to that endpoint; the token that lets it in is read from the environment variable
  `NAVES_MCP_TOKEN`, and a missing or malformed token is an error. `--project` does not go with it.

An editor that cannot be reached (not running, or **Settings → Agent → Let agents use the editor** is off) is an
error. A folder and `--attach` together are refused, and so is neither.

## `naves imagery fetch`

```sh
naves imagery fetch <ID> [DIR] [--from DATE --to DATE]
```

Fetches imagery from the catalogue source `ID` (see `naves imagery list`) for the area of the project in `DIR` into its
`imagery` folder and lists the files in `naves.toml` with their licence. It first prints the licence, a
**NON-COMMERCIAL** line where the source does not allow commercial use, and how much will be downloaded. `--from` and
`--to` (both, `YYYY-MM-DD`) set the dates of a search for scenes; by default the last two summers are searched. An
unknown `ID` is an error that lists the ids there are. See [Imagery](imagery.md).

## `naves imagery list`

```sh
naves imagery list [DIR]
```

Shows which imagery sources have something for the area of the project in `DIR` (default: the current folder), best
first, with how much of the map each covers, its pixel size, its licence and a **NON-COMMERCIAL** mark where the
licence does not allow commercial use. Sources of the user's own `imagery-sources.toml` are included. Nothing is
fetched. See [Imagery](imagery.md).

## `naves osm import`

```sh
naves osm import [DIR] [--refresh]
```

Imports the OpenStreetMap extracts listed in `[sources] osm` of `naves.toml` into the project's own copy,
`osm/copy.osm.pbf`, for the area of the project in `DIR` plus 1 km on every side. Builds, the GUI and the MCP server
read only that copy, so run this once for a project that has extracts but no copy yet, and again when the map's area
leaves the copy. It prints a progress line to standard error at the start of every pass over the extracts, then what it added, or
that the copy already covers the map, and warnings (extracts that do not cover the whole area; extracts in
`naves.toml` that the copy was not made from, which `--refresh` reads).

| Option | Meaning |
|---|---|
| `DIR` | The project folder (default: the current folder) |
| `--refresh` | Read the extracts again and replace the copy, even when it covers the map |

When an extract has changed since the import, a plain import stops and names the extract; `--refresh` reads it again.
A refresh lists the edits in `edits/ways.toml` whose OpenStreetMap original changed (`w<id>` for a way, `n<id>` for
a node you moved whose original position is another now): they still apply, but may no
longer match it. See [Troubleshooting](troubleshooting.md) and [Project file](project-file.md).

## `naves osm fetch`

```sh
naves osm fetch [DIR]
```

Downloads the OpenStreetMap data of the area of the project in `DIR` (default: the current folder) from the
[Overpass API](https://overpass-api.de/) and imports it, for a project that has no extract of its own yet. It asks for
every node, way and relation of the area to import (the map plus 1 km on every side) and then writes, inside the
project:

- `osm/overpass.osm.pbf`, the answer as an extract (written atomically);
- the entry `osm/overpass.osm.pbf` at the end of `sources.osm` of `naves.toml` (a project that lists it already keeps
  one entry);
- the project's own copy `osm/copy.osm.pbf`, read from the new extract.

The query is `[out:json][timeout:600][maxsize:1073741824];(nwr(S,W,N,E););(._;>;);out body;` with the corners of the
area in degrees with seven decimals, rounded outwards so the answer covers the whole area. The answer may be up to
1 GB; one that the server marks as incomplete (it ran into its limits or the query timed out) is refused rather than
written, because the extract would claim an area it does not hold. Elements the fetch cannot use (a node without a
position, a relation member of an unknown type) are left out and counted in a progress line.

The data is © OpenStreetMap contributors, ODbL 1.0, which the built map credits. A second fetch replaces the extract
and reads the project's copy again. See [Getting started](getting-started.md#roads) and [Project file](project-file.md).

## `naves weather fetch`

```sh
naves weather fetch [DIR]
```

Fetches the real monthly weather of the area of the project in `DIR` (default: the current folder) from
[Open-Meteo](https://open-meteo.com/) and writes it into `[weather.real]` of `naves.toml`: one value per month for the
reference period 1991 to 2020 — the mean daily maximum and minimum temperature, the share of the days with at least
1 mm of precipitation, the share of the precipitation that falls as snow, the cloud cover, the relative humidity, the
mean wind direction, and the mean of the daily maximum wind speed (see [Project file](project-file.md#weatherreal)
for the fields).

Two requests are made, one to the `era5_land` reanalysis for the temperatures and one to `era5` for everything
`era5_land` has no value for. The temperatures are downscaled by Open-Meteo to the height of the centre of the area,
which `ref_elevation_m` records. The temperature limits of the map (`weather.min_temp_c`, `weather.max_temp_c`) are
kept as they are; only a table that validates is written, and a fetch that fails leaves `naves.toml` as it was. A
second run replaces the table. Settings changed while the fetch runs stay; if the centre of the map was moved
meanwhile, nothing is written and the command fails, so fetch again.

The free API is for **non-commercial use only**, and it rate limits: one fetch uses about a third of the hourly allowance. A run
that hits the limit waits a minute and tries once more; if it is refused again, it says so and stops. With a paid Open-Meteo subscription, put the key into `NAVES_OPEN_METEO_API_KEY`; the paid host
is used then. The key is read from that variable and nowhere else, it may hold letters, digits, `_` and `-` only, and
it never reaches the project file, a log line or an error message.

The data is `Weather data by Open-Meteo.com (https://open-meteo.com/), CC BY 4.0`, which the built map credits, and
the Copernicus notice it carries names the year of the fetch. `naves fetch` and **Get missing data** in the editor
write the same table when a project has none. See [Getting started](getting-started.md#2-fetch-the-inputs).
