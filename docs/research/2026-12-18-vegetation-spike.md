<!--
SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>

SPDX-License-Identifier: AGPL-3.0-or-later
-->

# Vegetation spike: the object budget and the plant models

Task 0 of the vegetation plan (spec `docs/superpowers/specs/2026-11-28-ground-and-vegetation-design.md`, 5.6 and 9).
A throw-away patch (removed again, not in the repository) appended N trees to the world of the Berchtesgaden example
(`terrain_size` 2048, map 8192 m) and the project was built with the release build of `naves`. **Gate: passed.**
250 000, 500 000 and 1 000 000 trees are all playable on the measured views (frame rates below, with the 60 fps limit
lifted); the build, the world file and the navmesh are no obstacle either. What the measurement does not cover is
listed at the end of the *Gate* section.


## What was measured

- N trees at uniform random places (fixed seed) on cells of class `ForestConifer` or `ForestDeciduous` of the final
  surface grid; five models by equal chance: `t_PiceaAbies_3f`, `t_PiceaAbies_2f`, `t_FagusSylvatica_2f`,
  `t_LarixDecidua_2f` (all `DZ\plants\tree\`) and `b_corylusAvellana_2s` (`DZ\plants\bush\`); upright, random yaw,
  scale 0.9 to 1.1; height = the game's terrain height at the place (`sample_game`), nothing sunk. The binarize step
  needs the plant models on its P: drive; the patch unpacked `plants.pbo` next to the road archive for it.
- Machine: 24 threads, build under `nice -n 19 ionice -c 3` and a systemd scope with `CPUQuota=400%`,
  `MemoryMax=24G`. Peak memory is the peak of that cgroup (the build and its `binarize.exe` under Proton together),
  sampled once a second. The forest cells cover 45 % of the map (one place in 2.2 is forest), so 250 000 trees are
  about 83 per hectare of forest, 500 000 about 165 and 1 000 000 about 330; the design's 250 per hectare is therefore
  **about 750 000 trees** on this map.

| Trees | Build wall time | Peak memory | World file (source `.wrp`) | Binarized `.wrp` | Mod PBO | Binarize |
|---:|---:|---:|---:|---:|---:|---:|
| 0 (roads only) | 735 s | 4.8 GB | 19.2 MB | 23.2 MB | 235.7 MB | not logged |
| 250 000 | 771 s | 4.5 GB | 42.3 MB | 43.4 MB | 255.9 MB | 65 s |
| 500 000 | 865 s | 5.0 GB | 65.3 MB | 63.4 MB | 275.9 MB | 92 s |
| 1 000 000 | 915 s | 6.6 GB | 111.5 MB | 103.4 MB | 315.9 MB | 130 s |

(Binarize time = from the end of writing the source `.wrp` to the end of the binarized one, from file times;
it includes the Proton start. Peak memory at 0 trees is higher than at 250 000 because of other work on the machine,
the figures are good to about a gigabyte.) Reading: each tree costs about 90 bytes in the world file and
about 80 bytes in the PBO; the build time grows by about 0.18 s per 1000 trees (735 s to 915 s) and memory by about 1.8 GB per
million. **The build is not what limits the tree count**; one million trees add about three minutes and 2 GB.


## In the game

`tools/ingame-check/` with its camera mod patched (in a scratch copy, outside the repository) to log
`GetFPSStats` (the average of the last 64 frames) every 2 s; the same six views at every tree count: three in dense
forest (a dense 60 m cell holds 36 trees at 250 000: about 100 per hectare there, against 83 per hectare of forest on average) and three on a steep slope, an eye-level
and an overhead shot each (the eye-level shot holds 9 s, the overhead one 4 s), default graphics settings, a
3840 x 2160 window (the size in the player's `DayZ.cfg`), noon, clear weather, a test server of its own, no other
players.

**The fps limit was lifted without touching any setting of the client.** The 60 fps seen in the first run came
from the compositor, not the game: the headless sway output was a 60 Hz output and the game's v-sync followed it. A
copy of `dayz-client-headless.sh` with the output made `3840x2160@240Hz` (`output HEADLESS-1 mode --custom ...`)
lifted it; the game then ran at 100 to 240 fps. Nothing in `Documents/DayZ`, the profile or `DayZ.cfg` was changed
(`ingame-check` compares them before and after every run).

**Frame rate (median of the 64-frame averages, skipping the first, still loading, sample), forest views 1 to 3.**
Berchtesgaden has the models of the table above on all forest cells; Livonia is the vanilla Livonia (server and client,
no mod) at three of its densest places (found by scanning a 5 x 4 grid for the most objects within 40 m: 218, 172 and
154 objects, about 430 per hectare; 2500/3000, 4500/5500 and 8500/10500).

| | View 1 eye / top | View 2 eye / top | View 3 eye / top | Worst single sample |
|---|---:|---:|---:|---:|
| 250 000 trees | 237 / 232 fps | 176 / 209 | 237 / 234 | 53 fps |
| 500 000 trees | 211 / 209 | 146 / 190 | 236 / 206 | 23 |
| 1 000 000 trees | 159 / 168 | 100 / 130 | 177 / 134 | 37 |
| Livonia forest (vanilla) | 86 / 110 | 108 / 209 | 93 / 116 | 14 |

The frame rate falls by about a third from 250 000 to 1 000 000 trees (eye-level 237 to 159 fps at view 1, 176 to
100 at view 2) and stays above the Livonia forest's on average at every count (eye-level mean 96 fps in Livonia; 217, 198 and 145 fps
at 250 000, 500 000 and 1 000 000 trees; only view 2 at 1 000 000 trees, 100 fps, is a little below the Livonia
view 2, 108 fps), also at 1 000 000 trees (about 330 trees per hectare of forest).

The Livonia views are **not the same places** as the Berchtesgaden ones, and Livonia's density counts all objects within
40 m (trees, bushes, other objects), not trees only. The three slope views gave 80 to 235 fps at 250 000, 142 to 229 at 500 000 and 118 to 197 at
1 000 000 trees (one single view, 4299/1225 at 250 000 trees, averaged 80 fps with a minimum of 19 while its
surroundings loaded). **The views are static and the world is empty** (no players, zombies, animals, vehicles or loot):
they measure what the trees cost the renderer, not a game in play. There is no tree-free control at these views
(the road-only world was not photographed).

**Does the in-game map (M) draw forest for these trees? Trees yes, forest area no.** Checked at 250 000 trees only. The map was opened from a script at
two places and three scales (`MapMenu`, `MapWidget.SetMapPos/SetScale`). Every tree is drawn as a small green circle
(bushes as dots), from the `map = tree` / `map = bush` property of the models; at the scale of a few km the circles
give a speckled green area, at street scale single trees. **The green filled forest area of the official map
is not drawn**: Livonia's map shows its forest as a flat green fill (with the single trees drawn only in the clearings
and at the edges), and a Náves world has no such area. So a forest on a Náves map is readable from the circles but
looks nothing like the official maps. **The source of Livonia's forest fill is unknown**: either a density threshold
(Livonia's places had about 430 objects per hectare against our 83 per hectare of forest at 250 000 trees and 330 at
1 000 000; the map was not checked at 1 000 000) or separate world/map data. Not investigated.

**Correction (2026-12-24).** The paragraph below concluded that a tree written at ground height stands on the foot
of its trunk. That is wrong: the position in a world file is the bounding centre of the model, so such a tree is sunk
by `scale * centre.y` (9.7 m for `t_PiceaAbies_2f`), which ground cover hid in the eye-level shots. See
`docs/formats/binarize-world.md`, "Where a world file puts a model".

**How a tree stands: on its origin, the foot of the trunk.** With the height set to the ground height the trunks meet
the ground in the eye-level shots, on slopes too; none is sunk or floats by half its height (a model's bounding box
is about 29 m for `t_PiceaAbies_3f`, so a bounding-box-centre origin would have shown as 14 m). So **no large height
offset is needed**. The fine rule "terrain height at the trunk, sunk by slope x 0.3 m" could not be judged: at
three steep sites (slope 0.56, 0.62 and 0.68, 29 to 34 degrees) two identical spruces stood side by side, one at
the ground height and one sunk by slope x 0.3 m (0.17 to 0.20 m), and in the eye-level shots the foot of both trunks
is hidden by ground cover (ferns, bushes); no gap under the trunk, no root exposed and no difference between the two
could be seen. A 0.2 m difference is below what these shots show; it takes a camera at ground level or ground-cover
free terrain (a rock slope) to see it. Treat the rule as not contradicted and not confirmed.

- **Scale 0.9 to 1.1** (used on all trees) looks right: no visible stretching, trunks stay in proportion.
- **The ODOL bounding box is symmetric around the model's centre** (`bbox` of `t_PiceaAbies_3f` is +-14.6 m in y):
  it gives sizes, not where the origin is. The geometry LOD's vertices are in the same centred coordinates and so
  do not show the origin either. Use the bounding box for spacing (crown radius = half the x/z extent), not for the
  height offset.
- **Other things seen:** the surface under some trees was bare rock or scree (the spike used the class grid, not the
  slope rule); that is what the slope rule of 5.3 is for.
- **Navmesh** (`naves navmesh`, `DayZDiag`, 26 569 tiles, run in a headless session of its own):

| Trees | Time | Tiles built (empty) | Mesh |
|---:|---:|---:|---:|
| 0 (roads only) | 1221 s | 26 557 (12) | not recorded |
| 250 000 | 953 s | 26 555 (14) | 65.8 MB |
| 500 000 | 971 s | 26 555 (14) | not recorded |
| 1 000 000 | 991 s | 26 555 (14) | not recorded |

  The trees have no measurable navmesh cost (one run per count; the road-only run was the slowest, it may have shared the machine with other
  work, not checked; all four are 16 to 20 minutes). Why the road-only mesh has 2 empty tiles fewer than the runs
  with trees was not looked into.

## Gate

**250 000, 500 000 and 1 000 000 trees ran well on the measured views.** Forest-view medians were at least 100 fps at
4K at every count (one slope view, 4299/1225 at 250 000 trees, averaged 80 fps), with single forest-view samples down to 23 fps
(19 in the slope view while it loaded; Livonia 14). On average they were above three dense Livonia places (not the same places; Livonia counted as all
objects, about 430 per hectare); 1 000 000 trees at view 2 (100 fps) were slightly below Livonia's view 2 (108 fps).
The build (915 s, 6.6 GB at one million), the world file (111 MB), binarize (under 2.5 minutes) and navmesh (16 to
20 minutes) are not limited by the number of trees. The design's 250 trees per hectare (about 750 000 on this map)
lies between the two largest tested counts.

What is not covered, and has to be watched when the density is fixed:
1. Static views with an empty world: players, zombies, vehicles and loot cost frames and server CPU on top.
2. The server was not measured (its frame rate with a million static objects, memory, load time; it loaded and ran at
   every count).
3. One GPU at 4K only; a weaker CPU (the object cost is largely CPU and draw-call bound) and the 1080p default of
   most players were not tried.
4. The Livonia comparison: other places, and its density counts all objects.
5. No tree-free control at the same views.
6. The minima: one slope view at 80 fps and forest-view samples down to 23 fps (19 in the slope view while it loaded; Livonia 14).
7. One run per count (n = 1; the first 250 000 run died at load and was repeated).
8. Five models of one equal mix, not the final one, placed on the class grid, not on the forest outline of the plan.

1 000 000 trees ran well under these conditions; the default density stays a Task 14 decision within the caveats above.

## The plant models (facts, read from the install's archives)

All paths are in the game's `DZ\plants*` archives. No game files are in the repository.

| Archive (install) | Prefix | CfgPatches | Files |
|---|---|---|---|
| `addons/plants.pbo` | `DZ\plants` | `DZ_Plants` | 1623 (143 in `tree`, 12 in `bush`, `clutter`) |
| `addons/plants_bliss.pbo` | `DZ\plants_bliss` | `DZ_Plants_Bliss` | 876 (`Tree`, `Bush`, `Clutter`, `building` = ivy) |
| `sakhal/addons/plants_sakhal.pbo` | `DZ\plants_sakhal` | `DZ_Plants_Sakhal` | 564 (`winter`, `frozen`, `dark`, `latefall`, `clutter`) |
| `nasdara/addons/plants_nasdara.pbo` | `DZ\plants_takistan` | `DZ_Plants_Nasdara` | 433 (`Tree`, `Bush`, `Clutter`) |

All four require `DZ_Data`. The prefix of the Nasdara archive is `DZ\plants_takistan`, not `plants_nasdara`: a model
path must use the prefix. The Bliss models are the `_summer` copies of the base ones (`t_FagusSylvatica_2f_summer`),
Sakhal's are the `_winter`, `_frozen`, `_dark`, `_latefall` ones, Nasdara has its own species (olive, Aleppo pine,
`PhoenixRupicola`, oleander, cycas, ficus, prickly pear) and two `_spring` ash models.

**Names.** `t_` tree, `b_` bush, `d_` dead wood (`_fallen`, `_stump`), `p_` plant (Nasdara `p_ViciaSativa`),
`c_` clutter (ground cover). The species is the Latin name (`PiceaAbies` spruce, `FagusSylvatica` beech,
`LarixDecidua` larch, `PinusSylvestris` pine, `BetulaPendula` birch, `quercusRobur` oak, `salixAlba` willow, ...).
Measured on the models' bounding boxes (half extents; height = twice the y half extent):

| Model | Height | Crown radius | Note |
|---|---:|---:|---|
| `t_PiceaAbies_1f` | 8.8 m | 2.0 m | class `treesoft` |
| `t_PiceaAbies_2f` | 24.0 m | 3.2 m | |
| `t_PiceaAbies_2fb` | 24.1 m | 3.1 m | |
| `t_PiceaAbies_3f` | 29.2 m | 4.1 m | |
| `t_PiceaAbies_2s` | 17.7 m | 4.2 m | |
| `t_PiceaAbies_2sb` | 18.1 m | 3.7 m | `treesoft` |
| `t_PiceaAbies_3s` | 29.2 m | 7.3 m | |
| `t_FagusSylvatica_2f` / `_2s` | 26.6 / 17.4 m | 6.2 / 5.8 m | |
| `t_FagusSylvatica_3f` / `_3s` | 28.9 / 26.5 m | 6.2 / 10.0 m | |
| `t_LarixDecidua_2f` / `_2s` | 23.3 / 19.7 m | 5.4 / 5.1 m | |
| `b_corylusAvellana_2s` | 6.4 m | 5.7 m | `map = bush` |

- **The digit** is a size class, 1 small (4 to 9 m), 2 middle (17 to 26 m), 3 large (26 to 30 m): heights grow
  with it in every species looked at.
- **`f` and `s`**: `f` is a forest tree (narrow crown for its height: spruce 2f 24 m high, 3.2 m crown; fewer
  geometry vertices), `s` is a solitary or free-standing tree (broad crown for its height: spruce 2s 17.7 m high,
  4.2 m crown; the beech `3s` crown is 10 m). `b` after it (`fb`, `sb`) is a second variant of the same model: same
  size, a little different crown (`2fb` is 24.1 m against 24.0 m, crown 3.1 against 3.2), sometimes another
  damage class (`2sb` is `treesoft`, `2s` is `treehard`). Other letters: `d` dead (a bare tree, `t_piceaabies_2d`,
  trunk with 1.5 m crown), `w` a low model (`t_BetulaPendula_2w` is 5.8 m high: not a full tree, left alone),
  `_Trail_B/G/R/Y` marker trees along trails, `_xmas` Christmas tree. `fb` of a bush (`b_PiceaAbies_1fb`) is a
  1.2 to 1.5 m spruce seedling.
- **Origin** (corrected 2026-12-24): the origin of the author is the foot of the trunk, but a world file positions the
  bounding centre (`docs/formats/binarize-world.md`), so a plant written at ground height is sunk by
  `scale * centre.y`. `binarize.exe` does not move the position. The plant models still have to be on binarize's
  P: drive; the spike's patch unpacked `plants.pbo` for that, and the build does it since (`unpack_plants`). The build must unpack every plant archive a world uses (`plants`, and
  `plants_bliss`, `plants_sakhal`, `plants_takistan` by the models the world names), as it does for roads, and fail
  with the archive's name if one is missing. **What happens without the models on the P: drive was not tested**
  (the spike never built without them), so it is not known whether binarize fails, warns or writes a wrong offset.
- **Damage class** from the geometry LOD (`class`): `treehard` (can be cut with an axe), `treesoft`,
  `bushhard`, `bushsoft`; the `CfgNonAIVehicles` classes `TreeHard_<model>` and `BushSoft_<model>` give what cutting
  yields.
- **Hedge: no hedge model in `DZ\plants*`.** The shrubs usable as hedge plants are the `b_` models (hazel
  `b_corylusAvellana_1f`/`2s`, blackthorn `b_prunusSpinosa_1s`/`2s`, dog rose `b_rosaCanina_1s`/`2s`, hawthorn
  `b_crataegusLaevigata_1s`/`2s`, elder `b_sambucusNigra_1s`/`2s`, dwarf birch `b_betulaHumilis_1s`) and in Bliss the
  `_summer` ones (`b_prunusSpinosa`, `b_rosaCanina`, `b_sambucusNigra`, `b_corylusHeterophylla`,
  `b_caraganaArborescens`). A hedge is placed from these every 1.5 m, as the design says. Bliss' `building\ivy_*`
  models are ivy for walls.
- **Vineyard candidate:** `DZ\structures_bliss\walls\Wall_FenVineyard.p3d` (archive `structures_walls_bliss.pbo`, with
  the `vineyardfence_*` materials): a vineyard post-and-wire fence, no vine plant. No grape vine model exists in the
  plant archives; vineyard rows would be this fence plus low bushes.

## What is left

0. The build unpacks the plant archives the world uses onto binarize's P: drive. It does not yet add the centre to
   the height of a plant (see *Origin* above). Test a build without them to learn what binarize does.
1. The foot of a trunk on a steep rock slope (no ground cover), and the same views with a tree-free world, if the
   cost of the trees alone is needed.
2. Where Livonia's forest fill on the map comes from (a density threshold of the map's object drawing, or separate
   world/map data); check the map at 1 000 000 trees too. Owner: maintainer / a later task; blocks no vegetation task.
