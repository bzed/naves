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
| Binarize (file times, with the Proton start) | | 58 s | 72 s | 90 s |

- Two builds per density (one timed by wall clock, one for RSS); the ranges are the two runs. Peak RSS is
  `ru_maxrss` of the build process (the `binarize.exe` under Proton is a separate process and not in it). The
  cgroup peaks of the first runs (6.6, 6.3 and 5.3 GB) include page cache and are not a measure of the build.
- **Memory per tree** (RSS, 0 against 826 766): about 0.58 KB. Time per tree: about 0.06 s per 1000 plants (750 s
  to 837 s). The world file costs about 90 bytes per plant, the PBO about 80 bytes. The stage is not what limits the
  build.
- 1.0 gives 827 000 plants, **below the 1 000 000 trees that Task 0 ran in the game** (the design's 250 trees per
  hectare is reached only in part: 505 011 `forest` trees on 45.3 % forest cover is 166 per hectare of forest,
  because the 4.5 m minimum spacing and the edge band cut the density).
- By fill at 1.0: forest 505 011, forest edge 86 240, undergrowth 96 064, scrub 134 339, riparian 1 546, corridor
  scrub 2 192, tree groups 447, hedge 572, tree rows 24, single trees about 260, park 53, orchard 4.
- Not density dependent (identical at all three): `followers_moved` 70, `followers_dropped` 177 (longest dropped
  run at map (6523, 7558), next to bridge 957061371), `line_gap_cells` 5 377, `earthwork_cells` 3 383 263,
  `forest_share` 0.453.
- `typed_by_osm` is 0.07 %: the altitude band decides the leaf type of nearly every plant, OpenStreetMap's leaf type
  of the forest almost never. Worth a look by the maintainer (OSM `leaf_type` on forest ways of this area is rare,
  or the lookup misses).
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
trees per hectare of forest) is about 130 000 trees in such a view: about 11 ms of CPU, so the layer stays
interactive (above 60 fps) there; at 250 trees per hectare of forest the frame is at the 60 fps limit before the GPU.
The layer is off by default.

## In the game: what was done before the game was given up

One complete run at `density` 0.25 (all 27 sites, the six Task 0 views, the in-game map at two places and three
scales), at 3840 x 2160 and the 240 Hz output of Task 0. The runs at 0.5 and 1.0 failed (the client was kicked at
login, `WaitAuthPlayerLoginState`; one server segmentation fault at 1.0) and were then stopped for good.

- **Frame rate at 0.25** (median of the 64-frame averages, eye-level / overhead, six Task 0 places): 243/242,
  237/242, 242/243, 244/238, 245/244 and 245/246 fps. That is the 240 Hz output's ceiling; it says only that
  211 000 plants cost nothing measurable there, as Task 0 found at 250 000 trees (237 to 232 fps). Single samples
  fell to 43 to 56 fps while the surroundings streamed in. No Livonia re-run; Task 0's Livonia figures stand.
- Task 0 view 3 (3870, 630) is bare scree above the tree line with scrub in the real stage, not dense forest as in
  Task 0's class-grid trees; views 1, 2, 4 to 6 show forest, ferns and bushes on the slopes.
- **In-game map at 0.25:** every tree and bush is a small green circle, no forest fill, as Task 0 saw at 250 000
  (open item for the maintainer; not looked at at 0.5 and 1.0).
- Eye-check shots exist only at 0.25 (`game-025/`, scratch, not kept in the repository): the meadows keep their
  clearing with a tree wall beyond, a hedge strip stands beside the road at (6255, 7159), the hedge at (4923, 6220)
  could not be seen in its shots, the tree line sites show scree and grass with single trees at the edge. The other
  sites (road cut through forest, bridge deck, power line strip, moved or dropped roads, single trees) were
  photographed but **not judged**.

## Not done

- Runs and eye-check at 0.5 and 1.0, the Livonia control run, the small `cold` and `dry` maps (projects prepared,
  not built), the navmesh time, the bridge, the power line strip and the road cut judged by eye, rule 6.
- **Default densities: nothing set.** A 240 Hz-capped run at 0.25 and Task 0's static, empty, n = 1, 4K caveats do
  not support a "largest playable" value; Task 0's 1 000 000 trees (more than the 827 000 of density 1.0) ran at
  100 to 237 fps on its views, so density 1.0 is within what was measured, but the Task 14 check at 1.0 was not done.
