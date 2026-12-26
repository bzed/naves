<!--
SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>

SPDX-License-Identifier: AGPL-3.0-or-later
-->

# Binarizing a world with DayZ Tools under Proton

Result of the gate experiment of milestone 1, step 1 (`tools/bridge-experiment.sh`, replayable). **It works:**
BI's `binarize.exe` turns our editable world (8WVR, see `naves-formats`) into an `OPRW` world (version 32) when
run under Proton on Linux, and a local DayZ 1.30 server loads the result.

Tested 2026-11-04: DayZ Tools from Steam, Proton Hotfix, bzed's armake2 fork (now replaced by dayzmake 2.0.0), DayZ server 1.30 (build 127733 data),
flat test world (terrain 256 × 256, land 64 × 64 cells of 25 m, height 100 m, one tile material).

## Result

| Step | Outcome |
|---|---|
| `binarize.exe` | exit 0 in about 3 s, `out/bridgetest.wrp` starts with `OPRW`, version `32` (18 051 bytes for the flat world) |
| `armake2 build` + sign | `naves_bridgetest.pbo` (prefix `naves\worlds\bridgetest`) and a `.bisign`, 57 KB |
| local server (1.30, own ports) | RPT: `Loading landscape 'bridgetest'`, CE init finished, `Player connect enabled` |
| client join and screenshot | **not done**: the skill's recipe links the mod into the Steam `DayZ` folder, which `AGENTS.md` forbids; left for the user |

Warnings that did not stop anything are listed under "Open points".

## Layout the tool expects

Binarize runs in a sandbox that becomes Wine's `Z:`. The project root `P:` is a folder inside it:

```
<sandbox>/                      Z:\
  Binarize/                     copy of DayZ Tools' Bin/Binarize
  prefix/                       STEAM_COMPAT_DATA_PATH (Wine prefix, created by the first Proton run)
  out/                          output folder
  tex/                          (empty, passed as -textures)
  P/                            P:\   project root; also the current directory
    naves/worlds/<world>/
      config.cpp              world config as text (binarize reads it)
      <world>.wrp             the 8WVR
      data/layers/            s_XXX_YYY_lco.paa, m_XXX_YYY_lca.paa, p_XXX-YYY.rvmat
```

Wine's `Z:` must be confined to the sandbox, or binarize walks the whole filesystem:

```sh
export STEAM_COMPAT_CLIENT_INSTALL_PATH=$STEAM STEAM_COMPAT_DATA_PATH=<sandbox>/prefix SteamAppId=830640
"$STEAM/steamapps/common/Proton Hotfix/proton" run cmd.exe /c exit      # creates the prefix
ln -sfn <sandbox>   <sandbox>/prefix/pfx/dosdevices/z:
ln -sfn <sandbox>/P <sandbox>/prefix/pfx/dosdevices/p:
cd <sandbox>/P
"$PROTON" run cmd.exe /c 'Z:\Binarize\binarize.exe -always -textures=Z:\tex -binPath=P:\ P:\naves\worlds\bridgetest Z:\out > Z:\binarize.log 2>&1'
```

Notes:

- Every path has a drive letter and backslashes. The log is only readable through `cmd.exe /c "... > file"`.
- The first run creates the Wine prefix (about 30 s); later runs take seconds.
- Vanilla textures (`dz\surfaces_bliss\...`) did **not** have to exist under `P:` for the world to binarize.
- Vanilla **road models** (`dz\structures\roads\...`) do have to be there when the world places road pieces:
  otherwise binarize logs `Cannot open object <model>` for each model, finishes with exit 0, and every `Road N dirs`
  line of its log is 0, so no road is drawn in the game. `naves build` unpacks `structures_roads.pbo` of the DayZ
  Server install (dayzmake-core) to `P:\dz\structures\roads\` before binarize, and the archives of the Sakhal bridges,
  the concrete pipe (`structures_industrial.pbo`), the rails and the water (`water.pbo` to `P:\dz\water\`,
  `water_bliss.pbo` to `P:\dz\water_bliss\`) when the world uses them, removes `P:\dz` afterwards, and fails when the
  log names a model it could not open or has no road directions. The models never reach the mod. A build logs one
  `Cannot open object` with an empty name even without roads; that one is ignored. The
  message can start in the middle of a progress line (`... object "dz\Cannot open object dz\...`).
- Náves' own plant models (`P:\naves\plants\`, binarized already) lie beside the folder of the world, which is the only one
  the command line gives to be converted: binarize opens them as it opens the game's, and does not write them. The mod gets
  the files of the program, never files from `P:`.
- Nothing is written into Steam directories. Everything lives under `/var/tmp`.

## What binarize needs from the config

`config.cpp` next to the world file, with the world's class under `CfgWorlds` and `worldName` pointing at the
`.wrp` by its in-game path. The minimal config that worked is `tools/bridge-experiment/config.cpp`:

- `CfgPatches` with `requiredAddons[] = {"DZ_Data", "DZ_Surfaces_Bliss"}`,
- `CfgWorldList { class <world> {}; }`,
- `CfgWorlds`: `class DefaultWorld; class CAWorld: DefaultWorld { class Weather { class Overcast { class Weather1; ... Weather12; }; }; };`
  (the forward declarations the game's own world configs carry), then `class <world>: CAWorld` with `access`,
  `description`, `worldName`, `OutsideTerrain`, `Grid`, `centerPosition`, the clutter distances,
  `midDetailTexture`, `terrainNormalTexture`, `heightBlendingMode`, `bicubicMode` and an empty `class Names {}`.

The 8WVR material list holds the in-game path of every tile material, here
`naves\worlds\bridgetest\data\layers\p_000-000.rvmat`; the tile material format is in `terrain-layers.md`.

## Packing

`dayzmake build -k <key>` (armake2 before dayzmake 2.0.0, same arguments and result) on a folder whose `$PBOPREFIX$` is `naves\worlds\<world>` gives the PBO. It contains the
**binarized** `<world>.wrp` (not the 8WVR), the config (rapified to `config.bin`) and `data\layers\...`.

## Server side

- Mission: `mpmissions/dayzOffline.<world>`; the world is found by its `CfgWorlds` class name. A copy of
  `dayzOffline.enoch` with `init.c`, `db/`, `cfgeconomycore.xml` and a changed `cfgplayerspawnpoints.xml`
  (one position in the middle of the map) started the economy.
- Start with the mod in `-mod=@<world>`, the `.bikey` in `keys/`, and non-default ports.

## Open points

- The log has `Last problem is with texture ...s_000_000_lco.paa` and `...m_000_000_lca.paa` while building the
  primary texture mapping; the world still binarizes and loads. Whether the surface looks right in game is not
  checked (no client run). To check before relying on procedural satmaps: look at the world from a client.
- `OutsideTerrain>>satellite need to have TGA|PNG extension in config` (we used Livonia's outside satellite PAA
  path); harmless for loading.
- Server: no `ceFiles`, no navmesh (`AI (F): Unable to load navmesh for 'bridgetest'`), no `Names`. The server
  keeps running; infected and AI will not path without a navmesh (a later plan).
- Mission files missing from our copy: `cfgundergroundtriggers.json` and `cfgeffectarea.json` give warnings.
  Copying them from the source mission silences these.
- Binarize prints many `No entry '/CfgWorlds/DefaultWorld.*'` lines: values that the game's base config provides.

## Where a world file puts a model (2026-12-24)

The position of an object in a world file is the **bounding centre** of its model, not the origin its author built it
around. With `p` the position, `M` the 3x3 of the object (rotation times scale) and `c` the centre in the author's
coordinates, a point `v` of the author's model is at `p + M (v - c)`. So the origin is at `p - M c`, and to stand a
model's origin at a point, `p` is that point plus `M c`.

Evidence, from the official worlds (`enoch.wrp` and `chernarusplus.wrp` of the 1.30 install, OPRW 32): for each
object, the height of `p - M c` less the terrain height (triangle split, diagonal from the east vertex to the north
vertex) below that same point. `p.y - ground` is the figure if `p` were the origin.

| Kind (objects in enoch / chernarus) | median `p.y - ground` (enoch / chernarus) | `p - M c` within 0.25 m of the ground |
|---|---|---|
| residential houses (3 218 / 8 353) | 1.44 / 1.54 m | 90 % / 90 % |
| industrial houses (2 197 / 3 037) | 1.36 / 1.59 m | 90 % / 90 % |
| poles (12 480 / 18 235) | 0.69 / 1.12 m | 99 % / 99 % |
| trees (1.8 M / 2.2 M) | 5.05 / 6.76 m | 100 % / 100 % |
| bushes (684 k / 299 k) | 1.01 / 1.38 m | 100 % / 99 % |
| walls and fences (66 k / 148 k) | 0.52 / 0.50 m | 95 % / 94 % |

The ratio `(p.y - ground) / (scale * c.y)` has the median 1.00 for all of them. The horizontal part shows on slopes
(trees and bushes with more than 0.5 m between `p` and `p - M c` and more than 0.2 m of height between the two
places, 45 k and 106 k objects): 99 % and 98 % of them are within 2 cm of the ground at `p - M c`, 0 % at `p`. Road
parts are draped by their centre (`p.y` is the ground at `p`), and rocks are sunk at many different depths.

The grey pieces of the 7 m road (`asf3sakhal_*`) follow the same rule as the brown ones (2026-12-26). Their models have
the same bounding centres as their brown twins, to 0.02 m. The world that uses them cannot be read, so the check is on
other sets: if `p` is the centre, the ends of an arc must meet its neighbour. They do in `cherno.wrp` for `asf3` (99 % of
13 252 arc ends within 0.1 m; 2 % if `p` were the origin), in `enoch.wrp` for `asf2enoch` (100 % and 7 %), and in a
published community map for `asf2sakhal`, a set of the same archive as `asf3sakhal` (81 % within 0.5 m, laid by hand;
14 % if `p` were the origin).

The points `rail-water-objects.md` gives for the rail and water models, and with them the positions the rail and water
stages work out, are relative to the centre already: the build writes them as they are. Track is not draped, so a
piece of track placed by hand is put down by its origin like a house.

`binarize` does **not** move the position: the `OPRW` it writes holds exactly the position of the `8WVR` it reads,
for ODOL and MLOD models, houses, bridges and plants, at yaw 0, 30 and 90 degrees and scales 1 and 2
(`binarize_keeps_the_written_position`).

The centre of an ODOL model is stored in it. For an MLOD model `binarize` computes it, and it has no other source:
the middle of the box of the points of all LODs (memory, geometry and shadow LODs and proxies included, the Edit LODs
from 20000 to 30000 not), and zero with the property `autocenter = 0` in the Geometry LOD. Náves takes it from
dayzmake-core (`ModelShape::binarized_center`), whose documentation has the rules in full, measured with
`binarize.exe` 1.30.164484; animations and `model.cfg` do not change it.

Náves does this for placed models, the plants of the vegetation stage, the forest objects and the rocks: their
heights are those of the models' origin, and the build adds `M c` when it writes the world file (`build.rs`,
`to_centre`). The example
`ground-levels` of `naves-export` prints how far the plants of a build stand above or below the ground.

The game turns the object of a model by 180 degrees when its `Land_` class has `reversed` (mods; no model of the
vanilla game has it).

## Client requirements found later (2026-11-05)

The minimal config above is enough for binarize and for a server, but not for a game client:

- the config needs `ceFiles` pointing at a folder in the PBO that holds `cfgenvironment.xml` (and `env/`); without it
  the client logs `File "\cfgenvironment.xml" does not exist` and crashes;
- it also needs the sky, cloud, horizon and weather entries. Náves gets them by inheriting Livonia's world class
  (`class <world>: Enoch`, `requiredAddons` with `DZ_Worlds_Enoch`) and replaces `Navmesh`, `Holes` and `Names`;
- the player spawn points in `cfgplayerspawnpoints.xml` must be inside a `<group>` below `generator_posbubbles`,
  or the server logs `No points given inside <fresh> configuration` and the player cannot spawn.

Status: with these, a headless client connects and the player is placed on the map, but it still crashes a few
seconds later. The same config with Livonia's own world file works, so the open problem is in the binarized
world; see `examples/berchtesgaden/README.md`.
