<!--
SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>

SPDX-License-Identifier: AGPL-3.0-or-later
-->

# Vegetation spike: the object budget and the plant models

Task 0 of the vegetation plan (spec `docs/superpowers/specs/2026-11-28-ground-and-vegetation-design.md`, 5.6 and 9).
A throw-away patch (removed again, not in the repository) appended N trees to the world of the Berchtesgaden example
(`terrain_size` 2048, map 8192 m) and the project was built with the release build of `naves`. **Status of the
gate: open.** The offline figures are in; the game was used for one run at 250 000 trees (frame rate, how a tree
stands, scale), and then the game client was withdrawn for this task. Items marked *pending: needs the game client*
are to be done later.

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
about 80 bytes in the PBO; the build time grows by about 0.15 s per 1000 trees and memory by about 1.8 GB per
million. **The build is not what limits the tree count**; one million trees add under three minutes and 2 GB.

## In the game (one run, 250 000 trees)

`tools/ingame-check/` with its camera mod patched (in a scratch copy) to log `GetFPSStats` every 2 s; three fixed
views in dense forest (60 m cell with 36 trees, about 100 per hectare), an eye-level and an overhead shot each,
default settings, a 3840 x 2160 window (the size in the player's `DayZ.cfg`), noon, clear weather.

- **Frame rate at 250 000 trees: about 60 fps average at all three views** (averages of 64 frames 57 to 61.6;
  minima in single samples 22 to 58 while the view loaded, mostly above 35). The values sit at 60 and hardly move:
  the game is limited to 60 fps here (v-sync), so the run shows that **250 000 trees do not take the frame rate
  below the limit**, not how far above it the game could go. The limit has to be lifted (or a heavier view used) to
  see the headroom. Not measured: 500 000 and 1 000 000 trees, and the Livonia forest at the same views
  (*pending: needs the game client*).
- **How a tree stands: on its origin, which is the foot of the trunk.** With the height set to the ground height,
  the trunks meet the ground in the eye-level shots, on slopes too; none is sunk or floats by half its height
  (a model's bounding box is about 29 m for `t_PiceaAbies_3f`, so a bounding-box-centre origin would have shown
  as 14 m). So **no height offset is needed for trees** at the origin. The rule "terrain height at the trunk, sunk
  by slope x 0.3 m" can be judged only against the real foot of a trunk on a slope: not looked at in detail
  (*pending: needs the game client*).
- **Scale 0.9 to 1.1** (used on all trees) looks right: no visible stretching, trunks stay in proportion.
- **The ODOL bounding box is symmetric around the model's centre** (`bbox` of `t_PiceaAbies_3f` is +-14.6 m in y):
  it gives sizes, not where the origin is. The geometry LOD's vertices are in the same centred coordinates and so
  do not show the origin either. Use the bounding box for spacing (crown radius = half the x/z extent), not for the
  height offset.
- **Does the in-game map (M) draw forest for these trees: pending: needs the game client.** What the models say:
  their geometry LOD has the property `map = tree` (bushes `map = bush`), which is what the engine uses to draw tree
  symbols on the map from the objects; whether that also colours a forest area on the map is the open question.
- **Other things seen:** the surface under some trees was bare rock or scree (the spike used the class grid, not the
  slope rule); that is what the slope rule of 5.3 is for.
- **Navmesh time: pending: needs the game client** (`DayZDiag`). The one run at 250 000 trees finished and took 953 s
  for 26 569 tiles (26 555 tiles, 14 empty, mesh 65.8 MB). The road-only world was not run, so it is not known how much the trees add;
  500 000 and 1 000 000 were not run.

## Gate

At 250 000 trees (a third of the design's density on this map) the game holds its 60 fps limit in dense forest and
the build and world size are unproblematic; at one million trees the build and binarize are fine (915 s, 6.6 GB,
103 MB). **Playability at 500 000 and 1 000 000 is unmeasured, so the gate cannot be closed**: the frame rate at
the design's density (about 750 000 trees here) has to be measured in the game (see *pending* above) before densities
are fixed. Nothing so far says 250 000 is not playable.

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
- **Origin** is the foot of the trunk (see the game run above), so the height offset for trees is zero. **This holds
  only when the plant models are on binarize's P: drive.** The binarized bounding box is centred (+-14.6 m), yet trees
  placed at ground height stood on their trunk foot: `binarize.exe` read the models and wrote the right position
  into the world. In the spike the patch unpacked `plants.pbo` into the P: drive for that; today only
  `catalog_read::unpack_roads` (road archive) and `unpack_used` (Sakhal bridges) unpack models for binarize, and
  nothing unpacks a plant archive. The build must unpack every plant archive a world uses (`plants`, and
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

0. The build unpacks the plant archives the world uses onto binarize's P: drive; the zero tree offset depends on it
   (see *Origin* above). Test a build without them to learn what binarize does.
1. In the game: the frame rate at 500 000 and 1 000 000 trees and a Livonia
   forest at the same views, with the fps limit lifted; the map (M) check; the foot of a trunk on a steep slope;
   the navmesh time of the road-only world and at 500 000 and 1 000 000 trees.
2. Then close the gate: choose the default density.
