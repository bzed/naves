<!--
SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
SPDX-License-Identifier: AGPL-3.0-or-later
-->

# Simple Models in the 3D View Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Buildings and props in the 3D view are drawn with the shape and textures of their models, near ones first,
with the plain box wherever a model is not loaded, tiny, over the budget or broken.

**Architecture:** `naves-export` reads a model as a `dayzmake_core::render::Scene`. `naves-render` turns that scene into a
`ModelMesh` (plain data, textures shrunk), chooses per frame which objects get their model, and draws them. The GUI
keeps a library of loaded meshes, filled by worker threads, and puts it into the `Scene`; the renderer mirrors it on the
graphics card, as it does with the object sets now.

**Tech Stack:** Rust 1.99, wgpu 30, `dayzmake-core` 0.7.3 (feature `render`), egui.

**Spec:** `docs/superpowers/specs/2026-12-26-simple-models-design.md`

## Global Constraints

- AGENTS.md in full: test first, no game data in the repository, `make fastcheck` before every commit, no `unsafe`, no
  panics on file data, `tracing` in libraries.
- Kinds drawn as models: `StandInKind::Building` and `StandInKind::Prop` only. Road, Bridge, Plant and Unknown stay as they are.
- Constants: textures at most 256 pixels a side; box at least 12 pixels on the screen; 10,000,000 triangles per frame;
  512 MiB of loaded models; at most 1,000,000 triangles per model; at most 4 threads and half of the cores.
- Texture format `Rgba8Unorm`, never sRGB: the values are written as they are, as everywhere in `naves-render`.
- Light: `SUN_ELEVATION_DEG` and `AMBIENT` as for the boxes, and after it the tone curve of dayzmake-core per channel,
  `v' = (v + sqrt(v)) / 2` for `v` from 0 to 1, as `models.wgsl` has it. Textures with cut-outs drop pixels with alpha
  below 0.5; layers ignore alpha.
- Nothing of a model is written to disk.
- Selecting, moving, placing and picking keep using the box; `pick` is not changed.
- The window has the default wgpu limits (egui): at most 4 bind groups and 16 textures per shader stage.
- Drawing tests are `#[ignore = "needs a Vulkan device"]` in `--test gpu` and run with `NAVES_GPU_TESTS=1`.
- Commits end with `Co-Authored-By: Claude Opus 5.6 <noreply@anthropic.com>`.

## Review Focus

1. **The game folder or the mod list changes while models load**: late results of the old catalogue never show; the new ones do.
   Task 5, `a_new_catalogue_drops_what_the_old_one_reads`.
2. **More different models near the camera than the memory holds**: the nearest stay, the rest are boxes, and nothing is
   read again and again. Task 5, `models_beyond_the_memory_are_not_read_in_circles`.
3. **A damaged model file makes the reader panic**: that model keeps its box, all others still load. Task 5,
   `a_panic_while_reading_costs_one_model`.
4. **A model arrives while the user does nothing**: it shows without a move of the mouse. Task 5,
   `a_read_model_repaints_the_window`.
5. **The same model in a faded and in a full layer, or under a fading layer**: each copy has the strength of its layer.
   Task 4, `one_model_in_two_sets_has_the_opacity_of_each`.

## Files

| File | Responsibility |
|---|---|
| `crates/naves-render/src/models.rs` (new) | `ModelMesh`, `ModelTexture`: from a core scene, checked, shrunk |
| `crates/naves-render/src/choose.rs` (new) | which objects are drawn as models, which models are wanted |
| `crates/naves-render/src/models_gpu.rs`, `models.wgsl` (new) | GPU copies and drawing |
| `crates/naves-render/src/objects.rs`, `objects_gpu.rs`, `objects.wgsl`, `gpu.rs` | `Instance::model`, boxes that step back, `Scene::models` |
| `crates/naves-export/src/model_mesh.rs` (new) | a model of the catalogue as a core scene |
| `crates/naves/src/gui/viewport/model_library.rs` (new) | threads, memory limit, sharing of textures |
| `crates/naves/src/gui/viewport/stand_ins.rs`, `terrain.rs`, `gui/view_presets.rs` | wiring and the switch |

---

### Task 1: A model as checked data

**Files:** Create `crates/naves-render/src/models.rs`; modify `crates/naves-render/src/lib.rs`,
`crates/naves-render/Cargo.toml` (`dayzmake-core` 0.7.3, `default-features = false`, `features = ["render"]`); test
`crates/naves-render/tests/models.rs`

**Interfaces — Produces:**

```rust
pub const MAX_TEXTURE_SIDE: u32 = 256;

#[repr(C)] // Pod, 32 bytes
pub struct ModelVertex { pub at: [f32; 3], pub normal: [i8; 4], pub uv: [f32; 2], pub uv2: [f32; 2] }

pub struct ModelTexture { /* id: u64 from a counter, hash: u64 of the first level */ }
impl ModelTexture {
    pub fn new(image: &image::RgbaImage) -> ModelTexture;     // shrinks and makes all levels down to 1 x 1
    pub fn id(&self) -> u64;
    pub fn levels(&self) -> &[image::RgbaImage];
    pub fn bytes(&self) -> u64;
    pub fn is_same_as(&self, other: &ModelTexture) -> bool;   // hash first, then the pixels of level 0
}

pub struct TextureUse { pub texture: usize, pub second_uv: bool, pub u: [f32; 3], pub v: [f32; 3] }
pub enum SurfaceLook { Plain(TextureUse), Layers { layers: [Option<TextureUse>; 4], mask: Option<TextureUse> } }
pub struct MeshSurface { pub range: std::ops::Range<u32>, pub look: SurfaceLook }

pub struct ModelMesh { /* id, vertices, indices, surfaces, textures: Vec<Arc<ModelTexture>> */ }
impl ModelMesh {
    /// `centre`: what is taken off every point of the scene, so that the matrix of an instance applies.
    pub fn from_scene(scene: &dayzmake_core::render::Scene, centre: [f32; 3]) -> Result<ModelMesh, MeshError>;
    pub fn id(&self) -> u64;
    pub fn vertices(&self) -> &[ModelVertex];
    pub fn indices(&self) -> &[u32];
    pub fn surfaces(&self) -> &[MeshSurface];
    pub fn textures(&self) -> &[Arc<ModelTexture>];
    pub fn triangles(&self) -> u64;
    pub fn geometry_bytes(&self) -> u64;
    /// Replaces each texture by what `same` gives for it.
    pub fn share(&mut self, same: impl FnMut(&Arc<ModelTexture>) -> Arc<ModelTexture>);
}
pub enum MeshError { Empty, BadSurface(usize), NotFinite, TooLarge } // thiserror
```

Decisions: a plain colour is a 1 × 1 texture, so that the shader knows textures only. `u` and `v` are the rows
`(aside[0], up[0], pos[0])` and `(aside[1], up[1], pos[1])` of the `UvTransform`. A missing first layer is replaced by the
first one there is; without any layer the surface is `Plain` grey (128, 128, 128). Equal vertices are merged. Triangles are
sorted by surface, one range per surface that is used; textures no surface uses are left out. A normal that is not finite
or zero becomes the normal of the face; a point or texture coordinate that is not finite is `NotFinite`; more than
1,000,000 triangles is `TooLarge`.

- [ ] **Step 1: Write the failing tests** with scenes built by `Triangle::new` and `Scene::new`:
  - `points_are_moved_by_the_centre`: a point (1, 2, 3) with centre (1, 1, 1) is (0, 1, 2).
  - `equal_corners_are_one_vertex`: a square of two triangles has 4 vertices and 6 indices.
  - `triangles_are_grouped_by_surface`: surfaces 1, 0, 1 give two ranges, 0..3 and 3..9.
  - `a_colour_is_a_texture_of_one_pixel`.
  - `a_large_texture_is_halved_to_256`: 1024 × 512 gives levels 256 × 128, 128 × 64, …, 1 × 1; 8 × 2 stays 8 × 2.
  - `clear_pixels_give_no_dark_rim`: a level made of one opaque white and three clear black pixels is white with alpha 64.
  - `layers_keep_their_uv_set_and_transform`, `a_missing_first_layer_is_replaced`, `no_layer_is_grey`.
  - `a_surface_that_is_not_there_is_an_error`, `a_point_that_is_not_a_number_is_an_error`, `an_empty_scene_is_an_error`,
    `a_zero_normal_is_the_one_of_the_face`.
  - `equal_textures_can_be_shared`: two meshes with the same picture; after `share` both hold the same `Arc`, and
    `is_same_as` is false for a picture that differs in one pixel.
- [ ] **Step 2:** `cargo test -p naves-render --test models` → does not compile (no `ModelMesh`).
- [ ] **Step 3: Implement.** Halve with a 2 × 2 mean whose colours are weighted by alpha, until both sides are at most 256.
- [ ] **Step 4:** the same command → all pass. `make deny` and `make fastcheck` → pass.
- [ ] **Step 5:** Commit `feat: a model of the game as checked data for the 3D view`; the message says that the crate was in the tree already
  and gets the feature `render`.

### Task 2: Reading a model of the catalogue

**Files:** Create `crates/naves-export/src/model_mesh.rs`; modify `crates/naves-export/Cargo.toml` (feature `render`),
`crates/naves-export/src/model_catalog.rs` (keep the merged `ConfigLayer` in `ModelCatalog`), `src/lib.rs`; test
`crates/naves-export/tests/model_mesh.rs`

**Interfaces — Produces:**

```rust
pub const MAX_TRIANGLES: usize = 1_000_000;
pub struct ModelScene { pub scene: dayzmake_core::render::Scene, pub centre: [f32; 3] }
pub struct ModelReader<'a> { /* &'a ModelCatalog, LookupAssets<'a> */ }
impl ModelCatalog { pub fn reader(&self) -> ModelReader<'_>; }
impl ModelReader<'_> { pub fn read(&mut self, path: &str) -> Result<ModelScene, ModelSceneError>; }
pub enum ModelSceneError { NotFound(String), Read { path: String, source: std::io::Error } } // thiserror
```

Decisions: the options are `entry_scene_options(catalogue, config, map_entry(path))` with `max_triangles` set to the
constant. `centre` is `ModelInfo::centre`, for a `reversed` entry `reversed_point` of it, the rule of `around` in
`model_catalog.rs`. Warnings of the core go to `tracing::debug!`.

- [ ] **Step 1: Write the failing tests** with synthetic installs as in `tests/model_catalog.rs`:
  - `the_scene_fits_the_box_of_the_catalogue`: for an MLOD whose box is not around its zero, the least and greatest points
    minus `centre` equal `ModelInfo::bounds` within 1 mm.
  - `a_reversed_class_fits_its_box_too`: the same with `class("Land_House", HOUSE, "reversed = 1;")` and a model with a `class`
    property; the corner that was at +x is at −x.
  - `the_texture_of_the_class_is_used`: `hiddenSelectionsTextures` with `#(argb,8,8,3)color(1,0,0,1,CO)` gives a red surface.
  - `a_texture_of_a_mod_is_found`, `an_unknown_model_is_not_found`, `a_damaged_model_is_an_error`,
    `a_missing_texture_is_grey_and_no_error`.
- [ ] **Step 2:** `cargo test -p naves-export --test model_mesh` → does not compile.
- [ ] **Step 3: Implement.** Keep the config by moving it; do not clone it.
- [ ] **Step 4:** the same command → pass; `make deny`; `make fastcheck` → pass. Note in the commit how much more memory `naves gui`
  holds with the config kept (resident size after the catalogue is read, before and after).
- [ ] **Step 5:** Commit `feat: read the shape and the textures of a model of the catalogue`.

### Task 3: The choice between model and box

**Files:** Create `crates/naves-render/src/choose.rs`; modify `crates/naves-render/src/objects.rs`, `lib.rs`, and every place that makes
an `Instance` (`stand_ins.rs`, the tests); test `crates/naves-render/tests/choose.rs`

**Interfaces — Produces:**

```rust
pub struct Instance { /* as now */ pub model: Option<Arc<str>> } // None: always a box
pub const MIN_PIXELS: f64 = 12.0;
pub const TRIANGLE_BUDGET: u64 = 10_000_000;
pub struct Chosen {
    /// Set and instance (index in `Objects::instances`), the nearest first.
    pub drawn: Vec<(usize, usize)>,
    /// Every model that is loaded or should be, each once, the most urgent first.
    pub wanted: Vec<Arc<str>>,
}
pub fn choose_models(
    camera: &Camera, size: (u32, u32), sets: &[ObjectSet], marks: &Marks,
    triangles: &dyn Fn(&str) -> Option<u64>, budget: u64,
) -> Chosen;
```

Decisions: candidates are the instances with a model in the tiles in view, without those that are gone, hidden or in a set
that is not drawn. `Objects::new` keeps a list per tile of the instances that have a model, so that plants cost nothing.
Size in pixels: longest side of the box on the map × picture height ÷ (2 × tan(fov / 2) × distance to the nearest point of that
box, at least `NEAR_M`). Selected and hovered instances (the model at the pointer is one of them) come first and are exempt from size and
budget. Then the nearest first, ties by set and index. The walk ends at the first loaded one that does not fit; a model that is not loaded
is `wanted`, costs nothing and stays a box. `stand_ins.rs` sets `model: None` everywhere in this task.

- [ ] **Step 1: Write the failing tests**:
  - `a_loaded_model_near_the_camera_is_drawn`, `one_that_is_not_loaded_is_wanted_and_a_box`, `an_instance_without_a_model_is_never_chosen`.
  - `a_box_smaller_than_12_pixels_stays_a_box`: a 10 m box, picture 1000 pixels high, fov 90°: drawn at 400 m, not at 420 m.
  - `the_nearest_come_first_until_the_budget_ends`: three models of 40 triangles, budget 100: the two nearest, and a fourth, smaller one behind
    them is not drawn either.
  - `the_selected_one_is_drawn_whatever_it_costs`: budget 0, 3 pixels.
  - `gone_hidden_and_faded_out_ones_are_neither_drawn_nor_wanted`.
  - `a_wanted_model_is_named_once`, `out_of_view_is_not_wanted`.
- [ ] **Step 2:** `cargo test -p naves-render --test choose` → does not compile.
- [ ] **Step 3: Implement.**
- [ ] **Step 4:** the same command and `make fastcheck` → pass.
- [ ] **Step 5:** Commit `feat: choose which objects of the 3D view are drawn as models`.

### Task 4: Drawing

**Files:** Create `crates/naves-render/src/models_gpu.rs`, `models.wgsl`, `crates/naves-render/tests/gpu/models.rs` (a module of
`tests/gpu.rs`, as `objects.rs` is); modify `gpu.rs`, `objects_gpu.rs`, `objects.wgsl`, and every place that makes a `Scene`

**Interfaces:**
- Consumes: Tasks 1 and 3.
- Produces:

```rust
pub type LoadedModels = Arc<BTreeMap<Arc<str>, Arc<ModelMesh>>>;
pub struct Scene { /* as now */ pub models: LoadedModels }
impl Renderer { // the same three on OffscreenRenderer
    pub fn models_drawn(&self) -> u64;      // objects, last frame
    pub fn triangles_drawn(&self) -> u64;   // of models, last frame
    pub fn is_sending_models(&self) -> bool; // more is to be sent: draw another frame
}
```

Decisions:
- The renderer holds a GPU copy of exactly what is in `scene.models`, by `ModelMesh::id`, and textures by `ModelTexture::id`. It sends only
  wanted models, in that order, and stops for the frame after 16 MiB; at least one per frame. `triangles` of `choose_models` answers for
  models that are on the card completely, so an object is a box until then.
- One indexed, instanced draw per model surface and run of instances of one set. Instance data: the three columns of the matrix, the
  position, the marks. The position goes through `eye_hi`/`eye_lo` as in `objects.wgsl`. The buffer is written again only when the choice or the marks change.
- Bind group 1 per surface: a uniform (five times `u` and `v` rows and the UV set, bits for the layers that are there), five textures and
  one repeating, trilinear sampler; unused slots get a 1 × 1 texture. Layers blend as in dayzmake-core: red of the mask to
  layer 2, then green to 3, then blue to 4.
- No culling. A normal that looks away from the eye is turned round before the light.
- Tint of marks: selected 25 %, hovered 10 % of the mark's colour.
- `objects.wgsl` gets the mark bit `MODEL = 8u`: the box is not drawn, except that a selected or hovered one draws its lines and
  discards the rest, in the `depth_only` pass too. The marks of a set are kept on the CPU and written as one range from the first to the
  last change.
- Order in `paint`: roads, boxes and models of the full sets, then per faded set depth and colour of boxes and models, then the markers.

- [ ] **Step 1: Write the failing tests** (model: a synthetic L-shaped block with a different colour on each side, box 8 × 4 × 8 m):
  - `a_model_stands_in_its_box`: turned by 30°, scaled by 1.5, leaned, and mirrored: each side's colour is at the pixel of that side's middle,
    and the ground shows where the L has no volume.
  - `a_loaded_model_replaces_its_box_and_an_absent_one_does_not`, `a_far_object_is_a_box`.
  - `the_mask_blends_the_layers`: mask black, red, green, blue shows layer 1, 2, 3, 4, with a transform that scales the UV by 2.
  - `a_hole_in_a_texture_is_a_hole`, `the_light_is_that_of_the_boxes` (white side: `AMBIENT` and sun as in `lit`; mid grey goes through the tone curve).
  - `a_selected_model_shows_the_lines_of_its_box_and_a_tint`, the same for hovered; marks send nothing again (`uploads`).
  - `a_faded_model_does_not_show_its_inside`, `one_model_in_two_sets_has_the_opacity_of_each`.
  - `a_hidden_or_gone_model_is_not_drawn`, `a_model_that_left_the_scene_is_a_box_again`.
  - `models_are_sent_a_few_per_frame`: three models of 10 MiB need more than one frame, `is_sending_models` is true until the last.
  - `a_model_far_from_the_corner_of_the_map_does_not_shake`, as the test for boxes.
- [ ] **Step 2:** `NAVES_GPU_TESTS=1 cargo test -p naves-render --test gpu -- --ignored --test-threads=1 models` → does not compile.
- [ ] **Step 3: Implement.** A shared WGSL text for `Globals` and `from_eye` avoids a second copy (`concat!` of two files).
- [ ] **Step 4:** the same command without the filter → all pass, the old ones for boxes unchanged. `make fastcheck` → pass.
- [ ] **Step 5:** Commit `feat: draw models in the 3D view`.

### Task 5: Loading, and models in the window

**Files:** Create `crates/naves/src/gui/viewport/model_library.rs`, `crates/naves/src/gui/tests/model_library.rs`; modify
`viewport/stand_ins.rs`, `viewport/terrain.rs`, `viewport/mod.rs`, `docs/manual/src/gui.md`, `CHANGELOG.md`

**Interfaces:**
- Consumes: `ModelCatalog::reader`, `ModelMesh::from_scene` and `share`, `choose_models`, `Scene::models`.
- Produces:

```rust
pub trait ModelSource: Send + Sync {
    /// Reads each of `jobs` and hands it to `done`, until there are no more.
    fn serve(&self, jobs: &mut dyn Iterator<Item = Arc<str>>, done: &mut dyn FnMut(Arc<str>, Result<ModelMesh, String>));
}
impl ModelSource for Read { /* one ModelReader for all jobs */ }

pub const MEMORY: u64 = 512 * 1024 * 1024;
pub struct ModelLibrary { /* threads, state per path, loaded: LoadedModels, memory limit */ }
impl ModelLibrary {
    pub fn new(source: Arc<dyn ModelSource>, ctx: egui::Context, threads: usize, memory: u64) -> ModelLibrary;
    pub fn poll(&mut self);                         // takes in what was read
    pub fn want(&mut self, wanted: &[Arc<str>]);    // reads what is missing, forgets what is over the limit
    pub fn loaded(&self) -> &LoadedModels;
    pub fn triangles(&self, path: &str) -> Option<u64>;
    pub fn is_reading(&self) -> bool;
}
```

Decisions:
- No shared queue: each thread has a channel and at most two jobs; `want` gives out the first wanted models that are neither loaded, being
  read nor failed. A result calls `ctx.request_repaint()`. Dropping the library closes the channels; the threads are not waited for.
- `serve` runs in `catch_unwind`: a panic marks the job in work as failed, and `serve` starts again.
- A failed model is told once with `tracing::warn!` and not read again by this library.
- Equal textures become one `Arc` in `poll`. Memory: geometry plus each texture once. `want` walks the wanted models, nearest
  first, and stops reading once those loaded reach the limit; models not wanted go first, the longest unwanted before the others.
- The library belongs to one `Arc<Read>` and is made new when that changes (`Same`). `TerrainViewport::sync` calls `poll`, `choose_models` with
  `TRIANGLE_BUDGET` and the size of the view in pixels, `want`, and puts `loaded` into the scene.
- `shape_of` in `stand_ins.rs` gives buildings and props that the catalogue knows their path as `Instance::model`.
- `SceneCallback` gets the context and asks for another frame while `is_sending_models`.

- [ ] **Step 1: Write the failing tests** with a fake `ModelSource` that waits for a signal per model (no sleeping, `run_until` with its guard):
  - `the_nearest_wanted_model_is_read_first`, `a_model_is_read_once`, `a_failed_model_is_not_read_again_and_told_once`.
  - `equal_textures_are_held_once`: two models with one picture count it once.
  - `the_longest_unwanted_model_goes_first`, `models_beyond_the_memory_are_not_read_in_circles`: limit for two of three wanted models; after 20 rounds of
    `poll` and `want` the third was read at most once.
  - `a_panic_while_reading_costs_one_model`, `a_read_model_repaints_the_window`, `a_new_catalogue_drops_what_the_old_one_reads`.
  - In the window with the synthetic game of `tests/stand_ins.rs`: `houses_and_props_are_models_and_nothing_else` (house, tower, barrel, rock,
    railway track and culvert pipe, which are props, yes; oak, road, bridge and unknown model no), `the_model_at_the_pointer_is_read_first`,
    `a_placed_house_shows_its_model_without_a_build`.
- [ ] **Step 2:** `cargo test -p naves model_library` → does not compile.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Manual and changelog.** `gui.md`: "Objects as boxes" becomes "Objects": what is a model, when a box is shown instead (far, loading, very
  many, unreadable), that a click and **Place** use the box; correct the sentences that say "until real models are drawn"; adjust
  the words on the selected and the hanging object. `CHANGELOG.md`, *Added*: "The 3D view shows buildings and props, also those of
  mods, with their shape and textures instead of a plain box."
- [ ] **Step 5:** `cargo test -p naves`, `make docs`, `make fastcheck` → pass.
- [ ] **Step 6:** Commit `feat: buildings and props look like themselves in the 3D view`.

### Task 6: The switch

**Files:** Modify `crates/naves-core/src/prefs.rs` (`MapPrefs`), `crates/naves/src/gui/view_presets.rs`, `viewport/mod.rs` (`ObjectInputs::models_on:
bool`), `viewport/terrain.rs`, `docs/manual/src/gui.md`, `docs/manual/src/settings.md`, `CHANGELOG.md`; test
`crates/naves/src/gui/tests/view_presets.rs`, `crates/naves-core/tests` where the preferences are tested

**Interfaces — Produces:** `MapPrefs::plain_boxes: bool`, default `false`, left out of the file while `false`.

- [ ] **Step 1:** `/frontend-design:frontend-design` for the button: under the compass rose, 3D view only, as wide as the rose, label *Models*, pressed while
  models are on, tooltip "Show buildings and props as models instead of boxes"; the pressed state differs in more than its hue.
- [ ] **Step 2: Write the failing tests:** `old_preferences_have_models_on`, `plain_boxes_is_kept_in_the_preferences`, `the_button_is_in_the_3d_view_only`,
  `without_models_nothing_is_read_and_every_object_is_a_box`, `switched_on_again_they_come_back`.
- [ ] **Step 3:** `cargo test -p naves view_presets` → fails.
- [ ] **Step 4: Implement.** Off: the scene gets an empty map and `want` an empty list; what is loaded goes by the memory rule.
- [ ] **Step 5:** tests, `make docs`, `make fastcheck` → pass. Commit `feat: a switch between models and plain boxes in the 3D view`.

### Task 7: Measure and compare with the game

**Files:** Modify `crates/naves/src/gui/tests/stand_ins_real.rs` (ignored, reads the install); create
`docs/research/2026-12-26-simple-models-check.md`

- [ ] **Step 1:** Extend the real-data check: wait until nothing is read or sent, save pictures `village` (400 houses of the game, 30 m apart, placed on the example
  map) and `house` (one, near), print models and triangles drawn, median frame time at 2560 × 1440, bytes loaded, and the time from the first frame to
  the last model.
- [ ] **Step 2:** Run it with `--release` on a copy of the example project, on both graphics chips (`MESA_VK_DEVICE_SELECT` chooses), in the capped scope of the memory
  rules, not while a game runs. Goal: at most 33 ms on the weak chip with 400 houses, terrain, roads and plants. If it is
  missed, lower `TRIANGLE_BUDGET` until it is met and say so in the note.
- [ ] **Step 3:** Compare one house in the game (`tools/ingame-check`) with the view from the same camera: position, direction and mirroring agree. Pictures with game
  content stay out of the repository.
- [ ] **Step 4:** Write the note with the numbers, `make fastcheck`, commit `docs: the simple models of the 3D view measured and compared with the game`.
