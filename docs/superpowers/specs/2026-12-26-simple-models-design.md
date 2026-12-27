<!--
SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
SPDX-License-Identifier: AGPL-3.0-or-later
-->

# Náves: simple models in the 3D view

Status: design, 2026-12-26; the direction is approved by the maintainer ("go with the simple models"). It replaces the
tasks 1 to 4 and 7 of `docs/superpowers/plans/2026-12-05-naves-3d-phase4-real-models.md` and the paragraph "Real models"
of `2026-12-01-3d-view-design.md` (5.4). Tasks 5 (pictures and preview in the model browser) and 6 (agent tools) of that
plan stay as they are and are not part of this design.

## 1. Intent

Since phase 3 every object in the 3D view is a plain box. A box shows where a house is and how large, not which house it
is or where its door is, so nobody can place houses well with it. The view shall show the shape and the colours of the
models. It need not look like the game.

## 2. Goals and non-goals

- Goal: a house in the 3D view can be recognised, and its front told from its back, also while it is being placed.
- Goal: the view stays fluid on a weak graphics chip, whatever the project contains.
- Goal: models of mods work as those of the game.
- Non-goal: normal maps, shine, the light of the game, animated doors, the coarser levels of detail of the models.
- Non-goal: real trees, bushes, roads, bridges and panels. They stay boxes or lie on the ground as now.
- Non-goal: new files on disk. Nothing of a model is cached or stored; reading it again is fast enough.

## 3. What was measured (2026-12-26)

66 house models of the game, first level of detail with rooms and attached parts, textures shrunk to 256 × 256, drawn in
2560 × 1440 with a throwaway program, all houses in view, nothing else in the picture:

| Houses | Triangles | Radeon RX 9070 XT | Chip in the Ryzen 9 9900X (2 compute units) |
|---|---|---|---|
| 100 | 1.8 M | 0.5 ms | 7.5 ms |
| 400 | 7.3 M | 0.9 ms | 16 ms |
| 800 | 14.5 M | 1.5 ms | 28 ms |
| 1600 | 29.0 M | 2.8 ms | 52 ms |

- Reading all 66 models with their textures: 1.2 s on 4 threads.
- Shrinking and sending the textures: 4.2 s on one thread. So shrinking belongs on the reading threads.
- Textures: 646 MB when each model has its own, 164 MB when the same picture is kept once. Geometry: 69 MB.

## 4. The design

**Which objects.** Every object of the kinds *Building* and *Prop* is drawn as its model, whether the build made it, the
user placed it or it hangs at the pointer. That includes the rocks of the layer Trees
and the railway tracks, which are props. Roads, bridges, plants and unknown
models stay as they are.

**What a model looks like.** `dayzmake_core::render::model_scene` gives the triangles, normals, texture coordinates and
decoded textures, with attached parts (windows, doors, fittings) in place. The options are those of the entry the map
places (`ModelCatalog::map_entry`), so that class textures and the start state are right. The shader draws the texture
with the sun light of the boxes and the tone curve of dayzmake-core, which lifts the dark textures, blends the layers of `Multi` materials by their mask, and leaves out transparent
pixels (alpha below one half). Both sides of a triangle are drawn, as dayzmake-core does.

**Where it stands.** The matrix of the instance applies unchanged. It expects points around the bounding centre, the
scene has the author's coordinates, so the centre is taken off once when the model is read. A `reversed` class is turned
by `model_scene`; the box is turned already, and the two must agree.

**Reading.** Up to 4 threads, at most half of the cores, read what the view asks for: first the model at the pointer and the selected
ones, then the nearest in view. They also shrink the textures to at most 256 pixels a side, make the mipmaps and find
textures that are in memory already. The window only sends finished data to the graphics card, a limited amount per
frame, so that it does not stall. A new game folder or mod list starts over.

**Limits.** An object is drawn as its model when all of these hold, else as its box:

- its model is loaded;
- its box is at least 12 pixels high or wide on the screen, unless it is selected or under the pointer, which show
  their model whatever their size;
- the models nearer than it leave room in a budget of 10 million triangles per frame, about 550 houses and 20 ms on the
  weak chip above. The model at the pointer and the selected ones always have room.

Loaded models and textures take at most 512 MB of graphics memory, and as much main memory, because the
renderer mirrors what the window holds; the ones not wanted for the longest time go first. These numbers are constants,
not settings. The plan measures them again with the finished code.

**Marks.** The selected and the hovered object show the lines of their box, without its faces, around the model, and a
light tint on it. Colours and widths are those of now. A faded layer and the model at the pointer are see-through as now.

**Selecting, moving, placing** stay as they are and keep using the box. So a click beside a house but inside its box still
selects the house, and a model placed on a house stands on the top of its box, not on the slope of the roof.

**A switch** *Models* in the 3D view turns the models off and gives the plain boxes back. It is on by default and kept with
the other view settings.

**When something fails.** A model that does not read, has no triangles, or has more than 1 million keeps its box; one
warning per model goes to the log. A model without a single solid pixel in its pictures (the surface of a river, a lake
or a pond) keeps its box as well, and the log says that at debug level only, because it is ordinary. The rule looks at
the plain surfaces of a model only: a layered one, a `Multi` material, always shows, because a layer draws its whole
picture and ignores the alpha of it. A texture that is
missing is grey, as the core draws it. Model files are untrusted: sizes, indexes and numbers are checked before anything
goes to the graphics card.

## 5. Where the code goes

| Part | Place |
|---|---|
| Mesh and textures of a model, ready to send; no game files | `naves-render`, new module `models` |
| Drawing them, budget, memory | `naves-render`, new `models_gpu` and `models.wgsl` |
| Reading a model through `ModelCatalog` (feature `render` of dayzmake-core) | `naves-export`, new module `model_mesh` |
| Threads and queue, the switch | `naves`, `gui/viewport` |

`Instance` gets the path of its model. A texture is one GPU texture that all models share, and a model is one draw per
surface for all its instances. That is more draw calls than the measured program made, which had one per model.

## 6. Tests

- Synthetic models and textures only, made in the tests; no game data in the repository.
- Logic without a graphics card: the choice between model and box (budget, size on the screen, nearest first), the order
  of reading, what leaves the memory, the shrinking, sharing of equal textures, broken input.
- Pictures with the software renderer: a model stands exactly in its box, also turned, leaned, mirrored, scaled and
  `reversed`; the mask blends the layers; a hole in a texture is a hole; selected, hovered, faded and hidden objects.
- By hand: a village on the example map on both graphics chips with the frame times, and one house compared with the game
  from the same place.
