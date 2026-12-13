<!--
SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>

SPDX-License-Identifier: AGPL-3.0-or-later
-->

# Ground and climate checked in the game

Measured on 2026-12-11 on branch `ground` (HEAD `d0b9dff`) with a release build of `naves`: the ground classes of
OpenStreetMap and ESA WorldCover, the per-tile palettes of four ground materials, and the three climates
(`temperate`, `cold`, `dry`) with the world class and the mission script each of them ships. Three maps were built
and photographed in the game with `tools/ingame-check`: the Berchtesgaden example at `terrain_size = 2048` and two
1 km synthetic maps, one `cold` and one `dry`.

The shots stay under `/var/tmp` and are not in the repository; the paths below are the ones of this run.

## What was built

All three builds ran under `systemd-run --user --scope -p MemoryMax=24G` with `nice`/`ionice`, inside a headless
sway of their own, on a machine at 1-minute load 1.6 to 16.

| Map | Climate | Area | Grid | Build | PBO | Surface tiles |
|---|---|---|---|---|---|---|
| `berchtesgaden` (the example, copied to `/var/tmp`) | temperate | 16.4 km real, 8.2 km map | 2048 / 256 (4 m cells) | 15 min 9 s | 226 MB | 1024 of 256 m |
| `frostvale` (synthetic) | cold | 2 km real, 1 km map | 256 / 32 (4 m cells) | under a minute | 1.7 MB | 16 of 256 m |
| `drybasin` (synthetic) | dry | 2 km real, 1 km map | 256 / 32 (4 m cells) | under a minute | 1.9 MB | 16 of 256 m |

The two synthetic projects were made with GDAL: a Float32 DEM, a WorldCover raster of chosen class codes and an OSM
XML file (three closed ways each, converted with `osmium cat`) that draws a meadow, a broad-leaved wood and a glacier
on the cold map and two sand fields and a meadow on the dry map. Their inputs lie in `/var/tmp/naves-ground-game`.

No build warned `ground_material_missing`: the Sakhal and Nasdara packs are installed here, so `sakhal_snow`,
`nasdara_sand` and the rest were available for the tile materials. The worlds' `requiredAddons` came out as
`DZ_Data, DZ_Scripts, DZ_Structures_Roads, DZ_Surfaces_Bliss, DZ_Surfaces_Sakhal, DZ_Worlds_Enoch` (temperate),
`DZ_Data, DZ_Scripts, DZ_Surfaces_Bliss, DZ_Surfaces_Sakhal, DZ_Worlds_Sakhal` (cold) and
`DZ_Data, DZ_Scripts, DZ_Surfaces_Bliss, DZ_Surfaces_Nasdara, DZ_Worlds_Nasdara` (dry). The temperate map pulls in
the Sakhal pack although it has no snowy summit: snow is `sakhal_snow` in every climate, and the Berchtesgaden tiles
of the Blaueis glacier name it.

### Materials per tile

How many materials a tile names (the rest of its four slots are empty stages):

| Map | 1 | 2 | 3 | 4 |
|---|---|---|---|---|
| `berchtesgaden` | 32 | 148 | 224 | 620 |
| `frostvale` | 0 | 5 | 5 | 6 |
| `drybasin` | 0 | 6 | 9 | 1 |

545 of the 1024 Berchtesgaden tiles name the same surface in two slots (grass and scrub both draw with `en_grass1`,
and a tile with meadow and grass is the same) — that is what the per-class table of the manual predicts.

### Classes merged into another tile material

`build/report.json` → `ground.merged`, the share of the map's mask pixels:

| Class | `berchtesgaden` | `frostvale` | `drybasin` |
|---|---|---|---|
| grass | 0.187 % | 0.006 % | — |
| soil | 0.062 % | — | — |
| scrub | 0.060 % | — | — |
| settlement | 0.059 % | — | — |
| water bed | 0.079 % | — | — |
| meadow | 0.037 % | — | — |
| forest floor (conifer) | 0.026 % | — | — |
| rock | 0.024 % | — | — |
| forest floor (deciduous) | 0.012 % | — | — |
| farmland | 0.004 % | 0.189 % | — |
| snow | 0.005 % | — | — |
| orchard | 0.0005 % | — | — |

The dry map merges nothing. On the cold map the farmland of the south-west tile and a strip of grass lost their
slots to a tile that already had four materials.

## The sites

Both synthetic maps were shot with a site list written by hand (the tool's own `sites.json` format); the
Berchtesgaden sites were picked from the build's own tile materials and masks. For the masks the `.paa` files of the
build's staging folder were converted with `dayzmake paa2img` and read slot by slot, which gives the drawn material
of every square metre of the map. The camera positions the client reported match the asked ones in every probe.

### Berchtesgaden, temperate

| Site | Position | Shows |
|---|---|---|
| meadow in a forest clearing (Klingeralm) | x 4940, z 5010 | `shots-berchtesgaden3/shots/01-meadow-in-clearing-{eye,top}.png` |
| the Watzmann massif | x 3022, z 3148 | `.../02-watzmann-rock-{eye,top}.png` |
| the Blaueis glacier (`natural=glacier`) | x 1100, z 4380 | `.../03-glacier-blaueis-{eye,top}.png` |
| a tile seam (x = 5632) | x 5632, z 5700 | `.../04-seam-palettes-{eye,top}.png` |
| a tile of one material (`0-20`, `en_stones`) | x 128, z 2940 | `.../05-tile-one-material-{eye,top}.png` |
| a tile of one material (`21-24`, `en_forest_con`) | x 5500, z 1900 | `.../06-tile-one-material-2-{eye,top}.png` |
| the seam where a class is drawn differently | x 4608, z 6216 | `shots-berchtesgaden-seam/shots/01-seam-merge-{eye,top}.png` |

The full sheets are `.../index.md` and `.../sheet1.png` in each out folder.

### Cold and dry

| Map | Sites | Shots |
|---|---|---|
| `frostvale` (cold) | conifer floor, broad-leaved floor, meadow, rock, the snow line, the glacier, two seams, the sky | `shots-frostvale/shots/01` … `09` |
| `drybasin` (dry) | grass, conifer floor, sand, soil, rock, a seam, the sky | `shots-drybasin3/shots/01` … `07` |

## What looks right

- **Every class draws with the material of its climate, and with the clutter of that surface.** The cold map shows
  `sakhal_forest_spruce` with its dark spruce clutter, `sakhal_forest_birch` from an OSM wood with
  `leaf_type=broadleaved`, `sakhal_grass_brown` for a meadow, `sakhal_gravel` for bare ground, and `sakhal_snow` on
  the glacier and above the 1200 m snow line. The dry map shows `nasdara_grass_dry` with tall tufts,
  `nasdara_forest_pine` (pine-needle floor with green tufts and stones), `nasdara_sand`, `nasdara_soil` and
  `nasdara_stony`. Nothing is missing a texture: no checkerboard, no black or magenta surface, and no error line
  about a `.paa` of the mod in the client's RPT.
- **Snow and sand render from the DLC packs.** `sakhal_snow` on the Blaueis glacier and on the cold map's snow line;
  `nasdara_sand` on the dry map's dunes. Both come from the game's `sakhal/` and `nasdara/` folders, which load
  without an entry in `-mod=`.
- **A tile with fewer than four classes draws correctly.** Tile `0-20` names one material (`en_stones`) and its three
  other stages are `texture = ""`; the rock slope draws as rock, with the terrain's own shading, no seam inside the
  tile and no gap at its borders. Tile `21-24` (one material, `en_forest_con`) is the same on a forest floor, with
  the Königssee behind it.
- **The seam between two palettes is a hard, straight line where the two name different surfaces.** The cold map
  shows it at x = 256 (conifer floor with its dark clutter against grass, `08-seam-forest-grass`), the dry map at
  x = 512 (pine floor against sand, visible in the overhead shot of `07-sky`). No blend band, no gap, no stretched
  texture.
- **The tiles' satellite images and masks line up with the material boundaries.** The class boundary of the masks,
  the terrain's surface and the satellite colours meet at the same line within the resolution of the shots.
- **The sky and the light follow the world class.** The cold map's sky is a clear blue over the snowfield, the dry
  map's is a paler blue with a hazy horizon and the sand dunes fading into it, and the temperate map has the
  Berchtesgaden valleys with their haze.
- **The masks of the synthetic maps are exactly the layout that was drawn**: the class map read back from the build
  puts the broad-leaved wood in the north-west tile, the meadow at (380, 380), the glacier in the north-east, and the
  snow line where the height rule takes over — which also confirms that position x is east and z north.

## What looks wrong

1. **The Watzmann has no snow, and cannot have any.** The temperate snow line is 2900 m real, the Watzmann's summit
   is 2713 m, and the WorldCover tile holds no snow there, so the whole massif is `en_stones`. The satellite image
   still shows the snowy faces of the summit, which reads as "snow on the picture, rock under the boots"
   (`02-watzmann-rock-top.png`). The same map does show snow where OSM draws a glacier (Blaueis), so the class works;
   the line is simply above every summit of this map.
2. **No meadow is ever drawn as a meadow on Berchtesgaden.** Not one of the 1024 tiles names `en_flowers1`: the
   meadow class is 0.04 % of the map (532 OSM `landuse=meadow` areas, mostly small alpine pastures) and always loses
   its slot to forest, rock, grass and soil. The Klingeralm clearing is drawn as grass, which is what the merge table
   intends, but a player will not see the flowers of the temperate meadow on this map — and a tile that names
   `en_flowers1` would need a borrowed `_nopx` stage anyway (`docs/formats/terrain-layers.md`).
3. **The palette seam is invisible on the temperate map, in practice always.** Neighbouring Berchtesgaden tiles
   almost always name the same four surfaces, so a seam only exists where a class has lost its slot on one side of
   the line. That happens at 3 of the tile borders, and at the one I could reach (x = 4608) the conifer
   ground west of the line is `en_forest_con` and east of it `en_grass1` — the difference is not visible at eye level
   because the fern clutter of both covers the ground (`01-seam-merge-eye.png`). The site at x = 5632 (different
   palette sets: soil, soil, grass, grass against conifer, soil, soil, grass) shows no line either. This is the
   behaviour the manual describes, but it means "different palettes" is not something a player of a temperate map
   will notice; the synthetic maps are where the effect is visible.
4. **The cold map's snow line is speckled.** Where the height rule decides (`code 0` in the land cover), the snow
   follows the 1200 m contour, which gives a mottled snow and gravel transition over a few tens of metres
   (`05-snow-line-top.png`). It looks like patchy spring snow, which is plausible, but it is a mask artefact of the
   contour rather than a drawn patch.
5. **`sakhal_gravel` is very dark**, almost black, next to the snow of the cold map; on the same map the grass is
   bright green. The contrast between rock and snow is much harder than the two materials' own colours suggest, and
   worth a look when the design picks the cold climate's rock surface.

## The climate script and the world data

Each map's own copy of the mission `init.c` (only in the test server tree, never in the build output) printed the
`WorldData` class and its temperatures at the end of `main()`:

| Map | `climate` | written | `WorldData` class at run time | `GetBaseEnvTemperature()` |
|---|---|---|---|---|
| `berchtesgaden` | `temperate` | `EnochData` | **`EnochData`** | 19.44 °C |
| `frostvale` | `cold` | `SakhalData` | **`SakhalData`** | −5.19 °C |
| `drybasin` | `dry` | `NasdaraData` | **`NasdaraData`** | 17.04 °C |

The script compiles and wins over the game's own `InitialiseWorldData` in all three cases: without it a world name
the game does not know gets `ChernarusPlusData` and Chernarus' temperatures. The temperatures differ by roughly 25 K
between the cold and the temperate map, and the dry map sits at 17 °C, so the world data is really the climate's.

Since `1414ba7` the class the script declares is not the vanilla one but a subclass per world,
`Naves_<world>_WorldData`, which overrides `GetDefaultPRAPaths()` to return `null` (log error 1 below). The table
above is the run before that change; the cold map was checked again on a server with the new script and reports
class **`Naves_frostvale_WorldData`** with **−5.19125 °C** and no error.

`GetDayTemperature()`/`GetNightTemperature()` print 10 and 6 on all three maps: those two fields are legacy in
`scripts\3_Game\WorldData.c` ("legacy, no longer used") and say nothing about the climate.

Log errors that concern the ground or the climate:

1. **`SakhalData` made the server throw a virtual machine exception while the mission starts** (cold map only, fixed
   by `1414ba7`):
   ```
   Reason: [::LoadData] :: [ERROR] :: File "dz/worlds/frostvale/ce/pra/warheadstorage.json" does not exist, check the provided path
   Function: 'LoadData'
   Stack trace: scripts/3_Game/cfgplayerrestrictedareahandler.c:43 Function LoadData
                scripts/5_Mission/mission/missionserver.c:90 Function OnInit
   ```
   `SakhalData` is the world data that carries `playerRestrictedAreaFiles`, and
   `CfgPlayerRestrictedAreaHandler.LoadData()` builds their path from the world name, so it looks for Sakhal's
   restricted-area files in *this* map's `ce/pra/` folder, which the build does not write. The exception is logged
   into a `crash_*.log` and the server carries on: the map loaded, the client connected and all shots were taken. The
   temperate map (EnochData) and the dry one (NasdaraData) log nothing of the kind. **Fixed by `1414ba7`**: the mission
   script declares `Naves_<world>_WorldData`, a subclass of the climate's world data that overrides
   `GetDefaultPRAPaths()` to return `null`, so a cold map names no restricted areas it does not have and a
   `cfggameplay.json` with `enableCfgGameplayFile = 1` still applies its own.
2. **No missing addon, no missing surface.** The Sakhal and Nasdara addons load from the install, `DZ_Worlds_Sakhal`
   and `DZ_Worlds_Nasdara` are found, and neither the server's nor the client's RPT names a `.paa`, `.rvmat` or
   material of the mod as missing or unreadable.
3. **Warnings that all three maps log identically**, so they are not the climate's: 30 × `No entry
   'config.bin/CfgWorlds/DefaultWorld/Weather/…'` (including `Weather.Sandstorm`), the vanilla "Missing script
   declaration for method 'HumanInputController…'" lines, `@NavesCam/Anims/cfg/skeletons.anim.xml` (the camera helper
   mod of the check) and `sakhal/Anims/cfg/skeletons.anim.xml` (the DLC folder being scanned).
4. **The roads** warn about 64 stretches and slopes (not drivable, shorter than half their width) — the road work's
   own business, unchanged by the ground.

## Problems with the check itself

- The first `drybasin` run and two `berchtesgaden` attempts died because the client crashed with
  `Assertion 's' failed at ../src/pulse/stream.c:2500, function pa_stream_get_time()`. Restarting `wireplumber` and
  destroying the null sinks that killed runs leave behind (`object.linger=true`) made the next attempt work.
- `tools/ingame-check`'s `drive.py` waited 40 s for the client's acknowledgement of a camera move. The dry and cold
  world classes need more: the client was still loading sound sets after 40 s and the run gave up before
  `MissionGameplay` polled. The run above used a copy of `tools/ingame-check` in `/var/tmp` with a 240 s timeout; the
  tool in the repository waits 240 s for the first acknowledgement of a run now (`NAVES_ACK_TIMEOUT` overrides it)
  and 40 s for the later ones.
- I removed the `@naves_`/`@NavesCam` symlinks of the two runs I stopped by hand myself, and every game, server,
  sway session and null sink of this check is gone.

## Where the shots are

```
/var/tmp/naves-ground-game/shots-berchtesgaden3/{index.md,sheet1.png,shots/,probes/}
/var/tmp/naves-ground-game/shots-berchtesgaden-seam/{index.md,sheet1.png,shots/,probes/}
/var/tmp/naves-ground-game/shots-frostvale/{index.md,sheet1.png,sheet2.png,shots/,probes/}
/var/tmp/naves-ground-game/shots-drybasin3/{index.md,sheet1.png,sheet2.png,shots/,probes/}
```

## Soft edges: snow patches in a meadow (2026-12-13)

A check of the soft edges looked at the Watzmann snow/rock edge, the Blaueis glacier and a forest edge from the
usual overhead camera and found the branch almost the same as `main`. So this check paints snow patches into a flat
meadow, where the two classes differ as much as they can, and looks at them from close up.

**Set-up.** Branch `ground-edit-design` at 84691af (debug build), the Berchtesgaden example at terrain size 2048
(project default `[ground] edge_m = 4`), tile 019_007, a flat meadow east of map 4880,6200. `edits/ground.toml` held
four snow areas of 30 × 30 map metres, 30 m and more apart, with meadow all around:

| Patch | Centre (map) | `edge_m` of the snow | Meadow around it |
|---|---|---|---|
| A | 4905, 6345 | 0 | project default (4) |
| B | 4905, 6255 | 4 | project default (4) |
| C | 4965, 6345 | 12 | 12 (an area with `class = "auto"`, `edge_m = 12`, 8 m wider, painted first) |
| D | 4965, 6255 | 0 | 0 (the same with `edge_m = 0`): hard on both sides |

The build applied all six edits. Snow took slot 0 of the tile, because edited classes come first; the meadow
kept its slot.

**The mask.** Below is the share of snow pixels across the patch's east and west edges, by distance from the
painted border in whole metres (negative is inside the snow). It counts pixels with some snow and some meadow:

| Patch | Mixed from | Mixed to | Profile |
|---|---|---|---|
| A (0 / 4) | 0 m | +1 m | 1.00 inside, 0.71 at 0, 0.16 at +1, 0 at +2 |
| B (4 / 4) | −2 m | +1 m | 0.99 at −2, 0.89, 0.50 at 0, 0.05 at +1 |
| C (12 / 12) | −5 m | +5 m | 0.97 at −4, 0.83, 0.62, 0.53, 0.43 at 0, 0.26, 0.16, 0.05, 0.02 at +4 |
| D (0 / 0) | 0 m | 0 m | 1.00 inside, 0.33 at 0 (pixels split by the border), 0 outside |

The band is narrower than `edge_m`. Most of the mixing happens within about ±`edge_m`/3 of the border and the
rest tails off, so 4 m gives a fringe of 2–3 m and 12 m one of about 9 m. Patch A shows the
"own side only" rule: the meadow around it has a 4 m edge, but its band reaches only 1–2 m out.

**In the game** (July noon, clear weather; eye shots 1.7 m up, 4 m and 12 m before the south edge; overhead shots
10 m and 30 m up at 45°):

- **D (hard)** is a straight-edged white rectangle with a pixel-straight border on the ground. The grass clutter
  stops exactly at the snow and stands as a straight wall along it. This is what a hard edge looked like before the
  branch.
- **A (0 inside, 4 outside)** looks almost the same as D: a straight border with a few grass tufts a metre into the
  snow. The meadow's 4 m edge barely shows.
- **B (4 m)** has a visibly fringed border: tufts of grass and snow interlock over 1–3 m, and the grass at the edge
  stands in small clumps, not as a wall. From 30 m up the patch is still clearly a rectangle with a frayed outline.
- **C (12 m)** looks natural: the snow breaks up into islands and the meadow into clumps over several metres. There
  are snow flecks between the grass at the observer's feet and grass islands in the snow, and from 30 m up the
  outline is irregular, not a rectangle. Of the four it is the only one that reads like melting snow rather than a
  painted shape.
- The grass clutter follows the mask pixel by pixel in all four: where a pixel is snow, no grass grows. The soft
  edge therefore shows in the clutter as much as in the ground texture, and at eye height the clutter is what you
  see most.
- Nothing looked broken: no seams, no wrong colours, no flicker between the shots.

**Why the earlier sites looked the same as on `main`:** snow against rock or a glacier against scree are two pale
textures without clutter, seen from far away, so a few metres of dither do not show. The difference shows where
one side has clutter and the other has none, and from close up. On grass the default 4 m makes the border
visibly frayed, but it only looks natural at about 10 m or more.

**Open points for the maintainer:**

- The default `edge_m = 4` gives only a 2–3 m fringe. A default of 8 to 12 would look more natural on meadow
  borders (C), at the cost of wider bands everywhere, also at forest edges and field borders. It is a setting,
  so this is a decision, not a bug.
- With imagery, the satellite texture is the photograph and does not show the patches
  (`s_019_007_lco.paa` has no white where the snow is; `ground.md` says so). From 30 m up the ground texture
  still wins, but far away, where the game draws the satellite texture, a painted patch fades into the
  photograph's meadow. This was not checked.

**Where the shots are:** `/var/tmp/naves-snowshots.twVPnv/` (`sheet1.png`, `sheet2.png`, `shots/`, `index.md`,
`probes/`); the mask crops in `/var/tmp/naves-snowpatch.Njm4Mv/mask-crop.png` (mask left, satellite right), and the
project with its `edits/ground.toml` in the same folder. The run used a copy of `tools/ingame-check` that honours a
site's `back_m` and `top_m` (`/var/tmp/naves-snowtool.vXCI5S/`, not committed). The game, the server, the sway
session, the null sink and the `@naves_berchtesgaden`/`@NavesCam` links are gone.
