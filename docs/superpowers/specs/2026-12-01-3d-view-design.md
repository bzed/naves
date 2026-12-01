<!--
SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>

SPDX-License-Identifier: AGPL-3.0-or-later
-->

# Náves: the 3D view, editing in 3D, the road list and mouse navigation

Date: 2026-12-01. Status: design, agreed with the maintainer in conversation. Builds on
`2026-11-06-naves-editor-ui.md` (levels, rail, shortcuts, the `Viewport` seam), `2026-11-27-editing-design.md`
(edit files, tools, selector), `2026-11-28-ground-and-vegetation-design.md` (fills) and the spike note
`docs/research/2026-11-06-3d-view.md`. Where this document and those disagree, this one holds for what it covers.
Points marked **[my call]** were decided by the designer, not the maintainer; they are listed in section 9.

## 1. Intent

The 3D view is an **editing view**, not a viewer. The maintainer wants to:

- **edit the terrain in 3D**,
- **place all kinds of models in 3D** (and move, turn and scale them, generated ones included),
- **spread trees and bushes with a brush**.

To do that well, the view shows the map **as the game shows it**: the terrain the game gets, and every object as
the game's own model with its textures (the "in-game layer"). A placement is judged against what will really stand
there, without a trip into the game. The ground is first draped with the 2D map's picture; the game's own ground
textures come in a later phase (maintainer, 2026-12-02).

Two smaller things come with it, because they get in the way today:

- **The road list** on the left (the item selector of the Roads level) lists every catalog piece as the same grey
  rectangle with its file name; the pieces cannot be told apart.
- **Mouse navigation** in the 2D map: only the middle button pans. The maintainer wants the habits of a 3D editor;
  agreed: the scheme of Enfusion's Workbench, which DayZ modders know.

## 2. Goals, non-goals, anti-goals

**Goals**

- A 3D view of the whole map, reached with Ctrl+Tab, at the same place as the 2D map.
- The terrain the game gets (shaped around the roads), draped with the base map and the visible layers, as the 2D
  map shows them; later with the game's ground textures (phase 7).
- Every object (generated and placed) drawn with the game's visible mesh and textures, in its resting pose.
- The terrain tools of editing phase 3, the object tools of phase 4 and the vegetation brush work in the 3D view
  and in the 2D map alike, and store the same edits.
- A Workbench-style camera in 3D and the matching mouse rules in 2D.
- A road list whose entries can be told apart at a glance.
- Fast enough for the Berchtesgaden example at `terrain_size` 2048 with its forests (see 5.8).

**Non-goals**

- Animations of any kind (doors, windmills, trees in the wind): every model in its resting pose (maintainer).
- Time of day, weather, dynamic shadows, water simulation, physics, sound.
- Editing model meshes; reading MLOD (unbinarized) models.
- Models from mods. The catalog and the model cache must not rule them out (main design 5.11).

**Anti-goals** (failures even if it technically works)

- **A 3D view that disagrees with the game**: an object at another place, height, rotation or scale than the build
  writes into the world. Position and transform come from one function used by the build and the view.
- **3D tools that store something different from the 2D tools.** The view is a second way to aim the same tools.
- **Game data in the repo, in test fixtures, or anywhere it could be distributed.** Parsed meshes and textures live
  only in the per-user cache, like the road catalog today.
- **`naves build`, `naves mcp` or the 2D map getting slower or needing a GPU.**

## 3. Constraints

- AGENTS.md in full. In particular: `unsafe_code = "forbid"` (wgpu and `egui_wgpu` are safe APIs; the spike needed no
  `unsafe`); every new file format reader (visual LODs, rvmat, compressed textures, the vegetation edit file) is
  untrusted input with a fuzz target and limits; crates are searched for and reviewed before writing our own
  (candidates named in section 8); coverage stays ≥ 85 %; same input, same output.
- Clean-room: formats from public documentation and observation of game files, no BI tool code.
- Linux first, must build on Windows (wgpu picks Vulkan, DX12 or GL at run time).
- Keys follow the UI spec section 4 as revised 2026-11-28: defaults on the left half of the keyboard, WASD and Q/E
  move the view.
- UI work starts with the `frontend-design` skill (AGENTS.md); chrome dark and colourblind-safe, map items keep
  the DayZ look (memory `gui-dark-mode-colourblind`).
- Dependencies on unfinished work: editing phase 4 (`gui-editing-4`, objects and placing, not merged), the
  `dayzmake-core` crate (reading archives in process, planned and in a worktree) and the vegetation generator
  (designed, no plan yet). Section 7 orders the phases around them.

## 4. Approaches

| | Approach | Trade-off | |
|---|---|---|---|
| A | **Our own renderer on wgpu**, drawn into egui through `egui_wgpu`'s paint callback; the 3D view is a second `Viewport` | We write terrain mesh, instancing, LOD switching, picking, gizmos and a small material shader. In exchange: full control over the cost of a forest, the same scene renders offscreen for the agent, and the shell (stack, rail, selection, tools) stays as it is. +40 crates, +7 MB binary (spike). | **chosen** |
| B | A 3D library on the current OpenGL backend (`three-d`) | Instancing, materials and picking come ready, but one maintainer, its own app loop assumptions, offscreen rendering for the agent needs a headless GL context, and tuning a forest means working around it. | rejected |
| C | A game engine (Bevy) for the 3D part | Everything is there, but its own app loop and windowing: two GUIs side by side or the panels rewritten. Far too big for what it gives. | rejected |

For the look the maintainer chose **real meshes and textures** (over the collision hulls in one colour, or boxes and
cones), built in stages: stand-ins first so that editing works early, real meshes after. For the tree brush the
maintainer chose **painted density** (strokes the generator fills) over storing every tree, plus a Place tool for
single trees. For the mouse: **the Workbench scheme**.

## 5. The design

### 5.1 The road list

The Roads level's selector (editing design 5.6) keeps its groups and scope switch. What changes:

```
Search roads                       Ctrl+F
Last used
 ━━━━  Secondary, asphalt
Road classes
 ━━━━━ Primary   ━━━━ Secondary  …            (the line at true width, as today)
▾ Asphalt road, 9 m          (52)  [Straight][Curve][End]
   ▬▬▬▬▬▬   Straight 12 m
   ◜◜◜◜     Curve R 25, 15°
▸ Narrow asphalt, 7 m        (38)
▸ Junctions                  (12)
   ┳  T junction, asphalt 9 m into gravel 6 m
▸ Bridges                    (9)
```

- **Each piece is drawn in its plan shape** from the catalog's ports: a straight as a bar, an arc as an arc segment,
  an end cap as a bar with a rounded end, a junction as its T or X; filled with a surface colour per family (dark
  asphalt, town grey, light gravel, brown dirt), all at one scale so that lengths compare.
- **Names say what the piece is**: "Straight 12 m", "Curve R 25, 15°", "End", "T junction, asphalt 9 m into gravel
  6 m", "Bridge 24 m, concrete". The file name moves to the tooltip and the properties.
- **Groups fold**, show their count, and remember open/closed per level (settings). The family groups get filter
  chips for the piece kinds they contain.
- **Search** matches name, kind and file name.
- Once real meshes are read (phase 4 of this design), pieces, bridges and every catalog model get a **rendered
  top-down thumbnail** from the offscreen renderer, cached per user; the plan shapes stay as the fallback without
  a GPU or before the cache is filled.

### 5.2 Mouse and camera

One rule set, shared by both views through `viewport` (as `zoom_factor` and `pans` are today):

| Input | 2D map | 3D view |
|---|---|---|
| Right drag | pan | look around (the camera turns in place); while held, WASD flies and Q/E go down/up; the wheel changes the fly speed |
| Middle drag | pan | pan (the camera moves in its own plane) |
| Alt + left drag | — | orbit around the point under the cursor at the drag's start |
| Wheel | zoom towards the cursor | move towards the point under the cursor |
| Right click (released before the drag threshold) | finish a line or area / later a context menu, as today | the same |
| Left | the tools | the tools |
| WASD, Q/E (without a button) | pan, zoom (as today) | move forward, left, back, right, down, up (as the UI spec has it) |
| F, Shift+F | frame the selection, the whole map | the same, camera looks at it from above at 45° **[my call]** |

The right button's click and drag are told apart by egui's drag threshold, so "right click finishes a line" stays.
Space + left drag does not pan (it never did in the merged code). The Workbench camera's speed scales with the
height above the ground **[my call]**, so that flying close over a road and across the map both work. The
"Invert the zoom direction" setting holds in both views.

### 5.3 The renderer

- **Backend switch**: `eframe` feature `wgpu` instead of `glow`, `Renderer::Wgpu`, `depth_buffer: 24`; textures
  uploaded as `Rgba8Unorm` (not sRGB, see the spike note). Without a usable adapter the GUI starts with the 2D map
  alone and the status line says why (Ctrl+Tab then does nothing and says so).
- **`naves-render`**, a new library crate **[my call]**, holds the scene: terrain, objects, overlays, camera, and
  drawing into any `wgpu::TextureView`. The GUI's `TerrainViewport` draws it into egui's pass through the paint
  callback; the agent's tool (phase 6) draws it offscreen. The crate has no egui dependency, so its logic (camera,
  culling, LOD choice, picking) is tested without a window.
- **Which terrain**: the terrain the game gets, i.e. the heightmap the road generation shaped (`Generated.heightmap`)
  once it exists, the edited DEM before. **[my call]** Terrain strokes still edit the stored edits as in 2D (5.6).
- **Terrain**: the heightmap split into tiles with distance-based levels of detail **[my call: chunked LOD with
  skirts; the builder picks the scheme]**, so that the 2048 map renders whole. The drape is **one texture per visible
  layer**, blended in the fragment shader with the level opacities as uniforms (spike finding), so H, Shift+H and
  level changes render nothing new. Near the camera the drape samples a finer picture of the part in view (the
  spike's hatching problem).
- **Game ground textures (phase 7)**: later the drape near the camera is replaced by the surface materials the build
  writes (the detail textures of grass, rock, forest floor, blended by the build's masks as the game blends them),
  with the 2D picture kept for the distance. Phase 2 keeps the drape behind one shader input so that this is an
  addition, not a rewrite.
- **Sky and light**: a plain sky gradient, one fixed sun (noon, the map's latitude), no shadows **[my call]**. A
  flat sea at height 0 where the map has sea.
- **Overlays**: the editing overlay (selection outlines, node handles, edit ticks, AI proposals, brush circle) is
  drawn on the terrain in 3D, from the same `OverlayShape`s the 2D map gets.
- **Problem markers and the selection ring** sit on the ground through `project`, as the spike showed.

### 5.4 Objects: stand-ins, then real models

**Which objects**: everything the build places (road pieces, junctions, bridges, later houses, trees, props) and
everything in `edits/objects.toml`. The list comes from the same code that writes the world, with the same
transform (anti-goal 1): a function `object_transform(object, heightmap) -> Mat4` in `naves-export`, used by the WRP
writer and by the view.

**Road pieces lie on the ground the way the engine lays them.** The build writes road pieces without pitch ("the
engine drapes them", `naves-core/src/objects.rs` `piece_transform`), which `docs/formats/road-objects.md` part 2 calls
untested. Phase 3 starts with an in-game check of how the engine places a piece on a slope and a crest (rigid on its
origin, or bent to the ground); the view then does exactly that for road pieces, junctions and panels. **[my call]**

**Stand-ins** (phase 3): each model drawn as its bounding box from the catalog, coloured by kind. They are what the
view falls back to whenever a model's mesh is not (yet) readable.

**Real models** (phase 4):

- **A reader for the visual LODs** in `naves_formats::odol`: vertices, normals, UV set 0, faces and sections (each
  with its texture and material), and the named proxies. Animations, skeletons and the other UV sets are skipped.
  Limits on every count, fuzz target, tests on synthetic ODOL files written by our own test helper.
- **Proxies** (windows, doors and fittings of houses are proxies) are resolved recursively up to a depth limit and
  drawn as instances of their models; doors in their resting pose.
- **Textures**: PAA mipmaps decoded (DXT1, DXT5, ARGB formats) **[my call: upload BC-compressed data directly when
  the adapter supports it, decode on the CPU otherwise]**. The PAA module today only completes what we write; it
  gains a reader.
- **Materials**: the rapified `.rvmat` read for its stages; the shader uses the diffuse texture (`_co`, `_ca` with
  alpha test for foliage) and, where present, the normal map (`_nohq`) **[my call: diffuse + alpha test + normal map;
  specular and the rest not]**. Procedural textures (`#(argb,…)`) are understood for the plain-colour case.
- **LOD**: the model's own visual LODs, chosen by screen size; beyond a view distance **[my call: 2000 m at full
  scale, a setting]** objects are not drawn and the drape stands for them.
- **Instancing**: all instances of one model and LOD in one draw call; culling per terrain tile.
- **Cache**: parsed meshes and decoded textures are cached per user (XDG cache dir, like the catalog JSON), keyed by
  the archive's path, size and modification time. Never in the project, never distributed.
- **Reading archives**: through `dayzmake-core` in process (not one `dayzmake cat` per file, which would not scale to
  thousands of models).

**The general catalog**: placing "all kinds of models" needs a catalog of every model in the install, not only the
road pieces: model path, the archive it is in, bounding box, footprint, and a group from its folder (e.g.
`structures/residential`). Built by scanning the archives with `dayzmake-core`, cached per user. The vegetation
design's fill model lists and the later houses work use the same catalog. The selector's **Everything** scope lists
it (editing design 5.6), with search over path and group.

### 5.5 Picking and the view events

- `ViewEvent` positions gain the **height of the hit** and **what was hit** (`Hit::Terrain` or `Hit::Object(id)`)
  (the spike's open point). Tools that only need a ground point ignore both.
- The 3D view picks on the CPU: a ray against the terrain tiles (marched on the heightmap) and against the objects'
  bounding boxes in the tiles it crosses, then against the hit objects' **Geometry LOD** triangles, which the reader
  already reads. The nearest hit wins. Alt+click picks across levels, as in 2D.
- A drag across the horizon (no hit) is dropped, as the spike did; the tools already take events as a sequence of
  points.

### 5.6 Terrain editing in 3D

The phase 3 tools (B raise or lower, R smooth, T flatten, Shift+R ramp, the earthwork shapes) work unchanged: they
get the ground point under the cursor from the 3D view instead of the map. The brush circle is drawn on the terrain.
While a stroke is in progress the view shows the result live by applying the stroke to its own copy of the affected
tiles of the shown terrain **[my call: the 2D map shows the same preview the same way]**; the stored edit is the
stroke, as in phase 3. When the stroke ends, the worker fits the roads again in the background and the view takes
the new shaped terrain when it is there.

### 5.7 Placing and transforming models in 3D

The phase 4 tools (T place, G move, R rotate, Shift+R scale, X delete, Ctrl+G duplicate) work in 3D with a **gizmo**
on the selected object: arrows for the three axes, rings for the rotations, a handle for uniform scale; Shift+X
switches world and local axes, Shift+G follows the ground (UI spec). The axes carry their letters and differ in
lightness, not only in hue (colourblind rule).

- **Place (T)**: the model hangs at the cursor on the ground (or on the object under it, e.g. a prop on a bridge
  deck, using the hit height) and turns with Alt+wheel, as phase 4 has it in 2D; a click places it.
- **Free rotation [my call]**: in 3D an object can be pitched and rolled, not only turned about its vertical axis;
  not road pieces, junctions and panels, which keep the engine's rule (5.4).
  `objects.toml` gains `pitch_deg` and `roll_deg` (default 0, so phase 4 files stay valid) and the WRP writer writes the
  full rotation. "Follow the ground" (Shift+G) sets pitch and roll from the terrain normal under the object.
- **Height**: moving along the vertical axis sets the height offset of phase 4 ("On the ground" + offset).
- Generated objects are moved, turned and replaced through the same overrides phase 4 defines.

### 5.8 The vegetation brush

- **Stored as strokes** in a new edit file `edits/vegetation.toml` **[my call: name and layout to the builder within
  these rules]**: each stroke has its points (lat, lon), a radius in real metres, a fill preset id (from the
  vegetation design's presets: spruce forest, mixed forest, scrub, …), a density factor, and a mode (`add`, or
  `clear`, which removes generated vegetation and wins over OSM fills).
- **The generator fills them**: the vegetation generator treats the strokes' area as fill areas with the given preset
  and density, with the same Poisson placement, seeds and determinism as every other fill. A stroke over an existing
  fill raises or lowers its density.
- **Single trees** are placed with the Place tool (T on the Vegetation level) from the catalog's tree and bush models;
  they are placed models in `objects.toml`. Single generated trees can be moved or deleted through the phase 4
  overrides.
- **Keys**: Vegetation level B brush, R cut out (clear), T one tree (UI spec). Brush size and strength with `,` `.`
  and Ctrl+`,` `.`, as for terrain.
- **Live preview**: while painting, the view scatters trees in the stroke's area with the generator's own function
  for that area; the full build makes the real ones.

### 5.9 Performance

Target **[my call]**: at least 30 frames per second on the maintainer's machine (AMD, radv) in the Berchtesgaden
example at `terrain_size` 2048 with its generated forests, looking along a valley from 50 m above ground; at
least 60 with only terrain and roads. The plan includes a benchmark scene and records the numbers.

### 5.10 The agent's view (phase 6)

The MCP tool "3D view from a given camera" (main design 5.10) renders `naves-render`'s scene offscreen and returns a
PNG, as the spike note section 4 describes (no surface, `spawn_blocking`, a tool error without an adapter). The camera
is the view's camera type; the agent can also ask for "what the user sees now".

## 6. Testing

- `naves-render` logic (camera, Workbench input mapping, LOD choice, culling, picking, transforms) is tested without
  a GPU. The input mapping of 5.2 has a table test.
- The paint callback is built and not run in `egui_kittest` (as in the spike). Tests that draw are
  `#[ignore = "needs a Vulkan device"]` locally only where no device exists; **CI installs a software Vulkan driver
  (lavapipe, `mesa-vulkan-drivers`) and runs them** **[my call]**, so the drawing code is tested and counts towards the
  85 % floor. A faked renderer seam covers the GUI side.
- Readers (visual LODs, rvmat stages, PAA mipmaps, `vegetation.toml`) get fuzz targets and synthetic fixtures made by
  our own writers in the test helpers; no game data.
- **The anti-goal test**: `object_transform` is the only transform; a test places objects with pitch, roll, scale and
  offset and checks that the WRP writer and the view's instance matrices agree.
- Manual acceptance, per phase that draws objects: the same site photographed with `tools/ingame-check` and rendered
  in the 3D view from the same camera; objects at the same place, height and rotation.

## 7. Phases

Each phase has its own plan and ends in a working, tested state.

0. **`dayzmake-core`** first (maintainer, 2026-12-02): its plan is merged (`2026-11-28-naves-dayzmake-core.md`,
   worktree `/var/tmp/naves-dzcore/wt`); it is implemented and merged before phase 3. Phases 1 and 2 do not need it
   and may run in parallel.
1. **Road list and 2D mouse** (5.1 without thumbnails, 5.2's 2D column). No new dependencies; can start now. It touches
   the selector, which phase 4 of the editing work also changes: start after `gui-editing-4` is merged, or rebase.
2. **The 3D view**: backend switch, `naves-render` with terrain and per-layer drape, the Workbench camera, overlays,
   picking with heights, the terrain tools in 3D (5.6), Ctrl+Tab.
3. **Objects as stand-ins and placing in 3D**: the in-game check of road-piece draping (5.4), `object_transform`, the general catalog (needs `dayzmake-core`), stand-in
   boxes, the gizmo, free rotation in `objects.toml` and the WRP writer (needs editing phase 4 merged).
4. **Real models**: the visual LOD reader, proxies, PAA reader, rvmat, the material shader, LOD, instancing, the
   cache, rendered thumbnails in the selector.
5. **The vegetation brush**: `vegetation.toml`, the tools, the preview. Needs the vegetation generator (its plan is not
   written yet; this phase waits for it or its plan includes the generator's fill API first).
6. **The agent's 3D view tool.**
7. **Game ground textures** near the camera (5.3).

## 8. Left to the builder

- The terrain LOD scheme (chunked LOD, geomipmapping, CDLOD) within the frame-rate target; tile size.
- Crate choices after the AGENTS.md review. Candidates to look at first: `glam` or `nalgebra` (maths), `texture2ddecoder`
  or `bcdec_rs` (DXT decode), `transform-gizmo-egui` (the gizmo), `bytemuck` (vertex data). The commit message names
  what was considered.
- The exact layout of `vegetation.toml`, limits on counts and lengths.
- Drag thresholds, fly speeds, the exact surface colours of the road families, the gizmo's look.
- Cache layout and invalidation details within 5.4.

## 9. Designer's calls to check

1. A new crate `naves-render` for the scene (5.3).
2. Fixed noon sun, no shadows, plain sky (5.3).
3. Diffuse + alpha test + normal map; no specular (5.4). Upload BC textures directly where supported (5.4).
4. View distance 2000 m at full scale, a setting (5.4).
5. Free rotation (pitch and roll) for placed models, with new fields in `objects.toml` (5.7).
6. Live preview of terrain strokes in both views (5.6) and of vegetation strokes (5.8).
7. `edits/vegetation.toml` as its own file; a `clear` mode that wins over OSM fills (5.8).
8. F frames from above at 45° in 3D; camera speed scales with the height above ground (5.2).
9. The performance target (5.9).
10. Phase order (7): road list and mouse first, real models before the vegetation brush, ground textures last.
11. The view shows the road-shaped terrain; after a terrain stroke the roads are fitted again in the background (5.3,
    5.6).
12. Road pieces follow the engine's own placement, checked in the game at the start of phase 3, and get no free
    rotation (5.4, 5.7).
13. CI runs the drawing tests on lavapipe (6).
