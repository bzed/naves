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

## Not done (as of the first round; see the game runs at HEAD 3064139a below)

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
| Binarize time | not re-measured; the first-round figures (58, 72, 90 s) stand | | |

`followers_moved` 70, `followers_dropped` 177, `line_gap_cells` 5 377 (unchanged); `earthwork_cells` 3 377 819
(3 383 263 before). The new `below_2300m` band holds 9 727, 19 614 and 39 159 plants: the dwarf-pine belt (spruce
bushes `b_piceaabies_1f`/`_1fb`, small pines `t_pinussylvestris_1s`/`_1f`; the dwarf birch `b_betulahumilis_1s` stands
lower, from about 850 m map height). The small `cold` and `dry` maps (terrain 512, centre 47.600 N, 12.880 E) built in
75 s and 65 s with 22 104 and 18 475 plants; the dry one has `b_pinusbrutia_1s` (3 752), the cold one
`b_betulahumilis_1s` (4 157). **The game part of Steps 2 and 3 was not run in this round: a DayZ client that is not
mine (joined to a public server) was running, so no game was started.** The sites are prepared
(`sites-veg2.json`, 39 sites: the six Task 0 views, meadows, forest edges, four tree-line places with a close and a wide
view, dwarf-pine close-ups, hedges, single trees, road cuts, bridges, power line and cable car, moved or dropped roads).

## Game runs at HEAD 3064139a

Same builds as the rebuild table above, driven with `tools/ingame-check` (copies in scratch, 240 Hz sway output so that
the 60 fps cap does not apply, camera mod logging `GetFPSStats`), 39 sites, eye view and top view, 4K. n = 1 run per
density, static empty world, one machine.

**Runs, audio output and failures.** Counted from the run logs (`game-*.log`, `game-*.tryN.log`, tries at HEAD 3064139a; one
run is up to three tries). A failure is either the client dying before it acknowledges the camera (the log says "the client
did not acknowledge the camera"; where the client's RPT was read, 0.25 and `cold`, it stops in the middle of
`Loading SoundSet 'Impact_*'`, always at the same place, with no `crash_*.log`: the known audio start crash) or a server kick
("the server kicked the client"). Which output each run used ("sound goes to ..." in the log):

| run | output | tries | result |
|---|---|---|---|
| 1.0 (`game-100b`) | null sink | 1 | try 1 ok |
| 0.5 (`game-050b`) | null sink | 3 | 2 client deaths (sites 30 and 15), try 3 ok |
| 0.25 (`game-025b`) | null sink | 4 | 3 client deaths (sites 1, 2, 9), then ok after a `wireplumber` restart |
| Watzmann `wm-def` | null sink | 3 | 2 server kicks, try 3 ok |
| `wm-p100` | null sink | 2 | 1 client death, try 2 ok |
| `wm-p070` | null sink | 3 | 2 client deaths, try 3 ok |
| `wm-p050` | null sink | 1 | ok |
| `cold` (first) | null sink | 3 | 3 client deaths, failed |
| `dry` tries 1 and 2 | null sink | 2 | 2 client deaths |
| `dry` try 3 | HyperX | 1 | ok |
| `cold` again (`game-cold2`) | HyperX | 2 | 1 server kick, try 2 ok |
| Livonia (`game-liv`) | HyperX | 1 | ok |

**By output: null sink 15 failed of 22 tries (13 client deaths, 2 server kicks); HyperX 1 failed of 4 tries, and that one
was a server kick.** The 13 client deaths happened only with a null sink; none happened with the HyperX output (**superseded: the Task 16 runs below saw four client deaths with the HyperX output, so the audio crash is not tied to the null sink**).
Where the client's RPT was read (0.25 and `cold`) it was the audio-loading start crash; for the other deaths the RPT was not read.
Six of the 13 died mid-run, after earlier sites had been shot (0.25 tries 2 and 3 at sites 2 and 9, 0.5 tries 1 and 2 at
sites 30 and 15, `wm-p070` try 2 and `wm-p100` try 1 at site 3), so not all are start crashes. That is the data's answer, with n = 4 on the HyperX side and no control run
(the same map was not run on both outputs in the same state), and the 0.25 and 0.5 tries ran while an orphan silent sink
of another session (`naves-ingame-check-3973187`) existed, so they are not clean either. It fits the maintainer's rule
(HyperX, no null sink). The server kicks (`wm-def` tries 1 and 2, `cold2` try 1, and the 1.0 login timeout of the first
round) are a separate failure that appeared with both outputs; their cause is not found and no control run was made.

**Did the Watzmann and `cold` runs restart `wireplumber` before each try?** Yes. The `game-run.sh` of those runs had the
line `systemctl --user restart wireplumber` before every try (added for the 0.25 retry, removed 00:35 on 20 December); the user
journal shows a restart at each try boundary (23:34, 23:36, 23:39, 23:43, 23:46, 23:50, 23:55, 23:59, 00:02, 00:06, 00:12, 00:18,
00:22, 00:29 and 00:36; a further restart at 00:01 falls inside `wm-p070` try 3 and is not a try boundary, the last for `dry` try 3, which was already running with the changed `run-veg.sh` and used the HyperX
output). `cold2` and Livonia had no restart. So the null-sink client deaths of the Watzmann, `cold` and `dry` runs happened
with a restart before each try: the restart did not prevent them. (The 0.25 try that passed was the first run with a
restart; with one pass it says nothing.) **The 0.5 try 1 death** (site 30, log end 17:43:51) came about 50 s after three
`wireplumber` restarts at 17:42:49, 17:42:55 and 17:43:00. Our scripts did not make them: `game-run.sh` of that run (started
17:32 for 0.5 and 0.25) had no restart line (it had been removed earlier and was added again at 18:27), no run log or
helper script contains one, and the journal does not record who asked for a restart. Most likely another session or the
maintainer. That death probably followed a restart under a running client, not the null sink as such, and it is one of
the 13 deaths counted against the null sink. The statement in the first version of this note that these runs used "no restart"
and the HyperX output was wrong.

**fps** (median 64-frame average, eye / top, first sample dropped), the six Task 0 views:

| view | 0.25 | 0.5 | 1.0 | Livonia forest (Task 0 sites 1 to 3, other places) |
|---|---|---|---|---|
| 1 forest | 189 / 188 | 194 / 201 | 186 / 186 | 110 / 173 |
| 2 forest | 153 / 163 | 152 / 194 | 123 / 161 | 164 / 228 |
| 3 above the tree line | 219 / 221 | 222 / 207 | 223 / 233 | 162 / 197 |
| 4 slope | 209 / 228 | 167 / 241 | 82 / 243 | |
| 5 slope | 213 / 182 | 244 / 242 | 144 / 226 | |
| 6 slope | 180 / 209 | 169 / 213 | 158 / 105 | |

The output caps at about 245 fps. **Lows at 1.0, as measured** (the lowest single samples, `min` of a 1 s sample, and
64-frame windows, after dropping the first sample of every site): at 1.0 the lowest single samples are 2.2 fps (view 6
top, one sample), 21 (view 5 eye), 26 (view 4 eye) and 32 (view 6 eye); one 64-frame window at view 6 top averages 32 fps
(the other kept window there 177), view 4 eye has three windows of 78 to 83 fps in a row (a run, not one loading sample),
view 2 eye has windows of 97 to 125 (median 123, against 152 and 153 at 0.5 and 0.25), and view 5 eye one window of 85.
Outside the six views the 1.0 run has more depressed sites too (a site at 4519/5978 with windows of 38, 43, 60 and 115 fps;
several more with a lowest window of 85 to 139). At 4519/5978 0.5 and 0.25 stay at 183 or more; the other sites are not always
higher there: 4045/6101 eye has windows of 137 and 142 at 0.5, 3876/5514.8 eye one of 162 at 0.25. At 0.5 and 0.25 the lowest single
samples are 37 to 143 and the lowest windows 137 (0.5, 4045/6101) and 143 (0.25). Livonia's forest has a 2.3 fps sample as well (view 1 eye, window
median 110, lowest window 63), so a few deep single samples happen in the game's own forest too. Views 1 and 3 do not
separate the densities; **at 1.0 four of the six views (2, 4, 5, 6) show lower medians or deep dips that 0.5 and 0.25 do not.**
The cause is unknown: n = 1 per density, the 1.0 run was the first run of the session, the first sample of every site is dropped but streaming
while the camera moves is not controlled. **For Step 3 this means:** 1.0 is not shown to be playable on these views, and the
data does not rank 0.5 against 1.0 either; picking a "largest playable" density needs repeated runs at 0.5 and 1.0 on the slope
views (4 to 6) and the two sites above. The medians of the other cells stay above 80 fps and near the Livonia forest
(110 to 228 on its views).

**By eye** (sheets `sheet1..7.png` per run; 1.0 all seven, 0.5 sheets 1 and 3, 0.25 sheets 3 and 4). The three densities look
alike, thinner at 0.25. Forest: dense larch, spruce and deciduous mix, believable from the ground and from above.
Forest edge: a rank of dark spruces along the edge with ragged deciduous behind it, not a staircase. Meadows: site 7 keeps its clearing with a wall
of trees beyond; at site 8 (1.0 sheet 2) the clearing is dotted with young spruce and scrub. Tree line (sites 11 to 19): grass and a few shrubs below, bare rock
or snow above; the belt shows as scattered small dark cones on the snow, evenly sprinkled, no dense patches, no clear
thinning gradient from the ground. Sunny and shady side: the shady north side of the Watzmann (13, 14) has no plants
at those points at all, the sunny side (11, 12) has shrubs. Dwarf pine close-up (20, 21): spruce bushes read as
low dark mounds, the small Scots pine is thin. Hedge beside a road (22): a continuous strip, not short pieces; sites 23
and 39 show no hedge (followers dropped). Single OSM tree (24, 25): stands alone at its place. Road cuts (26 to 29): rock
with sparse young spruce and ferns on the steep faces, trees at the top and the foot, the road itself clear of trees
(input for the rule 6 decision). Bridges (30 to 32): deck and approach clear. Power line (33): no visible strip.
Aerialway (34): scrub on the strip. Sites 35 to 38 (followers dropped, side path dropped, squared join, collapsed
loop): tidy. In-game map: trees drawn as small circles only at the 0.05 scale, no forest fill (unchanged from Task 0).

**Upper forest and tree line look uniform** (maintainer's question): in the tree-line sites the belt is an even, sparse
sprinkle; the upper forest thins out at a steady rate. What the real Alpine tree line has, random areas of really dense
pines next to bare ground, is missing. Not implemented (follow-up).

**Small maps** (`cold` sheet in `game-cold2`, `dry` in `game-dry`): `dry` shows olive-like and pine shrubs and a sparse
ground, plausible for the climate; `cold` shows grass, birches and yellow larch, plausible; one rectangular patch of white
flowers with straight edges on the cold map (site 4) looks artificial. Plant counts: cold 22 104, dry 18 475.

**Livonia control** (`game-liv`): same client and machine, a vanilla Livonia forest renders at 110 to 228 fps on its
three views, so the map's views are not slower than the game's own forest. Livonia's spruce forest is denser at the ground.

## Latschen candidates (Watzmann, 4 km small map, default belt against `b_pinusbrutia_1s`)

Maps `wm-def` (default belt: spruce bushes and small Scots pines), `wm-p100`, `wm-p070`, `wm-p050` (a `dwarf_pine`
`[[fill]]` with the model `dz\plants_takistan\bush\b_pinusbrutia_1s.p3d`, scale 0.9 to 1.1, 0.63 to 0.77, 0.45 to 0.55).
The belt code scales bushes by the fill's `scale` only (`DWARF_TREE_SCALE` applies to trees). Sheets `game-wm*/sheet1.png`,
four sites each: two close (12 m from the plants) and two wide (80 m).

- Default belt: dark green spruce bushes and thin pines, dark enough to pass for mountain pine at a distance.
- Pinusbrutia 1.0: a bright, light green, upright rosette of long needles; clearly visible, taller than the grass, but
  too light in colour and too single-stemmed to look like crawling Pinus mugo.
- 0.7: smaller, still visible, a light green tuft in the grass.
- 0.5: almost lost in the grass at eye height.
- None of the four variants forms dense, low, dark patches: the belt is too sparse and evenly spread at these sites, so
  the shape and colour judgement is limited. **By eye the default dark spruce bush looks closer to Latschen in colour and
  mass than pinusbrutia; pinusbrutia at 1.0 is the best of the three scales** but would need a dense, patchy
  placement and a darker look. A mix with the spruce bush would help the colour; this was not run.
- The Nasdara archive is not DLC-gated for the files (it is in the base depot and the server), the Pinus brutia model is in the main game
  according to the maintainer; `b_betulahumilis_1s` is dropped (a deciduous birch).

## Step 3: default densities

Nothing set. The fps data (n = 1, static, empty, capped at 245, with the 1.0 lows listed above) does not support a
"largest playable" value. Task 0's 1 000 000 trees (more than the 864 000 of density 1.0) ran at 100 to 237 fps on its views,
but Task 0's layout differed (class-grid trees, and its view 3 was not the same place), so that is not a comparison. No
default changes in `fills.rs`.

## Open items for Step 4 (maintainer)

1. **Default densities and the switch.** What would settle them: repeated runs at 0.5 and 1.0 on views 4 to 6 and the site at
   4519/5978, on one output, to see whether the 1.0 dips are a density effect (see the fps section).
2. **Rule 6** (young growth and rock on a steep road cut, no tree on the road): input at sites 26 to 29 (rock with sparse
   young spruce and ferns, road clear); the decision is not made.
3. **Navmesh time** was never measured (Task 0: 0 trees 1221 s, 250k 953 s, 1M 991 s, spike layout); binarize time is only in
   the first-round table (58, 72, 90 s) and not re-measured at 3064139a.
4. **Not looked at by eye:** 0.5 sheets 2 and 4 to 7, 0.25 sheets 1, 2 and 5 to 7.
5. **Power line strip** at site 33: no strip seen, dense trees; a defect or a site off the line, not judged.
6. **In-game map:** circles only at the 0.05 scale, no forest fill; not addressed.
7. **Cold map:** the rectangular patch of white flowers with straight edges (site 4) looks artificial.
8. **Follow-ups named by the maintainer:** random areas of dense pines at the tree line (the belt is an even sprinkle),
   per-climate tree-line profiles, Pinus brutia and spruce bush mixed for a Latschen belt (not run), a denser, darker belt to judge it.
9. **Failures not explained:** the server kicks (`wm-def` tries 1 and 2, `cold2` try 1, the old 1.0 login timeout); the
   audio-start client deaths are tied to the null sink by the data but not proven.
10. **Sites 23 and 39** show no hedge (followers dropped; the 156 m hedge is not there).

## Task 16 Step 6: dense stands, thickets, tree-line profiles (HEAD 53a04c7c)

Build at HEAD 53a04c7c, `VEGETATION_ENABLED` flipped locally (not committed), `density = 0.5`: Watzmann small map `wm-t16`
(same area, scale and grid as `wm-def`, but **0.5; `wm-def` was 1.0**, so the two are not the same density), `cold16`, `dry16`.
Build times 13 s (wm) and 56 s (cold, dry). Plants: wm 10 928, cold 24 299, dry 18 413. Sheets: `game-wmt16/sheet1.png` (the four
`sites-wm.json` views of the `wm-def` run), `game-wmt16b` (six new views at the densest stands), `game-cold16` and `game-dry16`
(the earlier four and five sites), `game-cold16tl` and `game-dry16tl` (tree-line and belt sites picked from the build).

**Tries** (all with PULSE_SINK set to the HyperX output by `run-veg.sh`, no restart, no null sink; failure kind and the last RPT line):

| run | tries | result |
|---|---|---|
| `wmt16` (sites-wm.json) | 1 | ok |
| `cold16` | 1 | ok |
| `dry16` | 1 | ok |
| `wmt16b` (sites-wm16.json) | 1 | ok |
| `cold16tl` | 2 | try 1: client did not acknowledge the camera at site 1, last RPT line `AUDIO (E): Sound set 'Impact_plastic_sand_Soundset' references missing sound shader ...`; try 2 ok |
| `dry16tl` | 3 | **failed**: try 1 and 2 client did not acknowledge at site 1, last RPT lines `AUDIO (E): Sound set 'Impact_plastic_textile_Soundset' ...`; try 3 reached site 5 (sites 1 to 4 shot), then died, last RPT line `AUDIO : Loading SoundSet 'Impact_organic_foliage_Soundset'`. Sites 5 and 6 (dry belt) were not photographed. |

With the HyperX output in this task: 9 tries, 4 client deaths, all with an audio line last in the RPT (three at the start, one after
four sites). Together with the 4 HyperX tries of the first round (1 kick) that is 13 tries, 5 failures. So the audio-start crash
**does** happen with the HyperX output, and the earlier reading "only with a null sink" does not hold; the crash rate looks
similar on both outputs and the cause stays unknown. The map is not the cause (the same builds passed on other tries).

**Dense stands next to open ground near the tree line.** In the build yes: at 0.5 on the Watzmann map six 20 m cells hold 20 or
more belt plants (up to 28 in 400 m2, 700 per ha) and 27 hold 10 or more, in a few stands (around map (1140, 1700), (470, 300) and
(1410, 1700), roughly 120 m across, 96 to 250 plants each) with open grass between them. In the pictures (`game-wmt16b`, six
views at those stands, 14 m and 90 m below their centres) the stands are not seen as stands: the close top views show ten to
fifteen small dark bush clumps and a few light green tufts in a grass slope, the grass and the snow edge are open around them.
Nothing closes up.

**Does the belt read as Latschen thickets?** Not at these sites and at 0.5. The belt is a sprinkle of separate dark spruce-bush
clumps with a few bright Pinus brutia tufts, in open alpine grass; there is no low, closed, dark carpet. The densest cell (one
plant per 14 m2 at the very best) is too thin, and the bush models are small against the grass. A thicket would need roughly
five to ten times the density, or larger bush scales; not judged at 1.0 (not built here). The views of `sites-wm.json` (the
`wm-def` views, `game-wmt16`) differ little from `wm-def`: the same grass slope with a few clumps, a few more light tufts.

**The brutia share.** It is there and visible: 120 `b_pinusbrutia_1s` of 10 928 plants on the whole map, 16 to 20 per cent of
the plants in the belt stands (34 of 175, 41 of 250, 8 of 96). In close views they are light, lime green rosettes of long needles
among the dark spruce bushes (`game-wmt16b/01-stand-close-top.png`); at 90 m they are lost. It fits as a second species by shape
and colour, but not as Latschen: the light green is far from the dark mugo green, as judged in the Latschen section.

**The boreal tree line** (`cold16tl`, `cold16`): trees thin out with height in the build (spruce and birch up to about map
600 m, 1 to 2 trees per 50 m band above 600, then none; the belt of `b_betulahumilis_1s` from 650 to 950 m, 1 609 of them above 850).
In the pictures (sites 1 to 4, height about 590): scattered birch and spruce over an autumn leaf-litter ground, getting sparser
uphill, then grass; it reads as a thinning boreal tree line. The belt (sites 5 and 6, height about 820): low yellow-orange shrubs
(dwarf birch) in loose grass, in the top view set in near-regular rows and spacing, which looks planted rather than natural.

**The dry tree line** (`dry16tl` sites 1 to 4, height 660 to 710): scattered Aleppo pines and rounded grey-green shrubs on bare, brown,
rocky ground with grass tufts; pines thin out uphill (no trees above 750 in the build, 1 tree at 750). It reads as a believable
dry mountain tree line. The belt sites 5 and 6 were not photographed (three tries).

**The default dry belt is 100 % `b_pinusbrutia_1s`: monotone?** The belt band alone was not measured; the plants above map 850 m
are 216 `b_pinusbrutia_1s` among prickly pear (about 500 in three variants), gardenia (189) and `b_peganumharmala_1s` (173), since
the scrub fill also reaches there. In the photographed tree-line sites (below the belt) the vegetation is mixed (pines, grey shrubs,
grass tufts) and not monotone to the eye. What a belt of only that one rosette looks like was not photographed (sites 5 and 6
missing): open.

**The white-flower rectangle on the cold map** (site 4 of the cold sites, camera at (1500, 500) looking west): **still there,
unchanged** in `game-cold16/04-small-cold-*.png`: a patch of white flowers about 60 m across with a straight east edge, centred
roughly at (1440 to 1470, 500) by the view. The build has no plant for it: the 173 plants within 80 m of (1440, 500) are all spruce
and birch (no flower model in any fill). So it is ground clutter of a ground class painted in whole cells, not a vegetation fill.
Which class: not found. The mask tiles `m_005_006` and `m_005_005` (guessing the tile grid of the 2048 m map) show no rectangle, so the
patch may lie in a different tile or in the satellite/clutter layer; not fixed, as asked.

**Open from this section:** a closer look at stands at 1.0 or with larger bush scale; the dry belt above map 800 m by eye; the
audio start crash with both outputs (cause unknown); the white-flower patch's ground class.
