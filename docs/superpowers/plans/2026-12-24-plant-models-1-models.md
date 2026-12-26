<!--
SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
SPDX-License-Identifier: AGPL-3.0-or-later
-->

# Plant Models 1: The Pinus Mugo Models Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Two CC0 *Pinus mugo* models, a flat and a full-grown one, built by script and approved in the game.

**Architecture:** Plain Python (`models/plantkit/`) grows stems, places cards and writes dayzmake's MLOD JSON. A Blender script models
shoots, cones and bark and renders them to textures. `models/build.sh` turns both into binarized models with dayzmake and
`binarize.exe`. A throwaway bush goes through the whole chain first.

**Tech Stack:** Blender 5.2 (headless, Cycles on the CPU), Python 3 with numpy and PIL, dayzmake with the MLOD toolkit, DayZ Tools.

**Spec:** `docs/superpowers/specs/2026-12-24-plant-models-design.md` (sections 5.1 to 5.4, 7). Plan 2 (`…-plant-models-2-library-belt.md`) uses
the result.

## Global Constraints

- **Needs from dayzmake:** `model import`, `model edit --from-blender --mass`, `model check` (branch `feat/mlod-toolkit`, plans 1, 2 and 4)
  and, for Task 5, the convexity rule (dayzmake#181). Tasks 1 and 4 can start without them, Task 2 from Step 4 on cannot.
  Write down the dayzmake version used in `models/README.md`.
- `AGENTS.md` in full. `make fastcheck` before every commit. Subagents follow the `linux-basics` skill.
- Heavy commands: `systemd-run --user --scope -q -p MemoryMax=16G -p CPUQuota=400% nice -n 19 ionice -c3 <cmd>`.
- Scratch files in `mktemp -d /var/tmp/naves-models.XXXXXX`, never at a fixed path and never under `$HOME`.
- Wine and the game only in a headless sway of their own, stopped by PID. Check that no DayZ client of the player runs before a start.
  One game at a time. Never change the player's settings. Remove every symlink from the install.
- **No game data and no photo** in the repo, in a texture or in a model. Vanilla files are read to compare, never copied. Game files may be named by path.
- Everything in `models/` is **CC0-1.0**, scripts included.
- **No automatic decimation.** Every level is generated.
- Units: metres. Python and Blender: right-handed, Z up, faces and normals outward. The conversion to DayZ axes is done **only** by
  `dayzmake model edit --from-blender`. The V coordinate is flipped (`1 - v`) **only** by `plantkit.mlod`.
- Limits, triangles: level 0 2,000; 1 1,000; 2 450; 3 12; Geometry and Fire Geometry 60 each; View Geometry 30. A quad counts as two.
  A doubled card counts twice (4 triangles); three doubled far pictures are the 12 of level 3 (maintainer, 2026-12-25).
- LOD numbers: 1, 2, 3, 4; Geometry 1e13, Memory 1e15, View Geometry 6e15, Fire Geometry 7e15.
- Geometry properties: `canocclude=0`, `dammage=tree`, `map=bush`, `class=bushsoft`, `frequent=1`, `style=plant`, `drawimportance=0.1`. `lodnoshadow=1`
  on LODs 1, 2, 3 and Memory, not on 4. LOD 4 has the selection `lod4` on all faces. Mass 10,000 kg.
- Paths in the game: `naves\plants\pinus_mugo\`. Materials of collision parts: our own `foliage.rvmat` and `wood.rvmat`,
  whose `surfaceInfo` is the game's `dz\data\data\penetration\coniferFoliage.bisurf` and `wood.bisurf` (dayzmake#185: with the game's `.rvmat` the surface is lost).
- From the test bush (Task 3, `docs/research/2026-12-24-plant-model-test-bush.md`):
  - The game does not draw faces seen from behind. **All cards and all far pictures are doubled**; so there are half as many cards, 1.41 times larger, as in
    `test_doubled`. A card and its copy have the same vertex normals; `binarize.exe` then merges them.
  - Cards vanish where their vertex normals stand nearly across the view (cosine below about 0.2). Normals purely outward from the crown
    thin out the outline, so the card's own normal is mixed in (maintainer, 2026-12-25; design 5.1). The share is one constant, tried in the game before the
    bushes are finished.
  - `autocenter` is not set. The box is centred on the stem in x and z, because the game does not turn the box centre with the plant.
  - Far picture about a third as bright as the test bush's (mean of the opaque part near 20 to 25 of 255). `_mca` near 230, darker inside the crown, not a flat 128.
  - The sheet has gutters in the colour of the shoot that hold for small mipmaps.
  - The properties, the collision materials and the limits of levels 0 to 2 stay. No slowdown was found, but with an opaque sheet on a busy machine: Task 5 measures again.

## Review Focus

1. The script run twice, or on a machine with another locale: the same JSON byte for byte (Task 1).
2. A stem or card below the ground: only the 0.3 m stub goes below the origin, no needles do (Task 4).
3. The bush seen from behind, from above and against the sun: no missing cards, no black ones (Task 2).
4. The change from level to level while walking away: no jump in size or colour (Task 5).
5. A build with a missing tool, or a failed `binarize.exe`: `build.sh` stops, names the tool and leaves `built/` as it was (Task 2).

## Files

| File | Responsibility |
|---|---|
| `models/README.md` | how to build, versions, licence |
| `models/build.sh` | the chain from script to `built/`; `make models` calls it |
| `models/config.cpp` | the addon `Naves_Plants` |
| `models/plantkit/mlod.py` | mesh data to dayzmake JSON |
| `models/plantkit/grow.py` | stems, shoots, cards, collision hulls: plain Python |
| `models/plantkit/test_*.py` | unit tests, no Blender |
| `models/pinus_mugo/bush.py` | the numbers and the levels of the two bushes; writes JSON |
| `models/pinus_mugo/textures.py` | Blender: shoots, cones, bark, far pictures |
| `models/pinus_mugo/*.rvmat` | materials |
| `models/pinus_mugo/REFERENCES.md` | photos and size sources |
| `models/pinus_mugo/source/`, `built/` | editable models; shipped models, PAA, rvmat, `SOURCES.sha256` |

`make models` is never part of `make check`, CI or `naves build`.

---

### Task 1: plantkit

**Files:** create `models/plantkit/{__init__,mlod,grow}.py`, `test_mlod.py`, `test_grow.py`, `LICENSES/CC0-1.0.txt`; modify `REUSE.toml`, `Makefile`,
`tools/fastcheck/fastcheck.py`, `tools/fastcheck/test_fastcheck.py`.

**Interfaces, produces:**

```python
# mlod.py
@dataclass
class Mesh:
    points: list[Vec3]            # metres, Z up
    faces: list[Face]
@dataclass
class Face:
    points: tuple[int, ...]       # 3 or 4, counter-clockwise from outside
    normals: tuple[Vec3, ...]     # outward, one for each corner
    uvs: tuple[tuple[float, float], ...]   # v = 0 at the bottom of the picture
    texture: str; material: str
    part: str | None = None       # "component01" and so on
@dataclass
class Lod:
    resolution: float; mesh: Mesh
    properties: dict[str, str] = field(default_factory=dict)
    selections: dict[str, tuple[list[int], list[int]]] = field(default_factory=dict)  # points, faces
def triangles(mesh: Mesh) -> int
def to_json(lods: list[Lod]) -> str      # format "dayzmake-mlod", format_version 1

# grow.py
class Stem(NamedTuple): line: list[Vec3]; radii: list[float]
class Shoot(NamedTuple): at: Vec3; direction: Vec3; length: float; kind: int
def tube(stem: Stem, sides: int, uv_m: float) -> Mesh      # open below, closed at the tip
def cards(shoots: list[Shoot], crown_centre: Vec3, sheet: dict[int, UvRect], width: float, both_sides: bool) -> Mesh
def hull(points: list[Vec3], part: str, material: str) -> Mesh    # closed, convex, triangles
```

`to_json` rounds coordinates to 1e-5 m and normals to 1e-4 (then normalises), merges equal points and equal normals, and writes one `uv_set` with id 0, the
`part` of the faces as selections, and a `sharp_edges` tag only if a mesh has any (ours has none). `hull` uses `scipy.spatial.ConvexHull` on points welded at 1 mm and
drops a point that makes a triangle whose area is under 1e-4 of the square of its longest edge.

- [ ] **Step 1:** Failing tests in `test_mlod.py`: `test_the_json_has_the_shape_of_the_spec` (one triangle: the keys of the example in dayzmake's plan `2026-12-24-mlod-4-edit-json.md`, Task 4),
  `test_v_is_flipped` (uv `(0.25, 0.0)` becomes `(0.25, 1.0)`), `test_equal_points_are_merged` (two triangles sharing an edge: 4 points),
  `test_a_part_becomes_a_selection_of_points_and_faces`, `test_the_same_input_gives_the_same_text`, `test_a_quad_counts_as_two_triangles`, `test_a_value_that_is_not_finite_is_an_error` (`ValueError`).
- [ ] **Step 2:** Failing tests in `test_grow.py`: `test_a_tube_faces_outward` (each face normal points away from the stem's line), `test_a_card_normal_points_away_from_the_crown_centre`,
  `test_both_sides_doubles_the_faces_and_turns_their_order`, `test_a_hull_is_closed_and_convex` (each edge in two faces; no point more than 1e-6 m in front of a face),
  `test_a_hull_has_no_needle` (points of a box plus one point 1e-7 m off an edge).
- [ ] **Step 3:** Failing test in `test_fastcheck.py`: `test_a_change_under_models_runs_the_model_tests` (a change of `models/plantkit/grow.py` sets `python`, and not `workspace`; the commands include
  `unittest discover -s models/plantkit`); `test_a_change_of_a_shipped_model_tests_the_workspace` (`models/pinus_mugo/built/b_pinusmugo_flat.p3d` sets `workspace`).
- [ ] **Step 4:** Run `python3 -m unittest discover -s models/plantkit -t models -p 'test_*.py'`: fails, no module. Implement. It passes. `fastcheck.py` and `make test` run the
  same command. Skip nothing silently: without `scipy` the tests fail with the name of the package.
- [ ] **Step 5:** `REUSE.toml` gets an entry for `models/**` (CC0-1.0, "2026 Bernd Zeimetz <bernd@bzed.de>"); add the CC0 text with `reuse download CC0-1.0`. CI needs `python3-scipy` where it
  runs the Python tests: add it there.
- [ ] **Step 6:** `make fastcheck`, commit `feat: plantkit writes plant meshes as dayzmake JSON`.

### Task 2: The test bush and the chain

**Files:** create `models/build.sh`, `models/config.cpp`, `models/pinus_mugo/{leaves,far,trunk}.rvmat`; modify `Makefile` (target `models`). The test bush itself stays in the scratch folder.

**Interfaces, produces:** `models/build.sh <plant> [--keep]`: runs `textures.py` in Blender and `bush.py` in Python, then for each model `model import`, `model edit --from-blender --mass 10000`,
`model check`, `binarize.exe` (`dayzmake build --proton-binarize`), `img2paa` for each picture; replaces `source/` and `built/` only when all steps passed;
writes `built/SOURCES.sha256`, one line `<sha256>  <file>` for each file of `source/` and each `.rvmat`.

- [ ] **Step 1:** Write the addon. `config.cpp`: `CfgPatches` class `Naves_Plants`, `units[] = {}`, `weapons[] = {}`, `requiredVersion = 0.1`, `requiredAddons[] = {"DZ_Data", "DZ_Plants"}`. Prefix `naves\plants`.
- [ ] **Step 2:** Write the materials. `leaves.rvmat`: shaders `TreeAdv`; Stage1 our shoot normals (`_no`), Stage2 our `_mca` (uv set 1), Stage3 the game's `dz\plants\tree\data\t_piceaabies_lod1_dxt5.paa`
  by path (uvSource `WorldPos`), Stage4 our wind mask (`_co`). `trunk.rvmat`: `TreeAdvTrunk`. `far.rvmat`: `TreeAdv` with procedural normal and MC. Read the values of the spruce bush with
  `dayzmake derapify` to choose colours and render flags, and write the files by hand.
- [ ] **Step 3:** Make the test bush in the scratch folder: four stems, 300 crossed cards with a plain test sheet, all eight LODs. Two marks: **one arm to +X only**, and **one card with a red front and
  a blue back**. Two builds of it: cards single, and cards doubled.
- [ ] **Step 4:** Run the chain. Expected: `model check` exits 0; `dayzmake inspect` of the result shows ODOL 56, 8 LODs, the properties, materials and selections of the Global Constraints.
- [ ] **Step 5:** Break it on purpose: `PATH` without `dayzmake`, then a `binarize.exe` that fails. Expected each time: exit code not 0, the tool is named, `built/` unchanged.
- [ ] **Step 6:** `make fastcheck`, commit `feat: build plant models from scripts with dayzmake`.

### Task 3: The test bush in the game (controller, with the maintainer)

Tools: `tools/ingame-check` (server tree, `NavesCam`, headless client) on the vanilla Livonia world with a small test mod that holds the test bush. Spawn in the tree's copy of `init.c`:
`GetGame().CreateStaticObjectUsingP3D("naves\\plants\\pinus_mugo\\test.p3d", pos, "0 0 0", 1.0)`, beside `DZ\plants\tree\b_PiceaAbies_1f.p3d`.

- [ ] **Step 1:** Control run without the mod, then the run with it. Pictures from all four sides, above, 2, 20, 100 and 400 m, noon and dusk.
- [ ] **Step 2:** Answer each question of the spec's section 7 in `docs/research/<date>-plant-model-test-bush.md`, with the numbers and what was seen: both sides, mirrored or not, wind and seasonal colour,
  foot of the plant (`autocenter`), shadow, fading, collision.
- [ ] **Step 3:** Frame time, three runs each, order changed: 13 × 13 test bushes 2.7 m apart; 15 × 15 of today's plants 2.4 m apart, a third of them `t_PinusSylvestris_1f`, the rest `b_PiceaAbies_1f` at scale 1.6. Camera inside the thicket and
  30 m in front of it. Report median and spread. Slower by more than the spread: halve the cards and widen them, then measure again.
- [ ] **Step 4:** Write what follows into this plan's Global Constraints (single or doubled cards, properties, limits) and commit `docs: what the test bush showed`. **Stop and ask the maintainer** if an answer needs a change of the spec.

### Task 4: Shoots, cones, bark

**Files:** create `models/pinus_mugo/textures.py`, `REFERENCES.md`.

**Produces:** in the output folder, 8-bit PNG: `pinusmugo_ca` (2048 × 2048, colour and alpha), `pinusmugo_no`, `pinusmugo_mca`, `pinusmugo_wind_co`, `pinusmugo_bark_co` and `_no` (1024 × 1024, tiling),
and `sheet.json` (`{"shoots": {"0": [u0, v0, u1, v1], ...}, "cones": {"violet": [...], "brown": [...]}}`) for `bush.py`.

- [ ] **Step 1:** Model six shoots 12 to 25 cm long: needle pairs of 4 to 5 cm, 1.5 mm wide, denser at the tip, bud at the end; two with yellow or brown old needles at the base; two with cones on them (for level 1). Violet closed and brown open cone, 4 cm,
  with scales. Fixed seeds.
- [ ] **Step 2:** Render from the front, Cycles on the CPU, fixed samples, no denoiser. Bleed the colour 16 px beyond the alpha edge, so that no light seam shows in the mipmaps. The normals follow DirectX (green points down);
  save through PIL.
- [ ] **Step 3:** Check by script, in `textures.py --check`: alpha covers 35 to 70 % of each shoot's rectangle; at mipmap 4 at least 60 % of that cover is left; the bark tiles (mean difference across the seam no larger than inside the picture).
- [ ] **Step 4:** `REFERENCES.md`: the table of the spec's section 11 and the size sources.
- [ ] **Step 5:** A review sheet with our shoots, cones and bark beside reference photos 12 to 24, made in the scratch folder. **The maintainer approves it**; the photos do not enter the repo.
- [ ] **Step 6:** Commit `feat: textures of Pinus mugo`.

### Task 5: The two bushes

**Files:** create `models/pinus_mugo/bush.py`, `models/plantkit/test_pinus_mugo.py`; results in `source/` and `built/`; modify `models/README.md`, `CHANGELOG.md`.

**Interfaces, produces:** `bush.py`: `FLAT` and `FULL` (`Shape`), `def levels(shape: Shape, sheet: dict) -> list[Lod]`. Files `b_pinusmugo_flat.p3d`, `b_pinusmugo_full.p3d`.

| | `FLAT` | `FULL` |
|---|---|---|
| height × width, ±10 % | 1.0 × 3.0 m | 2.5 × 3.5 m |
| stems | 6 to 8, on the ground for 60 to 80 % of their length, ends up | 5 to 7 from one base, leaning 25 to 50° out, then up |
| cones | 8 | 16 |
| far level | two upright pictures and one lying | two upright pictures and one lying (a tilted one shades the upright ones, 2026-12-25) |

Cards of level 1: about two thirds of level 0 (at least 0.60), each about 1.22 times larger; level 2: about one third (at least 0.30), about 1.73 times larger; the covered area stays within 10 %. The far pictures are rendered from level 0 by `textures.py --far`.
Collision: component 01 is the crown (foliage), 02 and 03 stems (wood), made with `hull`.

- [ ] **Step 1:** Failing tests, for both shapes with a made-up sheet: `test_each_level_is_within_its_limit`, `test_the_size_is_as_designed`, `test_only_stems_go_below_the_ground` (lowest stem point -0.3 m ± 0.02, lowest card point at least 0),
  `test_the_levels_have_the_same_outline` (box of levels 0, 1, 2 within 8 %), `test_cones_are_solid_in_level_0_only`, `test_the_collision_parts_are_convex_and_named`, `test_the_same_seed_gives_the_same_bush`,
  `test_the_properties_are_those_of_a_soft_bush`.
- [ ] **Step 2:** They fail. Implement. They pass.
- [ ] **Step 3:** `make models`. Expected: `model check` without errors; write each warning that stays, with its reason, into `models/README.md`.
- [ ] **Step 4:** Pictures of each level beside the reference photos 1 to 11: outline, stems, density, colour. Compare critically and correct before showing them. **The maintainer approves the pictures.**
- [ ] **Step 5:** In the game as in Task 3: both bushes beside the spruce bush and in a mixed group of 40; walk away from 2 to 400 m; frame time of Step 3 there. Walk in, shoot through, look through, infected, a car. **The maintainer approves them in the game.**
- [ ] **Step 6:** `built/` is under 15 MB. `make fastcheck`, commit `feat: two Pinus mugo models`, pull request.
