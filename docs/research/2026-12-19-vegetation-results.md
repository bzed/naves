<!--
SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>

SPDX-License-Identifier: AGPL-3.0-or-later
-->

# Vegetation stage: measurements at three densities (draft, without the game check)

Task 14 of the vegetation plan, Step 1 and the GUI frame cost. **The in-game check (Step 2) is not done** and no
default density was set: the game was needed by the maintainer, so there is no basis for a "largest playable" value
(see *Not done*). Berchtesgaden example, `terrain_size` 2048 (map 8192 m), release build of `naves` with
`VEGETATION_ENABLED` flipped locally to true (not committed), `[vegetation] seed = 0`, default fills, `density`
0.25, 0.5 and 1.0. Build under `nice -n 19 ionice -c3` and a scope with `CPUQuota=400%`, on a shared, loaded machine
(times are good to a few percent).

## Step 1: the build

| `density` | 0 (stage on, nothing planted) | 0.25 | 0.5 | 1.0 |
|---|---:|---:|---:|---:|
| Plants placed | 0 | 211 597 | 419 372 | 826 766 |
| per km2 (map) | 0 | 3 153 | 6 249 | 12 320 |
| Build wall time | 750 s | 751 to 759 s | 793 to 794 s | 799 to 837 s |
| Peak RSS of `naves` | 3 240 MB | 3 523 MB | 3 583 MB | 3 719 MB |
| Source `.wrp` | (19.2 MB, Task 0) | 38.8 MB | 57.9 MB | 95.5 MB |
| Binarized `.wrp` | (23.2 MB, Task 0) | 40.5 MB | 57.1 MB | 89.7 MB |
| Mod PBO | (235.7 MB, Task 0) | 256.4 MB | 273.0 MB | 305.6 MB |
| Binarize (mtime gaps; may include the Proton start and image conversion) | | 58 s | 72 s | 90 s |

- Two builds per density (one timed by wall clock, one for RSS); the ranges are the two runs. Peak RSS is
  `ru_maxrss` of the build process (the `binarize.exe` under Proton is a separate process and not in it). The
  cgroup peaks of the first runs (6.6, 6.3 and 5.3 GB) include page cache and are not a measure of the build.
- **Memory per tree** (RSS, 0 against 826 766): about 0.58 KB. Time per tree: about 0.06 to 0.11 s per 1000 plants
  (750 s to 837 s; the density-0 figure is one run, the others two). The world file costs about 90 bytes per plant, the PBO about 80 bytes. The stage is not what limits the
  build.
- 1.0 gives 827 000 plants, **below the 1 000 000 trees that Task 0 ran in the game** (the design's 250 trees per
  hectare is reached only in part: 505 011 `forest` trees on 45.3 % forest cover is 166 per hectare of forest,
  because the 4.5 m minimum spacing and the edge band cut the density).
- By fill at 1.0: forest 505 011, forest edge 86 240, undergrowth 96 064, scrub 134 339, riparian 1 546, corridor
  scrub 2 192, tree groups 447, hedge 572, tree rows 34 (24 plus 10 typed `tree_row/broadleaved`), single trees 264 (101 plus 163 species- or
  leaf-typed presets), park 53, orchard 4.
- Not density dependent (identical at all three): `followers_moved` 70, `followers_dropped` 177 (longest dropped
  run at map (6523, 7558), next to bridge 957061371), `line_gap_cells` 5 377, `earthwork_cells` 3 383 263,
  `forest_share` 0.453.
- `typed_by_osm` is 0.07 % (measured before the report was changed to count the forest's plants only): it counted
  the plants where the forest has an OpenStreetMap leaf type at the place (`forest.osm_leaf(at)`,
  `vegetation_stage.rs`), and `typed_by_band` is one minus it, so OSM-typed single trees and rows count as "band". For forest plants the altitude band therefore decides the leaf type almost always and the
  OSM leaf type of the forest almost never. Worth a look by the maintainer (rare `leaf_type` on forest ways here, or
  the lookup misses).
- Binarize accepted all plant models (`dz\plants\...`) without a manual unpack: the build does it now.
- Navmesh: **not measured** (it starts `DayZDiag`). Task 0 found no measurable cost of trees (16 to 20 minutes
  at 0 to 1 000 000 trees).

## GUI: the Trees layer at just under 2 m/px

A throw-away test (not committed) in the editor's own code: `TreeIndex::within` and the collection of the points,
`paint_overlay` of an `OverlayShape::Trees` (one mesh of one quad per tree) and egui's tessellation, for a 1920 x
1080 map view at 1.99 m/px (3.8 x 2.1 km, about 800 ha), release build, median of 11 frames, one thread, machine
loaded. This is the CPU cost of the frame's tree part; the GPU upload and draw are not included.

| Trees in view | per hectare | Collect | Paint (mesh) | Tessellate | Together |
|---:|---:|---:|---:|---:|---:|
| 51 454 | 62 | 0.5 ms | 1.2 ms | 1.2 ms | 2.9 ms |
| 102 995 | 125 | 2.6 ms | 3.3 ms | 2.8 ms | 8.7 ms |
| 205 695 | 250 | 4.7 ms | 6.8 ms | 5.6 ms | 17 ms |

The index for 1.8 million trees builds in 95 ms (once per build). Full forest at the density 1.0 of this map (166
trees per hectare of forest) would be about 130 000 trees in such a view (this assumes a view that is all forest;
the test used a uniform synthetic layout, not the real one): about 11 ms of CPU, the CPU part within budget there;
at 250 trees per hectare of forest the CPU part alone is 17 ms, before the GPU.
The layer is off by default.

## In the game: what ran before the game was given up

Runs of the same 27 sites at 3840 x 2160 and the 240 Hz output of Task 0, one per density, n = 1 each, machine load
not controlled.

- **0.25: complete** (all 27 sites, the six Task 0 views, the in-game map at two places and three scales). The first
  try died (the client did not acknowledge the camera at site 1; a client crash, as in earlier audio-trouble runs);
  the second ran through.
- **0.5: partial, stopped.** The client logged in and photographed sites 1 to 17 (`fps-050.txt` has 17 sites), then
  the run was stopped from outside (exit 143) for the maintainer's game; the second try did not start because a
  DayZ client was already running. No in-game map shot, sites 18 to 27 not photographed.
- **1.0: no run.** The try on record ended with the client kicked at login, `WaitAuthPlayerLoginState` "Login timed out"
  at the Steam authentication (`game-100/.../DayZServer_2026-12-19_05-59-12.RPT` line 17594), after "Player connect
  enabled" and before the world loaded. The error logs look as at 0.25 and show no signature or PBO error, which
  points to the setup (Steam authentication), not to the build; that is **not proven**: no control run (0.25
  again, or a vanilla map) was made after it. The server segmentation faults of the 1.0 run (`threadtools.cpp`) and of
  0.5 try 2 (`completionportmanager_posix.cpp`) came after "Termination successfully completed": crashes at
  shutdown, not causes.

**Frame rate** (median of the 64-frame averages, eye-level / overhead, six Task 0 places; `fpsstat.py`):

| View | 0.25 | 0.5 (partial) |
|---|---:|---:|
| 1 (3570, 7290) | 243 / 242 | 206 / 208 |
| 2 (3750, 5250) | 237 / 242 | 194 / 194 |
| 3 (3870, 630) | 242 / 243 | 219 / 213 |
| 4 (4708, 7030) | 244 / 238 | 221 / 212 |
| 5 (4311, 1223) | 245 / 244 | 219 / 220 |
| 6 (2650, 5287) | 245 / 246 | 199 / 194 |

At 0.25 the views sit at the 240 Hz output's ceiling (Task 0: 237 to 232 fps at 250 000 trees); at 0.5 they are
below it (194 to 221 fps), so the ceiling no longer hides the cost of 419 000 plants, which is consistent with a loss
of 9 to 21 % against 0.25 on these views. Worst single samples (the lowest sample of each camera) on the six views: 53
to 200 fps at 0.25 and 38 to 67 at 0.5; over all sites photographed the lowest is 43 fps at 0.25 (27 sites) and 19 at
0.5 (17 sites), while the surroundings stream in. Caveats: n = 1, the 0.5 run is partial, the machine's load during the runs is unknown, static views in an
empty world (Task 0's caveats stand). No Livonia re-run; Task 0's Livonia figures stand.

- Task 0 view 3 (3870, 630) is bare scree above the tree line with scrub in the real stage, not dense forest as in
  Task 0's class-grid trees; views 1, 2, 4 to 6 show forest, ferns and bushes on the slopes.
- **In-game map at 0.25:** every tree and bush is a small green circle, no forest fill, as Task 0 saw at 250 000
  (open item for the maintainer; not looked at at 0.5 and 1.0).
- Eye-check shots exist at 0.25 (all sites) and 0.5 (sites 1 to 17) (`game-025/`, `game-050/`, scratch, not kept in
  the repository). Looked at, at 0.25: the meadows keep their clearing with a tree wall beyond, a hedge strip stands
  beside the road at (6255, 7159), the hedge at (4923, 6220) could not be seen in its shots, the tree line sites show
  scree and grass with single trees at the edge. The other sites (road cut through forest, bridge deck, power line
  strip, moved or dropped roads, single trees) were photographed but **not judged**.

## Not done

- Sites 18 to 27 and the map at 0.5, any run at 1.0 (**open: 1.0 login timeout at the Steam authentication, cause not found, no control run**), the eye-check judgement, the Livonia control run, the small `cold` and `dry` maps (projects prepared,
  not built), the navmesh time, the bridge, the power line strip and the road cut judged by eye, rule 6.
- **Default densities: nothing set.** A complete run at 0.25 (at the ceiling), a partial one at 0.5 and none at 1.0, with Task 0's static, empty, n = 1, 4K caveats do
  not support a "largest playable" value; Task 0's 1 000 000 trees (more than the 827 000 of density 1.0) ran at
  100 to 237 fps on its views, so density 1.0 is within what was measured, but the Task 14 check at 1.0 was not done.

## Rebuild at HEAD 3064139a (final-review fixes and the tree line of 9.5), no game yet

Same project, `VEGETATION_ENABLED` flipped locally, wall times of one run each (not an RSS run):

| `density` | 0.25 | 0.5 | 1.0 |
|---|---:|---:|---:|
| Plants placed | 221 081 | 438 444 | 864 461 |
| per km2 (map) | 3 294 | 6 533 | 12 881 |
| `forest` fill | 126 281 | 253 217 | 506 341 |
| Build wall time | 850 s | 822 s | 887 s |
| Source `.wrp` | 39.6 MB | 59.7 MB | 98.9 MB |
| Binarized `.wrp` | 41.3 MB | 58.7 MB | 92.8 MB |
| Mod PBO | 263.5 MB | 280.9 MB | 314.9 MB |

`followers_moved` 70, `followers_dropped` 177, `line_gap_cells` 5 377 (unchanged); `earthwork_cells` 3 377 819
(3 383 263 before). The new `below_2300m` band holds 9 727, 19 614 and 39 159 plants: the dwarf-pine belt (spruce
bushes `b_piceaabies_1f`/`_1fb`, small pines `t_pinussylvestris_1s`/`_1f`; the dwarf birch `b_betulahumilis_1s` stands
lower, from about 850 m map height). The small `cold` and `dry` maps (terrain 512, centre 47.600 N, 12.880 E) built in
75 s and 65 s with 22 104 and 18 475 plants; the dry one has `b_pinusbrutia_1s` (3 752), the cold one
`b_betulahumilis_1s` (4 157). **The game part of Steps 2 and 3 was not run in this round: a DayZ client that is not
mine (joined to a public server) was running, so no game was started.** The sites are prepared
(`sites-veg2.json`, 39 sites: the six Task 0 views, meadows, forest edges, four tree-line places with a close and a wide
view, dwarf-pine close-ups, hedges, single trees, road cuts, bridges, power line and cable car, moved or dropped roads).
