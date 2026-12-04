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
    Camera, CameraInput, DEPTH_CLEAR, DVec2, DVec3, Drape, Ground, MAX_LAYERS, Renderer, Scene,
    Terrain,
};

use super::map::{OverlayScreen, layer_data, paint_overlay};
use super::{
    DragRole, GpuInfo, ViewEvent, ViewFocus, ViewFrame, ViewKind, Viewport, WorldPoint, drag_role,
    zoom_factor,
};
use crate::gui::shortcuts::{Movement, PAN_VIEWS_PER_S, ZOOM_PER_S};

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

/// The map as terrain, with a Workbench-style camera.
pub struct TerrainViewport {
    gpu: GpuInfo,
    camera: Option<Camera>,
    pending: Option<ViewFocus>,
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
    /// Gives every picture its own number, so that the renderer sees a slot change its content.
    drape_clock: u64,
    /// The point an Alt drag turns round.
    pivot: Option<DVec3>,
    /// Whether the left drag in progress orbits (and is not for the tools).
    orbiting: bool,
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
            scene: None,
            heights: None,
            preview: None,
            stroke_base: None,
            last_stroke: None,
            base: None,
            layers: BTreeMap::new(),
            drape_clock: 0,
            pivot: None,
            orbiting: false,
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
    fn sync(&mut self, frame: &ViewFrame<'_>) -> Option<Arc<RwLock<Scene>>> {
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
            };
            self.scene = Some(Arc::new(RwLock::new(scene)));
        } else if fresh_heights && let Some(Ok(mut scene)) = self.scene.as_ref().map(|s| s.write())
        {
            // `replace` keeps the revision clock going; only the tiles of what changed are made again
            scene.terrain.replace(Arc::clone(heights), changed);
        }
        self.heights = Some(Arc::clone(heights));
        let scene = Arc::clone(self.scene.as_ref()?);
        let extent = scene.read().ok()?.terrain.extent_m();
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
        let mut drapes = Vec::new();
        let mut opacities = Vec::new();
        for visible in frame.layers.iter().take(MAX_LAYERS) {
            let stale = self
                .layers
                .get(&visible.layer)
                .is_none_or(|(g, _)| *g != frame.generation);
            if stale && let Ok(image) = render_layer(visible.layer, &layer_data(frame), &request) {
                let drape = self.next_drape(image);
                self.layers.insert(visible.layer, (frame.generation, drape));
                self.renders += 1;
            }
            if let Some((_, drape)) = self.layers.get(&visible.layer) {
                drapes.push(drape.clone());
                opacities.push(visible.opacity);
            }
        }
        let mut guard = scene.write().ok()?;
        if let Some((_, base)) = &self.base {
            guard.base = base.clone();
        }
        guard.layers = drapes;
        guard.opacities = opacities;
        drop(guard);
        Some(scene)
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
    let data = &frame.data.heightmap;
    match &frame.shaped {
        Some((shaped, generation))
            if shaped.size == data.size && shaped.cell_m.to_bits() == data.cell_m.to_bits() =>
        {
            (Arc::clone(shaped), *generation)
        }
        _ => (Arc::clone(data), frame.terrain_gen),
    }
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
fn ndc(rect: egui::Rect, pos: egui::Pos2) -> DVec2 {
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

/// Where the view is on the screen and what it looks at: enough to turn a pointer position into a ground point.
struct Lens<'a> {
    rect: egui::Rect,
    aspect: f64,
    ground: &'a Terrain,
}

impl Lens<'_> {
    /// The ground point under the screen position `pos`.
    fn pick(&self, camera: &Camera, pos: egui::Pos2) -> Option<DVec3> {
        self.ground
            .pick(&camera.ray(ndc(self.rect, pos), self.aspect))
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
            if scroll != 0.0 && !modifiers.alt {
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

    /// What the tools see: the ground point under the pointer, for every kind of click and for the left drag
    /// (unless it orbits).
    fn events(
        &mut self,
        ui: &egui::Ui,
        response: &egui::Response,
        camera: &Camera,
        lens: &Lens<'_>,
    ) -> Vec<ViewEvent> {
        let modifiers = ui.input(|i| i.modifiers);
        let primary = PointerButton::Primary;
        let at = |pos: egui::Pos2| lens.pick(camera, pos).map(Self::point);
        let mut events = Vec::new();
        match response.hover_pos() {
            Some(pos) => events.push(at(pos).map_or(ViewEvent::Left, ViewEvent::Hover)),
            None if !response.hovered() => events.push(ViewEvent::Left),
            None => {}
        }
        if let Some(pos) = response.interact_pointer_pos() {
            let tool = !self.orbiting;
            if tool && response.drag_started_by(primary) {
                let down = ui.input(|i| i.pointer.press_origin()).unwrap_or(pos);
                events.extend(at(down).map(|at| ViewEvent::Press { at, modifiers }));
            }
            if tool && response.dragged_by(primary) {
                events.extend(at(pos).map(|at| ViewEvent::Drag { at, modifiers }));
            }
            if tool && response.drag_stopped_by(primary) {
                events.extend(at(pos).map(|at| ViewEvent::Release { at, modifiers }));
            }
            if response.clicked() {
                events.extend(at(pos).map(|at| ViewEvent::Click { at, modifiers }));
            }
            if response.secondary_clicked() {
                events.extend(at(pos).map(|at| ViewEvent::SecondaryClick { at, modifiers }));
            }
            if response.double_clicked() {
                events.extend(at(pos).map(|at| ViewEvent::DoubleClick { at, modifiers }));
            }
        }
        if response.drag_stopped_by(primary) {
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
        let Some(scene) = self.sync(frame) else {
            return Vec::new();
        };
        let Ok(guard) = scene.read() else {
            return Vec::new();
        };
        let ground = &guard.terrain;
        let mut camera = self.camera.take().unwrap_or_else(|| {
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
        };
        let response = ui.allocate_rect(rect, egui::Sense::click_and_drag());
        self.navigate(ui, &response, &mut camera, &lens, frame.invert_zoom);
        let events = self.events(ui, &response, &camera, &lens);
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
            size: (to_px(rect.width() * ppp), to_px(rect.height() * ppp)),
            gpu: self.gpu,
        };
        ui.painter()
            .add(egui_wgpu::Callback::new_paint_callback(rect, callback));
        paint_overlay(ui, rect, frame.overlay, &overlay);
        drop(guard);

        self.camera = Some(camera);
        events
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

    fn project(&self, at: WorldPoint, rect: egui::Rect) -> Option<egui::Pos2> {
        let camera = self.camera?;
        let height = self.with_ground(|g| g.height(at.x, at.y))?;
        screen_of(&camera, rect, DVec3::new(at.x, at.y, height)).filter(|pos| rect.contains(*pos))
    }

    fn reset(&mut self) {
        self.camera = None;
        self.pending = None;
        self.scene = None;
        self.heights = None;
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
            renderer: Renderer::new(device, queue, gpu.format, gpu.depth),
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
            let depth = texture(gpu.depth, wgpu::TextureUsages::RENDER_ATTACHMENT);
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
