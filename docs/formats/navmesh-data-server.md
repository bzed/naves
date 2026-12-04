<!--
SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>

SPDX-License-Identifier: AGPL-3.0-or-later
-->

# DayZDiag as a navmesh data server

`DayZDiag_x64.exe` can send the navigation geometry of the world it loaded to another program. That is
how the navmesh of a Náves world is built: the game serves the tiles, `dayzmake-core` asks for them tile
by tile and writes the mesh. This file is what was measured on 2026-12-04, DayZ 1.30 client, "Proton -
Experimental" (Proton 11.0-100), headless sway. `crates/naves-export/src/navmesh_server.rs` follows it.

## Command line

Run `proton run` from the DayZ client install, with `./DayZDiag_x64.exe` as the program:

```sh
export STEAM_COMPAT_CLIENT_INSTALL_PATH=$STEAM_ROOT
export STEAM_COMPAT_DATA_PATH=<sandbox>/prefix        # fresh and empty; `proton run` fills it
export STEAM_COMPAT_INSTALL_PATH=<DayZ client install>
export STEAM_COMPAT_APP_ID=221100 SteamAppId=221100 SteamGameId=221100
cd <DayZ client install>
"$PROTON" run ./DayZDiag_x64.exe -server -startNavmeshDataServer \
  -config='Z:\<sandbox>\serverDZ_navmesh.cfg' \
  -mission='Z:\<sandbox>\mpmissions\dayzOffline.<world>' \
  -profiles='Z:\<sandbox>\profiles' \
  -port=2402 -dologs -adminlog -nosplash -nopause -mod='@naves_<world>'
```

- `-server` plus `-startNavmeshDataServer` is what makes it a data server instead of a game: the port
  the client connects to is TCP 36533, not `-port=` (`-port=` is the game port the server still opens).
- `-mod=` is resolved relative to the install folder, so the mod has to be reachable there: a symlink
  `<DayZ>/@naves_<world>` → the project's `build/@naves_<world>` is what the launcher places and removes
  again.
- Every path in a `-option=` is a Wine `Z:` path (`Z:\` is `/`). A path with a space, a quote or `..`
  cannot go onto that command line; the launcher refuses such a project path.

## The private Wine prefix works

A fresh, empty `STEAM_COMPAT_DATA_PATH` is fine. `proton run` creates the prefix itself ("Proton:
Upgrading prefix from None to 11.0-100", 320 MB) and no separate `cmd.exe /c exit` run is needed.

The game's own prefix (`steamapps/compatdata/221100`) is **not** used, so a stop cannot touch the user's
DayZ client. Stop with the `wineserver` of that prefix only:

```sh
WINEPREFIX=<sandbox>/prefix/pfx <proton dir>/files/bin/wineserver -k
```

That ends `DayZDiag_x64.exe`, the Wine `steam.exe` and the python Proton launcher within a second, and
port 36533 is closed afterwards. The Proton child process is killed and reaped as well, because the
launcher is not a Wine process and can outlive the `wineserver`.

## Readiness

Port 36533 listens about 9 s after the start, and the first answer to a probe comes after about 10 s. The
first run of a fresh prefix is slower (the prefix is created then). A probe that fails says nothing about
the mod or the world; wait, then look at the RPT.

**A connection right after a finished one is refused.** Measured on 2026-12-04 with a 2 km test map
(`DayZDiag`, real client): the port opens about 6 s after the start and answers. When a client finishes a
complete exchange (the world params request) and connects again at once, the new connection is refused
(`Connection refused`, `strace` shows `ECONNREFUSED` within microseconds); a connect half a second later is
answered, and a bare connect and close without a request does not trigger it. Probes every 0.4 s from the start
were answered without a gap from 6.1 s to 42 s, so the port does not close during loading. `dayzmake-core`
retries refused connects of tile requests, but not the world params request at the start of a run
(bzed/dayzmake#150). `naves navmesh` therefore retries its probe and the start of the run, and waits for three
probes in a row, two seconds apart, before it uses a server it started.

The RPT, the script log and the `.ADM` log land in `-profiles=`
(`<sandbox>/profiles/DayZDiag_x64_<date>.RPT`).

## The server config

A minimal `serverDZ.cfg` (hostname, password, passwordAdmin, `maxPlayers = 1`, `verifySignatures = 0`,
`forceSameBuild = 0`, `BattlEye = 0`, `disableVoN = 1`, `class Missions`) does **not** work: `DayZDiag`
logs `NETWORK: server: Player dpid=2 added at playerIndex=0`, then `[Server] :: termination in: 10`, and
quits about 15 s after the start. The same happens with the stock `dayzOffline.enoch` mission and without
a mod, so it is the config, not the map. The stock `serverDZ.cfg` works.

This key set works (not bisected further):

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

`instanceId` and `storageAutoFix` are part of it; the difference from a config with `maxPlayers = 1` is
not only the player count.

## The mission the server loads

The mission in `-mission=` is a copy of the project's `build/missions/dayzOffline.<world>`, with its
`init.c` replaced by an empty `void main() { }`: the data server needs the world, not the game mode.

## The seed of the island filter

The world params the data server sends hold the world's `seedPosition`, but with the height zeroed: the config
`naves build` wrote had `seedPosition[] = {1024, 585.51, 1024}` (Berchtesgaden, 2026-12-04), and the data server
reported the seed as `(1024.0, 0.0, 1024.0)`. Stock Livonia reports y 0 as well.

The generator's island filter searches for the polygon nearest to the seed in a box of 30 × 30 × 3 m
(`SEED_EXTENTS`), so with y 0 it finds nothing on a map whose ground is far from the water line, skips the filter
and leaves every isolated polygon unflagged (reachable for AI). `naves navmesh` therefore passes the seed of the
world config to the generator (`GenerateOptions::seed`), which `naves build` records in `build/report.json` under
`navmesh.seed`.

## What it measures

With a small test project (Berchtesgaden, `naves build`), a probe reports
`world 8150.0 x 8150.0 m, tiles 163 x 163 of 50.0 x 50.0 m`, and `generate --range 80,80,84,84
--threads 4` built 25 tiles in 2.2 s (11.5 tiles/s, all from the running game).
