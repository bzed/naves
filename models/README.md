# Plant models

Our own plant models for DayZ and the scripts that make them. The files in `*/built/` are what Náves ships; they are
committed, so `naves build` needs none of the tools below.

**Licence:** everything in this folder is [CC0-1.0](../LICENSES/CC0-1.0.txt), scripts included. Use it, change it and
ship it in your own mod without conditions. No model, texture or script comes from a game file or a photo. Two things
refer to the game: the light and wind numbers in the materials (`*.rvmat`) are those of its spruce bush, rounded, and the
neutral grey of the two collision materials has the numbers of the game's files; and the materials name three of the
game's files by their path: the texture `dz\plants\tree\data\t_piceaabies_lod1_dxt5.paa` and the surfaces
`coniferFoliage.bisurf` and `wood.bisurf` in `dz\data\data\penetration\`.

## What is where

| Path | Content |
|---|---|
| `build.sh` | builds one plant, from the scripts to `built/` |
| `config.cpp` | the addon `Naves_Plants`; its prefix in the game is `naves\plants` |
| `plantkit/` | Python for all plants: stems, cards, collision hulls, the JSON for dayzmake, the tags of textures |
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

- **dayzmake** with `model import`, `model edit` and `model check`. Version 3.3.1 does not have them yet; the build
  stops and says so.
- **Blender** 5.2 for a plant with a `textures.py`, with numpy and PIL in its Python (Debian's Blender uses the system's)
- **Python 3** with numpy, PIL and scipy (Debian: `python3-numpy`, `python3-pil`, `python3-scipy`)
- **DayZ Tools** and **Proton** from Steam. `STEAM_ROOT`, `DAYZ_TOOLS` and `PROTON` name them if they are not in the usual
  places.

If a build is killed while it replaces the results, it leaves `<plant>/.new-models.*`, and the next build stops and names
it. Move what is in its `old/` back to the plant folder, in place of what is there, and delete the folder.

The scratch folder is made in `/var/tmp`, or in `NAVES_MODELS_TMP`.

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
  `wood.rvmat`, never a `.rvmat` of the game: `binarize.exe` copies the material into the model, and dayzmake gives it only
  the files of the addon, so the surface of a game material is lost without a message
  ([dayzmake#185](https://github.com/bzed/dayzmake/issues/185)). The build stops if a model names a `.rvmat` outside
  `naves\plants\` or if a surface of ours is missing.
- Pictures that end in `_ca` or `_mca` become DXT5 textures with alpha, all others DXT1 without. The sides are powers of two.
  `plantkit/paa.py` adds the colour and alpha tags, because `dayzmake img2paa` writes none
  ([dayzmake#184](https://github.com/bzed/dayzmake/issues/184)).
- `built/SOURCES.sha256` has the checksums of `source/` and the materials that `built/` was made from. Check it in the plant
  folder with `sha256sum -c built/SOURCES.sha256`.
