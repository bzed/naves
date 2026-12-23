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

## For the maintainer

The game checks were done after this first part of the note (sections "Game runs at HEAD 3064139a", "Task 16 Step 6", "Task 18 Step 6"
below). To see the latest state (HEAD 090d7785), look at these sheets in the scratch folder `/var/tmp/naves-veg14.JoCJ4U`:
- the real conifer stand at 1.0: `game-wmt18d1/sheet1.png`, first row (`06-stand-real-eye.png`, `06-stand-real-top.png`);
- the same stand at 0.5: `game-wmt18d5/sheet1.png`, first row;
- belt sites 4 and 5 at 1.0: `game-wmt18d1/sheet1.png`, second and third rows (`04-stand-belt-*`, `05-stand-belt-*`).

Open questions:
1. **Is the belt dense enough?** At 1.0 the belt stands are at the 1.2 m spacing, but they read as distinct clumps, not as closed thickets.
2. **Is the Pinus brutia colour acceptable?** The crowns are light, lime green next to the dark spruce bushes; far from the dark green of mugo pine.
3. **0.5 against 1.0.** At 0.5 the stand is loose and the belt an open sprinkle; the frame rate showed no difference (205 to 244 fps at all views, n = 1).
   No default density is set.
4. **The crash pattern.** The clients die in many tries on both sound outputs (null sink 15 of 22, HyperX 6 of 16 before Task 18): glibc heap aborts (`corrupted size vs. prev_size`,
   `corrupted double-linked list`, `malloc(): unaligned tcache chunk detected`) and `radv/amdgpu: The CS has been rejected`; one kernel ring timeout
   in all of it. Cause not found.
5. **The density figures from before Task 19 are not comparable.** The default `density_variation` 0.5 makes `density` the upper end of a
   noise between `density x 0.5` and `density`, so the mean density of forest, edge, undergrowth, scrub and tree groups drops against the
   uniform default. Measured on flat test terrain (1000 m map, `density` 1.0): the forest has 10322 plants at 0.5 against 15318 at 0 (0.67),
   scrub 14940 against 22031 (0.68); the belt's `dwarf_pine` fill is not thinned (68375 both). Edge, undergrowth and tree groups were not
   measured; they multiply by the same noise, so about 0.67 is an estimate for them. Counts and frame rates measured before Task 19 were
   taken with the uniform density; set `density_variation = 0` to compare with them.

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
was a server kick.** The 13 client deaths in the table all happened with a null sink, but the HyperX runs of Task 16 (below) died as well, and the last RPT line
being an audio line is only the last line the client wrote: the cause is not audio and not the output, see the Task 16 section. Six of the 13 died
mid-run, after earlier sites had been shot (0.25 tries 2 and 3 at sites 2 and 9, 0.5 tries 1 and 2 at sites 30 and 15, `wm-p070` try 2 and
`wm-p100` try 1 at site 3), so they are not start crashes in any case. That is the data's answer, with n = 4 on the HyperX side and no control run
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
   *Answered 2026-12-22:* the site is on the line and the rule worked, but the strip of 8 m closes under the crowns, and no pole
   or wire marks it. See `docs/superpowers/specs/2026-12-22-power-lines-design.md`, 3.3.
6. **In-game map:** circles only at the 0.05 scale, no forest fill; not addressed.
7. **Cold map:** the rectangular patch of white flowers with straight edges (site 4) looks artificial.
8. **Follow-ups named by the maintainer:** random areas of dense pines at the tree line (the belt is an even sprinkle),
   per-climate tree-line profiles, Pinus brutia and spruce bush mixed for a Latschen belt (not run), a denser, darker belt to judge it.
9. **Failures not explained:** the server kicks (`wm-def` tries 1 and 2, `cold2` try 1, the old 1.0 login timeout); the
   client deaths: not tied to the output (see the Task 16 section); a GPU fault is seen next to some, a glibc heap abort in others.
10. **Sites 23 and 39** show no hedge (followers dropped; the 156 m hedge is not there).

## Task 16 Step 6: dense stands, thickets, tree-line profiles (HEAD 53a04c7c)

Build at HEAD 53a04c7c, `VEGETATION_ENABLED` flipped locally (not committed). Watzmann small map `wm-t16` at `density = 0.5` (same area, scale
and grid as `wm-def`, which was **1.0**, so those two are not the same density), `wm-t16d1` at 1.0, and the small `cold16`, `dry16` at 0.5.
Build times 13 to 15 s (wm) and 56 s (cold, dry). Plants: wm at 0.5 10 883 (the object count of the world file is 10 928, 45 of them road
pieces), wm at 1.0 21 526 (21 571 objects, 45 of them road pieces), cold 24 299, dry 18 413. Sheets:
`game-wmt16/sheet1.png` (the four `sites-wm.json` views of the `wm-def` run), `game-wmt16b` (first six stand views, see the correction below),
`game-wmt16d1` (five stand views at 1.0), `game-cold16`, `game-dry16`, `game-cold16tl` and `game-dry16tl` (tree-line and belt sites picked
from the build), `game-dry16belt` (the dry belt, 0.5).

**Tries** (all with PULSE_SINK set to the HyperX output by `run-veg.sh`, no restart, no null sink):

| run | tries | result (failure, last `game.log` line where the log survived, kernel log in the 15 minutes before) |
|---|---|---|
| `wmt16` (sites-wm.json) | 1 | ok |
| `cold16` | 1 | ok |
| `dry16` | 1 | ok |
| `wmt16b` (sites-wm16.json) | 1 | ok |
| `cold16tl` | 2 | try 1: client did not acknowledge at site 1 (RPT last line `AUDIO (E): Sound set 'Impact_plastic_sand_Soundset' ...`; `game.log` not kept); try 2 ok |
| `dry16tl` | 3 | **failed**: tries 1 and 2 client did not acknowledge at site 1 (RPT last line `AUDIO ... 'Impact_plastic_textile_Soundset'`, `game.log` not kept); try 3 died at site 5 after four sites, `game.log` ends `radv/amdgpu: The CS has been rejected, see dmesg for more information (-22).`, RPT last line `AUDIO : Loading SoundSet 'Impact_organic_foliage_Soundset'`; sites 5 and 6 are in `dry16belt` |
| `wmt16d1` (1.0, sites-wm16d.json) | 2 | try 1 died at site 1 (`game.log` ends `malloc(): unaligned tcache chunk detected`, RPT last line `AUDIO (E): Sound set 'Impact_plastic_textile_Soundset'`, no kernel line); try 2 ok |
| `dry16belt` (sites 5, 6) | 1 | ok |

**Why the clients die.** The RPT's last line says what the client wrote last, nothing more. What the surviving `game.log` files and the
kernel log show, for every failed try that left one: `game-100` (1.0, first round, try 3) `corrupted double-linked list` (glibc heap abort);
`game-cold` (first `cold`, try 3, null sink) `radv/amdgpu: The CS has been rejected ... (-2)`; `game-dry16tl` try 3 (HyperX) the same with `(-22)`;
`game-wmt16d1` try 1 (HyperX) `malloc(): unaligned tcache chunk detected`. No successful run's `game.log` ends like this. The kernel log (`journalctl -k`, readable as
the user) has **one** amdgpu event since the start of the first game run: at 18:14:11 on 19 December `ring gfx_0.0.0 timeout ... Process enfMain ...
thread dxvk-submit`, a ring reset and "device wedged, but no recovery needed", during `game-025b` try 2 (18:11 to 18:15, died at site 2).
No other failed try (21 of 22 on the null sink, all HyperX ones) has a kernel line within its time. **The likely cause is a GPU or driver fault
(DXVK on radv: a rejected command submission, one ring timeout) or heap corruption in the client; audio has not been shown to be the cause**, and
the cause of the rest is not known. Counts per output as measured: **null sink 15 of 22 tries failed (HEAD 3064139a); HyperX 6 of 16 failed**
(first round 1 of 4, a kick; Task 16 first runs 4 of 9; this fix round's runs 1 of 3; 5 client deaths and 1 kick).
The data cannot separate the two outputs.

**Dense stands next to open ground near the tree line.** In the build yes: at 0.5 on the Watzmann map six 20 m cells hold 20 or
more belt plants (up to 28 in 400 m2, 700 per ha) and 27 hold 10 or more, in a few stands of about 120 m with open grass between them.
**My first six stand views (`wmt16b`) missed the stands**: the site point was set 14 m below the stand centre and the harness puts the eye
camera 12 m further back (the top view 22 m); the three "wide" views (75 m below, pitch +5) looked at a rock face and two grass slopes.
Only the three close top views are usable: projecting the build into `01-stand-close-top.png` puts 72 plants in frame (41 spruce bushes, 15
brutia, 15 small pines); the brutia read as lime tufts, the spruce bushes and pines only as small dark specks, so the "ten to fifteen
clumps" I saw are about a fifth of what stands there (the models are small, not missing).

**At 1.0, aimed at the stands** (`wmt16d1`, sites picked from the build's plant positions, the site point is the cell centre, top view
from 30 m up in the scratch harness; three cells just below the tree line at map heights 887 to 991, two in the belt at 1063 to 1074).
**Correction (re-review N1): the three "below the tree line" cells are not stands.** I picked them by plants per 900 m2 over all models.
Sites 2 and 3 (44 and 41 plants) hold only broadleaved shrubs from the `scrub` fill (rosa, sambucus, prunus, crataegus, corylus, dwarf
birch; no conifer, one beech at site 3), and site 1 is grass with few plants. The `scrub` fill depends on the ground surface only, not on the
altitude band, the tree line or stands: on this map about 2 300 lowland hedge shrubs of that kind stand between map 875 and 1000 m
(1 750 to 2 000 m real). So the autumn-coloured shrub patch beside mown-looking grass in `02-` and `03-stand-below-top.png` is the scrub
fill and its surface edge, and the verdict "the stands below the tree line read at 1.0" is withdrawn. Lowland hedge shrubs at 1 900 m is
a band question for the maintainer.
- In the belt (sites 4 and 5, 75 and 44 plants per 900 m2, conifers only: spruce bushes, brutia, small pines): in the top views the dark
  clumps are clearly denser than at 0.5 (a few tens in frame, clustered), among open grass and snow patches. At eye height one sees grass
  with the odd dark clump. **No closed thicket**, not even at the densest cell (75 per 900 m2).
- **A real forest stand below the tree line** (the densest forest-conifer cell on the map, (1725, 1485), 16 spruce and larch trees plus 8
  spruce bushes per 900 m2, height about 886; picked from forest and forest-edge plants): site 6 of `sites-wm16e.json`, three tries at 1.0 all
  failed, so it is **not photographed**: tries 1 and 3 the server kicked the client (RPT last line `ANIMATION (E): Failed to open file`; the
  `game.log` of try 3 ends `corrupted size vs. prev_size`), try 2 the client died at site 6 (RPT last line an AUDIO line, no kernel line, no
  `game.log` end). The open item stays open.

**Does the belt read as Latschen thickets?** Not at 0.5, and at 1.0 only as clusters of dark clumps in grass, not as a closed carpet. In
the build the stand plants are laid at the hedge spacing (nearest neighbour 1.51 m minimum) and then thinned by `density`: median nearest
neighbour 2.19 m in stand A, 2.78 m in B and 3.87 m in C at 0.5. So the gap to a thicket at 0.5 is about a factor of two in plant count, not
the "five to ten times" I first wrote. At 1.0 the belt stands are at the hedge spacing (nearest neighbour median 1.78 m at site 4, 2.10 m at site 5, minimum
1.50 m), so in plant count they are as dense as the rules make them, and what is left is the small size of the bush models against the grass.

**The brutia share.** 120 `b_pinusbrutia_1s` of 10 883 plants on the whole 0.5 map (1.1 %), 8 to 20 per cent of the plants in the belt stands (34 of
175, 41 of 250, 8 of 96). In close views they are light, lime green rosettes of long needles among the dark spruce bushes
(`game-wmt16b/01-stand-close-top.png`); at 90 m they are lost. It works as a second species by shape and colour, but not as Latschen: the
light green is far from the dark mugo green, as judged in the Latschen section.

**The boreal tree line** (`cold16tl`, `cold16`): the build has 128 trees between map 600 and 650 m, 1 above 650, then the belt of `b_betulahumilis_1s`
from 650 to 950 m (1 608 above 850). In the pictures (sites 1 to 4, height about 590): scattered birch and spruce over an autumn leaf-litter ground,
getting sparser uphill, then grass; it reads as a thinning boreal tree line. The belt (sites 5 and 6, height about 820): low yellow-orange shrubs
(dwarf birch) scattered in loose grass. **The regular rows in the top view of site 6 (`06-cold-belt-top.png`) are not plants and not a placement
fault:** they are dark green bushes on a light green, checkered ground to the right of a dashed boundary, and no build plant stands in that
region; every `b_betulahumilis_1s` there lies left of the boundary among the scattered shrubs, laid at the scrub spacing (3 m, nearest neighbour
median 3.9 m, irregular when projected). The rows are the engine's ground clutter of a grass surface, laid on its clutter grid (the review reads the tile's
material as listing a Sakhal green grass; I did not check that). Same engine-grid look in the dry tree-line top views (rock and grass clutter in rows on bare ground).
Whether a belt on such a clutter-heavy surface should be avoided is a ground question, not a vegetation one.

**The dry tree line** (`dry16tl` sites 1 to 4, height 660 to 710): scattered Aleppo pines and rounded grey-green shrubs on bare, brown, rocky
ground with grass tufts; pines thin out uphill (94 trees in 700 to 750, 1 in 750 to 800). It reads as a believable dry mountain tree line.

**The dry belt and monotony** (`dry16belt`, sites 5 and 6 at 0.5, built at the densest 30 m cell at 780 to 900: 36 plants, 23 of them
`b_pinusbrutia_1s`, and 22 plants with 7): small dark green pine rosettes, grass tufts and a prickly pear on bare, light brown ground,
a sparse sprinkle with a few darker clumps. Not monotone in species or shape because the scrub fill adds prickly pear, gardenia and
harmala to the pine bush (above map 850: 216 brutia against about 500 prickly pear and about 360 gardenia and harmala), but empty-looking: the
plants are small and far apart, and the ground and grass clutter dominates the picture. A belt of only the pine bush would look
the same as the pine part of these pictures, a thin sprinkle of identical small rosettes; at the density of these cells one would see
the repetition only when looking at a hundred of them at once.

**The white-flower rectangle on the cold map** (site 4 of the cold sites, eye camera at (1522, 500) looking west): **still there,
unchanged** in `game-cold16/04-small-cold-*.png`. Back-projecting the top view puts a straight east edge at x about 1505 and a straight north
edge at z about 509 to 513; the patch is about 50 m across and runs west and south out of the frame. The build has no plant for it: the
173 plants within 80 m of (1440, 500) (a circle that covers the patch) are all spruce and birch, no flower model in any fill. So it is ground
clutter of a ground surface, not a vegetation fill. **Class and cause not found**; the three mask tiles I decoded (`m_005_006`, `m_005_005`,
`m_004_006`) show no rectangle. Next step for whoever picks it up: the mask tile whose overlap covers (1490, 480) and its material.

**Open from this section:** the cold belt's clutter-heavy ground (ground question); the dry belt's emptiness at 0.5 (density or model size);
client deaths on both outputs (GPU or heap faults; run-to-run, no cause found); the white-flower patch's ground class.

## Task 18 Step 6: scrub follows the band, conifer stands, belt thickets (HEAD 090d7785)

Build at HEAD 090d7785 (`VEGETATION_ENABLED` flipped locally, not committed): Watzmann small map at 1.0 (`wm-t18d1`, 21 928 plants, 15 s) and
0.5 (`wm-t18d5`, 11 138 objects), same data as `wm-t16d1`. Sites of `sites-wm18.json` (eye view and a 30 m top view in the scratch harness): the real
stand at map (1725, 1485), the two belt stands (the earlier sites 4 at (1155, 1695) and 5 at (1395, 1695)), and the former scrub site 3 at (1185, 2025)
(map height 894, about 1 790 m real). Sheets `game-wmt18d1/sheet1.png` and `game-wmt18d5/sheet1.png`. HyperX output, no restart.

**Tries** (failure, last `game.log` line, last RPT line, kernel excerpt of the 15 minutes before):

| run | tries | result |
|---|---|---|
| 1.0 `wmt18d1` | 2 | try 1 died at site 4: `game.log` ends `corrupted size vs. prev_size`, RPT last line an AUDIO line, kernel excerpt empty; try 2 ok |
| 0.5 `wmt18d5` | 3 | try 1 died at site 4: `radv/amdgpu: The CS has been rejected ... (-22)` and then `corrupted double-linked list`, RPT AUDIO line, no kernel line; try 2 died at site 6: `radv/amdgpu: The CS has been rejected ... (-22)`, RPT AUDIO line, no kernel line; try 3 ok |

Same picture as before: heap aborts and one rejected command submission, no output dependence, no kernel GPU event.

**Does the stand read as a dense conifer stand next to open ground?** Yes at 1.0 (`06-stand-real-*`). From above: spruce and larch crowns close
together on one side with dark spruce-bush undergrowth (the light green straight-edged rectangles next to a white square are clutter or surface patches, the same at 0.5, not undergrowth), a pale open slope on the other; from eye level a dark wall of spruce
branches, ferns and larch needles with fallen branches on the ground. At 0.5 it is the same stand with the trees further apart (five or six trees
in the top view) and much more open ground; it reads as a loose stand, not as dense.

**Do the belt stands read as closed Latschen thickets?** **No, not even at 1.0.** The belt plants are at 1.2 m spacing (nearest neighbour
minimum 1.20 m, median 1.44 m at site 4, 1.82 m at site 5; 373 plants within a 60 m square at site 4 against about 233 before) and bigger than
before, but in the pictures they are distinct clumps, mostly not touching. Site 4 (30 m up, 1.0): dark spruce-bush crowns and lime brutia crowns in
clusters with grass and snow patches between them, a dense sprinkle. Site 5: the belt plants are the scattered dark and lime clumps (156 plants in
the 60 m square, 11 within 10 m of the site, 73 within 20 m, one per 17 m2); **the green "carpet" in its top view is grass clutter**, present
identically at 0.5 (the 1.0 and 0.5 top views differ in 0.9 % of their pixels, although the 0.5 build has half the plants) and not belt
plants. At eye height the near crowns at site 4 are large and read as shrubs, beyond them the grass dominates; site 5 is grass with a few dark
clumps. At 0.5 the belt is an open sprinkle. So the belt closes nowhere in these views. The light green of the Pinus brutia crowns next to the spruce
bushes is still the main difference from Latschen.

**Is the high scrub free of lowland shrubs?** In the build, yes: between map 800 and 1250 m there is no rosa, sambucus, prunus, crataegus, corylus or beech
at 1.0 (0, 0 and 0 in the bands 800 to 875, 875 to 1000 and above; at `wm-t16d1` there were 1 637 lowland shrubs between 875 and 1 000 and 3 221 between 800 and 1 000); the scrub there is now
spruce bushes, dwarf and silver birch (151 and 157 in 875 to 1 000) and the belt models. In the pictures (`03-stand-below-*`, map height 894, about 1 790 m real): grass slope with small
spruce and a few larch and low orange shrubs (the band's dwarf birch); no rounded hedge shrubs, no autumn-coloured shrub patch. It reads as a high alpine slope.

**Frame rate at the thickets** (median 64-frame average, eye / top, first sample dropped, n = 1, output capped near 245 fps, static empty world):

| view | 1.0 | 0.5 |
|---|---|---|
| real stand (1725, 1485) | 243 / 244 | 241 / 243 |
| belt stand site 4 | 240 / 244 | 240 / 242 |
| belt stand site 5 | 232 / 244 | 234 / 244 |
| former scrub site 3 | 205 / 234 | 214 / 244 |

Lowest windows 203 to 244 at 1.0 (site 3 eye 203), lowest single samples 77 (site 3 eye, 1.0) and 56 (site 5 eye, 0.5). The thickets cost nothing
measurable on these views; they are not the views where the first-round 1.0 run dipped.

**Open:** the lime Pinus brutia crowns in a Latschen belt (colour); whether the belt reads from eye level on steeper ground; client deaths on
both outputs (heap and GPU faults, run to run).

## Final-review-2 fix wave: the thicket stream and the belt's tiles (HEAD 60f4b961 and later), no game

The second final review (finding 2) warned that the belt's two map-wide areas (`dwarf_pine`, 2.5 m, and
`dwarf_pine/thicket`, 1.2 m) draw their Poisson candidates in every tile of the map, about 28 000 a tile for the thicket,
also on tiles far below the belt, and that the last full-size figures predate the thicket stream. Since then the two
areas carry the set of tiles whose real heights, moved by the most that the noise (60 m) and the aspect (80 m) add,
meet the range a belt band can hold (from 50 m under the band below it to 50 m over its own top).

**Measured without Wine.** The build's Binarize step runs `binarize.exe` under Proton, which this round did not start
(no game, server or Wine). A scratch example (not committed) ran the generation of the Berchtesgaden project at
`terrain_size` 2048 and `density` 0.5 (the project of the first round, `proj-050`) up to the plants and the road check,
`VEGETATION_ENABLED` left false and the stage switched on in `Stages` for the call; one run each, on a machine
that was also compiling at 4 jobs. So the wall times below are **not comparable with the "Build wall time" row** of the
tables above (that row includes the imagery, the world file, Binarize and the packing); the stage times and the RSS
are what compare.

| 0.5, Berchtesgaden 2048, generation only | stage off | thicket and belt in every tile (before) | belt in its tiles (now) |
|---|---:|---:|---:|
| Plants placed | 0 | 471 730 | 471 730 |
| Wall time, load to road check | 654 s | 674 s | 672 s |
| of it "Planting the vegetation" | none | 19.8 s | 14.5 s |
| Peak RSS (`ru_maxrss`) | 1 547 MB | 1 811 MB | 1 547 MB |

- The plants are the same list (the test `limiting_the_belt_to_its_tiles_changes_no_plant` checks it on a small map; the
  count agrees at full size). 471 730 against 438 444 at 3064139a is the later work (stands, thickets, scrub).
- The candidates of the belt in every tile cost 264 MB of RSS above the stage-off peak and 5 s of the stage; with the
  tiles limited the peak is the road planning's, the same as without the stage (1 547 MB), and the stage takes 14.5 s.
  The review's 0.46 GB estimate was for 16 bytes a point; the measured step is smaller.
- Binarize and the packing were not run, so the whole-build wall time and the full-process RSS (3.7 GB in the first
  round, which holds the imagery and the world file as well) are not re-measured; they follow from the figures above
  and from the first round's by the 264 MB and a few seconds at most.

## Task 20: the test client without sound and on one GPU (commit 4f164237)

`tools/ingame-check/run.sh` now starts the client with `NAVES_GAME_AUDIO=off` (Wine's `winepulse.drv` and
`winealsa.drv` switched off by `WINEDLLOVERRIDES`, for the process only) and pins sway and the game to the discrete
GPU (`NAVES_GAME_GPU` unset: the card with the most video memory, here the RX 9070 at `0000:03:00.0`), and every
start adds a line to `starts.tsv`.

One run, the four sites of `sites-wm18.json` on the build `wm-t18d1` (out `/var/tmp/naves-t20/try1`):

| Starts | Outcome (`starts.tsv`) | Audio | GPU |
|---:|---|---|---|
| 1 | `connected` | off | `0000:03:00.0` (1002:7550) |

- The client started without sound on the first try, connected to the server and took all eight shots (eye and
  overhead, four sites); the run ended with exit 0 and no sink, link or sway of ours was left behind. One start is
  not a crash rate: the earlier deaths came after minutes to hours, and more runs are needed before "no sound and
  the discrete GPU" can be called a fix.
- The variables reached the client: `/proc/<pid>/environ` of the `DayZ_x64.exe` of our sway holds
  `WINEDLLOVERRIDES=winepulse.drv,winealsa.drv=d`, `MESA_VK_DEVICE_SELECT=1002:7550` and
  `WLR_RENDER_DRM_DEVICE=/dev/dri/by-path/pci-0000:03:00.0-render`, and no `PULSE_SINK`.
- sway's log still says `Failed to get backend DRM FD` (four times) with `WLR_RENDER_DRM_DEVICE` set: the message
  comes from the dmabuf protocol of the headless backend, which has no DRM FD of its own, so it is no sign of the
  wrong render device and the pin does not remove it.
- Whether the game's Vulkan really ran on the RX 9070 was not read from the client's logs (the RPT names no
  adapter); only that `MESA_VK_DEVICE_SELECT` was set for it.
- `NAVES_GAME_AUDIO=off` stays the default.

## Task 21: sunk and scaled dwarf pines (design 9.8, HEAD b076358b)

**Step 0, model heights.** From the bounding boxes of the game's models (the catalog cache `trees.json`, read from the
binarized `.p3d` of the install by `tree_catalog`; the box is centred on the model, so its Y extent is the height):
`t_pinussylvestris_1f` 4.85 m (crown 3.65 x 3.73 m), `t_pinussylvestris_1s` 2.67 m (2.15 x 2.19 m), and the
`_summer` variants of both have the same boxes. dayzmake has no command for a bounding box, so the box of the
catalog was used. The depths below are fractions of the 1f height (4.85 m): none, 1.6 m (a third), 2.4 m (half),
3.2 m (two thirds), the same number of metres at both scales. At scale 0.7 a 1f pine is 3.4 m tall, at 1.0 4.85 m; the
1s pine (2.67 m, 1.9 m at 0.7) is below the ground completely at 3.2 m.

**Build and run.** The Watzmann small project (`wm-t18d1` of the scratch folder: 4096 m real at 0.5, terrain size 512,
density 1.0, `density_variation` 0.5) built with the committed code and `VEGETATION_ENABLED` flipped locally (not
committed), one project per variant with `belt_pine_sink_m` and `belt_pine_scale = [s, s]`: 8 builds of 15 s each. Sites:
belt stands 4 (1155, 1695) and 5 (1395, 1695) of `sites-wm18.json`, and a new site 7 (450, 330, real height about
2050 m, 66 small pines in 3600 m2 in the earlier build), shot looking uphill (yaw 20; the first try at yaw 200 looked down
into the valley and was dropped). One eye and one 30 m top view per site. Client of Task 20 (no sound, RX 9070 pinned).
One game per variant, so eight games; the sites 4 and 5 are from the first set of runs, site 7 from a second set of eight.

**Starts** (`starts.tsv` of each run, collected in `starts-all.tsv` and `starts7-all.tsv` of the scratch folder): 19
starts of the client, 16 connected and finished, 2 crashed after connecting (the second set at `d24_s10` and `d24_s07`,
"the client did not acknowledge the camera"; both were done by the next try) and 1 kicked by the server (`d32_s10`,
first set; done by the next try). No start failed to start.

**Sheets**, one per depth, rows are the sites 4, 5, 7, columns are eye and top at scale 1.0, then eye and top at scale
0.7 (2592 x 1179 px):
- `/var/tmp/naves-veg21.UnSOCA/sheets/depth-0.png` (no sink)
- `/var/tmp/naves-veg21.UnSOCA/sheets/depth-16.png` (1.6 m)
- `/var/tmp/naves-veg21.UnSOCA/sheets/depth-24.png` (2.4 m)
- `/var/tmp/naves-veg21.UnSOCA/sheets/depth-32.png` (3.2 m)

The single shots and the logs are in `game-wv_d<depth>_s<scale>/shots` (sites 4 and 5) and `game7-wv_d<depth>_s<scale>/shots`
(site 7) of the same folder.

**What they look like** (plain words; the maintainer picks the defaults, none is set):
- No sink: the pines stand as upright trees among the dark spruce-bush crowns and the lime Pinus brutia crowns; at scale
  1.0 they stand clearly higher than the bushes at the eye views of site 4, at 0.7 they are lower and thinner.
- 1.6 m and more: the dark crowns of the belt lie closer to the grass, in the top views as dark round patches between
  the lime ones and the grass; the tall upright trunk is gone at the eye views. The lime brutia bushes are not touched,
  so they now stand out above the pines at site 4.
- 2.4 m and 3.2 m look alike from 30 m up and at eye height: little of the pine is left above the ground, only dark
  tufts, more of them at scale 1.0 than at 0.7. Whether they read as a Latsche mat is for the maintainer to judge on
  the sheets; the grass hides much of the lower crown at the eye views.
- The difference between scale 1.0 and 0.7 is small from above and a little larger at eye height; the difference between
  1.6 and 2.4 m is small in all views.

A belt pine that is moved or replaced in the GUI is sunk by what it is and where it stands now: a size-1 Scots pine standing in the
belt gets `belt_pine_sink_m`, any other plant, or a pine standing outside the belt, only the slope sink (whichever fill its id names).
The generated pines are sunk as before.

### Verification (the sheets looked identical: do the variants differ?)

**Method.** The source `.wrp` of each build (`build/staging/P/naves/worlds/<w>/<w>.wrp`, the file the build writes before
binarize) read with naves' own `EditableWorld::read` through a throw-away example (deleted again, not committed); the
object's scale is the length of the first column of its transform, the height is the transform's y. The binarized
`.wrp` of the three builds have different md5 sums too (d0 `93f91a48`, d16 `7a2cbcd1`, d32 `a298128e`), so the game
loads different data. Plants are matched by their x, y.

**Numbers** (all four builds have 16 184 objects):

| | d0_s10 | d16_s10 | d32_s10 | d0_s07 |
|---|---:|---:|---:|---:|
| small Scots pines, whole map (1f 318, 1s 311) | 629 | 629 | 629 | 629 |
| pines within 40 m of site 4 (all plants 425) | 132 | 132 | 132 | 132 |
| pines within 40 m of site 5 (all plants 182) | 54 | 54 | 54 | 54 |
| pines within 40 m of site 7 (all plants 294) | 83 | 83 | 83 | 83 |

The same 629 pines stand at the same x, y in every build. Against d0_s10: d16 stands 1.600 m lower (mean 1.572, max
1.600) and d32 3.200 m lower (mean 3.144, max 3.200), scale unchanged (ratio 1.0); d0_s07 has the same heights and a
scale ratio of 0.7 (mean 0.705). The mean is a little under the setting because a few pines are not belt pines (pines of
the tree line below the belt keep their scale and are not sunk: height difference 0, scale ratio 1.0).
Examples (x, y: model, d0_s10 height and scale, then the other build):
- (460.802, 254.156) `1s`: 986.385, 1.0; d16 984.785, d32 983.185, d0_s07 scale 0.7
- (470.982, 252.034) `1f`: 985.099, 1.0; d16 983.499, d32 981.899, d0_s07 scale 0.7
- (496.072, 213.049) `1f`: 955.083, 1.0; d16 953.483, d32 951.883, d0_s07 scale 0.7

**So the setting does reach the placed pines, and they are many** (31 % of the plants within 40 m of site 4). The game
shows the difference, but a small one. Share of pixels (fuzz 8 %) that differ from depth 0 at scale 1.0, from the
single shots (the sheets scale them down to 640 px, which hides it):

| site, view | d16 | d24 | d32 | d0, scale 0.7 |
|---|---:|---:|---:|---:|
| 4 eye | 1.86 % | 1.95 % | 1.89 % | 1.44 % |
| 4 top | 0.83 % | 0.95 % | 0.93 % | 0.50 % |
| 5 eye | 0.32 % | 0.32 % | 0.32 % | 0.23 % |
| 5 top | 0.36 % | 0.40 % | 0.40 % | 0.23 % |
| 7 eye | 0.23 % | 0.23 % | 0.23 % | 0.20 % |
| 7 top | 0.52 % | 0.59 % | 0.59 % | 0.33 % |

`/var/tmp/naves-veg21.UnSOCA/sheets/diff-depth0-vs-32.png` marks in red what differs between depth 0 and depth 3.2 m
(scale 1.0), eye and top at the sites 4, 5, 7: each red patch is one pine (about 3 m across at the eye view of site 4)
that is there at depth 0 and gone at 3.2 m. Individual files: `diffs/o-<site>-<view>.png` of the same folder.

**What the shots show.** Within 40 m of site 4 the plants are spruce bushes (`b_piceaabies_1f`, `_1fb`: 210, 49 %), the
small Scots pines (132, 31 %), Pinus brutia bushes (`b_pinusbrutia_1s`: 70, 16 %) and a few larch and spruce trees. The
dark tufts in the shots are the spruce bushes and, the same dark green, the Scots pines; the light-green rosettes are
the Pinus brutia bushes (inferred from the counts and the shapes, not checked by taking them out). The Pinus brutia
bushes and the spruce bushes are not changed by the setting, so most of every picture stays the same. What changes is
that the dark pine crowns vanish. At depth 1.6 m the pines are already almost all gone, which is why 1.6, 2.4 and
3.2 m look alike (differences 1.86, 1.95, 1.89 % at site 4 eye): the visible mass of a 1f pine is low on the model, so a
sink of a third of its height already takes it away. Sinking it deeper does not leave a low mat, it removes the plant.
A shallower sink (0.3 to 1.0 m) would be the range in which a part of the crown stays visible; this has not been shot.
Scale 1.0 against 0.7 changes about 1.4 % of the pixels at site 4 eye (smaller crowns).

No code change was needed; no new commit besides the docs one.

## Task 21 shallow depths (sink 0.3, 0.6 and 1.0 m, with close views)

Same project, binary and client settings as the first Task 21 runs (Task 20 defaults: no sound, RX 9070 pinned);
sink 0 is the reference. Per variant: sites 4, 5 and 7 (eye and 30 m top, as before) and two close views of belt
Scots pines at 7 m, camera 1.7 m above the ground, shot at eye level:
- site 8: a `t_pinussylvestris_1f` at map (485.008, 335.175), real height 1024 m in the game (1024.3), looked at from the
  east-north-east side (yaw 240), pitch +1; 88 plants within 15 m of it;
- site 9: a `t_pinussylvestris_1s` at (1121.398, 1775.065), height 1037.7, yaw 60, pitch -5; 23 plants within 15 m.
Both x, y and heights come from the source `.wrp` of the build (scale 1.0, a belt pine, the same x, y in all builds); the
pines were picked where the slope is below 0.6 and no other plant stands within 1 m of the line from the camera.
(A first choice at (475.192, 396.928) was dropped after its first shot: the ground there is so steep that the camera
stood 5 m above the pine and the shot showed snow; that run was stopped by hand and is not in `starts.tsv`.)

**Starts** (`starts2-all.tsv` of the scratch folder): 10 starts of the client, 8 connected and finished, 2 crashed after
connecting (`d0_s10` and `d03_s10`, both "the client did not acknowledge the camera", both fine on the next try), 0
kicked, 0 failed to start.

**Sheets** (`/var/tmp/naves-veg21.UnSOCA/sheets/`):
- `shallow-0.png`, `shallow-03.png`, `shallow-06.png`, `shallow-10.png`: sink 0, 0.3, 0.6, 1.0 m; rows are the sites 4, 5, 7,
  columns eye and top at scale 1.0, then eye and top at scale 0.7 (2592 x 1179 px).
- `closeups.png`: the close views of all depths, rows are the depths 0, 0.3, 0.6, 1.0 m, columns are scale 1.0 `1f`, scale
  1.0 `1s`, scale 0.7 `1f`, scale 0.7 `1s`.
- `closeups-zoom.png`: the same, each cropped to the centre of the frame (427 x 240 px of 1280 x 720) so that the pine is
  larger.
Single shots: `game2-wv_d<depth>_s<scale>/shots` (depth 0, 03, 06, 10).

**Pixels (fuzz 8 %) that differ from sink 0**, scale 1.0 (scale 0.7 at sink 0 in the last column):

| site, view | 0.3 m | 0.6 m | 1.0 m | scale 0.7 |
|---|---:|---:|---:|---:|
| 4 eye | 1.13 % | 1.44 % | 1.73 % | 1.57 % |
| 4 top | 0.29 % | 0.44 % | 0.62 % | 0.43 % |
| 5 eye / top | 0.14 / 0.14 % | 0.20 / 0.21 % | 0.26 / 0.27 % | 0.24 / 0.22 % |
| 7 eye / top | 0.12 / 0.22 % | 0.17 / 0.32 % | 0.22 / 0.42 % | 0.20 / 0.32 % |
| 8 close 1f eye / top | 0.16 / 0.15 % | 0.19 / 0.25 % | 0.23 / 0.36 % | 0.22 / 0.27 % |
| 9 close 1s eye / top | 0.04 / 0.05 % | 0.05 / 0.08 % | 0.05 / 0.11 % | 0.04 / 0.08 % |

Unlike 1.6 to 3.2 m, the shallow depths differ from each other, and the difference grows with the depth.

**What each depth looks like** (plain words; no default is picked):
- *Sink 0:* the 1f pine at the close view is a dense, dark green, rounded conifer crown with branches down to the grass,
  about the size of a large shrub (a bush about as tall as a standing person, seen from 7 m); at scale 0.7 the same
  crown is smaller and lower. From 30 m up the pines are dark round blobs among the spruce bushes and the lime
  Pinus brutia crowns. The 1s pine of site 9 is not visible at 7 m: it stands in tall grass and herbs, and only a
  small dark bush shows on the horizon at the left. It reads as a young conifer, not as a Latsche mat.
- *Sink 0.3 m:* the 1f crown is the same shape, but its lowest branches are in the grass; the crown looks a little
  squatter. Top views: unchanged to the eye (0.3 % of pixels at site 4).
- *Sink 0.6 m:* the 1f crown has lost about its lower third in the grass and the crown is wider than it is tall; it now looks
  like a dense bush growing out of the herbs. At site 4 the pines are less conspicuous between the spruce bushes.
- *Sink 1.0 m:* only the upper half of the 1f crown is above the herbs, a dark rounded top sitting in the grass, with no
  trunk or lower branches; this is the nearest to a low mat in the set, but it is a single small dome per tree, not a
  mat. At scale 0.7 little more than a handful of branch tips stands above the grass. Tops from above: the dark blobs of the
  pines are smaller than at 0.
- *Scale 0.7 against 1.0 at every depth:* the crown is smaller (about 1.5 % of the pixels at site 4 eye), the sunk part
  is a larger share of it, so that 0.7 with 1.0 m looks like the deepest.
- *All depths, site 9 (1s):* no visible difference; the pine is hidden in the grass already at 0.

**A finding for the maintainer.** The bounding box of `t_pinussylvestris_1f` is 4.85 m high, but the pine in the close
view is a crown of about 2 m or less (the sink of 1.6 m already removes it, see Verification). Either the box includes a
bare trunk or a tall thin top that cannot be seen against the sky and the herbs, or the model is smaller than its box.
Not checked in the model itself. Sink depths in fractions of the box (a third, half, two thirds) were therefore too deep; the useful range is
0.3 to 1.0 m.

## Task 22: the belt pines as picked (1f, scale 1.0, sunk 0.6 to 1.0 m)

Implemented (commit 4047bfb1): `belt_pine_sink_m` is a range, default `[0.6, 1.0]`, the depth uniform in it from a hash
of the seed and the place (to a centimetre), the same for generated and edited pines; `belt_pine_scale` defaults to
`[1.0, 1.0]`; the belt's own recipe takes the size-1 Scots pines of the forest stand (`1f`), and every small Scots pine
where there are none. **The game check (Step 6) is open:** a DayZ client that was not started for this task (a
connection to a public server) was running, so no game was started. Sites 4, 5, 7 and the close view of site 8 with the
default belt are still to be photographed.

## Belt on rock, brutia and density runs (HEAD 08b460f0)

Scratch folder `/var/tmp/naves-veg23.4vMbXx` (not kept by the repo). `VEGETATION_ENABLED` was flipped to true locally for the
builds and restored afterwards (not committed). Task 20 client settings (`NAVES_GAME_AUDIO=off`, `NAVES_GAME_GPU=0000:03:00.0`),
every game in a `systemd-run` scope (client 14 G, server 8 G), one game at a time, own headless sway.

**What was built** (Watzmann small map, 4096 m real at 0.5, terrain size 512, so the map is 2048 m; seed 0, default
`density_variation` 0.5; the data files came from `examples/berchtesgaden`, because the data folders of the earlier scratch
projects were empty):

| map | binary | setting | plants (`report.json`) | `dwarf_pine` |
|---|---|---|---:|---:|
| `def10` | HEAD 08b460f0 | density 1.0, defaults | 29 808 | 15 743 |
| `def05` | HEAD | density 0.5 | 15 038 | 7 890 |
| `nobrutia` | HEAD | density 1.0, `[[fill]] dwarf_pine` with `models` | 29 806 | 15 741 |
| `def10main` (counts only) | main ac664da9 | density 1.0, defaults | 16 138 | 2 073 |

`nobrutia` is a project setting, no code change: `[[fill]] id = "dwarf_pine"` with the preset's own default values
(`form = "bush"`, 2.5 m, 400 per hectare, scale 0.9 to 1.1, tilt 8) and `[fill.models]` of `b_piceaabies_1f` 0.325,
`b_piceaabies_1fb` 0.325 and `t_pinussylvestris_1f` 0.35 (the default shares are 15 % brutia, about 30 % pines, the rest
bushes). A model has to be named with its full archive path with backslashes (`'dz\plants\tree\b_piceaabies_1f.p3d'`); the
short name is dropped with a `vegetation_model_missing` warning (first build: identical to `def10`), and a path with `/`
made `binarize` fail on it (second build). The model list replaces the belt's whole recipe, so the Kampfzone's small
trees of the band below are gone too; the belt plants at 2000 m real and above are 13 413 against 13 164 in `def10`.
The `main` build for the comparison is the same binary with `fills.rs` of ac664da9 (built in the worktree, file restored).

**Counts** (from the source `.wrp` of each build, which carries no fill ids: belt plants are counted as the models
`b_piceaabies_1f`, `b_piceaabies_1fb`, `b_pinusbrutia_1s`, `t_pinussylvestris_1f` standing where the terrain of the
world file is at or above the real height; other plants in that zone: 65 at 2100 m in `def10`, 25 in main). Real height is
twice the map height here:

| terrain at or above (real) | `def10` HEAD | main ac664da9 | `def05` HEAD |
|---|---:|---:|---:|
| 2000 m | 13 164 | 1 389 | 6 572 |
| 2100 m | 7 480 | 647 | 3 743 |
| 2150 m | 4 583 | 227 | 2 311 |
| 2300 m | 440 | 0 | 237 |

At 2100 m and above, 6 833 of the 7 480 plants of `def10` have no plant of main within 0.1 m, so they are the new ones on
rock (647 are the old ones); main's belt stops at the grass line, HEAD's goes up to 2300 m real. Shares in the belt of
`def10` (2000 m and above): brutia 15.2 %, small Scots pines 30.2 %, spruce bushes the rest; `nobrutia`: brutia 0, pines
34.2 %, spruce bushes 65.8 %.

**Small pines** (`t_pinussylvestris_1f`, 2000 m real and above, `def10`): 3 972, all of them scale 1.0, no other Scots
pine model in the zone. Depth below the terrain (terrain height at the plant, bilinear from the world file's 4 m grid, minus
the plant's height): min 0.61, median 0.95, max 1.26 m (5th and 95th percentile 0.75 and 1.16). On ground below 10 degrees
(134 pines) it is 0.61, 0.85 and 1.08 m, so the 0.6 to 1.0 m draw is there; the larger values stand on steep ground, where
the slope sink adds, and where the bilinear interpolation of a coarse grid is also off by some centimetres. Above 2100 m:
2 239 pines, 0.61 / 0.95 / 1.26 m. `nobrutia` and `def05` give the same (0.63 / 0.96 / 1.27 and 0.61 / 0.94 / 1.26 m).

**Sites** (`sites23.json`): 4 (1155, 1695), 5 (1395, 1695), 7 (450, 330) yaw 20, the close view 8 (a `1f` pine at (485.008,
335.175), 7 m, in `def10` and `nobrutia` at the same place), and two new ones in the belt on rock above 2100 m, picked from the
`def10` world file: grid of 15 m, terrain 2150 to 2300 m real, at least 20 belt plants within 30 m, then the cells with the most
plants within 30 m whose plants are (nearly) all new against main (no main plant within 0.1 m: the ground was rock), taken
by hand from the top of that list with a gentle ground under the camera and the two sites far apart: site 11 at (385, 460), 2 211 m real, 492
belt plants within 30 m, all new, slope within 8 m of the site 17 to 21 degrees, yaw 300; site 12 at (1810, 1210), 2 200 m real, 323 within 30 m, all
new, slope within 8 m up to 27 degrees, yaw 180. Yaw was the one of 36 with the most belt plants in front of the camera. Rock is
inferred from "new against main"; the surface class itself is not in the build's files.

**Starts of this first part** (`starts-all.tsv`; the follow-up runs A and B below have their own starts and the total is
given after them): 12 starts of the client, 7 connected, 4 crashed, 1 kicked, 0 failed to start.
- `shots-def10`: 1 start, connected, all 6 sites.
- `shots-nobrutia`: **3 starts, none finished**: try 1 crashed before connecting, try 2 kicked by the server (reason not
  looked at: the run's folder was removed), try 3 crashed after site 4 (shots 04 eye and top were taken, then "the client did not
  acknowledge the camera" at site 5; the folder with the two shots was removed by my retry script). After three tries
  I went on, as the rules say. There was no `nobrutia` sheet after this part; follow-up A below has it.
- `fps-d10-1` 2 starts (try 1 crashed, try 2 connected), `fps-d05-1` 1, `fps-d10-2` 1, `fps-d05-2` 1, `fps-d10-3` 2
  (try 1 crashed, try 2 connected), `fps-d05-3` 1; all six games finished.
At the end no DayZ process and no `@naves_*` or `@NavesCam` link was left in the install; `nc_fps.txt` was removed from
the client profile after every game.

**Sheet**: `/var/tmp/naves-veg23.4vMbXx/sheets/sheet-def10.png` (6 rows, eye and 30 m top; rows 4, 5, 7, 8, 11, 12);
the same file is `game-shots-def10/sheet1.png`. Single shots: `game-shots-def10/shots/`.

**Frame rate of the small map: this table does not answer the density question.** It is the wrong map (the open question is about
the full Berchtesgaden example) and the output was capped at 60 Hz (follow-up B explains the cap and has the answer). Six games alternating `def10`, `def05` (3 each), the slope views 4 (1155, 1695), 5 (1395, 1695) and 6 (1725, 1485)
of `sites-wm18.json`, eye and top, 64-frame average per 2 s sample, the first sample of every view dropped. The site at
4519/5978 is not on this map (the map is 2048 m, coordinates up to 2048), so only the slope views were measured.
In this session the output stood at **60 to 62 fps everywhere** (the earlier Task 18 runs reached 245), so the frame rate is
capped and cannot show a difference above about 62 fps; I did not look for the cause.

| view | density | samples | median | 5th percentile | lowest window | lowest single sample |
|---|---|---:|---:|---:|---:|---:|
| 4 eye | 1.0 | 36 | 62 | 61 | 45 | 2 |
| 4 eye | 0.5 | 37 | 62 | 60 | 46 | 3 |
| 4 top | 1.0 / 0.5 | 6 / 5 | 62 / 61 | 60 / 60 | 60 / 60 | 29 / 36 |
| 5 eye | 1.0 / 0.5 | 12 / 12 | 62 / 62 | 61 / 61 | 60 / 61 | 31 / 31 |
| 5 top | 1.0 / 0.5 | 6 / 6 | 62 / 62 | 62 / 60 | 62 / 60 | 38 / 24 |
| 6 eye | 1.0 / 0.5 | 11 / 12 | 62 / 62 | 62 / 60 | 62 / 60 | 38 / 29 |
| 6 top | 1.0 / 0.5 | 4 / 3 | 62 / 62 | 62 / 61 | 62 / 61 | 50 / 43 |

Per site (eye and top together) the medians are 62 at both densities everywhere (site 4: 62 / 62, 5: 62 / 62, 6: 62 / 62), the
5th percentiles 61 and 60 (4), 61 and 61 (5), 62 and 61 (6) for 1.0 and 0.5. Dips: one 64-frame window of 45 at 1.0 (game 2,
view 4 eye) and one of 46 at 0.5 (game 1, view 4 eye), both in a single game out of three; the single-sample lows of 2 and 3 fps
at view 4 eye occur at both densities. The earlier 1.0 dips (windows of 32 to 83 fps on views 4 to 6) did **not** repeat,
and 1.0 was not slower than 0.5 on these views (n = 3 games each, output capped at 62).

**What I saw** (sheet `sheet-def10.png`, n = 1 start per site):
- *Does the belt reach above 2100 m on rock?* Yes. Sites 11 and 12 (2 200 m real) stand on bare grey rock with plants on it:
  at site 11 the eye view is cracked grey rock in the foreground, light green brutia crowns and dark spruce bushes and pines
  scattered up the slope, thicker further down; the top view shows round crowns, many of them lime green, spread over the
  rock ridge with open rock between them. Site 12: grey rock slab at the left, small dark conifers on it and a patch of
  thicket to the right; from above the plants are scattered clumps on a white (snow-textured) ground, not a closed cover.
  A dark, blurred patch of the ground texture beside the ridge at site 12 (top view) is not a plant; I did not look into it.
- *Sites 4, 5, 7, 8*: grass slopes with the belt as in the earlier runs (site 4 a dense sprinkle of dark and lime clumps; site 5
  mostly grass with a few clumps; site 7 and 8 a few dark pines in the grass; the pines are sunk, the crowns sit low in the
  grass). The 1f pines read as dark round bushes, not as upright trees.
- *With and without brutia*: see follow-up A. In the `def10` pictures the brutia crowns are the light, lime green ones, the
  spruce bushes and pines the dark green ones, as before.
- *1.0 against 0.5*: the 62 fps cap hid any difference on these views (above); see follow-up B for the answer. No `def05`
  pictures were taken.

### Follow-up A: the belt with and without Pinus brutia (same sites, `def10` against `nobrutia`)

Binary and project as above; only the starts were repeated. Up to 3 more tries were allowed, each with only the sites still
missing, every try in its own folder, nothing deleted (`game-nb-try1`, `game-nb-try2`, `fail-nb-try1`, ... in the scratch folder).

**Starts**: 2. Try 1 (00:40 UTC): the client died before it connected (the run: "the client died before it connected"); the last
lines of the client's `game.log` are `WARNING: radv is not a conformant Vulkan implementation, testing use only.` and a
`Fossilize INFO: Overriding serialization path` line; the last RPT lines (at 1:41:29) are `PARTICLES (E): ParticleEffect
graphics/particles/smoking_barrel.ptc cannot find material Graphics/Particles/materials/smoke/gunsmoke_muzzle_1.emat`, still
in the start-up resource loading; the server's RPT ends with the normal shutdown the run caused (`Player dpid=... index not
removed`, `~DayZGame()`). Try 2 (00:42 UTC) connected and photographed all six sites; no site was missing, so no third try. The
`nobrutia` run is therefore complete in one folder (`game-nb-try2/shots`).

**The three failed tries of the first part** (their folders were deleted by my retry script, so only what survives is quoted):
- try 1 (23:58 UTC), "client died before it connected": `game.log` ends with the same radv warnings and the `Fossilize INFO`
  line; the client RPT `DayZ_x64_2026-12-21_00-58-15.RPT` ends at 0:58:24 in the start-up loading with `PARTICLES (E):
  ParticleEffect graphics/particles/smoking_barrel.ptc cannot find material ...gunsmoke_muzzle_1.emat`.
- try 2 (23:59 UTC), "the server kicked the client": the server's folder is gone, so the kick reason is not known; the client
  RPT `DayZ_x64_2026-12-21_00-59-28.RPT` ends at 0:59:33 with `ANIMATION (E): Can't load sakhal/Anims/cfg/skeletons.anim.xml` /
  `Failed to open file, line 0, column 0`, again in the start-up loading.
- try 3 (00:02 UTC), crashed after site 4: the run's last lines are `site 5 eye: player 5.7 m from the camera` and `site 5: the
  client did not acknowledge the camera`; `game.log` ends with the radv warnings; the client RPT `DayZ_x64_2026-12-21_01-02-49.RPT`
  ends at 1:03:20 with `AUDIO (E): Sound set 'Impact_plastic_textile_Soundset' references missing sound shader
  'Impact_Item_plastic_SoundShader'` (sound sets loading), no crash line.
In all three the last RPT lines are start-up resource and sound-set loading, as in the earlier session's start crashes; nothing in
them names a cause. The same start crash happened with `def10` (B-d05-1 tries 1 and 2 below), so I see no sign that the
`nobrutia` map is the cause; that is not proven.

**Sheet**: `/var/tmp/naves-veg23.4vMbXx/sheets/sheet-def10-vs-nobrutia.png`, rows are the sites 4, 5, 7, 8, 11, 12, columns left to
right: eye `def10`, eye `nobrutia`, top `def10`, top `nobrutia` (each 640 x 360). `sheets/sheet-nobrutia.png` is the run's own sheet.

**Kampfzone**: my `[[fill]]` with `models` replaced the belt's whole recipe, so the few single small trees of the band below
(the Kampfzone, lowest 100 m of the belt) are gone from `nobrutia`. Counted in the world files within 40 m of each site: trees
other than the `1f` pine, `def10` against `nobrutia`: site 4 15 against 0, site 5 14 against 0, site 8 1 against 0, sites 7, 11
and 12 0 against 0. The total plants within 40 m are the same at sites 4, 7, 8, 11, 12 (529, 294, 319, 697, 381) and 304 against
309 at site 5. So sites 4 and 5 differ in this too, apart from brutia; at 7, 8, 11, 12 the difference is the models only.

**What I saw** (n = 1 per map and site): in `nobrutia` there are no lime green crowns anywhere; the foreground tufts at site 11
(eye) that are bright light green in `def10` are dark spruce bushes and a pine in `nobrutia`, and the light-green dots in the top
views of sites 4, 5, 7, 11 and 12 are all dark green. The plants stand at the same places (the same sprinkle in the top views); the
crowns at a place differ because the model there differs (at site 5, eye, a dark pine stands in the foreground in `nobrutia`;
in `def10` that spot is grass and a distant bush). The belt reads darker and more uniform green without brutia, and more like
the spruce and pine of the rest of the slope; with brutia the lime crowns are the one colour that stands out, in the
eye views as light tufts. I did not judge which one reads as mountain pine.

### Follow-up B: frame rate on the full Berchtesgaden example, 0.5 against 1.0

**The cap.** The small-map runs were at 60 to 62 fps because the client's headless sway output ran at 60 Hz: the runs used the
dayz-dev skill's `dayz-client-headless.sh` (`output HEADLESS-1 resolution $RES`), while the Task 0 and Task 18 runs used the
scratch copy `scripts/dayz-client-headless.sh` of `/var/tmp/naves-veg14.JoCJ4U`, whose sway config has `output HEADLESS-1 mode
--custom $RES@240Hz` (and starts sway in a `systemd-run` scope). `DAYZ_DEV_SCRIPTS` pointed to the copy in these runs; nothing
was changed in the user's client settings or in the skill, only our own headless output. The first game confirmed the
cap was gone: samples of 150 to 245 fps, singles up to 333 (`max`), after 60 to 62 on the same machine before.

**Builds** (full example, `terrain_size` 2048, map 8192 m, HEAD 08b460f0 with the stage flipped locally, `seed` 0, default
`density_variation` 0.5; the data came from `examples/berchtesgaden`): density 1.0: **868 366 plants** (`dwarf_pine` 256 286);
density 0.5: **438 132 plants** (`dwarf_pine` 127 985).

**Sites**: slope views 4 (4708.6, 7030.1), 5 (4311.1, 1222.6), 6 (2650.3, 5286.7) and the meadow site 7 (4531, 5978, camera at
4519/5978), eye and 30 m top, of `sites-veg2.json`; 6 games, alternating 1.0, 0.5 (1.0 first), at 3840 x 2160, 240 Hz output, no sound,
RX 9070.

**Starts**: 8 starts, 6 connected, 2 crashed (the first two tries of the second game, `B-d05-1` tries 1 and 2, the client died
before it connected; try 3 connected). All six games finished.

**Frame rate** (64-frame average per 2 s sample; per game: number of samples n / median / 5th percentile / lowest window; eye and
top views of a site together; the lowest single sample of a game in brackets; the output ceiling is about 245):

| site | density | game 1 | game 2 | game 3 |
|---|---|---|---|---|
| 4 | 1.0 | 14 / 148 / 138 / 134 (38) | 14 / 183 / 177 / 176 (77) | 14 / 180 / 164 / 158 (83) |
| 4 | 0.5 | 14 / 244 / 234 / 228 (111) | 14 / 171 / 144 / 139 (67) | 14 / 244 / 239 / 231 (50) |
| 5 | 1.0 | 6 / 167 / 128 / 121 (71) | 6 / 240 / 218 / 213 (91) | 6 / 207 / 177 / 172 (100) |
| 5 | 0.5 | 6 / 245 / 239 / 237 (143) | 6 / 195 / 159 / 155 (48) | 6 / 245 / 232 / 229 (45) |
| 6 | 1.0 | 6 / 170 / 138 / 132 (12) | 6 / 164 / 125 / 121 (38) | 5 / 194 / 187 / 185 (53) |
| 6 | 0.5 | 5 / 237 / 236 / 236 (200) | 6 / 224 / 191 / 187 (100) | 5 / 239 / 238 / 238 (167) |
| 7 | 1.0 | 5 / 161 / 144 / 142 (59) | 5 / 160 / 159 / 158 (111) | 6 / 192 / 144 / 131 (67) |
| 7 | 0.5 | 6 / 229 / 221 / 219 (59) | 5 / 196 / 169 / 165 (100) | 6 / 243 / 221 / 219 (67) |

**Reading** (measured, n = 3 games per density and site, static views in an empty world): at 1.0 the median of a game is 148 to
240 fps and the lowest window 121 to 213; at 0.5 the median is 171 to 245 and the lowest window 139 to 237. Comparing game
with game of the same number (1 with 1, 2 with 2, 3 with 3) at each of the four sites, 0.5 has the higher median in 10 of 12
pairs (by 36 to 96 fps) and the lower in 2: site 4 game 2 (171 against 183) and site 5 game 2 (195 against 240). Game 2 of 0.5 is the
low one at sites 4 and 5 (site 4 at 0.5 in the three games: 244, 171, 244), so there is a spread between games of the size of the
difference at some sites, and the machine's load was not controlled. 0.5 reached 237 fps or more in 7 of its 12 site-games,
1.0 in 1 (240, site 5 game 2). The lowest windows are 121 (site 6, game 2) at 1.0 and 139 (site 4, game 2) at 0.5; the lowest single
samples are 12 fps (site 6 game 1) and 38 fps (site 4 game 1) at 1.0 against 45 to 50 at 0.5. The windows of 32 to 83 fps that
the first round showed at 1.0 did not appear at either density in these six games.

**Whether 1.0 is playable against 0.5** (this machine, static views, no player or animals): at 1.0, 868 000 plants, no window of
any game fell below 121 fps, and 0.5 is faster in most pairs of games; so 1.0 costs frame rate against 0.5 (the medians are lower in
most games) without a dip problem in these views. n = 3.

**Starts in total** (first part, A and B): 22 starts, 14 connected, 7 crashed, 1 kicked,
0 failed to start. At the end no DayZ process and no `@naves_*` or `@NavesCam` link was left in the install; `nc_fps.txt` was
removed from the client profile after every game.

## Stands, crown spacing and soft edges (design 9.9, HEAD ae9784a1 and badcde83)

Berchtesgaden example, `terrain_size` 2048 (map 8192 m, scale 0.5), density 1.0, `density_variation` 0.5, seed 0, stage
flipped locally (not committed). Two builds: `bg-st10` (ae9784a1, all measurements below) and `bg-st11` (badcde83, narrow
woods and frame rate). **The last fix, 6ef448ac (the noise is added after the stretch in a narrow wood, the main species
under a size cap), is in neither build**: it is covered by tests only. "Map ha" is a hectare of the map, which is
four real hectares at this scale.

### Plants, time and memory

| | before (08b460f0) | ae9784a1 | badcde83 |
|---|---:|---:|---:|
| plants | 868 366 | 934 004 | 932 670 |
| `forest` | 378 498 | 351 547 | 353 102 |
| `forest_edge` | 67 047 | 159 555 | 156 669 |
| planting the vegetation | not measured | 25.7 s | 23.1 s |
| peak memory of the program | not measured | 3 861 MB | 3 842 MB |

The ae9784a1 build ran on a loaded machine. The other fills are the same but for a few plants (`tree_group` 454 to 637).

### Against the design (ae9784a1)

- **Cover**: median 0.73 of the ground in 3 347 undisturbed stands of 0.5 ha real or more. 9 are under the limit of 0.5
  (lowest 0.46), at the margin of steep or cut ground; on clean ground none is (lowest 0.501).
- **Trees per map ha** (median): spruce monocultures young, middle and old 383, 199 and 158; beech 131, 76 and 72; oak 109,
  47 and 44; mixed stands 123.
- **Monocultures**: 50.7 % of the stands, main species 95 % (median). In 33 of 1 841 groups of one stand and one band it is
  under 90 % (lowest 52 %), worst in the band of 1 800 to 2 000 m real.
- **Edge**: 271 bushes per map ha in the first 2 m inside the outline, 137 in the first 2 m outside, 20 at 10 to 12 m
  outside; small trees peak at 125 at 8 to 10 m inside. The forest's own trees rise from 5 at 4 to 6 m to 124 at 24 m.
  No plant of the edge stands outside the forest on ground other than grass and meadow.
- **Fruit trees**: 5.5 % of the edge's trees in the lowest band, 16 % within 300 m real of settlement ground (20 % asked;
  the search samples rings and misses small settlements).
- **Narrow woods**: at ae9784a1 woods under 20 m real had almost no trees (0.7 per 100 m real under 10 m wide, 2.6 at 10 to
  20 m). badcde83 and 6ef448ac changed that; the counts were not repeated on the full map. In the tests at 6ef448ac a wood
  of 12 to 24 m real has at least 3 forest trees per 100 m of map in every one of five seeds.

### In the game

Noon, clear, 1.7 m above the ground and from the air. What the pictures show:

- The edge at a meadow is a ramp from bushes over small trees to the tall stand, in clumps and not in rows.
- No rows and no packing pattern of the crowns from the ground, though the plan drawn from above looks evenly packed.
- Borders between stands are irregular; a spruce stand against a broadleaved one is abrupt.
- Two of three spruce monocultures read as such; the third has a birch or beech and larches in view.
- The two old oak views show a thicket with trunks 3 to 5 m apart, against 44 trees per map ha in the numbers. Both may
  show the edge of the stand; not resolved, one oak stand should be looked at from above.
- The floor under some spruce stands is leaf litter with ivy: the ground follows the altitude band, not the stand.
- Narrow woods (badcde83) have trees along their length but are thin: a wood of 20 m real reads as one row of trees.
- No floating or sunk plants and none on roads were seen.

### Frame rate (badcde83, sites, driver and statistic of Follow-up B)

Median of each of three games; the last column is one game of the old density 1.0 build on the same day.

| site | badcde83 | 08b460f0, same day (n = 1) |
|---|---|---:|
| 4 | 245, 238, 244 | 244 |
| 5 | 244, 244, 244 | 244 |
| 6 | 237, 238, 238 | 190 |
| 7 | 241, 220, 238 | 191 |

The output ceiling is about 245. No window was under 204 fps; the lowest single sample was 59. The old build was much slower
in Follow-up B (148 to 240) than on this day, so the machine made most of that difference, and the numbers of the two days
must not be compared. The new forest is not slower than the old one at these sites.

14 starts were needed for 7 finished runs; the others crashed, were kicked or stopped answering, as in earlier sessions.

### Found on the way

`binarize` cannot open `dz\structures\industrial\misc\misc_concretepipe.p3d` (4 pipes placed). The check of its log stops
the `bg-st11` build because of it; `bg-st10` passed only because the line was garbled by other output. For the game run the
check was patched in a scratch copy. This is not part of the vegetation work and is open.

### The floor follows the stand (a0ee2508 against f863034f)

The Berchtesgaden example at `terrain_size` 2048 with the stage on: 8192 × 8192 ground cells of 1 m, 268,435,456 mask
pixels. Release builds, 4 cores, one run each, stopped after the surface layers (no binarize). The plants are the same
(933,159, equal digest of model, place, turn, size and height).

| | before | after |
|---|---|---|
| deciduous floor (cells) | 5,622,724 | 6,167,711 |
| conifer floor (cells) | 22,494,406 | 21,949,419 |
| mask pixels merged, all classes | 7,816,307 (2.91 %) | 12,270,687 (4.57 %) |
| merged: grass | 1,701,751 | 2,768,473 |
| merged: rock | 1,710,510 | 2,143,974 |
| merged: deciduous floor | 491,807 | 1,253,906 |
| merged: conifer floor | 460,146 | 774,739 |
| merged: settlement | 1,236,815 | 1,473,633 |
| merged: soil | 669,331 | 1,072,236 |
| merged: meadow | 869,800 | 1,007,939 |
| merged: scrub | 352,352 | 439,184 |
| merged: water bed | 284,158 | 296,966 |
| merged: tarmac, farmland, orchard, snow | 39,637 | 39,637 |
| painting the floor (best of 3) | 6.9 s, one thread | 5.2 s, rayon |
| ground step (forest outline to planting, without the extra timing runs) | about 10 s | about 9 s |

More tiles now hold both floors beside their other ground classes, so more pixels lose their slot and are drawn with
another class: 1.7 points more of the map, the deciduous floor two and a half times as often as before. Not looked at
in the game.

### Open for the maintainer

1. Should the forest floor follow the stand (needles under spruce) instead of the band? Decided (maintainer
   2026-12-22): it follows the stand (design 9.9); implemented, not yet judged in the game.
2. Cold and dry forests lost their lower density: they close like temperate ones now. Decided (maintainer
   2026-12-22): thinner again, with factors 0.8 (cold) and 0.48 (dry) on the density; not yet judged in the game.
3. A tree's place now depends on tiles up to three away, so a changed road or building moves more trees around it and more
   tree edits lose their tree.
4. The oak stands (see above), before the stage is switched on.
