<!--
SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>

SPDX-License-Identifier: AGPL-3.0-or-later
-->

# Náves: the 3D view, editing in 3D, the model browser, mods and mouse navigation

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

More comes with it, because it gets in the way today or the 3D work needs it:

- **The road list** on the left (the item selector of the Roads level) lists every catalog piece as the same grey
  rectangle with its file name; the pieces cannot be told apart. It becomes a **model browser** like the DayZ
  Editor's: on the left, with a preview, quick to scroll through, and searchable by class name, in-game name and
  description (maintainer, 2026-12-02).
- **Mods**: the project chooses which mods new models may come from; the generators use their models too, and the
  map then requires those mods (maintainer, 2026-12-02).
- **Agents see the models**: the agent (MCP and agent chat) can fetch previews of models so that it can decide how to
  place them (maintainer, 2026-12-02).
- **Reusable parts go to dayzmake-core first** (maintainer, 2026-12-02): format readers and game-install indexes that
  are not specific to making maps are added to `dayzmake-core` and released before the Náves phase that needs them.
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
- A model browser whose entries can be told apart at a glance, with a preview, fast scrolling and search over
  class names, in-game names and descriptions.
- A per-project list of mods; their models placed by hand and used by the generators; the map declares them.
- Model previews for the agent.
- Fast enough for the Berchtesgaden example at `terrain_size` 2048 with its forests (see 5.8).

**Non-goals**

- Animations of any kind (doors, windmills, trees in the wind): every model in its resting pose (maintainer).
- Time of day, weather, dynamic shadows, water simulation, physics, sound.
- Editing model meshes; reading MLOD (unbinarized) models.

**Anti-goals** (failures even if it technically works)

- **A 3D view that disagrees with the game**: an object at another place, height, rotation or scale than the build
  writes into the world. Position and transform come from one function used by the build and the view.
- **3D tools that store something different from the 2D tools.** The view is a second way to aim the same tools.
- **Game data in the repo, in test fixtures, or anywhere it could be distributed.** Parsed meshes and textures live
  only in the per-user cache, like the road catalog today.
- **`naves build`, `naves mcp` or the 2D map getting slower or needing a GPU.**

## 3. Constraints

- AGENTS.md in full. In particular: `unsafe_code = "forbid"` (wgpu and `egui_wgpu` are safe APIs; the spike needed no
  `unsafe`); every new file format reader (in dayzmake-core: visual LODs, rvmat stages, PAA mipmaps, stringtables;
  in Náves: the vegetation edit file and the project's mods list) is untrusted input with a fuzz target and limits; crates are searched for and reviewed before writing our own
  (candidates named in section 8); coverage stays ≥ 85 %; same input, same output.
- What is reusable outside map making lives in `dayzmake-core` (section 5.0); gaps there become issues in
  `bzed/dayzmake` (duplicates checked first with `gh issue list -R bzed/dayzmake --state all`), as in the
  dayzmake-core plan.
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

### 5.0 What goes into dayzmake-core first

Checked against `dayzmake-core` 0.4.0 and the `dayzmake` program (2026-12-02). Already there: PAA reading with DXT
decoding (`Paa::to_dynamic_image`), reading rapified configs (so `.rvmat`), an ODOL listing per LOD (textures,
materials, proxies, named selections, no geometry), PBO reading. To add, each with tests and a fuzz target, in
dayzmake's own standards:

1. **ODOL geometry**: per LOD the vertices, normals, UV set 0, triangles and sections (texture, material, face range),
   and the proxy transforms.
2. **Náves's ODOL reader moves there**: what `naves-formats::odol` reads (memory points, Geometry LOD, Roadway LOD)
   is built on item 1 in dayzmake-core; Náves drops its copy.
3. **Material stages**: an `.rvmat` as its stages (texture path, UV source); procedural textures
   (`#(argb,8,8,3)color(…)`) as a colour.
4. **Raw PAA mipmaps**: a mipmap's compressed DXT blocks, so that they can be uploaded to the GPU without decoding.
5. **An install index**: every `.p3d` of a game or mod folder with its full path (prefix + path) and the archive it is
   in.
6. **The config index and mod discovery move from the `dayzmake` program into the library**
   (`src/api/config_index.rs`, `source.rs`, `steam.rs`): the merged classes of the game and the selected mods in the
   engine's load order, cached, and the Workshop mods found on the machine.
7. **Stringtables**: the `stringtable.csv` files of the game and the mods, so that `$STR_…` resolves to the in-game
   text; English unless the setting says otherwise.

Rendering, the per-user cache of meshes and textures, and everything about maps stay in Náves.

**Update 2026-12-24:** `dayzmake-core` 0.7.1 also has the model catalogue with sizes, the search, and a renderer on the
CPU for still pictures (`index::catalogue`, `index::find`, `measure`, `render`). Náves uses them for the general catalog
(5.4), the browser's search and thumbnails (5.1) and the agent's `model_preview` (5.10), which therefore needs no GPU.
The core's caches are in Náves' own cache folder (maintainer). The 3D view and the turning preview stay in
`naves-render`.

### 5.1 The model browser (left pane)

The item selector (editing design 5.6) stays on the left and keeps one list for every level. Small items of a level
(road classes, ground surfaces, fill presets, earthwork shapes) stay at the top as today. Models get a browser after
the pattern of the DayZ Editor's object list:

```
+--------------------------------+
| Search models          Ctrl+F  |
| [Roads][Buildings][Plants]     |  categories from the game's folders,
| [Props][Military][Mod: …][All] |  one per chosen mod; grid/list toggle
|                         ▦ ☰    |
+--------------------------------+
| Last used  ▣ ▣ ▣ ▣ ▣           |
+--------------------------------+
| ▾ Residential (214)          A |  right edge: jump index of the groups
|  ▣ Two-storey house        F |  (click, or drag along it)
|    Land_House_2W01  12×9 m   H |
|  ▣ house_1w02        10×8 m  M |  no in-game name: the file name
| ▸ Industrial (380)           W |
+--------------------------------+
|        turning 3D preview      |  the hovered or highlighted model
|     figure 1.8 m      drag     |  a figure for scale; drag to turn it
| Two-storey house  12 × 9 × 8 m |
| description, class, path       |
+--------------------------------+
```

- **Rows**: the in-game name, the class name below it in `ink-quiet`; without an in-game name the file name. The
  size on the right. A mod's models carry the mod's chip. Grid mode shows larger thumbnails only.
- **Moving quickly**: the list draws only the visible rows (virtualised) and scrolls smoothly at any length; the
  group index on the right edge jumps between groups by click or drag; typing in the list filters at once; Up/Down
  move the highlight and the preview follows without a click; the wheel scrolls. Groups fold, show their count and
  remember open/closed per level.
- **Thumbnails**: rendered once by `dayzmake-core` (5.0, update) and cached per user; road pieces and junctions from
  above (their plan matters), everything else at an angle (houses and trees are recognised that way; the core looks
  from the south-west).
  Until a thumbnail exists, the **plan shape** stands in: a straight as a bar, an arc as an arc segment, an end cap
  rounded, a junction as its T or X, filled with a colour per road family (dark asphalt, town grey, light gravel,
  brown dirt), all at one scale; other models their footprint.
- **Road pieces get readable names** where the game has none: "Straight 12 m", "Curve R 25, 15°", "End",
  "T junction, asphalt 9 m into gravel 6 m", "Bridge 24 m, concrete"; the file name is in the tooltip and the
  preview. Family groups get filter chips for the piece kinds they hold.
- **The preview** is the one bold element of the browser: the real model turning slowly in the bottom of the left
  pane, with a 1.8 m figure beside it for scale; drag turns it, the wheel zooms. Below: in-game name, size
  (L × W × H), description, class names, path. Tiles are flat, without shadows; the selected one has a thin `active`
  outline. Before phase 4 the preview shows the stand-in box.
- **Picking a model switches to Place**, as in phase 4.
- **The categories** come from the model's folder in the install index (e.g. `structures/residential` →
  Buildings, `plants` → Plants) through a small mapping table in Náves **[my call]**; unknown folders go to Props.
  The scope switch of the editing design stays: the level's own items, or Everything.

**Search** (Ctrl+F, or typing in the list) looks in, from the config index and the install index (5.0):

- every class whose `model` is the `.p3d` (`Land_…`, item and vehicle classes),
- the in-game name (`displayName`, resolved through the stringtables),
- the description (`descriptionShort`, resolved),
- the file name and the path.

Many map objects (trees, rocks) have no class; for them only file name and path match. Case is ignored, words match
in any order and all must match; results rank class or file name first, then in-game name, then folder names,
then description (the order of `dayzmake_core::index::find`, 5.0 update).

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
writer and by the view. It also needs the model's bounding centre and `has_own_origin`: a world file positions the
bounding centre, not the author's zero (`docs/formats/binarize-world.md`, "Where a world file puts a model").

**Road pieces lie on the ground the way the engine lays them.** The build writes road pieces without pitch ("the
engine drapes them", `naves-core/src/objects.rs` `piece_transform`), which `docs/formats/road-objects.md` part 2 calls
untested. Phase 3 starts with an in-game check of how the engine places a piece on a slope and a crest (rigid on its
origin, or bent to the ground); the view then does exactly that for road pieces, junctions and panels. **[my call]**

**As built (2026-12-25).** Panels are rigid, with a surface of their own (`docs/formats/road-objects.md` part 2), so the
view does not lay them on the ground; only road pieces and junctions follow it. The shared function takes the finished
height, not the heightmap: `object_transform(object: &PlacedObject, height: f32, orientation: Orientation,
centre: Option<[f32; 3]>) -> [f32; 12]`. `centre` is `None` for a model with an origin rule of its own, and
`orientation_of` says which objects are built upright.

**Stand-ins** (phase 3): each model drawn as its bounding box from the catalog, coloured by kind. They are what the
view falls back to whenever a model's mesh is not (yet) readable.

**Real models** (phase 4):

**Changed 2026-12-26:** `2026-12-26-simple-models-design.md` replaces this list.

- **The visual LODs** from dayzmake-core (5.0 item 1): vertices, normals, UV set 0, faces and sections (each with
  its texture and material), and the proxies. Animations, skeletons and the other UV sets are not used.
- **Proxies** (windows, doors and fittings of houses are proxies) are resolved recursively up to a depth limit and
  drawn as instances of their models; doors in their resting pose.
- **Textures**: PAA mipmaps from dayzmake-core (5.0 item 4) **[my call: uploaded BC-compressed when the adapter
  supports it, decoded with `Paa::to_dynamic_image` otherwise]**.
- **Materials**: the `.rvmat` stages from dayzmake-core (5.0 item 3); the shader uses the diffuse texture (`_co`, `_ca` with
  alpha test for foliage) and, where present, the normal map (`_nohq`) **[my call: diffuse + alpha test + normal map;
  specular and the rest not]**. Procedural textures (`#(argb,…)`) are understood for the plain-colour case.
- **LOD**: the model's own visual LODs, chosen by screen size; beyond a view distance **[my call: 2000 m at full
  scale, a setting]** objects are not drawn and the drape stands for them.
- **Instancing**: all instances of one model and LOD in one draw call; culling per terrain tile.
- **Cache**: parsed meshes and decoded textures are cached per user (XDG cache dir, like the catalog JSON), keyed by
  the archive's path, size and modification time. Never in the project, never distributed.
- **Reading archives**: through `dayzmake-core` in process (not one `dayzmake cat` per file, which would not scale to
  thousands of models).

**The general catalog**: placing "all kinds of models" needs a catalog of every model in the install and the chosen
mods, not only the road pieces: model path, the archive and mod it is in, bounding box, footprint, a category from
its folder, and from the config index its class names, in-game name and description. Built from dayzmake-core's
install index and config index (5.0 items 5–7), cached per user. The vegetation design's fill model lists, the later
houses work, the browser (5.1) and the agent's tools (5.10) use the same catalog.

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

### 5.10 The agent's view and model previews

The MCP tool "3D view from a given camera" (main design 5.10) renders `naves-render`'s scene offscreen and returns a
PNG, as the spike note section 4 describes (no surface, `spawn_blocking`, a tool error without an adapter). The camera
is the view's camera type; the agent can also ask for "what the user sees now" (phase 6).

**Model previews for the agent** (maintainer, 2026-12-02: agents must be able to fetch previews of models to decide
how to place them), with phase 4:

- `model_info { model }`: in-game name, description, class names, size and footprint, the mod it comes from, the
  ports of a road piece.
- `model_preview { model, views (from above, from the side, at an angle; default all three), turn (quarter turns of the
  camera, to see every side), size_px (≤ 1024) }`: PNG
  renders from `dayzmake-core` (5.0, update), with a labelled metre grid for scale. They need no GPU.
- `catalog_search` (named in the agent chat design) searches the same fields as the browser (5.1).

In approval mode they are read-only and need no approval.

### 5.11 Mods

- **Per project**, in Project settings (level 0): a list of mods to take new models from, picked from the Workshop mods
  found on the machine (`steamapps/workshop/content/221100/<id>/`, through 5.0 item 6) or added as a folder. The
  project file stores each mod's Workshop id and name; the folder is found on each machine, so the project stays
  portable. A folder-only mod stores its folder name and is found under a per-user mods path (settings).
- **The indexes** (models, configs, stringtables) cover the chosen mods; the browser gets a category per mod, and every
  model from a mod carries its chip.
- **Generators use mod models** (maintainer, 2026-12-02): presets, fill model lists and tag files may name models from
  mods. A preset that names a model from a mod the project has not chosen, or one not found on this machine, is a
  problem (warning) and the generator leaves that model out of the list; the vegetation and houses designs take this
  rule over.
- **The build declares what it uses**: the generated `config.cpp`'s `requiredAddons` gets the `CfgPatches` of every mod
  a placed or generated model comes from; the build output lists the mods players need (Workshop ids), and a chosen
  mod that ends up unused is a note, not a requirement. The order of the mods is the config index's load order.
- **A mod that goes missing**: its placed models stay in the edit file byte for byte, are shown as stand-ins and are
  reported as a problem, as phase 4 does with a broken edit. The build fails with a clear error naming the mod and
  where to get it **[my call]**, because a map that requires a missing mod cannot be tested.
- **The in-game check** (`tools/ingame-check`) loads the project's mods into the test server and client.

## 6. Testing

- `naves-render` logic (camera, Workbench input mapping, LOD choice, culling, picking, transforms) is tested without
  a GPU. The input mapping of 5.2 has a table test.
- The paint callback is built and not run in `egui_kittest` (as in the spike). Tests that draw are
  `#[ignore = "needs a Vulkan device"]` locally only where no device exists; **CI installs a software Vulkan driver
  (lavapipe, `mesa-vulkan-drivers`) and runs them** **[my call]**, so the drawing code is tested and counts towards the
  85 % floor. A faked renderer seam covers the GUI side.
- Readers in Náves (`vegetation.toml`, the mods list in the project file; the format readers are tested in dayzmake-core) get fuzz targets and synthetic fixtures made by
  our own writers in the test helpers; no game data.
- **The anti-goal test**: `object_transform` is the only transform; a test places objects with pitch, roll, scale and
  offset and checks that the WRP writer and the view's instance matrices agree.
- Manual acceptance, per phase that draws objects: the same site photographed with `tools/ingame-check` and rendered
  in the 3D view from the same camera; objects at the same place, height and rotation.

## 7. Phases

Each phase has its own plan and ends in a working, tested state.

0. **`dayzmake-core`** first (maintainer, 2026-12-02): (a) the existing plan `2026-11-28-naves-dayzmake-core.md`
   (worktree `/var/tmp/naves-dzcore/wt`) switches Náves to the crate; (b) the additions of 5.0 are made in the
   dayzmake repository and released, items 5–7 before phase 1b, items 1–4 before phase 4. Phases 1a and 2 do not need
   them and may run in parallel.
1. **a. 2D mouse and the browser's shape** (5.2's 2D column; 5.1 with plan shapes, readable piece names, the
   virtualised list, the group index and folding, no preview yet). It touches the selector, which editing phase 4
   also changes: start after `gui-editing-4` is merged, or rebase.
   **b. Search and mods**: the config index, stringtables and install index from dayzmake-core; search over classes,
   names and descriptions; categories; the mods list in the project and its build declaration (5.11).
2. **The 3D view**: backend switch, `naves-render` with terrain and per-layer drape, the Workbench camera, overlays,
   picking with heights, the terrain tools in 3D (5.6), Ctrl+Tab.
3. **Objects as stand-ins and placing in 3D**: the in-game check of road-piece draping (5.4), `object_transform`, the general catalog (needs `dayzmake-core`), stand-in
   boxes, the gizmo, free rotation in `objects.toml` and the WRP writer (needs editing phase 4 merged).
4. **Real models**: on dayzmake-core's geometry, materials and mipmaps (5.0 items 1–4), proxies, the material
   shader, LOD, instancing, the cache, rendered thumbnails and the turning preview in the browser, the agent's
   `model_info` and `model_preview` (5.10).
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

1. A new crate `naves-render` for the scene (5.3) and the turning preview. Thumbnails and the agent's previews come
   from `dayzmake-core` (5.0, update 2026-12-24).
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
14. Browser categories from a folder mapping in Náves; unknown folders under Props (5.1).
15. Search ranking and matching rules (5.1): since 2026-12-24 those of `dayzmake_core::index::find`, with folder names
    before the description.
16. A build with a missing chosen-and-used mod fails; an unused chosen mod is a note (5.11).
17. The agent's preview views and the metre grid; preview tools need no approval (5.10).
