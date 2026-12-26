<!--
SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>

SPDX-License-Identifier: AGPL-3.0-or-later
-->

# Náves: own plant models, starting with *Pinus mugo*

Date: 2026-12-24. Status: approved by the maintainer on 2026-12-24. Extends `2026-11-28-ground-and-vegetation-design.md` sections 9.5 to 9.9;
where this document and that one disagree about the dwarf-pine belt, this one wins. Figures of game models are from the
local DayZ 1.30 install, read with `dayzmake`.

## 1. Intent

The game has no *Pinus mugo* (*Latsche*, dwarf mountain pine). In the Alps it covers most of the ground between the
forest and the bare rock. Náves plants stand-ins there: about 35 % small Scots pines sunk into the ground and 65 %
spruce bushes, enlarged 1.4 to 1.8 times in thickets. In the game they read as single dark clumps, not as a mat.

This design adds two *Pinus mugo* models of our own, and the **model library** they live in, so that later plants need
only a new model and not new machinery.

Maintainer's decisions (2026-12-24):

- Náves gets its own model library; *Pinus mugo* is the first plant in it.
- **Two models**: "one rather low, flat version for the higher regions and a full grown one".
- The models are built in Blender by script, needles, bark and **cones** included.
- dayzmake makes the `.p3d` files, not py3d-dayz; what it lacks is added to dayzmake.
- The models are **CC0**, so that map makers can ship them without conditions.
- The reference photos of section 5.1 are approved.

## 2. What exists today

- **Choice of plants.** `vegetation-tags.toml` has one line for each model (species, kind, size, climate, ...).
  `belt_plant` in `vegetation/fills/choose.rs` picks the plants of the belt, `ProfileData::small_pine_share`
  (0.35, alpine) is the share of the pines, `THICKET_SCALE` enlarges the plants of a thicket.
- **Catalogue.** `tree_catalog` reads the four plant archives of the server install; the size of a model sets the
  crown radius. `fills_with_game_models` removes every `[[fill]]` model that these archives lack.
- **Build.** The models a world uses are unpacked to the `P:` folder of the staging area, because `binarize.exe` reads
  the model to place an object. `pack_mod` writes one archive, `addons/naves_<world>.pbo`, and signs it with the key
  of the project. The world's `requiredAddons` come from `plant_archives_of`.
- **Lean.** A bush leans by a small random angle (`bush_tilt`). No plant follows the slope of the ground.
- **The vegetation stage is off** (`VEGETATION_ENABLED = false`) until railways and water are done. (State of 2026-12-24; it is on since 2026-12-25.)
- **dayzmake** reads and writes MLOD models. Its MLOD toolkit is being built now: JSON import, conversion from
  Blender axes, mass and memory points, and `model check`. Issue dayzmake#181 asks for a check that collision parts
  are convex.
- **The branch `model-catalog`** (the model browser of the GUI, dayzmake-core 0.7.1) is not merged yet. It reads the
  archives of the game and of chosen mods, and is separate from `tree_catalog`.
- **Spacing in the belt** is a fixed number, not the crown: about 1.1 m in patches and 1.2 m in thickets. The crown radius
  spaces only the forest and tree groups.

## 3. Goals, non-goals, anti-goals

**Goals**

- From a distance the belt reads as closed, dark green mats with open ground between them. Close up a plant is
  recognisable as a *Latsche*: many curved stems, upright brush-like shoots, cones.
- The two models change over with height, with no visible line.
- A thicket costs no more frame time than one of today's stand-ins.
- A new plant needs: a script, its built files, a line in the library's list and a line in the tag file.
- `naves build` works on Linux and Windows without Blender and without a download.

**Non-goals**

- Other plants, snow variants, dead wood, *Pinus mugo* below the tree line (bogs, gardens).
- New rules for where the belt grows. The outlines of patches and thickets, their loose edges and the measured cover
  stay as they are.
- Plants that can be cut down. They behave as the game's bushes do.
- Plugging in models of other mods.
- Library plants as ordinary hand-placed objects. They come from fills and tree edits, as game plants do today.
  (Changed 2026-12-25, ruling R12: a library plant can now be placed by hand, listed among the plants, because the
  build ships it. It is not leaned with the slope.)
- Switching the vegetation stage on.

**Anti-goals**

- Any part of a game model, or a photo, in our models or textures. That would end the CC0 licence.
- A mat that floats over a slope, or the same plant visibly repeated side by side.
- Needles that vanish when seen from behind.

## 4. Constraints

- No game data in the repo and no game models in the mod. Naming a game file by its path is allowed; the collision
  materials do that (`dz\data\data\penetration\coniferFoliage.bisurf`, `wood.bisurf`, named by small materials of our own).
- The Náves world mod stays self-contained: players install one mod.
- The same input gives the same output.
- Tests run without the game, Blender or BI tools.
- Every file has a licence entry for `make reuse`. `LICENSES/` gets the CC0 text.
- Automatic decimation of meshes is not used; each level of detail is generated.

## 5. The design

### 5.1 The two models

Both are bushes built by one script from one set of rules, with different numbers. Sizes of the species, from the
Gymnosperm Database and Wikipedia: 1 to 3 m high (rarely 5), long branches that lie on the ground at the base,
needles in pairs of 2.3 to 7.5 cm, cones of 1.8 to 5.5 cm, thin ash-grey to blackish scaly bark.

| | Flat | Full-grown |
|---|---|---|
| File | `b_pinusmugo_flat.p3d` | `b_pinusmugo_full.p3d` |
| Height × width | about 1.0 × 3.0 m | about 2.5 × 3.5 m |
| Stems | 6 to 8, lying on the ground, only the ends turn up | 5 to 7, rising from one base in a curve |
| Crown | closed, slightly domed, uneven edge | dense outside, stems visible below, shoot tips upright |
| Cones | about 8 | about 16 |
| Main reference photos | Pinus mugo Chornohora stones (outline), Latsche02 (stems) | Conifer in Italy (outline), Rax 2017-11-02 (378) (stems) |

All 24 approved photos are on Wikimedia Commons and listed in section 11. They are not copied into the repo and are only
looked at.

**Shoots.** The needles are modelled in Blender: pairs of 4 to 5 cm along a shoot, denser at the tip, a few yellow
or brown old needles near the base. About six different shoots are rendered to one texture sheet (colour with alpha,
normals, and the light masks the material needs). In the model a shoot is a pair of crossed cards. The normals of the cards
point outwards from the crown, so that the bush is shaded as one body, with a part of the card's own direction mixed in
(maintainer, 2026-12-25): the game hides a card where its normals stand nearly across the view, and purely outward normals
thin out the edge of the bush. How large that part is, is tried in the game.

**Cones.** Two kinds, modelled in Blender and rendered to the same sheet: closed violet ones near the tips, open brown
ones further back, about 4 cm long. In the nearest level they are small solid shapes with that texture, about 20
triangles each; in the next one they are part of the shoot cards; further away they are left out. Male flowers are left
out, because they show for only a few weeks.

**Bark.** Our own tiling texture, made in Blender from procedural noise, grey-brown with small scales.

**Below the ground.** The stems go on for 0.3 m below the origin, so that no gap shows on uneven ground.

### 5.2 Levels of detail

| Level | Content | Triangles, at most |
|---|---|---|
| 0 | stems, shoot cards, solid cones | 2,000 |
| 1 | thinner stems, two thirds of the cards but larger, cones on cards | 1,000 |
| 2 | main stems, a third of the cards, larger again | 450 |
| 3 | three crossed pictures of the whole bush, each from both sides | 12 |
| Geometry, Fire Geometry | convex parts: the crown as foliage, one or two stem parts as wood | 60 |
| View Geometry | the crown | 30 |
| Memory | the points that the spruce bush `b_PiceaAbies_1f` has | |

For comparison, the spruce bush has 783 / 470 / 239 / 6 faces and the small Scots pine 3,605 / 2,187 / 1,178 / 3. With 35 %
pines, today's mix has about 1,770 on average in the nearest level. With the numbers of
section 5.6 a thicket has about as many triangles as now where the flat bush grows, and fewer where the full-grown one does. Overlapping transparent cards can cost
more than triangles, so the test bush is also timed as a thicket (stage 1). If it is too slow, the cards get
fewer and larger first, then the limits above go down. The mat stays closed.

For the flat model, the pictures of level 3 include one lying flat, because it is seen from above on slopes.

Properties, `class=bushsoft` among them, shadow settings and mass follow the spruce bush. So a player can push through
slowly and is hidden, and a bullet passes through the crown. Real *Latschen* are nearly impassable, but a belt that
cannot be crossed would close whole mountainsides to players and infected.

### 5.3 Materials

Own `.rvmat` files with the shaders of the game's plants (`TreeAdv` for shoots, `TreeAdvTrunk` for stems), so that wind,
seasonal colour and fading work as they do for the plants beside them. They are written from the public description of
the format. Own textures wherever the texture carries the look of the plant.

### 5.4 The library in the repo

```
models/
  README.md                 how to build a model; licence
  pinus_mugo/
    REFERENCES.md           the photos of section 11 and the size sources
    build.py                Blender script: both models, all textures, fixed seeds
    built/                  what Náves ships: .p3d (binarized), .paa, .rvmat
    source/                 the editable .p3d (MLOD) that the shipped one was made from
  config.cpp                the addon Naves_Plants
```

- Everything in `models/` is CC0, the scripts too.
- `make models` runs Blender, dayzmake (`model import`, `model edit --from-blender`, `model check`) and `binarize.exe`. It is run
  by hand and its results are committed. Neither CI nor `naves build` runs it: a render differs between Blender versions,
  so the committed files are what counts.
- A small Rust module holds the list of the library: path in the game, size, files. The files are compiled into the
  `naves` program. Limit for the whole library in this design: 15 MB.
- The size of a model in that list is checked against the model by a test, not typed by hand and trusted.

### 5.5 The library in a build

- The models have the fixed path `naves\plants\...`, the same in every world. Tag file, project files and edits name them
  like any game model.
- When a world uses at least one of them, the build writes the library's files to `P:` for `binarize`, adds
  `Naves_Plants` to `requiredAddons`, and packs a second archive, `addons/naves_plants.pbo`, signed with the key of the
  project. A world without them gets no second archive.
- The catalogue of plants is the game's four archives plus the library, so `[[fill]]`, the checks, the crown radius and the
  reports know the models without special cases. The model browser of `model-catalog` reads archives, so it gets the library as
  a source of its own once that branch is merged.
- `ATTRIBUTION.txt` needs no entry for CC0. The manual says that the models may be taken and used elsewhere.
- Two Náves worlds loaded at the same time would both bring `naves_plants.pbo`. That is not a supported setup: a server
  runs one world.
- Note, 2026-12-25 (ruling R12): besides fills and tree edits, a library plant can now be placed by hand; a world with
  such a placed plant gets the archive too. See section 3.

### 5.6 The belt

Only the **alpine** profile changes. Boreal and dry stay as they are.

- In patches and thickets, *Pinus mugo* replaces both stand-ins. The single small trees of the *Kampfzone* stay game trees.
- **Which of the two** depends on the height within the belt, measured with the effective height, so that it wanders
  as the tree line does: only full-grown in the lowest quarter, only flat in the top 30 %, and between them the
  share of the flat one rises evenly. The choice comes from a hash of seed and place, like the band.
- The scale is 0.85 to 1.15 in patches and thickets. The enlargement in thickets ends for these models. The crown radius
  does not set the spacing (section 2), so the number of plants follows from the crown area per area of ground: 1.1 in
  thickets, 0.5 to 1.0 in patches (at density 1). Patches have that today; thickets have about 1.35, more than a closed
  mat of 3 m bushes needs, because a third of the plants are pines with crowns of 3.7 m. The settings for density
  and the loose edges work as before. The pictures of stage 4 decide whether patches need more.
- **Slope.** The flat model turns to follow the ground under it, up to 35°, plus the small random lean. The full-grown one follows half
  of the slope, up to 15°, because its stems rise again. The slope is taken over the width of the plant. Today every plant is also
  sunk by 0.3 m per unit of slope; for these models only the part of the slope that they do not follow counts.
  A moved or replaced plant takes the slope of the place where it stands afterwards.
- **Only in the belt.** The two models are tagged with the species `pinusmugo`, the climate `temperate` and a new mark
  `belt`. Automatic choice uses a marked model in the belt and nowhere else. Without the mark, the entry `pinus` of the
  lowland band would match them and plant them in the undergrowth. A `[[fill]]` that names a model may plant it anywhere.
- An alpine belt on a **cold or dry** map keeps today's plants, because there is no snow variant.
- A project that names its own plants for the belt keeps them. The settings for sunk Scots pines
  (`belt_pine_sink_m`, `belt_pine_scale`) still apply where a project plants those pines in its belt.

### 5.7 Stages

1. **Test bush.** One simple bush, with about the planned number of cards, through the whole chain (Blender, dayzmake, binarize, archive, game), on a local
   server, spawned from the mission script. It settles the open questions of section 7 and is thrown away. Until dayzmake
   has the JSON import, only the Blender part can start.
2. **The two models.** Shoots, cones and bark first, then the bushes. The maintainer approves pictures of each next to
   the reference photos, then the models in the game.
3. **Library and build** (5.4, 5.5). Only the model browser waits for `model-catalog`.
4. **Belt** (5.6). Before the change, take pictures and frame times of today's belt at four places on the Watzmann map
   (a thicket and a patch, each near and across a slope) and write the places down; repeat them after it.

Each stage is its own pull request. All can be merged while the vegetation stage is off.

## 6. Approaches

**The `.p3d` files**

| | Trade-off |
|---|---|
| **A. dayzmake gets the missing parts (picked by the maintainer)** | any mod can use it, checks included; Náves waits for a release |
| B. a tool in Náves on dayzmake-core | no release needed, but general model code in the wrong project |
| C. py3d-dayz | has most of it today; small, unreleased Python dependency whose compare step does not look at geometry |

**What Náves ships** (designer's call)

| | Trade-off |
|---|---|
| **A. Binarized models, committed (picked)** | builds stay fast and give the same bytes; the committed file has to be rebuilt when the source changes, which a test watches |
| B. Editable models, binarized in every build | no second file to keep in step; every build is slower and depends on one more run of `binarize.exe` |
| C. A separate mod on the Workshop | smaller world mods; players and server owners need a second download, and versions can disagree |

**The look of the plant**: modelling in Blender (picked by the maintainer) instead of buying a model, whose licences
do not allow an open repo, or cutting needles out of photos, which would bring in the photo's licence.

## 7. Questions the test bush answers

| Question | If the answer is bad |
|---|---|
| Are the cards visible from both sides? One card carries a mark on one side. | double the cards with turned copies, and lower the number of cards |
| Is the model mirrored? The bush has one arm on one side only. | fix the axis step |
| Does it move in the wind and take the seasonal colour? | compare the material with the spruce bush, stage by stage |
| Does it need `autocenter=0`? Is the origin at the foot of the plant? | set the property, repeat |
| Is a thicket of 13 × 13 bushes, 2.7 m apart, as fast as one of today's plants (15 × 15, 2.4 m apart, a third of them pines)? | fewer, larger cards; then lower limits (5.2) |
| Do shadow, fading and collision work as for the spruce bush beside it? | adjust properties and parts |

## 8. Testing

**Automated, no game**

- Each source model passes `P3D::check` of dayzmake-core without an error, warnings only from a written list.
- The shipped model fits its source: same levels, materials and size. `make models` records a checksum of the source
  that the shipped file was made from; a test compares it.
- Every texture and material that a model names is in the library or on a short list of game paths.
- Triangles for each level and the total size stay within the limits.
- A build with a library plant has the second archive, signed, with the addon in `requiredAddons`; one without has
  neither. `binarize` is faked as in the existing tests.
- The belt: only full-grown at the bottom, only flat at the top, both between; the same seed gives the same plants; the
  boreal and dry belts do not change, nor does an alpine belt on a cold map. No marked model stands outside the belt in the
  default bands of any climate. The crown area per area of ground is within 10 % of section 5.6.
- Slope: a plant on a tilted plane has its up axis at the expected angle, with the limits.

**In the game, by hand**

- Each model from four sides, at 2, 20, 100 and 400 m, at noon and at dusk, next to the spruce bush.
- Walking through, bullets, line of sight, infected on the move, a car driving in.
- Frame time in a thicket and looking over a slope with the belt, against the stand-ins at the same places. Our plants
  may not be slower by more than the noise of the measurement.

**Documentation.** `vegetation.md` in the manual (belt, models, their licence), `CHANGELOG.md`, `models/README.md`.

## 9. Left to the builder

- The rules for growing stems, the number of shoots, the layout of the texture sheet and texture sizes, within the limits.
- The form of the data between `build.py` and dayzmake, as its JSON import defines it.
- Where the library module lives, and how it joins the catalogue after `model-catalog`.

## 10. Designer's calls to check

1. Sizes: 1.0 m high and 3.0 m wide for the flat bush, 2.5 m and 3.5 m for the full-grown one.
2. Players can push through slowly, as with the game's soft bushes, although real *Latschen* are nearly impassable.
3. The shares over the height of the belt: lowest quarter only full-grown, top 30 % only flat.
4. The binarized models are committed, and Blender is needed only to change a model.
5. The library sits in a second archive inside the world mod, not in a mod of its own.
6. The Blender scripts are CC0 as well.
7. Patches keep today's crown cover at first and thickets get a little less; the pictures decide whether that is enough.
8. Cold maps keep the stand-ins, because green bushes on snow would look wrong.

## 11. Reference photos

Approved by the maintainer on 2026-12-24. To look at only.

| No. | Use | Photo | Author | Licence |
|---|---|---|---|---|
| 1 | Flat form, higher regions | [Pinus mugo Chornohora Ukrainian Carpathians stones](<https://commons.wikimedia.org/wiki/File:Pinus_mugo_Chornohora_Ukrainian_Carpathians_stones.JPG>) | Mykola Swarnyk | CC BY-SA 3.0 |
| 2 | Flat form, higher regions | [Latsche02](<https://commons.wikimedia.org/wiki/File:Latsche02.jpg>) | Benutzer:Tigerente | CC BY-SA 3.0 |
| 3 | Flat form, higher regions | [Another Pinus mugo in Krkonoše](<https://commons.wikimedia.org/wiki/File:Another_Pinus_mugo_in_Krkono%C5%A1e.jpg>) | Nefronus | CC0 |
| 4 | Flat form, higher regions | [Gruber-Hirnkogel 07](<https://commons.wikimedia.org/wiki/File:Gruber-Hirnkogel_07.jpg>) | Clemens Stockner | CC BY-SA 4.0 |
| 5 | Flat form, higher regions | [BgPN kosodrzewina](<https://commons.wikimedia.org/wiki/File:BgPN_kosodrzewina.jpg>) | Andrzej Otrębski | CC BY-SA 3.0 |
| 6 | Full-grown form | [Conifer in Italy](<https://commons.wikimedia.org/wiki/File:Conifer_in_Italy.jpg>) | Tiia Monto | CC BY-SA 3.0 |
| 7 | Full-grown form | [2017-11-02 (378) Pinus mugo subsp. mugo at Rax, Austria](<https://commons.wikimedia.org/wiki/File:2017-11-02_(378)_Pinus_mugo_subsp._mugo_at_Rax,_Austria.jpg>) | GT1976 | CC BY-SA 4.0 |
| 8 | Full-grown form | [Pinus mugo tree (28)](<https://commons.wikimedia.org/wiki/File:Pinus_mugo_tree_(28).jpg>) | Hubert | CC0 |
| 9 | Full-grown form | [Pinus mugo Bucegi](<https://commons.wikimedia.org/wiki/File:Pinus_mugo_Bucegi.jpg>) | see page | CC BY-SA 3.0 |
| 10 | Full-grown form | [Kosodrzewina na Śnieżce](<https://commons.wikimedia.org/wiki/File:Kosodrzewina_na_%C5%9Anie%C5%BCce.JPG>) | Katarzyna Malyszko | CC BY-SA 3.0 pl |
| 11 | Full-grown form | [2018-08-29 (156) Pinus mugo subsp. mugo at Rax, Austria](<https://commons.wikimedia.org/wiki/File:2018-08-29_(156)_Pinus_mugo_subsp._mugo_at_Rax,_Austria.jpg>) | GT1976 | CC BY-SA 4.0 |
| 12 | Twigs and needles | [Pinus mugo needles (23)](<https://commons.wikimedia.org/wiki/File:Pinus_mugo_needles_(23).jpg>) | Nick Kleinschmidt | CC BY 4.0 |
| 13 | Twigs and needles | [Pinus mugo needles (16)](<https://commons.wikimedia.org/wiki/File:Pinus_mugo_needles_(16).jpeg>) | Joss Carr | CC BY 4.0 |
| 14 | Twigs and needles | [2018-08-29 (136) Pinus mugo subsp. mugo at Rax, Austria](<https://commons.wikimedia.org/wiki/File:2018-08-29_(136)_Pinus_mugo_subsp._mugo_at_Rax,_Austria.jpg>) | GT1976 | CC BY-SA 4.0 |
| 15 | Twigs and needles | [Pinus mugo branch close-up 01](<https://commons.wikimedia.org/wiki/File:Pinus_mugo_branch_close-up_01.jpg>) | Ximeg | CC BY-SA 3.0 |
| 16 | Cones | [Pinus mugo cone 01](<https://commons.wikimedia.org/wiki/File:Pinus_mugo_cone_01.jpg>) | Agnieszka Kwiecień, Nova | CC BY 2.5 |
| 17 | Cones | [Koralmkar 14, Berg Kiefer](<https://commons.wikimedia.org/wiki/File:Koralmkar_14,_Berg_Kiefer.jpg>) | Naturpuur | CC BY-SA 4.0 |
| 18 | Cones | [Pinus mugo female cone (75)](<https://commons.wikimedia.org/wiki/File:Pinus_mugo_female_cone_(75).jpeg>) | Vladimír Fuka | CC BY 4.0 |
| 19 | Cones | [Pinus mugo cone Bulgaria](<https://commons.wikimedia.org/wiki/File:Pinus_mugo_cone_Bulgaria.jpg>) | Georgi Kunev | CC BY 2.5 |
| 20 | Cones | [Detail šišky borovice kleče (Pinus mugo) i se semenem](<https://commons.wikimedia.org/wiki/File:Detail_%C5%A1i%C5%A1ky_borovice_kle%C4%8De_(Pinus_mugo)_i_se_semenem.jpg>) | Topi Pigula | CC BY-SA 4.0 |
| 21 | Stems and bark | [Pinus mugo bark (01)](<https://commons.wikimedia.org/wiki/File:Pinus_mugo_bark_(01).jpg>) | Gijs Romijn | CC BY 4.0 |
| 22 | Stems and bark | [Pinus mugo bark (04)](<https://commons.wikimedia.org/wiki/File:Pinus_mugo_bark_(04).jpg>) | Daniel Mietchen | CC0 |
| 23 | Stems and bark | [Pinus mugo bark (05)](<https://commons.wikimedia.org/wiki/File:Pinus_mugo_bark_(05).jpg>) | Nick Kleinschmidt | CC BY 4.0 |
| 24 | Stems and bark | [Pinus mugo bark (06)](<https://commons.wikimedia.org/wiki/File:Pinus_mugo_bark_(06).jpg>) | Vicente Lopes | CC BY 4.0 |
