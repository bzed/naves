# Plant models

Our own plant models for DayZ and the scripts that make them. The files in `*/built/` are what Náves ships; they are
committed, so `naves build` needs none of the tools below.

**Licence:** everything in this folder is [CC0-1.0](../LICENSES/CC0-1.0.txt), scripts included. Use it, change it and
ship it in your own mod without conditions. No model, texture or script comes from a game file or a photo.

The light and wind numbers in the materials (`*.rvmat`) are our own: we tried them in the game and chose them by the look
beside its plants and by the movement of the shoots in the wind. These are as in the game's spruce bush:

- the second number of `treeColorization`, because -12 instead of -25 made the bush lighter;
- the fourth numbers of `forcedDiffuse` (rounded) and `emmisive` (the same), which changed next to nothing;
- `forcedDiffuse`, `emmisive` and `specularPower` in `trunk.rvmat`: they are "off" there, with values that many materials have.

`ambient` differs from the game's only a little, because a higher one makes the bush too light.

Two more things refer to the game: the neutral grey of the two collision materials has the numbers of the game's files; and the
materials name three of the game's files by their path: the texture `dz\plants\tree\data\t_piceaabies_lod1_dxt5.paa` and the
surfaces `coniferFoliage.bisurf` and `wood.bisurf` in `dz\data\data\penetration\`.

## What is where

| Path | Content |
|---|---|
| `build.sh` | builds one plant, from the scripts to `built/` |
| `config.cpp` | the addon `Naves_Plants`; its prefix in the game is `naves\plants` |
| `plantkit/` | Python for all plants: stems, cards, collision hulls, the JSON for dayzmake |
| `test_build.py`, `*/test_*.py` | tests; they need no Blender, no dayzmake and no game |
| `pinus_mugo/` | mountain pine: scripts, materials, and `REFERENCES.md` with the photos and size sources |

## Building

```sh
make models                        # pinus_mugo, with limits on memory and processor time
models/build.sh pinus_mugo         # the same without limits
models/build.sh /path/to/plant     # a plant folder somewhere else (a path has a "/")
models/build.sh pinus_mugo --keep  # keeps the scratch folder and prints it
```

The build runs only by hand, never in CI: a render differs between versions of Blender. It starts `binarize.exe` with
Proton. `source/` and `built/` change only when every step passed. Commit both.

You need:

- **dayzmake** 3.4.1 or newer; the build stops for an older one. `built/` was made with 3.4.1.
- **Blender** 5.2 for a plant with a `textures.py`, with numpy and PIL in its Python (Debian's Blender uses the system's)
- **Python 3** with numpy, PIL and scipy (Debian: `python3-numpy`, `python3-pil`, `python3-scipy`)
- **DayZ Tools** and **Proton** from Steam. `STEAM_ROOT`, `DAYZ_TOOLS` and `PROTON` name them if they are not in the usual
  places.

If a build is killed while it replaces the results, it leaves `<plant>/.new-models.*`, and the next build stops and names
it. Move what is in its `old/` back to the plant folder, in place of what is there, and delete the folder.

The scratch folder is made in `/var/tmp`, or in `NAVES_MODELS_TMP`.

## The two bushes of *Pinus mugo*

| | `b_pinusmugo_flat` | `b_pinusmugo_full` |
|---|---|---|
| Form | creeps over the ground, only the ends turn up | several stems from one base, dense crown |
| Height x width | 1.0 x 3.0 m | 2.5 x 3.5 m |

- **The numbers** of both stand at the top of `pinus_mugo/bush.py`: size, outline, stems, cards, cones and the seed.
- **`OWN_NORMAL_SHARE`** there says how much of its own direction a card has in its vertex normals; the rest points away from
  the middle of the crown. The game hides a card where its normals stand nearly across the view. It is tuned in the game.
- **Two sheets:** `pinusmugo_ca` has the six single shoots and the cones, `pinusmugo_branch_ca` seven branchlets (`BRANCHES` in
  `textures.py`: a leader and shoots that turn up, their tips apart), made of the same needles, twigs and buds. A level has room for
  some 120 crosses of cards; behind them stand dark **thickets**, and **mats** close the crown for a view from above:
  small ones below the tips, large ones low inside. A test limits how much ground shows from above and from a slope.
- **No card lies flat** in the near levels: a lying card is a dark line from the side and shades what is below it with a
  straight edge. The far level has the picture from above as a roof over the two upright ones, for the view from a slope.
  Its normals point straight up, so the game leaves it out at eye level.
- **The light** of the far level must be that of the near ones. `far.rvmat` has the light numbers of `leaves.rvmat` but for
  two, `forcedDiffuse` and the third of `treeColorization`; its comments say why. `FAR_MEAN` in `textures.py` is the brightness
  of its pictures. After a change of any of these, look at both levels in the game at the distance where they change (about
  145 m for the flat bush, 195 m for the full one), at noon and at dusk, with the sun in front and behind.
- **The far pictures** `pinusmugo_*_far_ca` are level 0 as `bush.py` makes it, rendered by `textures.py`. Change the bush, and they
  change with the next build.
- **Wood:** `branching` in `plantkit/grow.py` leads twigs from the stems to the foot of every branchlet, first to the farthest;
  the others leave these, so there are limbs that fork. Level 0 draws them as ridges without a side towards the stem (closed
  around where they carry four branchlets or more), level 1 as bands, level 2 not at all.
- **Single cones:** `_cone` in `textures.py` models each kind of cone as a mesh. The solid cones of level 0 are only 10 faces with
  its picture.
- `dayzmake model check -v` has no errors and no warnings for them. These notes stay: a card and its back enclose no volume, so
  rounding can make such a pair "inside out" (if it is so for all pairs of a level, it is a warning);
  `autocenter` is not set because the box is centred on the stem already; and `pos center` is a point of items, which the game's
  bushes do not have.

## A plant folder

The name of the folder is part of the path in the game: `naves\plants\<folder>\<file>`. Folder and files have names of
`a-z`, `0-9` and `_`.

| File | |
|---|---|
| `bush.py` | Called as `python3 bush.py --pictures DIR --out DIR`, with `plantkit` ready to import. Writes one `<model>.json` for each model into `--out`, as `plantkit.mlod.to_json` gives it. `--pictures` holds the pictures and `sheet.json`. |
| `textures.py` | Optional. Blender runs it with `-- --out DIR`. Writes **all** pictures as `<name>.png`, those of the far level too, and `sheet.json` if `bush.py` needs one. |
| `*.png`, `sheet.json` | The pictures of a plant without `textures.py`. |
| `*.rvmat` | The materials. |
| `source/` | Result: the editable models (MLOD). |
| `built/` | Result: the shipped models (ODOL), textures and materials, and `SOURCES.sha256`. |

- The same input has to give the same files, so scripts use fixed seeds.
- Models name textures and materials by their path in the game, for example `naves\plants\pinus_mugo\leaves.rvmat`.
- Collision parts in Fire Geometry use materials of the plant with a `surfaceInfo`, as `pinus_mugo/foliage.rvmat` and
  `wood.rvmat`, never a `.rvmat` of the game: `binarize.exe` copies the material into the model, and the
  surface of a file that it does not find is lost ([dayzmake#185](https://github.com/bzed/dayzmake/issues/185); from 3.4.0 on
  dayzmake gives it the game's file, but our own need no game install). The build stops if a model names a `.rvmat` outside
  `naves\plants\` or if a surface of ours is missing.
- Pictures that end in `_ca` or `_mca` become DXT5 textures with alpha, all others DXT1 without. The sides are powers of two.
  `dayzmake img2paa` writes the colour and alpha tags that the textures of the game have.
- `built/SOURCES.sha256` has the checksums of all that `built/` was made from: `source/`, the materials, the scripts, and
  those of plantkit for a plant beside it (not the tests). Check it in the plant folder with
  `sha256sum -c built/SOURCES.sha256`. `test_build.py` does so too: after a change to a script, also to a comment, build again.
- `test_pinus_mugo.py` measures the crown with a small mask of the branch picture. When a test says that the picture changed,
  `opaque_mask.py` prints the new mask.
