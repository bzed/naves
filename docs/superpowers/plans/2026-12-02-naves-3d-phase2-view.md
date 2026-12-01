<!--
SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>

SPDX-License-Identifier: AGPL-3.0-or-later
-->

# The 3D view: terrain, Workbench camera, picking and terrain tools (3D design phase 2) Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Ctrl+Tab opens a 3D view of the whole map at the place the 2D map shows: the terrain the game gets, draped
with the base map and the visible layers, a Workbench-style camera, the editing overlay on the ground, picking that
reports the ground height, and the terrain tools working there as on the map.

**Architecture:** A new library crate `naves-render` holds everything that does not need egui: the camera and its
input mapping, the terrain tiles and their levels of detail, culling, ray picking, and a wgpu renderer that draws a
`Scene` into any texture view (the window's pass now, offscreen for the agent and thumbnails later). The GUI switches
eframe to wgpu, adds a `TerrainViewport` that implements the existing `Viewport` trait and draws through
`egui_wgpu`'s paint callback, and falls back to the 2D map alone where no adapter exists. Drape layers are one
texture each, blended in the shader by opacity uniforms (spike note, section 3).

**Tech Stack:** Rust 1.99, eframe/egui 0.37 with the `wgpu` feature (and `glow` kept as fallback), `egui-wgpu`,
`wgpu` (the version eframe 0.37 uses), `glam` for maths (review it, Task 2), `bytemuck` (already in the tree).

**Spec:** `docs/superpowers/specs/2026-12-01-3d-view-design.md` (sections 5.2, 5.3, 5.5, 5.6, phase 2 in section 7);
`docs/research/2026-11-06-3d-view.md` (the spike: backend switch, colour space, the seam).

## Global Constraints

- All of `AGENTS.md`; `unsafe_code = "forbid"` stays (wgpu and `egui_wgpu` are safe); every new crate gets the
  AGENTS.md review in its commit message and `make deny`; coverage ≥ 85 % with the drawing tests counted (Task 5).
- Read `/home/bzed/.claude/skills/linux-basics/SKILL.md` and follow it; every subagent brief repeats this line.
  Heavy jobs: `CARGO_BUILD_JOBS=12 nice -n 19 ionice -c 3 systemd-run --user --scope --quiet -p CPUQuota=1200% -p MemoryMax=16G make check`.
  Anything that opens a window (manual checks): only in its own headless sway (memory `wine-only-in-headless-sway`
  applies to any GUI run by an agent); never kill the user's sway.
- Branch `gui-3d-view-2` from `gui-3d-view` after phase 1a Task 1 (needs `drag_role`). `gui-editing-4` changes
  `gui/mod.rs` and `viewport/map.rs` a lot: Tasks 1–5 (the `naves-render` crate) do not touch them and start at once;
  Tasks 6–9 start after `gui-editing-4` is merged to `main` (merge `main` in first).
- Textures for egui's surface are `Rgba8Unorm`, never `…Srgb` (spike: sRGB decode makes them too dark).
- Same input, same output for everything that is not a frame on screen (tiles, picking, offscreen PNGs on lavapipe).
- `naves build` and `naves mcp` must not need a GPU: `naves-render` is a dependency of the GUI only in this phase.
- Workbench table (design 5.2) for the 3D view: right drag look (with WASD fly, Q/E down/up, wheel = fly speed while
  held), middle drag pan, Alt+left drag orbit around the point under the cursor at the drag's start, wheel moves
  towards the point under the cursor, F frames the selection from above at 45°, Shift+F the whole map; camera speed
  scales with the height above ground; "Invert the zoom direction" holds.

## Review Focus

1. **No GPU, or a driver that fails to create the device** (CI without lavapipe, a VM, an old laptop): the window
   must still open with the 2D map, and Ctrl+Tab says why there is no 3D view. Task 1 test
   `without_a_gpu_only_the_map_is_offered`.
2. **The camera below the terrain or inside a mountain** after a fly or an orbit: it must stay at least 1.5 m above
   the ground under it. Task 2 test `the_camera_never_goes_under_the_ground`.
3. **A ray that grazes a ridge or runs along a flat valley floor** must hit the first crossing, not a later one, and
   a ray towards the sky hits nothing. Task 4 tests `a_grazing_ray_hits_the_ridge_first` and
   `a_ray_over_the_horizon_hits_nothing`.
4. **A map of 4097 × 4097 vertices** (largest project size): tiles and LOD must keep memory and the first frame
   bounded. Task 3 test `a_4097_map_builds_tiles_in_bounded_memory` (vertex buffer total under 64 MB at the coarsest
   LOD selection).
5. **A terrain stroke while roads are being fitted again**: the view keeps showing the preview, then switches to the
   new shaped terrain when the worker delivers it, never to an older one. Task 8 test
   `an_older_shaped_terrain_does_not_replace_a_newer_preview`.

---

### Task 1: wgpu backend with a fallback; views built from what the GPU offers

**Files:**
- Modify: `crates/naves/Cargo.toml` (eframe features `["default_fonts", "glow", "wgpu", "wayland", "x11"]`),
  `crates/naves/src/gui/mod.rs` (`run`, `default_views` call), `crates/naves/src/gui/viewport/mod.rs`
  (`default_views(gpu: Option<GpuInfo>)`), `NavesApp::with_views` loses `#[cfg(test)]`
- Test: `crates/naves/src/gui/tests/viewport.rs`

**Interfaces:**
- Produces: `pub struct GpuInfo { pub format: wgpu::TextureFormat, pub depth: wgpu::TextureFormat }`;
  `pub fn default_views(gpu: Option<GpuInfo>) -> Vec<Box<dyn Viewport>>` (map alone for `None`; map and the 3D view
  from Task 6 for `Some` — until Task 6 it returns the map alone for both); `NavesApp::no_3d_reason: Option<String>`
  shown in the status line when Ctrl+Tab cannot switch.
- `run` tries `Renderer::Wgpu` with `depth_buffer: 24`; on an error from `run_native` it starts again with
  `Renderer::Glow` and `no_3d_reason = Some("The 3D view needs a graphics card with Vulkan, Metal or DirectX 12: {error}")`.
  **[plan's call]** Both renderers are compiled; this costs build time, not run time.

- [ ] **Step 1: Write the failing test** `without_a_gpu_only_the_map_is_offered`: an app built with
  `default_views(None)` and `no_3d_reason = Some(..)`; Ctrl+Tab → the map is still active and the status line holds
  the reason.
- [ ] **Step 2:** FAIL. **Step 3:** implement. **Step 4:** PASS; `make deny` (record the +crates and binary size as the
  spike did, in the commit message); `make check`.
- [ ] **Step 5:** manual: `naves gui` on the example project in a headless sway starts with Vulkan (log line from
  eframe). **Step 6: Commit** `build: the GUI draws with wgpu and falls back to OpenGL`.

### Task 2: the `naves-render` crate, the camera and the Workbench input

**Files:**
- Create: `crates/naves-render/{Cargo.toml,src/lib.rs,src/camera.rs}`, `crates/naves-render/tests/camera.rs`
- Modify: root `Cargo.toml` (`glam` in `[workspace.dependencies]` if the repo uses them, else per crate), `deny.toml` only if needed

**Interfaces:**
- Produces (`f64` in metres, map frame: x east, y north, z up):
  - `pub struct Camera { pub eye: glam::DVec3, pub yaw: f64 /* radians clockwise from north */, pub pitch: f64 /*
    radians, negative looks down, clamped to ±89° */, pub fov_y: f64 /* default 60° */ }`
  - `Camera::view_proj(&self, aspect: f64, near: f64, far: f64) -> glam::Mat4` (reverse-Z, f32 for the GPU, relative
    to `eye` so that large maps keep precision **[plan's call]**), `Camera::ray(&self, ndc: glam::DVec2, aspect: f64)
    -> Ray`, `pub struct Ray { pub origin: DVec3, pub dir: DVec3 }`.
  - `pub trait Ground { fn height(&self, x: f64, y: f64) -> f64; fn pick(&self, ray: &Ray) -> Option<DVec3>; }`
    (implemented by Task 3's terrain and by test fakes).
  - `pub enum CameraInput { Look { dx: f64, dy: f64 /* pixels */ }, Pan { dx: f64, dy: f64 }, Orbit { pivot: DVec3,
    dx: f64, dy: f64 }, Dolly { towards: DVec3, steps: f64 /* wheel, signed */ }, Fly { forward: f64, right: f64, up:
    f64, dt: f64, speed: f64 } }`; `Camera::apply(&mut self, input: CameraInput, ground: &dyn Ground)`.
  - Speeds: look 0.15°/px; pan and fly scale with `max(10, height above ground)` m per second / per 100 px **[plan's
    call]**; dolly moves 15 % of the distance to `towards` per wheel step, never closer than 2 m; after every input
    the eye is lifted to `ground.height + 1.5` if lower.
  - `Camera::from_focus(center: (f64, f64), span_m: f64, ground: &dyn Ground) -> Camera` (looks at `center` from the
    south at 45° pitch, distance so that `span_m` fits the field of view) and `Camera::focus(&self, ground) ->
    ((f64, f64), f64)` (the ground point at the screen centre, the span by the same rule); `frame(&mut self, bounds:
    (DVec3, DVec3))` for F and Shift+F.

- [ ] **Step 1: Write the failing tests** (`tests/camera.rs`, a flat and a sloped fake `Ground`):
  `look_turns_in_place` (eye unchanged, yaw +15° for 100 px right); `pan_moves_in_the_camera_plane`;
  `orbit_keeps_the_distance_to_the_pivot` (within 1e-6 after 10 steps); `the_wheel_moves_towards_the_point`;
  `fly_speed_scales_with_the_height_above_ground` (same input at 20 m and 200 m above ground → 10× the distance);
  `the_camera_never_goes_under_the_ground`; `focus_round_trips` (`from_focus` then `focus` → same centre within
  0.5 m and span within 1 %); `a_ray_through_the_centre_points_where_the_camera_looks`.
- [ ] **Step 2:** FAIL. **Step 3:** review `glam` (AGENTS.md *Dependencies*), `cargo add -p naves-render glam`,
  implement. **Step 4:** PASS; `make check`.
- [ ] **Step 5: Commit** `feat: naves-render with a Workbench-style camera` (crate review in the message).

### Task 3: terrain tiles, levels of detail and culling

**Files:** Create `crates/naves-render/src/terrain.rs`; Test `crates/naves-render/tests/terrain.rs`

**Interfaces:**
- Consumes: `naves_core::heightmap::Heightmap` (`size`, `cell_m`, `h` south row first).
- Produces: `pub struct Terrain` with `Terrain::new(hm: Arc<Heightmap>) -> Terrain`; tiles of 64 × 64 cells
  **[plan's call]**, LOD `0..=4` (step 1, 2, 4, 8, 16 cells), skirts 10 m deep at tile edges against cracks;
  `Terrain::select(&self, camera: &Camera, aspect: f64) -> Vec<TileDraw>` with `pub struct TileDraw { pub tile:
  (u32, u32), pub lod: u8 }` (frustum-culled by the tile's bounding box; LOD by distance: the projected cell size
  stays above 4 px at 1080 lines); `Terrain::mesh(&self, tile, lod) -> TileMesh { positions: Vec<[f32; 3]>,
  normals: Vec<[f32; 3]>, uv: Vec<[f32; 2]> /* map-wide 0..1 */, indices: Vec<u32> }` (positions relative to the
  tile's south-west corner); `impl Ground for Terrain` (bilinear `height`; `pick` in Task 4);
  `Terrain::replace(&mut self, hm: Arc<Heightmap>, changed: Option<(Range<u32>, Range<u32>)>) -> Vec<(u32, u32)>`
  (the tiles to rebuild).

- [ ] **Step 1: Write the failing tests**: `vertex_heights_match_the_heightmap` (LOD 0 of a tile equals `hm.at`);
  `lod_drops_with_distance`; `tiles_outside_the_frustum_are_culled`; `skirts_hang_below_every_edge`;
  `replace_names_only_the_touched_tiles`; `a_4097_map_builds_tiles_in_bounded_memory` (select from far above the
  middle; the sum of `TileMesh` vertex bytes for the selection under 64 MB).
- [ ] **Step 2:** FAIL. **Step 3:** implement. **Step 4:** PASS. **Step 5: Commit** `feat: terrain tiles with levels of detail`.

### Task 4: picking on the terrain

**Files:** Modify `crates/naves-render/src/terrain.rs`; Test `crates/naves-render/tests/terrain.rs`

**Interfaces:**
- Produces: `impl Ground for Terrain { fn pick(&self, ray: &Ray) -> Option<DVec3> }`: march the ray in steps of half
  a cell through the tiles whose bounding boxes it crosses, then bisect the first crossing to 1 cm; give up beyond
  the map or after 50 km. Ray start under the ground → `None`.

- [ ] **Step 1: Write the failing tests**: `a_ray_hits_the_terrain_where_it_crosses` (sloped plane, analytic answer
  within 1 cm); `a_grazing_ray_hits_the_ridge_first` (a ridge then a lower valley floor along the ray);
  `a_ray_over_the_horizon_hits_nothing`; `a_ray_from_under_the_ground_hits_nothing`.
- [ ] **Step 2:** FAIL. **Step 3:** implement. **Step 4:** PASS. **Step 5: Commit** `feat: picking on the terrain`.

### Task 5: the wgpu renderer with per-layer drape, offscreen, and tests on lavapipe

**Files:**
- Create: `crates/naves-render/src/gpu.rs`, `crates/naves-render/src/terrain.wgsl`, `crates/naves-render/tests/gpu.rs`
- Modify: `.github/workflows/ci.yml` (install `mesa-vulkan-drivers` in the test and coverage jobs), `Makefile`
  (`test` and `coverage-check` run `cargo test -p naves-render --test gpu -- --ignored` when `NAVES_GPU_TESTS=1`,
  which CI sets)

**Interfaces:**
- Produces:
  - `pub struct Scene { pub terrain: Terrain, pub base: Drape, pub layers: Vec<Drape>, pub opacities: Vec<f32>,
    pub sky: [f32; 3] }`, `pub struct Drape { pub image: Arc<image::RgbaImage> /* whole map, north up */, pub
    generation: u64 }`. At most 8 layers **[plan's call]**.
  - `pub struct Renderer` with `Renderer::new(device: &wgpu::Device, format: wgpu::TextureFormat, depth:
    wgpu::TextureFormat) -> Renderer`, `Renderer::prepare(&mut self, device, queue, scene: &Scene, camera: &Camera,
    size: (u32, u32))` (uploads only tiles and drapes whose generation changed; opacities are a uniform),
    `Renderer::paint<'a>(&'a self, pass: &mut wgpu::RenderPass<'a>)`, `Renderer::uploads(&self) -> u64` (counter for
    tests).
  - `pub fn render_offscreen(scene: &Scene, camera: &Camera, size: (u32, u32)) -> Result<image::RgbaImage,
    RenderError>` (own instance and adapter without a surface; `RenderError::NoAdapter` when none).
  - Shader: one directional light from the fixed noon sun at the map's latitude (Lambert, ambient 0.35), base drape
    × light, then each layer blended over by its alpha × opacity; distance fog none; sky colour clear.

- [ ] **Step 1: Write the failing tests** in `tests/gpu.rs`, each `#[ignore = "needs a Vulkan device"]`:
  `a_flat_map_renders_its_base_colour` (a 64 × 64 flat map, base drape all `(200, 100, 50)`, camera from above → the
  centre pixel within 6 of the colour times the light); `a_layer_at_half_opacity_blends`; `fading_a_layer_uploads_nothing`
  (`uploads()` unchanged after changing `opacities` only); `the_same_scene_renders_the_same_bytes` (two renders equal).
  And a non-ignored `without_an_adapter_offscreen_says_so` that forces a backend set with no adapter
  (`wgpu::Backends::empty()` through a test-only option) → `Err(RenderError::NoAdapter)`.
- [ ] **Step 2:** `NAVES_GPU_TESTS=1 make test` locally (`mesa-vulkan-drivers` is installed on the maintainer's
  machine; force lavapipe with `VK_ICD_FILENAMES=/usr/share/vulkan/icd.d/lvp_icd.x86_64.json`) → FAIL.
- [ ] **Step 3:** implement. **Step 4:** PASS locally on lavapipe and on the maintainer's radv; CI change in the same
  commit. **Step 5: Commit** `feat: the 3D renderer drapes the map with one texture per layer`.

### Task 6: the 3D view in the GUI

**Files:**
- Create: `crates/naves/src/gui/viewport/terrain.rs`
- Modify: `crates/naves/src/gui/viewport/mod.rs` (`default_views`, `Viewport::fly`), `crates/naves/src/gui/mod.rs`
  (`move_view` gives held movement to `fly` first), `crates/naves/Cargo.toml` (`naves-render` path dependency within
  the workspace)
- Test: `crates/naves/src/gui/tests/viewport3d.rs`

**Interfaces:**
- Consumes: Task 1 `GpuInfo`, Tasks 2–5, phase 1a's `drag_role(…, ViewKind::ThreeD)`.
- Produces: `pub struct TerrainViewport` implementing `Viewport` (`name() == "3D view"`); `Viewport` gains
  `fn fly(&mut self, movement: &shortcuts::Movement) -> bool { false }` (default: the shell moves the focus as today);
  the 3D view returns `true` and turns the movement into `CameraInput::Fly`. The view builds its `Scene` from
  `ViewFrame`: base = `render_topdown` of the whole map at `min(4096, map px)` px, layers = `render_layer` per
  `VisibleLayer`, each re-rendered only when `frame.generation` changes (not on opacity changes). The paint callback
  holds the camera matrices and the `Scene` handle only; GPU resources live in `CallbackResources` (spike).
  `ViewEvent`s come from CPU picking (Task 4) on the pointer position, so clicks work in tests where the callback is
  never run.

- [ ] **Step 1: Write the failing tests** (`egui_kittest`, the callback built but not run, `default_views` with a fake
  `GpuInfo`): `ctrl_tab_opens_the_3d_view_at_the_same_place` (focus centre within 1 m, span within 5 %);
  `a_click_in_3d_reports_the_ground_point` (click the view centre → `ViewEvent::Click` at the focus centre within
  1 m); `a_right_drag_looks_around` (yaw changes, eye does not); `alt_left_drag_orbits`; `a_left_drag_goes_to_the_tools`
  (Press/Drag/Release reported); `holding_w_flies_forward`; `the_invert_setting_turns_the_wheel_around_in_3d`.
- [ ] **Step 2:** FAIL. **Step 3:** implement. **Step 4:** PASS; `make check`.
- [ ] **Step 5:** manual in a headless sway on the Berchtesgaden example (terrain size 2048): Ctrl+Tab, fly, orbit;
  write the frame rate seen (terrain only) into the PR description; target ≥ 60 fps (design 5.9).
- [ ] **Step 6:** `docs/manual/src/gui.md` gets a "3D view" section (the mouse table, the keys, no GPU), `shortcuts.md`
  the 3D column, CHANGELOG ("A 3D view of the map: Ctrl+Tab, with the mouse and keys of Workbench."). **Commit**
  `feat: the 3D view`.

### Task 7: the editing overlay, selection and problem markers in 3D

**Files:** Modify `crates/naves/src/gui/viewport/terrain.rs`; Test `crates/naves/src/gui/tests/viewport3d.rs`

**Interfaces:**
- Produces: `TerrainViewport::project` (the `Viewport` method) through `Camera::view_proj` (`None` behind the camera
  or outside the rect); overlay shapes (`OverlayShape::{Line, Circle, Ring, …}`) are drawn with egui's painter over
  the 3D picture by sampling each shape every 2 m on the ground (`Ground::height` + 0.3 m) and projecting
  **[plan's call: CPU-drawn, no depth test; a shape hidden behind a hill shows through]**; the selection ring and
  problem markers as on the map.

- [ ] **Step 1: Tests**: `the_brush_circle_lies_on_the_ground_in_3d` (the circle's projected points come from heights
  of the slope, not a plane); `markers_behind_the_camera_are_not_drawn`. **Step 2:** FAIL. **Step 3:** implement.
  **Step 4:** PASS. **Step 5: Commit** `feat: the editing overlay and markers in the 3D view`.

### Task 8: the shown terrain is the game's, with a live stroke preview

**Files:** Modify `crates/naves/src/gui/viewport/terrain.rs`, `crates/naves/src/gui/edit/` (the brush tool's
in-progress stroke is readable by the view), `crates/naves/src/gui/viewport/mod.rs` (`ViewFrame` gains
`shaped: Option<(Arc<Heightmap>, u64 /* generation */)>`); Test `crates/naves/src/gui/tests/viewport3d.rs`

**Interfaces:**
- Consumes: `naves_core::edits::shape::apply_terrain_edits` (to apply the in-progress stroke to a copy of the touched
  tiles), `Generated::heightmap` (the road-shaped terrain).
- Produces: the view shows `shaped` when present, `MapData::heightmap` before; while a stroke is in progress the
  touched tiles show the stroke applied to the shown terrain; the worker's existing regeneration after an edit
  delivers a new `shaped` with a higher generation, which replaces the preview; a delivery with a generation lower
  than the one the preview was made on is ignored.

- [ ] **Step 1: Tests**: `the_3d_view_shows_the_road_shaped_terrain` (with generated roads, the height under a road
  cut equals `Generated::heightmap`, not `MapData::heightmap`); `a_stroke_previews_while_dragging`;
  `a_brush_stroke_in_3d_stores_the_same_edit_as_in_2d` (the same drag in both views → equal `edits/terrain.toml`);
  `an_older_shaped_terrain_does_not_replace_a_newer_preview`.
- [ ] **Step 2:** FAIL. **Step 3:** implement. **Step 4:** PASS; `make check`; manual `gui.md` (what the 3D view shows,
  that roads are fitted again after a stroke). CHANGELOG. **Step 5: Commit** `feat: the 3D view shows the terrain the
  game gets and previews terrain strokes`.

### Task 9: finish

- [ ] **Step 1:** `make check` with `NAVES_GPU_TESTS=1`; `make coverage-check` ≥ 85 %.
- [ ] **Step 2:** manual run on the example and on Berchtesgaden 2048 in a headless sway: frame rate terrain only,
  memory, a click, a stroke; numbers into the PR description.
- [ ] **Step 3:** whole-branch review (superpowers:requesting-code-review), fix, merge to `main` and push (standing OK
  for finished, reviewed, green branches).
