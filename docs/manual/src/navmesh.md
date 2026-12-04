<!--
SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>

SPDX-License-Identifier: AGPL-3.0-or-later
-->

# Navigation mesh

Infected, animals and AI move along a navigation mesh (a `.nm` file). A terrain without one still loads, but the
server logs `Unable to load navmesh` and nothing walks by itself. Náves makes the mesh itself: `naves navmesh` starts
`DayZDiag_x64.exe` as a navmesh data server, fetches the navigation geometry of every tile from it and builds the
mesh with the generator inside Náves (the `dayzmake-core` library). No other program is needed.

The order is `naves build`, then `naves navmesh`, then `naves build` again:

1. `naves build <project>` builds the mod. The generated world config has a `Navmesh` class that inherits the game's
   agent size, tile size and jump and climb link types from Livonia and sets the file name and the generation seed:
   the ground at the middle of the map. The build records that seed in `build/report.json` as well.
2. `naves navmesh <project>` writes `<project>/navmesh/<world>.nm`. It passes the seed of the build to the generator
   itself, because `DayZDiag` sends the world's seed at height 0 and the generator's island filter looks 30 m around
   the seed only: with the seed at height 0 it finds no polygon on a map whose ground is far from the water line and
   skips the filter, which leaves isolated islands walkable. A project without `build/report.json` (built with an
   older Náves) makes the run say so and use the seed of the data server, so run `naves build` first.
3. `naves build <project>` packs the mesh into the mod. **If `<project>/navmesh/<world>.nm` exists, `naves build`
   packs it.**

```sh
naves build  berchtesgaden
naves navmesh berchtesgaden
naves build  berchtesgaden
```

## What the run does

`naves navmesh` needs what the build already needs for `binarize`: the DayZ client (with `DayZDiag_x64.exe`),
*Proton* and a Steam folder, see [External tools](installation.md#external-tools). A game window may appear.

- The mod is linked into the DayZ install while `DayZDiag` runs, because the game resolves `-mod=` relative to its
  own folder: a symlink `<DayZ>/@naves_<world>` to `<project>/build/@naves_<world>`. It is removed when the run ends.
- Everything else lives in a sandbox folder: the server config, a copy of the mission with an empty `init.c`, the
  profile folder and a private Wine prefix. The game's own prefix is never used, so stopping a run cannot damage your
  DayZ client. The sandbox is deleted when the run ends.
- The data server is used once it has answered three probes in a row, two seconds apart: the mesh starts about ten
  to fifteen seconds after the start. `DayZDiag` refuses a connection that comes right after a finished one, so
  such a connect is tried again after a second. The first run takes longer, because Proton creates the prefix then.
  `--start-timeout <SECS>` (default 300) says how long to wait.
- **One game at a time.** The data server listens on port 36533. If something else holds it, the run stops before it
  starts anything.
- The generator builds about 10 to 20 tiles per second. A 6.4 km map has 128 × 128 tiles of 50 m.
- Progress goes to standard error, at most once a second (`navmesh: 32/163 tiles`). The last line on standard output
  names the file: `wrote <project>/navmesh/<world>.nm (161 tiles, 2 empty, 12.4 s)`.
- The island filter floods the mesh from the seed and flags every polygon it cannot reach. When it finds no polygon
  near the seed it does not run, and the run says so on standard error:
  `navmesh: island filter skipped: no polygon near the seed (512.0 585.5 512.0)`. Such a mesh has no islands
  flagged; a seed on the ground (the one from `build/report.json`) is what the filter needs.
- A run that fails after the server started — the wait for a server that never answers steadily, or tiles that
  cannot be built — stops `DayZDiag` too and keeps the sandbox, because the `diag.log` and the RPT in it are what
  explain the failure; the error says where the folder is. A run that worked deletes it.
- **`Ctrl-C` stops `DayZDiag` too**, and removes the link and the sandbox. A run that was killed hard (`kill -9`, a
  crash) can leave `DayZDiag` running: stop it with
  `WINEPREFIX=<sandbox>/prefix/pfx "<Proton folder>/files/bin/wineserver" -k`, where the sandbox is the
  `naves-navmesh.*` folder in the sandbox base (`/var/tmp` by default, or `NAVES_SANDBOX_BASE`). The next run
  reuses a leftover link by itself.

**Rebuild the mesh after the terrain changes.** Roads reshape the terrain around them (see
[Roads](getting-started.md#roads)), and a mesh made for the terrain from before no longer fits it: infected and
animals would stand in cuttings or walk through embankments. `naves build` warns when the project has a mesh and the
world has roads. Run `naves navmesh` again after such a change, and `naves build` once more to pack the new mesh.

## When a few tiles fail

A run that cannot build every tile writes `<project>/navmesh/<world>.partial.nm` and leaves the previous
`<project>/navmesh/<world>.nm` as it was, so a broken run never replaces a working navmesh. The error names the first
five tiles that failed and the sandbox that was kept, which holds the logs of the run. Fix the cause and run the whole
map again; a complete run deletes the partial file.

## `--server`: a data server you started yourself

Use `--server` when you start `DayZDiag` yourself, or when it runs on another machine:

```sh
naves navmesh <project> --server 127.0.0.1            # port 36533 by default
naves navmesh <project> --server 192.0.2.10:36533
```

`DayZDiag` needs the mod in its install folder, an empty mission (a mission whose `init.c` has an empty `main()`),
a server config with these keys, and `-port=` set to a port that is not the default:

```text
DayZDiag_x64.exe -server -startNavmeshDataServer
    -mod=@naves_<world> -config=serverDZ_navmesh.cfg -mission=<empty mission folder>
    -profiles=<folder> -port=<free port>
```

```cpp
hostname = "naves navmesh";
password = "";
passwordAdmin = "";
maxPlayers = 10;
verifySignatures = 0;
forceSameBuild = 0;
BattlEye = 0;
disableVoN = 1;
instanceId = 1;
storageAutoFix = 1;
class Missions
{
    class DayZ
    {
        template="dayzOffline.<world>";
    };
};
```

`maxPlayers = 1` does not work: `DayZDiag` logs `[Server] :: termination in: 10` and quits about fifteen seconds
after the start. The keys above are the ones that were tested; the full measurement is in
`docs/formats/navmesh-data-server.md` in the source.

On Linux, run it through Proton like the game client (see `AGENTS.md`, *Testing a built map in the game*); the mod
folder has to be reachable inside the install, which means the symlink `<DayZ>/@naves_<world>`.

## `--capture`: a recording of a data server

A run can be repeated without the game. `dayzmake navmesh generate --record` saves what a data server sends into a
`.dzgeo` file, and `naves navmesh` replays it:

```sh
naves navmesh <project> --capture berchtesgaden.dzgeo
```

The mesh is the same byte for byte as from the server it was recorded from, so a capture is what a bug report about
a mesh needs.

## Windows

Starting `DayZDiag` automatically is Linux only (Proton). On Windows, start the server as above and pass it:
`naves navmesh <project> --server 127.0.0.1`.

## After an interrupted run

A run that was killed may leave the link `<DayZ>/@naves_<world>` behind. The next run reuses it when it points at
this project's mod, and stops with an error when it does not: anything else at that path is never replaced, so the
message asks you to move it away yourself.

The server log of the final map should no longer contain `Unable to load navmesh`.
