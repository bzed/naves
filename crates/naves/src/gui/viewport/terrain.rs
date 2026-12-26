// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The 3D view: the map as terrain with a free camera, drawn by `naves-render`.
//!
//! The GPU is touched only inside the paint callback (`prepare` and `paint`), which runs when the window paints:
//! the view itself holds the camera and the scene on the CPU, so that picking, the camera and the events work
//! (and are tested) without a GPU. `naves build` and `naves mcp` never get here.

use std::collections::BTreeMap;
use std::ops::Range;
use std::sync::{Arc, RwLock};

use eframe::egui::{self, PointerButton};
use eframe::egui_wgpu;
use eframe::wgpu;
use naves_core::edits::{Stroke, TerrainEdits, apply_terrain_edits};
use naves_core::heightmap::{Heightmap, MapGeo};
use naves_core::imagery::TileImagery;
use naves_core::render::{MapLayer, Overlay, RenderRequest, render_layer, render_topdown};
use naves_render::{
    Camera, CameraInput, DEPTH_CLEAR, DVec2, DVec3, Drape, Ground, Hit, LoadedModels, MAX_LAYERS,
    Marks, ObjectKey, ObjectLook, ObjectSet, Renderer, Scene, StandInKind, TRIANGLE_BUDGET,
    Terrain, Tiling, ViewPreset, choose_models,
};

use super::gizmo::GizmoPointer;
use super::map::{OverlayScreen, layer_data, paint_overlay};
use super::model_library::{self, ModelLibrary, ModelSource};
use super::stand_ins::{self, Ghost, Site, StandIns};
use super::{
    DragRole, Footing, GpuInfo, Pointed, ViewEvent, ViewFocus, ViewFrame, ViewKind, Viewport,
    WorldPoint, drag_role, zoom_factor,
};
use crate::gui::edit::gizmo::{Eye, Gizmo};
use crate::gui::models::Read;
use crate::gui::shortcuts::{Movement, PAN_VIEWS_PER_S, ZOOM_PER_S};

/// The depth buffer of the view's own picture. The window's format has 24 bits for a whole number: with the near plane
/// at the front of all of them that leaves steps of some centimetres at 500 m and of half a metre at 2 km, too coarse
/// for a road that lies on the ground. A float keeps the steps small far away (reverse-Z).
const SCENE_DEPTH: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;
/// The widest picture of the whole map that the 3D view drapes over the terrain.
const MAX_DRAPE_PX: u32 = 4096;
/// The colour of the sky: light, a little blue, so that the horizon reads against the ground.
const SKY: [f32; 3] = [0.62, 0.72, 0.84];
/// One wheel step moves the camera this fraction of the way (the camera's own constant, `ln` of it is what the
/// wheel's zoom factor is turned into).
const DOLLY_KEEP: f64 = 0.85;
/// The fly speed (a factor) stays within these limits.
const FLY_SPEED_RANGE: (f64, f64) = (0.05, 50.0);

/// A map pixel count the draping picture is rendered at: the vertices of the map, at most [`MAX_DRAPE_PX`].
fn drape_px(vertices: u32) -> u32 {
    vertices.clamp(1, MAX_DRAPE_PX)
}

/// The box the map fills: x and y from 0 to the map size, z from the lowest to the highest height.
fn map_bounds(heights: &Heightmap) -> (DVec3, DVec3) {
    let size = f64::from(heights.size) * f64::from(heights.cell_m);
    let (low, high) = heights.min_max();
    (
        DVec3::new(0.0, 0.0, f64::from(low)),
        DVec3::new(size, size, f64::from(high)),
    )
}

/// The map as terrain, with a Workbench-style camera.
pub struct TerrainViewport {
    gpu: GpuInfo,
    camera: Option<Camera>,
    pending: Option<ViewFocus>,
    /// The preset asked for before there was a scene to put it on.
    pending_preset: Option<ViewPreset>,
    scene: Option<Arc<RwLock<Scene>>>,
    /// The heightmap the scene's terrain was made from.
    heights: Option<Arc<Heightmap>>,
    /// The terrain a stroke in progress (or one not saved and read back yet) makes, and the generation of the
    /// edits it stands for.
    preview: Option<Preview>,
    /// The terrain a stroke in progress starts from.
    stroke_base: Option<Arc<Heightmap>>,
    /// The stroke the preview shows.
    last_stroke: Option<Stroke>,
    /// The base picture, and what it was made for.
    base: Option<((Overlay, u64), Drape)>,
    /// One picture per layer, and the generation it was made for.
    layers: BTreeMap<MapLayer, (u64, Drape)>,
    /// The boxes that stand for the objects.
    stand_ins: StandIns,
    /// The models that the objects are drawn as, read on threads, and the catalogue it belongs to.
    models: Option<ModelLibrary>,
    models_of: Option<stand_ins::Same<Read>>,
    /// No model at all, for the scene while there is no catalogue to read one from.
    no_models: LoadedModels,
    /// The identity of the box of what is acted on, which is drawn and not picked.
    ghost_set: Option<u64>,
    /// Boxes to show in place of them.
    #[cfg(test)]
    fixed_objects: Option<Arc<naves_render::Objects>>,
    /// Gives every picture its own number, so that the renderer sees a slot change its content.
    drape_clock: u64,
    /// The point an Alt drag turns round.
    pivot: Option<DVec3>,
    /// Whether the left drag in progress orbits (and is not for the tools).
    orbiting: bool,
    /// The last ground point a press or drag of the tools reported: where the release goes when the pointer
    /// is over nothing by then.
    drag_at: Option<WorldPoint>,
    /// Whether the press that began the left drag in progress was sent: the tools see none of a drag otherwise.
    press_sent: bool,
    /// What the pointer does with the gizmo.
    gizmo: GizmoPointer,
    /// Whether the wheel's scroll in progress began with Alt: it turns something and does not move the camera, also what
    /// egui has left of it once Alt is up.
    wheel_turns: bool,
    /// How fast the movement keys fly, 1 is normal; the wheel changes it while the right button is down.
    fly_speed: f64,
    /// How many pictures were rendered so far.
    renders: u64,
}

impl TerrainViewport {
    /// A 3D view that draws into a target of the window's formats.
    #[must_use]
    pub fn new(gpu: GpuInfo) -> Self {
        Self {
            gpu,
            camera: None,
            pending: None,
            pending_preset: None,
            scene: None,
            heights: None,
            preview: None,
            stroke_base: None,
            last_stroke: None,
            base: None,
            layers: BTreeMap::new(),
            stand_ins: StandIns::default(),
            models: None,
            models_of: None,
            no_models: LoadedModels::default(),
            ghost_set: None,
            #[cfg(test)]
            fixed_objects: None,
            drape_clock: 0,
            pivot: None,
            orbiting: false,
            drag_at: None,
            press_sent: false,
            gizmo: GizmoPointer::default(),
            wheel_turns: false,
            fly_speed: 1.0,
            renders: 0,
        }
    }

    fn next_drape(&mut self, image: image::RgbaImage) -> Drape {
        self.drape_clock += 1;
        Drape {
            image: Arc::new(image),
            generation: self.drape_clock,
        }
    }

    /// Brings the scene up to date with `frame`: the terrain when the heights are new, the pictures when their
    /// generation is, and the opacities always. `None` while the map cannot be shown.
    fn sync(&mut self, ctx: &egui::Context, frame: &ViewFrame<'_>) -> Option<Arc<RwLock<Scene>>> {
        let shown = self.choose_heights(frame);
        let heights = &shown;
        let fresh_heights = self
            .heights
            .as_ref()
            .is_none_or(|h| !Arc::ptr_eq(h, heights));
        let changed = self
            .heights
            .as_ref()
            .filter(|_| fresh_heights)
            .and_then(|old| changed_range(old, heights));
        if self.scene.is_none() {
            let scene = Scene {
                terrain: Terrain::new(Arc::clone(heights)),
                base: Drape {
                    image: Arc::new(image::RgbaImage::new(1, 1)),
                    generation: 0,
                },
                layers: Vec::new(),
                opacities: Vec::new(),
                sky: SKY,
                objects: Vec::new(),
                look: ObjectLook::default(),
                marks: Marks::default(),
                models: LoadedModels::default(),
            };
            self.scene = Some(Arc::new(RwLock::new(scene)));
        } else if fresh_heights && let Some(Ok(mut scene)) = self.scene.as_ref().map(|s| s.write())
        {
            // `replace` keeps the revision clock going; only the tiles of what changed are made again
            scene.terrain.replace(Arc::clone(heights), changed);
        }
        self.heights = Some(Arc::clone(heights));
        let scene = Arc::clone(self.scene.as_ref()?);
        let (extent, tiling) = {
            let scene = scene.read().ok()?;
            (scene.terrain.extent_m(), Tiling::from(&scene.terrain))
        };
        if extent <= 0.0 {
            return None;
        }
        let request = RenderRequest {
            x0: 0.0,
            y0: 0.0,
            x1: extent,
            y1: extent,
            px: drape_px(heights.size),
            overlay: frame.base,
        };
        let key = (frame.base, frame.generation);
        if self.base.as_ref().is_none_or(|(k, _)| *k != key)
            && let Ok(image) = render_topdown(
                heights,
                &request,
                Some(&frame.data.surfaces),
                frame
                    .data
                    .imagery
                    .as_ref()
                    .map(|loaded| TileImagery {
                        composite: &loaded.composite,
                        project: frame.project,
                    })
                    .as_ref(),
            )
        {
            let drape = self.next_drape(image);
            self.base = Some((key, drape));
            self.renders += 1;
        }
        let (drapes, opacities) = self.layer_drapes(frame, &request);
        let mut objects = self.boxes(ctx, frame, heights, tiling);
        let ghost = self
            .stand_ins
            .ghost(&frame.objects, &Self::ground(frame, heights, tiling));
        self.ghost_set = ghost.as_ref().map(|set| set.objects.id());
        let let_go = self.stand_ins.let_go(&frame.objects);
        objects.extend(ghost);
        self.renew_models(ctx, frame.objects.models);
        let mut guard = scene.write().ok()?;
        guard.objects = objects;
        guard.look = stand_ins::look(ctx.pixels_per_point());
        guard.marks.clone_from(&frame.objects.shown.marks);
        let hanging = matches!(frame.objects.ghost, Some(Ghost::Hanging(_)));
        mark_the_ghost(&mut guard, let_go, hanging);
        if let Some((_, base)) = &self.base {
            guard.base = base.clone();
        }
        guard.layers = drapes;
        guard.opacities = opacities;
        drop(guard);
        Some(scene)
    }

    /// Makes the library the models are read with new when the catalogue changed: what the old one still reads never
    /// shows.
    fn renew_models(&mut self, ctx: &egui::Context, read: Option<&Arc<Read>>) {
        let of = stand_ins::Same::of(read);
        if self.models_of.as_ref() == Some(&of) {
            return;
        }
        self.models = read.map(|read| {
            let source: Arc<dyn ModelSource> = read.clone();
            ModelLibrary::new(source, ctx.clone(), model_threads(), model_library::MEMORY)
        });
        self.models_of = Some(of);
    }

    /// Takes in what the threads read, chooses the models of this frame with the camera that this frame has, and puts
    /// them into the scene. It runs once the camera is final, so that the frame that opens the view or jumps to
    /// another place reads what stands in front of it instead of what stood in front of the last frame.
    ///
    /// `models_on` is off while the boxes are wanted: nothing is wanted then, no thread starts, and the scene shows no
    /// model at all. The library keeps what it has, so that the switch back shows it in the same frame.
    fn models_now(
        &mut self,
        scene: &Arc<RwLock<Scene>>,
        camera: &Camera,
        rect: egui::Rect,
        ctx: &egui::Context,
        models_on: bool,
    ) {
        let Ok(mut guard) = scene.write() else {
            return;
        };
        let models = match &mut self.models {
            Some(library) => {
                library.poll();
                if models_on {
                    let chosen = {
                        let triangles = |path: &str| library.triangles(path);
                        choose_models(
                            camera,
                            picture_size(rect, ctx.pixels_per_point()),
                            &guard.objects,
                            &guard.marks,
                            &triangles,
                            TRIANGLE_BUDGET,
                        )
                    };
                    library.want(&chosen.wanted);
                    library.loaded().clone()
                } else {
                    library.want(&[]);
                    Arc::clone(&self.no_models)
                }
            }
            None => Arc::clone(&self.no_models),
        };
        guard.models = models;
    }

    /// The pictures of the layers over the base map, drawn again when their generation is new, and their opacities.
    fn layer_drapes(
        &mut self,
        frame: &ViewFrame<'_>,
        request: &RenderRequest,
    ) -> (Vec<Drape>, Vec<f32>) {
        let mut drapes = Vec::new();
        let mut opacities = Vec::new();
        // the objects stand on the ground as boxes; their outlines on it would only be a dark blur beside them
        let layers = frame.layers.iter();
        let layers = layers.filter(|l| l.layer != MapLayer::Objects);
        for visible in layers.take(MAX_LAYERS) {
            let stale = self
                .layers
                .get(&visible.layer)
                .is_none_or(|(g, _)| *g != frame.generation);
            if stale && let Ok(image) = render_layer(visible.layer, &layer_data(frame), request) {
                let drape = self.next_drape(image);
                self.layers.insert(visible.layer, (frame.generation, drape));
                self.renders += 1;
            }
            if let Some((_, drape)) = self.layers.get(&visible.layer) {
                drapes.push(drape.clone());
                opacities.push(visible.opacity);
            }
        }
        (drapes, opacities)
    }

    /// The boxes of the objects on the terrain `heights`, which is cut as `tiling` says.
    fn boxes(
        &mut self,
        ctx: &egui::Context,
        frame: &ViewFrame<'_>,
        heights: &Arc<Heightmap>,
        tiling: Tiling,
    ) -> Vec<ObjectSet> {
        #[cfg(test)]
        if let Some(fixed) = &self.fixed_objects {
            return vec![ObjectSet::new(Arc::clone(fixed), 1.0)];
        }
        let ground = Self::ground(frame, heights, tiling);
        self.stand_ins.update(ctx, &frame.objects, &ground)
    }

    /// The terrain the boxes stand on.
    fn ground<'a>(
        frame: &ViewFrame<'_>,
        heights: &'a Arc<Heightmap>,
        tiling: Tiling,
    ) -> stand_ins::Ground<'a> {
        stand_ins::Ground {
            shown: heights,
            dragging: frame.stroke.is_some(),
            tiling,
            height_scale: frame.project.scale.height,
        }
    }

    /// The terrain to show: the newest of what the roads shaped, what the map data holds and what a stroke in
    /// progress makes of it. A terrain made from older edits than the one shown never replaces it.
    fn choose_heights(&mut self, frame: &ViewFrame<'_>) -> Arc<Heightmap> {
        let (real, real_gen) = real_terrain(frame);
        // the preview ends when the real terrain has caught up with it, or when its stroke was never saved
        if self.preview.as_ref().is_some_and(|p| {
            p.generation <= real_gen || (frame.stroke.is_none() && frame.edits_gen < p.generation)
        }) {
            self.preview = None;
        }
        match frame.stroke {
            None => {
                self.stroke_base = None;
                self.last_stroke = None;
            }
            Some(preview) if self.last_stroke.as_ref() != Some(&preview.stroke) => {
                let shown = self
                    .preview
                    .as_ref()
                    .map_or(real.clone(), |p| Arc::clone(&p.heights));
                let base = Arc::clone(self.stroke_base.get_or_insert(shown));
                if let Some(heights) = stroke_on(&base, frame, &preview.stroke) {
                    self.preview = Some(Preview {
                        generation: frame.edits_gen + 1,
                        heights: Arc::new(heights),
                    });
                }
                self.last_stroke = Some(preview.stroke.clone());
            }
            Some(_) => {}
        }
        self.preview
            .as_ref()
            .map_or(real, |p| Arc::clone(&p.heights))
    }

    fn point(at: DVec3) -> WorldPoint {
        WorldPoint { x: at.x, y: at.y }
    }

    /// Runs `f` with the terrain, when there is one.
    fn with_ground<R>(&self, f: impl FnOnce(&Terrain) -> R) -> Option<R> {
        let scene = self.scene.as_ref()?.read().ok()?;
        Some(f(&scene.terrain))
    }
}

/// A terrain made from a stroke that is not in the map data yet.
struct Preview {
    /// The generation of the edits it stands for.
    generation: u64,
    heights: Arc<Heightmap>,
}

/// The terrain the map and the roads make, without a stroke in progress, and the generation of its edits: what the
/// roads shaped, however old its edits (a refit in progress must not drop the cuts and embankments; a stroke is kept
/// on top until the refit has caught up with it), and the map data's only when there are no roads.
fn real_terrain(frame: &ViewFrame<'_>) -> (Arc<Heightmap>, u64) {
    let shaped = frame.shaped.as_ref();
    let shown = shaped_or(shaped.map(|(shaped, _)| shaped), &frame.data.heightmap);
    let generation = shaped
        .filter(|(shaped, _)| Arc::ptr_eq(shaped, &shown))
        .map_or(frame.terrain_gen, |(_, generation)| *generation);
    (shown, generation)
}

/// The terrain the roads `shaped`, where it is of the grid of the map `data`, else that.
pub(in crate::gui) fn shaped_or(
    shaped: Option<&Arc<Heightmap>>,
    data: &Arc<Heightmap>,
) -> Arc<Heightmap> {
    let shaped = shaped.filter(|shaped| {
        shaped.size == data.size && shaped.cell_m.to_bits() == data.cell_m.to_bits()
    });
    Arc::clone(shaped.unwrap_or(data))
}

/// The gizmo the editor offers, at the zero of the object on the shown `heights`.
fn gizmo_of(frame: &ViewFrame<'_>, heights: &Heightmap) -> Option<Gizmo> {
    let offer = frame.gizmo?;
    let (source, _) = frame.objects.source?;
    let site = Site {
        frame: &source.frame,
        map_size_m: source.map_size_m,
        height_scale: frame.project.scale.height,
    };
    Some(Gizmo {
        anchor: stand_ins::zero_of(&offer.subject, &site, heights)?,
        axes: offer.axes,
        handles: offer.handles.clone(),
    })
}

/// `base` with `stroke` applied, as the build applies it.
fn stroke_on(base: &Heightmap, frame: &ViewFrame<'_>, stroke: &Stroke) -> Option<Heightmap> {
    let geo = MapGeo::new(frame.project).ok()?;
    let mut edits = TerrainEdits::default();
    edits.strokes.push(stroke.clone());
    let mut heights = base.clone();
    // a stroke that misses the map is reported by the build, not here
    apply_terrain_edits(
        &mut heights,
        &frame.data.dem,
        &edits,
        stroke.stage,
        &geo,
        &frame.project.scale,
        &|_| true,
    );
    Some(heights)
}

/// The columns and rows of the vertices that differ between two heightmaps of the same grid, or `None` when the
/// grids differ.
fn changed_range(old: &Heightmap, new: &Heightmap) -> Option<(Range<u32>, Range<u32>)> {
    if old.size != new.size
        || old.cell_m.to_bits() != new.cell_m.to_bits()
        || old.h.len() != new.h.len()
    {
        return None;
    }
    let size = usize::try_from(old.size).ok().filter(|&s| s > 0)?;
    let mut cols: Option<(u32, u32)> = None;
    let mut rows: Option<(u32, u32)> = None;
    for (row, (a, b)) in old.h.chunks(size).zip(new.h.chunks(size)).enumerate() {
        let Some(first) = a
            .iter()
            .zip(b)
            .position(|(x, y)| x.to_bits() != y.to_bits())
        else {
            continue;
        };
        let last = a
            .iter()
            .zip(b)
            .rposition(|(x, y)| x.to_bits() != y.to_bits())
            .unwrap_or(first);
        let row = u32::try_from(row).ok()?;
        let (first, last) = (u32::try_from(first).ok()?, u32::try_from(last).ok()?);
        cols = Some(cols.map_or((first, last), |(lo, hi)| (lo.min(first), hi.max(last))));
        rows = Some(rows.map_or((row, row), |(lo, hi)| (lo.min(row), hi.max(row))));
    }
    Some(match (cols, rows) {
        (Some((c0, c1)), Some((r0, r1))) => (c0..c1 + 1, r0..r1 + 1),
        _ => (0..0, 0..0),
    })
}

/// The near plane of the picture the renderer draws; what is closer than this is not seen.
const NEAR_M: f64 = 0.5;
/// The far plane the overlay's matrix is made with (only the sign of depth matters here).
const FAR_M: f64 = 100_000.0;
/// How far above the ground the overlay is laid, so that it does not sink into it.
const OVERLAY_LIFT_M: f64 = 0.3;
/// The overlay follows the ground in steps of at most this many metres.
const OVERLAY_STEP_M: f64 = 2.0;
/// No segment is cut into more pieces than this (a shape across the whole map stays bounded).
const MAX_STEPS_PER_SEGMENT: u32 = 2000;

/// Where the world position `at` is on the screen inside `rect` for `camera`, whatever the rect holds, or `None` for
/// what is behind the camera or too close to it. This is the matrix the renderer draws with.
pub(in crate::gui) fn screen_of(
    camera: &Camera,
    rect: egui::Rect,
    at: DVec3,
) -> Option<egui::Pos2> {
    let (width, height) = (f64::from(rect.width()), f64::from(rect.height()));
    if width < 1.0 || height < 1.0 {
        return None;
    }
    let m = camera.view_proj(width / height, NEAR_M, FAR_M);
    let clip = m * (at - camera.eye).as_vec3().extend(1.0);
    if !clip.is_finite() || f64::from(clip.w) < NEAR_M {
        return None;
    }
    let (right, up) = (clip.x / clip.w, clip.y / clip.w);
    Some(egui::pos2(
        rect.left() + f32::midpoint(right, 1.0) * rect.width(),
        rect.top() + f32::midpoint(-up, 1.0) * rect.height(),
    ))
}

/// `points` laid on the ground, a little above it, every 2 m or finer, as runs of screen points. A run ends where the
/// path goes behind the camera. Hills do not hide it: it is drawn without a depth test.
pub(in crate::gui) fn ground_runs(
    camera: &Camera,
    rect: egui::Rect,
    ground: &dyn Ground,
    points: &[WorldPoint],
) -> Vec<Vec<egui::Pos2>> {
    let mut runs: Vec<Vec<egui::Pos2>> = Vec::new();
    let mut run: Vec<egui::Pos2> = Vec::new();
    let mut add = |at: WorldPoint, runs: &mut Vec<Vec<egui::Pos2>>| {
        let p = DVec3::new(at.x, at.y, ground.height(at.x, at.y) + OVERLAY_LIFT_M);
        match screen_of(camera, rect, p) {
            Some(pos) => run.push(pos),
            None if !run.is_empty() => runs.push(std::mem::take(&mut run)),
            None => {}
        }
    };
    for (i, to) in points.iter().enumerate() {
        match i.checked_sub(1).and_then(|j| points.get(j)) {
            Some(from) if to.x.is_finite() && to.y.is_finite() => {
                let length = (to.x - from.x).hypot(to.y - from.y);
                // `ceil` of a finite length over 2 m, clamped, fits a u32
                #[expect(
                    clippy::cast_possible_truncation,
                    clippy::cast_sign_loss,
                    reason = "clamped first"
                )]
                let steps = ((length / OVERLAY_STEP_M)
                    .ceil()
                    .clamp(1.0, f64::from(MAX_STEPS_PER_SEGMENT)))
                    as u32;
                for k in 1..=steps {
                    let t = f64::from(k) / f64::from(steps);
                    add(
                        WorldPoint {
                            x: from.x + (to.x - from.x) * t,
                            y: from.y + (to.y - from.y) * t,
                        },
                        &mut runs,
                    );
                }
            }
            Some(_) => {}
            None => add(*to, &mut runs),
        }
    }
    if !run.is_empty() {
        runs.push(run);
    }
    runs
}

/// The overlay of the 3D view: laid on the ground and seen through the camera.
struct GroundScreen<'a> {
    camera: &'a Camera,
    rect: egui::Rect,
    ground: &'a Terrain,
}

impl OverlayScreen for GroundScreen<'_> {
    fn point(&self, at: WorldPoint) -> Option<egui::Pos2> {
        let p = DVec3::new(at.x, at.y, self.ground.height(at.x, at.y) + OVERLAY_LIFT_M);
        screen_of(self.camera, self.rect, p)
    }

    fn runs(&self, points: &[WorldPoint]) -> Vec<Vec<egui::Pos2>> {
        ground_runs(self.camera, self.rect, self.ground, points)
    }
}

/// The screen position `pos` inside `rect` as normalised device coordinates: x right, y up, both -1 to 1.
pub(in crate::gui) fn ndc(rect: egui::Rect, pos: egui::Pos2) -> DVec2 {
    let (w, h) = (f64::from(rect.width()), f64::from(rect.height()));
    DVec2::new(
        f64::from(pos.x - rect.left()) / w * 2.0 - 1.0,
        1.0 - f64::from(pos.y - rect.top()) / h * 2.0,
    )
}

/// What the held movement keys ask of the camera. The shell's [`Movement`] speaks of map fractions per frame;
/// the signs are the keys held, and how far it is from "no move" says how long the frame was and how fast.
fn fly_input(movement: &Movement, fly_speed: f64) -> CameraInput {
    let sign = |v: f64| {
        if v > 0.0 {
            1.0
        } else if v < 0.0 {
            -1.0
        } else {
            0.0
        }
    };
    // seconds times speed factor, from whichever axis is held
    let scale = (movement.pan.0.abs().max(movement.pan.1.abs()) / PAN_VIEWS_PER_S)
        .max(movement.zoom.ln().abs() / ZOOM_PER_S.ln());
    CameraInput::Fly {
        forward: sign(movement.pan.1),
        right: sign(movement.pan.0),
        // Q goes down and E up, as in Workbench: a zoom factor above 1 is Q
        up: -sign(movement.zoom.ln()),
        dt: scale,
        speed: fly_speed,
    }
}

/// Where the view is on the screen and what it looks at: enough to turn a pointer position into what is under it.
struct Lens<'a> {
    rect: egui::Rect,
    aspect: f64,
    ground: &'a Terrain,
    /// The heights the terrain is made of.
    heights: &'a Heightmap,
    objects: Vec<ObjectSet>,
}

impl Lens<'_> {
    /// The ground point under the screen position `pos`.
    fn pick(&self, camera: &Camera, pos: egui::Pos2) -> Option<DVec3> {
        self.ground
            .pick(&camera.ray(ndc(self.rect, pos), self.aspect))
    }

    /// The ground point under `pos`, also behind an object ([`None`] where there is no ground), and the nearest thing
    /// there.
    fn pointed(&self, camera: &Camera, pos: egui::Pos2) -> Option<(Option<WorldPoint>, Pointed)> {
        let ray = camera.seen_ray(ndc(self.rect, pos), self.aspect);
        let picked = naves_render::pick(&ray, self.ground, &self.objects)?;
        let footing = match picked.kind {
            None | Some(StandInKind::Road) => Footing::Here,
            Some(StandInKind::Building | StandInKind::Bridge | StandInKind::Prop) if picked.up => {
                Footing::Top(self.heights.sample_game(picked.at.x, picked.at.y))
            }
            Some(_) if picked.ground.is_some() => Footing::Behind,
            Some(_) => Footing::Nowhere,
        };
        let on = Pointed {
            at: TerrainViewport::point(picked.at),
            z: Some(picked.at.z),
            hit: picked.hit,
            footing,
            has_ground: picked.ground.is_some(),
        };
        Some((picked.ground.map(TerrainViewport::point), on))
    }
}

impl TerrainViewport {
    /// The mouse moves the camera: the right button looks, the middle one pans, Alt and the left button orbit round
    /// the point under the cursor where the drag began, the wheel moves towards the point under the cursor (and,
    /// with the right button down, sets the fly speed).
    fn navigate(
        &mut self,
        ui: &egui::Ui,
        response: &egui::Response,
        camera: &mut Camera,
        lens: &Lens<'_>,
        invert_zoom: bool,
    ) {
        let modifiers = ui.input(|i| i.modifiers);
        let primary = PointerButton::Primary;
        let delta = response.drag_delta();
        let (dx, dy) = (f64::from(delta.x), f64::from(delta.y));
        if response.drag_started_by(primary) {
            // the end of the drag before may have gone to another view
            self.press_sent = false;
            self.drag_at = None;
            self.orbiting = drag_role(primary, modifiers, ViewKind::ThreeD) == DragRole::Orbit;
            self.pivot = if self.orbiting {
                let down = ui.input(|i| i.pointer.press_origin());
                down.and_then(|pos| lens.pick(camera, pos))
            } else {
                None
            };
        }
        for button in [PointerButton::Secondary, PointerButton::Middle, primary] {
            if !response.dragged_by(button) {
                continue;
            }
            let input = match drag_role(button, modifiers, ViewKind::ThreeD) {
                DragRole::Look => Some(CameraInput::Look { dx, dy }),
                DragRole::Pan => Some(CameraInput::Pan { dx, dy }),
                DragRole::Orbit => self
                    .pivot
                    .filter(|_| self.orbiting)
                    .map(|pivot| CameraInput::Orbit { pivot, dx, dy }),
                DragRole::Tool => None,
            };
            if let Some(input) = input {
                camera.apply(input, lens.ground);
            }
        }
        if let Some(pos) = response.hover_pos() {
            let scroll = f64::from(ui.input(|i| i.smooth_scroll_delta.y));
            let notch = |event: &egui::Event| match event {
                egui::Event::MouseWheel { modifiers, .. } => Some(modifiers.alt),
                _ => None,
            };
            if let Some(alt) = ui.input(|i| i.events.iter().rev().find_map(notch)) {
                self.wheel_turns = alt;
            }
            if scroll != 0.0 && !modifiers.alt && !self.wheel_turns {
                let factor = zoom_factor(scroll, invert_zoom);
                if ui.input(|i| i.pointer.secondary_down()) {
                    self.fly_speed =
                        (self.fly_speed / factor).clamp(FLY_SPEED_RANGE.0, FLY_SPEED_RANGE.1);
                } else if let Some(towards) = lens.pick(camera, pos) {
                    let steps = factor.ln() / DOLLY_KEEP.ln();
                    camera.apply(CameraInput::Dolly { towards, steps }, lens.ground);
                }
            }
        }
    }

    /// The drag in progress is one of the gizmo: neither the tools nor the camera get anything of it.
    fn leave_the_drag(&mut self, ui: &egui::Ui) {
        self.press_sent = false;
        self.drag_at = None;
        self.orbiting = false;
        self.pivot = None;
        // nor does what is left of a turn of the wheel move the camera after it
        let is_wheel = |event: &egui::Event| matches!(event, egui::Event::MouseWheel { .. });
        self.wheel_turns |= ui.input(|i| i.events.iter().any(is_wheel));
    }

    /// What the tools see: the ground point under the pointer and what is on it, for every kind of click and for the
    /// left drag (unless it orbits, is one of the gizmo, or began where there is no ground).
    fn events(
        &mut self,
        ui: &egui::Ui,
        response: &egui::Response,
        camera: &Camera,
        lens: &Lens<'_>,
        is_the_gizmos: bool,
    ) -> Vec<ViewEvent> {
        let modifiers = ui.input(|i| i.modifiers);
        let primary = PointerButton::Primary;
        // a hover or a click without ground behind an object is at the point on the object; a press or a drag needs
        // the ground, so that a tool's drag does not jump between the ground and what stands against the sky
        let at = |pos: egui::Pos2| {
            let (ground, on) = lens.pointed(camera, pos)?;
            Some((ground.unwrap_or(on.at), on))
        };
        let on_ground = |pos: egui::Pos2| {
            let (ground, on) = lens.pointed(camera, pos)?;
            Some((ground?, on))
        };
        let mut events = Vec::new();
        match response.hover_pos() {
            Some(pos) => {
                let hover = at(pos).map(|(at, on)| ViewEvent::Hover { at, on });
                events.push(hover.unwrap_or(ViewEvent::Left));
            }
            None if !response.hovered() => events.push(ViewEvent::Left),
            None => {}
        }
        if let Some(pos) = response.interact_pointer_pos() {
            let tool = !self.orbiting && !is_the_gizmos;
            if tool && response.drag_started_by(primary) {
                let down = ui.input(|i| i.pointer.press_origin()).unwrap_or(pos);
                let down = on_ground(down);
                self.drag_at = down.as_ref().map(|(at, _)| *at);
                self.press_sent = down.is_some();
                events.extend(down.map(|(at, on)| ViewEvent::Press { at, modifiers, on }));
            }
            if tool
                && self.press_sent
                && response.dragged_by(primary)
                && let Some((at, on)) = on_ground(pos)
            {
                self.drag_at = Some(at);
                events.push(ViewEvent::Drag { at, modifiers, on });
            }
            // a click on the gizmo is for nothing behind it, and what the buttons do during its drag is no click
            let through = !is_the_gizmos && !self.gizmo.is_on_a_handle();
            if through && response.clicked() {
                events.extend(at(pos).map(|(at, on)| ViewEvent::Click { at, modifiers, on }));
            }
            if !is_the_gizmos && response.secondary_clicked() {
                events.extend(at(pos).map(|(at, on)| ViewEvent::SecondaryClick {
                    at,
                    modifiers,
                    on,
                }));
            }
            if through && response.double_clicked() {
                events.extend(at(pos).map(|(at, on)| ViewEvent::DoubleClick { at, modifiers, on }));
            }
        }
        if response.drag_stopped_by(primary) {
            // a release must end the tool's drag, also over the horizon
            let release = match response
                .interact_pointer_pos()
                .and_then(|pos| lens.pointed(camera, pos))
            {
                Some((Some(at), on)) => Some((at, on)),
                here => self.drag_at.map(|at| {
                    let nothing = Pointed {
                        at,
                        z: None,
                        hit: Hit::None,
                        footing: Footing::Here,
                        has_ground: false,
                    };
                    (at, here.map_or(nothing, |(_, on)| on))
                }),
            };
            if self.press_sent
                && let Some((at, on)) = release
            {
                events.push(ViewEvent::Release { at, modifiers, on });
            }
            self.drag_at = None;
            self.press_sent = false;
            self.orbiting = false;
            self.pivot = None;
        }
        events
    }
}

impl Viewport for TerrainViewport {
    fn name(&self) -> &'static str {
        "3D view"
    }

    fn kind(&self) -> ViewKind {
        ViewKind::ThreeD
    }

    fn show(
        &mut self,
        ui: &mut egui::Ui,
        rect: egui::Rect,
        frame: &ViewFrame<'_>,
    ) -> Vec<ViewEvent> {
        let (w, h) = (f64::from(rect.width()), f64::from(rect.height()));
        if w < 1.0 || h < 1.0 {
            return Vec::new();
        }
        let Some(scene) = self.sync(ui.ctx(), frame) else {
            return Vec::new();
        };
        let Ok(guard) = scene.read() else {
            return Vec::new();
        };
        let ground = &guard.terrain;
        let Some(heights) = self.heights.clone() else {
            return Vec::new();
        };
        let mut camera = self.camera.take().unwrap_or_else(|| {
            if let Some(preset) = self.pending_preset.take() {
                let bounds = self.heights.as_deref().map_or_else(
                    || {
                        (
                            DVec3::ZERO,
                            DVec3::new(ground.extent_m(), ground.extent_m(), 0.0),
                        )
                    },
                    map_bounds,
                );
                return Camera::preset(preset, bounds, ground);
            }
            let focus = self.pending.take().unwrap_or_else(|| {
                let size = ground.extent_m();
                ViewFocus {
                    center: WorldPoint {
                        x: size / 2.0,
                        y: size / 2.0,
                    },
                    span_m: size,
                }
            });
            Camera::from_focus((focus.center.x, focus.center.y), focus.span_m, ground)
        });
        let lens = Lens {
            rect,
            aspect: w / h,
            ground,
            heights: &heights,
            objects: guard
                .objects
                .iter()
                .filter(|set| Some(set.objects.id()) != self.ghost_set)
                .cloned()
                .collect(),
        };
        let response = ui.allocate_rect(rect, egui::Sense::click_and_drag());
        let gizmo = gizmo_of(frame, &heights);
        let body = frame.gizmo.and_then(|offer| offer.body.as_ref());
        let of_the_gizmo = self.gizmo.events(
            ui,
            &response,
            &Eye { camera, rect },
            (gizmo.as_ref(), body),
            |pos| Some(lens.pointed(&camera, pos)?.1),
        );
        let is_its_drag = self.gizmo.holds() || !of_the_gizmo.is_empty();
        if is_its_drag {
            self.leave_the_drag(ui);
        } else {
            self.navigate(ui, &response, &mut camera, &lens, frame.invert_zoom);
        }
        let mut events = self.events(ui, &response, &camera, &lens, is_its_drag);
        events.extend(of_the_gizmo);
        let overlay = GroundScreen {
            camera: &camera,
            rect,
            ground,
        };
        // over the picture the callback draws: the painter keeps the order the shapes were added in
        let ppp = ui.ctx().pixels_per_point();
        let callback = SceneCallback {
            scene: Arc::clone(&scene),
            camera,
            size: picture_size(rect, ppp),
            gpu: self.gpu,
            ctx: ui.ctx().clone(),
        };
        ui.painter()
            .add(egui_wgpu::Callback::new_paint_callback(rect, callback));
        paint_overlay(ui, rect, frame.overlay, &overlay);
        drop(guard);
        // the models of this frame, with the camera of this frame: the callback draws them after this
        self.models_now(&scene, &camera, rect, ui.ctx(), frame.objects.models_on);
        if let Some(gizmo) = gizmo {
            let dragging = frame.gizmo.is_some_and(|offer| offer.dragging);
            let shapes = self.gizmo.shapes(&gizmo, &Eye { camera, rect }, dragging);
            ui.painter().with_clip_rect(rect).extend(shapes);
        }

        self.camera = Some(camera);
        events
    }

    fn shown_heights(&self) -> Option<Arc<Heightmap>> {
        self.heights.clone()
    }

    #[cfg(test)]
    fn terrain_height(&self, at: WorldPoint) -> Option<f64> {
        self.with_ground(|ground| naves_render::Ground::height(ground, at.x, at.y))
    }

    #[cfg(test)]
    fn tile_revision(&self, tile: (u32, u32)) -> Option<u64> {
        self.with_ground(|ground| ground.revision(tile))
    }

    fn focus(&self) -> Option<ViewFocus> {
        match &self.camera {
            Some(camera) => {
                let ((x, y), span_m) = self.with_ground(|g| camera.focus(g))?;
                Some(ViewFocus {
                    center: WorldPoint { x, y },
                    span_m,
                })
            }
            None => self.pending,
        }
    }

    fn set_focus(&mut self, focus: ViewFocus) {
        let from_focus = |ground: &Terrain| {
            Camera::from_focus((focus.center.x, focus.center.y), focus.span_m, ground)
        };
        match self.with_ground(from_focus) {
            Some(camera) if self.camera.is_some() => self.camera = Some(camera),
            _ => self.pending = Some(focus),
        }
    }

    fn has_presets(&self) -> bool {
        true
    }

    fn show_preset(&mut self, preset: ViewPreset) -> bool {
        let Some(heights) = self.heights.clone() else {
            // no terrain yet: the preset is put on the first one that shows
            self.pending_preset = Some(preset);
            return true;
        };
        let camera =
            self.with_ground(|ground| Camera::preset(preset, map_bounds(&heights), ground));
        match camera {
            Some(camera) => self.camera = Some(camera),
            None => self.pending_preset = Some(preset),
        }
        true
    }

    fn project(&self, at: WorldPoint, rect: egui::Rect) -> Option<egui::Pos2> {
        let camera = self.camera?;
        let height = self.with_ground(|g| g.height(at.x, at.y))?;
        screen_of(&camera, rect, DVec3::new(at.x, at.y, height)).filter(|pos| rect.contains(*pos))
    }

    fn reset(&mut self) {
        self.camera = None;
        self.pending = None;
        self.pending_preset = None;
        self.drag_at = None;
        self.press_sent = false;
        self.gizmo.reset();
        self.scene = None;
        self.heights = None;
        self.stand_ins = StandIns::default();
        self.invalidate();
    }

    fn invalidate(&mut self) {
        self.base = None;
        self.layers.clear();
    }

    fn fly(&mut self, movement: &Movement) -> bool {
        let input = fly_input(movement, self.fly_speed);
        if let Some(camera) = &mut self.camera {
            let Some(scene) = self.scene.as_ref().and_then(|s| s.read().ok()) else {
                return true;
            };
            camera.apply(input, &scene.terrain);
        }
        true
    }

    #[cfg(test)]
    fn renders(&self) -> u64 {
        self.renders
    }

    #[cfg(test)]
    fn holds_picture(&self) -> bool {
        self.base.is_some()
    }

    #[cfg(test)]
    fn camera(&self) -> Option<Camera> {
        self.camera
    }

    #[cfg(test)]
    fn set_camera(&mut self, camera: Camera) {
        self.camera = Some(camera);
    }

    #[cfg(test)]
    fn set_objects(&mut self, instances: Vec<naves_render::Instance>) {
        let objects = self.with_ground(|ground| naves_render::Objects::new(instances, ground));
        self.fixed_objects = objects.map(Arc::new);
    }

    #[cfg(test)]
    fn scene(&self) -> Option<Arc<RwLock<Scene>>> {
        self.scene.clone()
    }

    #[cfg(test)]
    fn model_library(&self) -> Option<&ModelLibrary> {
        self.models.as_ref()
    }

    #[cfg(test)]
    fn set_inline_objects(&mut self, count: usize) {
        self.stand_ins.inline = count;
    }
}

/// The marks of what is acted on: its box is blue while it hangs at the pointer, and the box it was let go at takes the
/// marks of the one that is drawn in its place.
fn mark_the_ghost(scene: &mut Scene, let_go: Option<ObjectKey>, hanging: bool) {
    if let Some(key) = let_go {
        // as during the drag that has just ended
        for selected in &mut scene.marks.selected {
            if *selected == key {
                *selected = stand_ins::GHOST;
            }
        }
        scene.marks.hidden = Some(key);
    }
    if hanging {
        scene.marks.hovered = Some(stand_ins::GHOST);
    }
}

/// The threads that read models: at most four, and half of what the machine has.
fn model_threads() -> usize {
    let cores = std::thread::available_parallelism().map_or(1, std::num::NonZeroUsize::get);
    (cores / 2).clamp(1, 4)
}

/// The size of the view's picture in the window's pixels, which the renderer and the choice of the models take.
fn picture_size(rect: egui::Rect, scale: f32) -> (u32, u32) {
    (to_px(rect.width() * scale), to_px(rect.height() * scale))
}

/// Window pixels, at least 1.
fn to_px(v: f32) -> u32 {
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "clamped to 1..=16384 first"
    )]
    let px = v.round().clamp(1.0, 16384.0) as u32;
    px
}

/// What the window's paint pass needs for one frame: the camera and a handle to the scene. The GPU resources are
/// in the window's `CallbackResources`, created by the first `prepare`.
struct SceneCallback {
    scene: Arc<RwLock<Scene>>,
    camera: Camera,
    size: (u32, u32),
    gpu: GpuInfo,
    /// To ask for the frame that sends the models that are loaded and not on the card yet.
    ctx: egui::Context,
}

/// The renderer and the texture it draws into, kept between frames.
struct GpuState {
    renderer: Renderer,
    blit: wgpu::RenderPipeline,
    layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    target: Option<Target>,
}

struct Target {
    size: (u32, u32),
    colour: wgpu::TextureView,
    depth: wgpu::TextureView,
    bind_group: wgpu::BindGroup,
}

impl GpuState {
    fn new(device: &wgpu::Device, queue: &wgpu::Queue, gpu: GpuInfo) -> Self {
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("naves 3d blit"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("naves 3d blit"),
            source: wgpu::ShaderSource::Wgsl(include_str!("blit.wgsl").into()),
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("naves 3d blit"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let blit = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("naves 3d blit"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &module,
                entry_point: Some("vs_main"),
                compilation_options: wgpu::PipelineCompilationOptions::default(),
                buffers: &[],
            },
            primitive: wgpu::PrimitiveState::default(),
            // the window's pass has a depth buffer (cleared to 1): this pipeline must name its format, and
            // neither tests nor writes
            depth_stencil: Some(wgpu::DepthStencilState {
                format: gpu.depth,
                depth_write_enabled: Some(false),
                depth_compare: Some(wgpu::CompareFunction::Always),
                stencil: wgpu::StencilState::default(),
                bias: wgpu::DepthBiasState::default(),
            }),
            multisample: wgpu::MultisampleState::default(),
            fragment: Some(wgpu::FragmentState {
                module: &module,
                entry_point: Some("fs_main"),
                compilation_options: wgpu::PipelineCompilationOptions::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: gpu.format,
                    blend: None,
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        });
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("naves 3d blit"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..wgpu::SamplerDescriptor::default()
        });
        Self {
            renderer: Renderer::new(device, queue, gpu.format, SCENE_DEPTH),
            blit,
            layout,
            sampler,
            target: None,
        }
    }

    /// The colour and depth textures for a view of `size`, made again when the size changed; the size they have.
    fn ensure_target(
        &mut self,
        device: &wgpu::Device,
        gpu: GpuInfo,
        size: (u32, u32),
    ) -> (u32, u32) {
        let limit = device.limits().max_texture_dimension_2d;
        let size = (size.0.clamp(1, limit), size.1.clamp(1, limit));
        if self.target.as_ref().is_none_or(|t| t.size != size) {
            let extent = wgpu::Extent3d {
                width: size.0,
                height: size.1,
                depth_or_array_layers: 1,
            };
            let texture = |format, usage| {
                device
                    .create_texture(&wgpu::TextureDescriptor {
                        label: Some("naves 3d"),
                        size: extent,
                        mip_level_count: 1,
                        sample_count: 1,
                        dimension: wgpu::TextureDimension::D2,
                        format,
                        usage,
                        view_formats: &[],
                    })
                    .create_view(&wgpu::TextureViewDescriptor::default())
            };
            let colour = texture(
                gpu.format,
                wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            );
            let depth = texture(SCENE_DEPTH, wgpu::TextureUsages::RENDER_ATTACHMENT);
            let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("naves 3d blit"),
                layout: &self.layout,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: wgpu::BindingResource::TextureView(&colour),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::Sampler(&self.sampler),
                    },
                ],
            });
            self.target = Some(Target {
                size,
                colour,
                depth,
                bind_group,
            });
        }
        size
    }
}

impl egui_wgpu::CallbackTrait for SceneCallback {
    /// Draws the scene into a texture of its own, with a depth buffer of its own (the window's is cleared for
    /// egui's 2D order, not for reverse-Z).
    fn prepare(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        _screen: &egui_wgpu::ScreenDescriptor,
        encoder: &mut wgpu::CommandEncoder,
        resources: &mut egui_wgpu::CallbackResources,
    ) -> Vec<wgpu::CommandBuffer> {
        if resources.get::<GpuState>().is_none() {
            resources.insert(GpuState::new(device, queue, self.gpu));
        }
        let Some(state) = resources.get_mut::<GpuState>() else {
            return Vec::new();
        };
        let Ok(scene) = self.scene.read() else {
            return Vec::new();
        };
        let size = state.ensure_target(device, self.gpu, self.size);
        state
            .renderer
            .prepare(device, queue, &scene, &self.camera, size);
        // a model that is loaded but not on the card yet comes with the frames that follow
        if state.renderer.is_sending_models() {
            self.ctx.request_repaint();
        }
        let Some(target) = &state.target else {
            return Vec::new();
        };
        let [red, green, blue] = scene.sky.map(f64::from);
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("naves 3d"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &target.colour,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color {
                        r: red,
                        g: green,
                        b: blue,
                        a: 1.0,
                    }),
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: &target.depth,
                depth_ops: Some(wgpu::Operations {
                    load: wgpu::LoadOp::Clear(DEPTH_CLEAR),
                    store: wgpu::StoreOp::Discard,
                }),
                stencil_ops: None,
            }),
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        state.renderer.paint(&mut pass);
        Vec::new()
    }

    fn paint(
        &self,
        _info: egui::PaintCallbackInfo,
        pass: &mut wgpu::RenderPass<'static>,
        resources: &egui_wgpu::CallbackResources,
    ) {
        let Some(state) = resources.get::<GpuState>() else {
            return;
        };
        let Some(target) = &state.target else {
            return;
        };
        pass.set_pipeline(&state.blit);
        pass.set_bind_group(0, &target.bind_group, &[]);
        pass.draw(0..3, 0..1);
    }
}

/// The paint callback on a real wgpu device (lavapipe in CI), without a window: the callback is run the way the
/// window's paint pass runs it, into a texture that is read back. `#[ignore]`d like the renderer's drawing tests;
/// `make test` and `make cover` run them with `NAVES_GPU_TESTS=1` (the module name is the filter).
#[cfg(test)]
mod gpu_callback {
    use super::*;
    use egui_wgpu::CallbackTrait as _;
    use image::{Rgba, RgbaImage};

    const SIZE: (u32, u32) = (64, 64);

    fn info() -> GpuInfo {
        GpuInfo {
            format: wgpu::TextureFormat::Rgba8Unorm,
            depth: wgpu::TextureFormat::Depth24Plus,
        }
    }

    /// A device and queue, or `None` (with a message) when there is no adapter and CI does not demand one.
    #[expect(clippy::print_stderr, reason = "the skip message is the point")]
    fn device() -> Option<(wgpu::Device, wgpu::Queue)> {
        let instance =
            wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle_from_env());
        let adapter = pollster_block(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::None,
            force_fallback_adapter: false,
            compatible_surface: None,
            apply_limit_buckets: false,
        }));
        let Ok(adapter) = adapter else {
            assert!(
                std::env::var("NAVES_GPU_TESTS").as_deref() != Ok("1"),
                "NAVES_GPU_TESTS=1 but there is no Vulkan adapter"
            );
            eprintln!("SKIP: no Vulkan adapter (set NAVES_GPU_TESTS=1 to make this a failure)");
            return None;
        };
        match pollster_block(adapter.request_device(&wgpu::DeviceDescriptor {
            label: Some("naves callback test"),
            required_limits: adapter.limits(),
            ..wgpu::DeviceDescriptor::default()
        })) {
            Ok(pair) => Some(pair),
            Err(e) => panic!("no device: {e}"),
        }
    }

    /// Runs a future that finishes without outside help (the adapter and device requests do on native targets).
    fn pollster_block<F: std::future::Future>(future: F) -> F::Output {
        let mut future = std::pin::pin!(future);
        let mut cx = std::task::Context::from_waker(std::task::Waker::noop());
        loop {
            if let std::task::Poll::Ready(v) = future.as_mut().poll(&mut cx) {
                return v;
            }
            std::thread::yield_now();
        }
    }

    fn scene(base: [u8; 4]) -> Arc<RwLock<Scene>> {
        let hm = Arc::new(Heightmap {
            size: 65,
            cell_m: 1.0,
            h: vec![10.0; 65 * 65],
        });
        Arc::new(RwLock::new(Scene {
            terrain: Terrain::new(hm),
            base: Drape {
                image: Arc::new(image::RgbaImage::from_pixel(8, 8, Rgba(base))),
                generation: 1,
            },
            layers: Vec::new(),
            opacities: Vec::new(),
            sky: SKY,
            objects: Vec::new(),
            look: ObjectLook::default(),
            marks: Marks::default(),
            models: LoadedModels::default(),
        }))
    }

    fn from_above() -> Camera {
        Camera {
            eye: DVec3::new(32.0, 32.0, 80.0),
            pitch: -89.0_f64.to_radians(),
            ..Camera::default()
        }
    }

    fn at_the_sky() -> Camera {
        Camera {
            eye: DVec3::new(32.0, 32.0, 80.0),
            pitch: 60.0_f64.to_radians(),
            ..Camera::default()
        }
    }

    fn callback(scene: &Arc<RwLock<Scene>>, camera: Camera, size: (u32, u32)) -> SceneCallback {
        in_a_window(scene, camera, size, egui::Context::default())
    }

    /// The same with the context of the frame, which the callback asks for a repaint of.
    fn in_a_window(
        scene: &Arc<RwLock<Scene>>,
        camera: Camera,
        size: (u32, u32),
        ctx: egui::Context,
    ) -> SceneCallback {
        SceneCallback {
            scene: Arc::clone(scene),
            camera,
            size,
            gpu: info(),
            ctx,
        }
    }

    /// One frame as the window makes it: `prepare` on the frame's encoder, then `paint` inside the window's pass
    /// (cleared to black, with a depth buffer cleared to 1), read back as a picture of `size`.
    #[expect(clippy::too_many_lines, reason = "one frame of the window, in order")]
    fn frame(
        (device, queue): &(wgpu::Device, wgpu::Queue),
        resources: &mut egui_wgpu::CallbackResources,
        callback: &SceneCallback,
        size: (u32, u32),
    ) -> RgbaImage {
        let extent = wgpu::Extent3d {
            width: size.0,
            height: size.1,
            depth_or_array_layers: 1,
        };
        let make = |format, usage| {
            device.create_texture(&wgpu::TextureDescriptor {
                label: Some("window"),
                size: extent,
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage,
                view_formats: &[],
            })
        };
        let colour = make(
            wgpu::TextureFormat::Rgba8Unorm,
            wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        );
        let depth = make(
            wgpu::TextureFormat::Depth24Plus,
            wgpu::TextureUsages::RENDER_ATTACHMENT,
        );
        let row = size.0 * 4;
        let padded = row.next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
        let readback = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("readback"),
            size: u64::from(padded) * u64::from(size.1),
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        let screen = egui_wgpu::ScreenDescriptor {
            size_in_pixels: [size.0, size.1],
            pixels_per_point: 1.0,
        };
        let extra = callback.prepare(device, queue, &screen, &mut encoder, resources);
        assert!(extra.is_empty());
        {
            let colour_view = colour.create_view(&wgpu::TextureViewDescriptor::default());
            let depth_view = depth.create_view(&wgpu::TextureViewDescriptor::default());
            let mut pass = encoder
                .begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("window"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: &colour_view,
                        depth_slice: None,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                            store: wgpu::StoreOp::Store,
                        },
                    })],
                    depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                        view: &depth_view,
                        depth_ops: Some(wgpu::Operations {
                            load: wgpu::LoadOp::Clear(1.0),
                            store: wgpu::StoreOp::Discard,
                        }),
                        stencil_ops: None,
                    }),
                    timestamp_writes: None,
                    occlusion_query_set: None,
                    multiview_mask: None,
                })
                .forget_lifetime();
            let rect = egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(
                    f32::from(u16::try_from(size.0).unwrap()),
                    f32::from(u16::try_from(size.1).unwrap()),
                ),
            );
            let info = egui::PaintCallbackInfo {
                viewport: rect,
                clip_rect: rect,
                pixels_per_point: 1.0,
                screen_size_px: [size.0, size.1],
            };
            callback.paint(info, &mut pass, resources);
        }
        encoder.copy_texture_to_buffer(
            colour.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &readback,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(padded),
                    rows_per_image: None,
                },
            },
            extent,
        );
        queue.submit([encoder.finish()]);
        readback.slice(..).map_async(wgpu::MapMode::Read, |r| {
            r.unwrap();
        });
        device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
        let mapped = readback.slice(..).get_mapped_range().unwrap();
        let mut pixels = Vec::new();
        for line in mapped.chunks(padded as usize).take(size.1 as usize) {
            pixels.extend_from_slice(&line[..row as usize]);
        }
        drop(mapped);
        readback.unmap();
        RgbaImage::from_raw(size.0, size.1, pixels).unwrap()
    }

    fn centre(img: &RgbaImage) -> [u8; 4] {
        img.get_pixel(img.width() / 2, img.height() / 2).0
    }

    fn near(got: u8, want: f32) -> bool {
        (f32::from(got) - want).abs() <= 6.0
    }

    fn light() -> f32 {
        naves_render::AMBIENT
            + (1.0 - naves_render::AMBIENT) * naves_render::SUN_ELEVATION_DEG.to_radians().sin()
    }

    /// A model of `triangles` triangles, which the renderer draws in the place of the box of its instance.
    fn a_model_of(triangles: usize) -> Arc<naves_render::ModelMesh> {
        let corners = (0..triangles).map(|i| {
            #[expect(
                clippy::cast_precision_loss,
                reason = "a few hundred thousand triangles"
            )]
            let x = i as f32 * 0.01;
            let points = [[x, 0.0, 0.0], [x + 1.0, 0.0, 0.0], [x, 1.0, 0.0]];
            dayzmake_core::render::Triangle::new(
                points,
                [[0.0, 0.0, 1.0]; 3],
                [[0.0, 0.0], [1.0, 0.0], [0.0, 1.0]],
                0,
            )
        });
        let drawn = dayzmake_core::render::Scene::new(
            corners.collect(),
            vec![dayzmake_core::render::Surface::Colour([200, 100, 50, 255])],
        );
        Arc::new(naves_render::ModelMesh::from_scene(&drawn, [0.0; 3]).unwrap())
    }

    /// A model of one triangle, which the renderer draws in the place of the box of its instance.
    fn a_model() -> Arc<naves_render::ModelMesh> {
        a_model_of(1)
    }

    /// A model that takes more than the bytes of one frame, so that a frame with it and another one leaves it for the
    /// frame after.
    fn a_model_over_a_frame() -> Arc<naves_render::ModelMesh> {
        let model = a_model_of(400_000);
        assert!(
            model.geometry_bytes() > 16 * 1024 * 1024,
            "the model takes {} bytes",
            model.geometry_bytes()
        );
        model
    }

    /// An instance of a building that stands at the middle of the view and draws `path`.
    fn house(key: u64, path: &Arc<str>) -> naves_render::Instance {
        naves_render::Instance {
            key: naves_render::ObjectKey::Placed(key),
            matrix: [
                [1.0, 0.0, 0.0, 0.0],
                [0.0, 0.0, 1.0, 0.0],
                [0.0, 1.0, 0.0, 0.0],
                [32.0, 32.0, 10.0, 1.0],
            ],
            bbox_min: [-10.0, 0.0, -10.0],
            bbox_max: [10.0, 4.0, 10.0],
            kind: naves_render::StandInKind::Building,
            lift: [0.0; 4],
            model: Some(Arc::clone(path)),
        }
    }

    /// From close above the middle of the map, with the box of an instance large in the picture.
    fn close_above() -> Camera {
        Camera {
            eye: DVec3::new(32.0, 32.0, 40.0),
            pitch: -89.0_f64.to_radians(),
            ..Camera::default()
        }
    }

    #[test]
    #[ignore = "needs a Vulkan device"]
    fn gpu_callback_asks_for_the_frame_that_sends_the_models() {
        let Some(gpu) = device() else { return };
        let scene = scene([200, 100, 50, 255]);
        let house_path: Arc<str> = Arc::from("dz\\structures\\residential\\house.p3d");
        let barn_path: Arc<str> = Arc::from("dz\\structures\\residential\\barn.p3d");
        {
            let mut s = scene.write().unwrap();
            let objects = naves_render::Objects::new(vec![house(1, &house_path)], &s.terrain);
            s.look = stand_ins::look(1.0);
            s.objects = vec![ObjectSet::new(Arc::new(objects), 1.0)];
            s.models = Arc::new(BTreeMap::from([(Arc::clone(&house_path), a_model())]));
        }
        let frames = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let ctx = egui::Context::default();
        let waited = Arc::clone(&frames);
        ctx.set_repaint_observer(move |_| {
            waited.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        });
        let cb = in_a_window(&scene, close_above(), SIZE, ctx);
        let mut resources = egui_wgpu::CallbackResources::default();
        let asked = |frames: &Arc<std::sync::atomic::AtomicUsize>| {
            frames.load(std::sync::atomic::Ordering::SeqCst)
        };
        frame(&gpu, &mut resources, &cb, SIZE);
        assert_eq!(
            asked(&frames),
            0,
            "the only model of the frame was sent in it: nothing is left to wait for"
        );
        // a second house stands in the scene, and its model is too large for the frame that sends the first
        {
            let mut s = scene.write().unwrap();
            let objects = naves_render::Objects::new(
                vec![house(1, &house_path), house(2, &barn_path)],
                &s.terrain,
            );
            s.objects = vec![ObjectSet::new(Arc::new(objects), 1.0)];
            s.models = Arc::new(BTreeMap::from([
                (Arc::clone(&house_path), a_model()),
                (Arc::clone(&barn_path), a_model_over_a_frame()),
            ]));
        }
        frame(&gpu, &mut resources, &cb, SIZE);
        assert!(
            asked(&frames) > 0,
            "the callback asks for the frame that sends the model that is still missing"
        );
    }

    #[test]
    #[ignore = "needs a Vulkan device"]
    fn gpu_callback_draws_the_terrain_and_the_sky_into_the_window_pass() {
        let Some(gpu) = device() else { return };
        let scene = scene([200, 100, 50, 255]);
        let mut resources = egui_wgpu::CallbackResources::default();
        let ground = frame(
            &gpu,
            &mut resources,
            &callback(&scene, from_above(), SIZE),
            SIZE,
        );
        let [red, green, blue, alpha] = centre(&ground);
        let lit = light();
        assert!(
            near(red, 200.0 * lit)
                && near(green, 100.0 * lit)
                && near(blue, 50.0 * lit)
                && alpha == 255,
            "the ground is the base colour in the sun: {:?}",
            centre(&ground)
        );
        let sky = frame(
            &gpu,
            &mut resources,
            &callback(&scene, at_the_sky(), SIZE),
            SIZE,
        );
        let [r, g, b, _] = centre(&sky);
        assert!(
            near(r, SKY[0] * 255.0) && near(g, SKY[1] * 255.0) && near(b, SKY[2] * 255.0),
            "looking up shows the sky colour: {:?}",
            centre(&sky)
        );
    }

    #[test]
    #[ignore = "needs a Vulkan device"]
    fn gpu_callback_draws_the_boxes_of_the_objects() {
        let Some(gpu) = device() else { return };
        let scene = scene([200, 100, 50, 255]);
        let house = naves_render::Instance {
            key: naves_render::ObjectKey::Placed(1),
            matrix: [
                [1.0, 0.0, 0.0, 0.0],
                [0.0, 0.0, 1.0, 0.0],
                [0.0, 1.0, 0.0, 0.0],
                [32.0, 32.0, 10.0, 1.0],
            ],
            bbox_min: [-10.0, 0.0, -10.0],
            bbox_max: [10.0, 4.0, 10.0],
            kind: naves_render::StandInKind::Building,
            lift: [0.0; 4],
            model: None,
        };
        {
            let mut scene = scene.write().unwrap();
            let objects = naves_render::Objects::new(vec![house], &scene.terrain);
            scene.look = stand_ins::look(1.0);
            scene.objects = vec![ObjectSet::new(Arc::new(objects), 1.0)];
        }
        let mut resources = egui_wgpu::CallbackResources::default();
        let picture = frame(
            &gpu,
            &mut resources,
            &callback(&scene, from_above(), SIZE),
            SIZE,
        );
        let [r, g, b, _] = crate::gui::theme::map_objects::BUILDING.to_array();
        let want = [r, g, b].map(|v| f32::from(v) * light());
        let got = centre(&picture);
        assert!(
            got.iter().zip(want).all(|(&got, want)| near(got, want)),
            "{got:?} is not {want:?}"
        );
    }

    #[test]
    #[ignore = "needs a Vulkan device"]
    fn gpu_callback_makes_its_target_again_when_the_size_changes() {
        let Some(gpu) = device() else { return };
        let scene = scene([200, 100, 50, 255]);
        let mut resources = egui_wgpu::CallbackResources::default();
        let first = frame(
            &gpu,
            &mut resources,
            &callback(&scene, from_above(), SIZE),
            SIZE,
        );
        assert_eq!(first.dimensions(), SIZE);
        let size_of_target = |r: &egui_wgpu::CallbackResources| {
            r.get::<GpuState>()
                .and_then(|s| s.target.as_ref().map(|t| t.size))
        };
        assert_eq!(size_of_target(&resources), Some(SIZE));
        let wide = (96, 40);
        let second = frame(
            &gpu,
            &mut resources,
            &callback(&scene, from_above(), wide),
            wide,
        );
        assert_eq!(second.dimensions(), wide);
        assert_eq!(size_of_target(&resources), Some(wide));
        let [r, ..] = centre(&second);
        assert!(near(r, 200.0 * light()), "the new target is drawn into");
    }

    #[test]
    #[ignore = "needs a Vulkan device"]
    fn gpu_callback_uploads_a_layer_once_and_again_when_its_picture_changes() {
        let Some(gpu) = device() else { return };
        let scene = scene([200, 100, 50, 255]);
        let mut resources = egui_wgpu::CallbackResources::default();
        let uploads =
            |r: &egui_wgpu::CallbackResources| r.get::<GpuState>().map(|s| s.renderer.uploads());
        let cb = callback(&scene, from_above(), SIZE);
        frame(&gpu, &mut resources, &cb, SIZE);
        let plain = uploads(&resources).unwrap();
        frame(&gpu, &mut resources, &cb, SIZE);
        assert_eq!(
            uploads(&resources),
            Some(plain),
            "a second frame uploads nothing"
        );

        let layer = |generation, colour| Drape {
            image: Arc::new(image::RgbaImage::from_pixel(8, 8, Rgba(colour))),
            generation,
        };
        {
            let mut s = scene.write().unwrap();
            s.layers = vec![layer(2, [0, 0, 255, 255])];
            s.opacities = vec![1.0];
        }
        let covered = frame(&gpu, &mut resources, &cb, SIZE);
        let [r, _, b, _] = centre(&covered);
        assert!(
            r < 20 && b > 100,
            "an opaque layer covers the base: {:?}",
            centre(&covered)
        );
        assert_eq!(uploads(&resources), Some(plain + 1), "one picture, no tile");
        {
            let mut s = scene.write().unwrap();
            s.layers = vec![layer(3, [255, 0, 0, 255])];
        }
        let changed = frame(&gpu, &mut resources, &cb, SIZE);
        let [r, _, b, _] = centre(&changed);
        assert!(
            r > 100 && b < 20,
            "the new generation is uploaded: {:?}",
            centre(&changed)
        );
    }

    #[test]
    #[ignore = "needs a Vulkan device"]
    fn gpu_callback_paints_nothing_before_its_first_prepare() {
        let Some(gpu) = device() else { return };
        let scene = scene([200, 100, 50, 255]);
        let resources = egui_wgpu::CallbackResources::default();
        // `paint` alone, with no resources of the callback: the window's pass stays as it was cleared
        let (device, _) = &gpu;
        let colour = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("window"),
            size: wgpu::Extent3d {
                width: 4,
                height: 4,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            view_formats: &[],
        });
        let view = colour.create_view(&wgpu::TextureViewDescriptor::default());
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        let mut pass = encoder
            .begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("window"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            })
            .forget_lifetime();
        let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(4.0, 4.0));
        callback(&scene, from_above(), (4, 4)).paint(
            egui::PaintCallbackInfo {
                viewport: rect,
                clip_rect: rect,
                pixels_per_point: 1.0,
                screen_size_px: [4, 4],
            },
            &mut pass,
            &resources,
        );
        drop(pass);
        assert!(resources.get::<GpuState>().is_none());
    }

    #[test]
    #[ignore = "needs a Vulkan device"]
    fn gpu_callback_survives_a_scene_that_a_panic_poisoned() {
        let Some((device, queue)) = device() else {
            return;
        };
        let scene = scene([200, 100, 50, 255]);
        let other = Arc::clone(&scene);
        let joined = std::thread::spawn(move || {
            let _guard = other.write().unwrap();
            panic!("a thread that dies holding the lock");
        })
        .join();
        assert!(joined.is_err());
        let mut resources = egui_wgpu::CallbackResources::default();
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        let screen = egui_wgpu::ScreenDescriptor {
            size_in_pixels: [64, 64],
            pixels_per_point: 1.0,
        };
        let extra = callback(&scene, from_above(), SIZE).prepare(
            &device,
            &queue,
            &screen,
            &mut encoder,
            &mut resources,
        );
        assert!(extra.is_empty());
        let state = resources
            .get::<GpuState>()
            .expect("the state is made first");
        assert!(state.target.is_none(), "no target without a readable scene");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn grid(size: u32, f: impl Fn(u32, u32) -> f32) -> Heightmap {
        let h = (0..size)
            .flat_map(|row| (0..size).map(move |col| (col, row)))
            .map(|(col, row)| f(col, row))
            .collect();
        Heightmap {
            size,
            cell_m: 1.0,
            h,
        }
    }

    fn view() -> egui::Rect {
        egui::Rect::from_min_size(egui::pos2(10.0, 20.0), egui::vec2(800.0, 600.0))
    }

    fn above() -> Camera {
        Camera {
            eye: DVec3::new(100.0, 40.0, 90.0),
            yaw: 0.0,
            pitch: -0.7,
            ..Camera::default()
        }
    }

    fn walker() -> TerrainViewport {
        TerrainViewport::new(GpuInfo {
            format: wgpu::TextureFormat::Rgba8Unorm,
            depth: wgpu::TextureFormat::Depth24Plus,
        })
    }

    #[test]
    fn the_changed_range_is_the_box_round_what_differs() {
        let old = grid(8, |_, _| 1.0);
        let new = grid(8, |c, r| {
            if (c, r) == (2, 3) || (c, r) == (5, 4) {
                9.0
            } else {
                1.0
            }
        });
        assert_eq!(changed_range(&old, &new), Some((2..6, 3..5)));
        assert_eq!(changed_range(&old, &old), Some((0..0, 0..0)));
    }

    #[test]
    fn grids_that_differ_have_no_changed_range() {
        let old = grid(8, |_, _| 1.0);
        assert_eq!(changed_range(&old, &grid(9, |_, _| 1.0)), None);
        let mut coarser = grid(8, |_, _| 1.0);
        coarser.cell_m = 2.0;
        assert_eq!(changed_range(&old, &coarser), None);
        let mut short = grid(8, |_, _| 1.0);
        short.h.pop();
        assert_eq!(changed_range(&old, &short), None);
        let empty = grid(0, |_, _| 0.0);
        assert_eq!(changed_range(&empty, &empty), None);
    }

    #[test]
    fn the_drape_is_as_wide_as_the_vertices_up_to_the_limit() {
        assert_eq!(drape_px(0), 1);
        assert_eq!(drape_px(2049), 2049);
        assert_eq!(drape_px(100_000), MAX_DRAPE_PX);
    }

    #[test]
    fn window_pixels_are_at_least_one_and_at_most_the_texture_limit() {
        assert_eq!(to_px(0.0), 1);
        assert_eq!(to_px(-5.0), 1);
        assert_eq!(to_px(799.6), 800);
        assert_eq!(to_px(1.0e9), 16384);
    }

    #[test]
    fn a_rect_with_no_area_shows_nothing() {
        let tiny = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(0.5, 600.0));
        assert_eq!(
            screen_of(&above(), tiny, DVec3::new(100.0, 100.0, 0.0)),
            None
        );
        let thin = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 0.0));
        assert_eq!(
            screen_of(&above(), thin, DVec3::new(100.0, 100.0, 0.0)),
            None
        );
    }

    #[test]
    fn what_is_behind_the_camera_has_no_screen_position() {
        let behind = DVec3::new(100.0, -500.0, 0.0);
        assert_eq!(screen_of(&above(), view(), behind), None);
        let ahead = screen_of(&above(), view(), DVec3::new(100.0, 100.0, 0.0));
        assert!(ahead.is_some_and(|p| view().contains(p)));
    }

    #[test]
    fn a_ground_path_breaks_where_it_passes_behind_the_camera() {
        struct Flat;
        impl Ground for Flat {
            fn height(&self, _: f64, _: f64) -> f64 {
                0.0
            }
            fn pick(&self, _: &naves_render::Ray) -> Option<DVec3> {
                None
            }
        }
        let at = |x, y| WorldPoint { x, y };
        // ahead, then far behind (the camera looks north from y = 40), then ahead again
        let path = [at(100.0, 80.0), at(100.0, -400.0), at(100.0, 80.0)];
        let runs = ground_runs(&above(), view(), &Flat, &path);
        assert_eq!(
            runs.len(),
            2,
            "one run before the camera, one after: {runs:?}"
        );
        assert!(runs.iter().all(|r| !r.is_empty()));
        // a point that is not a number is skipped, the others stay one run
        let nan = [at(100.0, 80.0), at(f64::NAN, 5.0), at(120.0, 85.0)];
        assert_eq!(ground_runs(&above(), view(), &Flat, &nan).len(), 1);
        // a single point is a run of one; no points are no runs
        assert_eq!(
            ground_runs(&above(), view(), &Flat, &path[..1]),
            vec![vec![
                screen_of(&above(), view(), DVec3::new(100.0, 80.0, OVERLAY_LIFT_M)).unwrap()
            ]]
        );
        assert_eq!(ground_runs(&above(), view(), &Flat, &[]).len(), 0);
    }

    #[test]
    fn the_keys_say_which_way_to_fly() {
        let key = |pan: (f64, f64), zoom: f64| match fly_input(&Movement { pan, zoom }, 2.0) {
            CameraInput::Fly {
                forward,
                right,
                up,
                dt,
                speed,
            } => (forward, right, up, dt, speed),
            other => panic!("not a flight: {other:?}"),
        };
        let (forward, right, up, dt, speed) = key((-0.75, 0.75), 1.0);
        assert_eq!((forward, right, up, speed), (1.0, -1.0, 0.0, 2.0));
        assert!((dt - 1.0).abs() < 1e-9, "one second of keys: {dt}");
        // Q zooms out (factor above 1) and goes down, E goes up
        assert_eq!(key((0.0, -0.75), 2.0).2, -1.0);
        assert_eq!(key((0.0, -0.75), 0.5).2, 1.0);
        assert_eq!(key((0.0, -0.75), 0.5).0, -1.0);
    }

    #[test]
    fn a_focus_asked_for_before_the_map_is_there_is_kept_for_later() {
        let mut view = walker();
        assert_eq!(view.name(), "3D view");
        assert_eq!(view.focus(), None);
        let focus = ViewFocus {
            center: WorldPoint { x: 10.0, y: 20.0 },
            span_m: 300.0,
        };
        view.set_focus(focus);
        assert_eq!(view.focus(), Some(focus));
        assert_eq!(view.project(focus.center, view_rect()), None);
        view.reset();
        assert_eq!(view.focus(), None);
        assert!(!view.holds_picture());
        assert_eq!(view.renders(), 0);
        assert_eq!(view.camera().map(|c| c.eye), None);
    }

    fn view_rect() -> egui::Rect {
        view()
    }

    #[test]
    fn flying_without_a_camera_still_takes_the_keys() {
        let mut view = walker();
        assert!(view.fly(&Movement {
            pan: (0.0, 0.75),
            zoom: 1.0,
        }));
        assert_eq!(view.camera().map(|c| c.eye), None);
    }
}
