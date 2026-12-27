// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The objects of a scene on the GPU: one instance per box, sent once per [`Objects`] and drawn tile by tile.

use std::collections::{BTreeMap, BTreeSet};
use std::ops::Range;
use std::sync::Arc;

use bytemuck::{Pod, Zeroable};
use glam::{DVec3, Mat4};
use wgpu::util::DeviceExt;

use crate::gpu::{AMBIENT, SUN_ELEVATION_DEG};
use crate::models_gpu::{ModelsGpu, ModelsPass};
use crate::objects::{
    Instance, Marks, ObjectKey, ObjectSet, Objects, ROAD_LIFT_M, ROAD_NEAREST, StandInKind,
    visible_tiles,
};
use crate::{Camera, Scene};

/// How much higher than it is a road part counts against the ground, per metre between the vertices the ground is drawn
/// with, where that is not every vertex of the heightmap: on the example with cells of 4 m, 1 % of the area of its road
/// parts lies deeper than 0.8, 3.1, 5.4 and 10.5 m where the ground has every 2nd, 4th, 8th and 16th vertex (measured
/// 2026-12-25). Those vertices are 4 to 8 pixels apart, so this is never more than 1.6 pixels.
const COARSE_LIFT: f64 = 0.2;
/// Vertices of a box: six faces of two triangles.
const BOX_VERTICES: u32 = 36;
/// Vertices of the marker over an unknown model: two triangles.
const MARKER_VERTICES: u32 = 6;
/// See `objects.wgsl`.
const MIRRORED: u32 = 0x100;
/// See `objects.wgsl`.
pub(crate) const SELECTED: u32 = 1;
/// See `objects.wgsl`.
pub(crate) const HOVERED: u32 = 2;
/// See `objects.wgsl`.
const HIDDEN: u32 = 4;
/// See `objects.wgsl`.
const MODEL: u32 = 8;

/// The colours of the boxes, red, green and blue from 0 to 1, and the size of their lines. Those of the kinds are
/// lit by the sun, the others are drawn as they are.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ObjectLook {
    /// [`StandInKind::Road`].
    pub road: [f32; 3],
    /// [`StandInKind::Bridge`].
    pub bridge: [f32; 3],
    /// [`StandInKind::Building`].
    pub building: [f32; 3],
    /// [`StandInKind::Plant`].
    pub plant: [f32; 3],
    /// [`StandInKind::Prop`].
    pub prop: [f32; 3],
    /// [`StandInKind::Unknown`].
    pub unknown: [f32; 3],
    /// The thin lines along the edges.
    pub edge: [f32; 3],
    /// The lines and the tint of a selected object.
    pub selected: [f32; 3],
    /// The lines and the tint of the object under the pointer.
    pub hovered: [f32; 3],
    /// The diamond over an unknown model.
    pub marker: [f32; 3],
    /// The rim of the diamond.
    pub marker_edge: [f32; 3],
    /// Pixels per point: lines and markers keep their size on a screen with small pixels.
    pub scale: f32,
}

impl Default for ObjectLook {
    /// Greys, for a scene without objects.
    fn default() -> Self {
        let grey = [0.5; 3];
        ObjectLook {
            road: grey,
            bridge: grey,
            building: grey,
            plant: grey,
            prop: grey,
            unknown: grey,
            edge: [0.0; 3],
            selected: [1.0; 3],
            hovered: [1.0; 3],
            marker: [0.0; 3],
            marker_edge: [1.0; 3],
            scale: 1.0,
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Globals {
    view_proj: [[f32; 4]; 4],
    eye_hi: [f32; 4],
    eye_lo: [f32; 4],
    sun: [f32; 4],
    screen: [f32; 4],
    road: [f32; 4],
    kinds: [[f32; 4]; 6],
    edge: [f32; 4],
    selected: [f32; 4],
    hovered: [f32; 4],
    marker: [f32; 4],
    marker_edge: [f32; 4],
}

/// What the shader gets per box.
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Packed {
    origin: [f32; 3],
    flags: u32,
    sides: [[f32; 3]; 3],
    lift: [f32; 4],
}

impl Packed {
    fn new(instance: &Instance) -> Option<Packed> {
        let frame = instance.frame()?;
        let kind = match instance.kind {
            StandInKind::Road => 0,
            StandInKind::Bridge => 1,
            StandInKind::Building => 2,
            StandInKind::Plant => 3,
            StandInKind::Prop => 4,
            StandInKind::Unknown => 5,
        };
        Some(Packed {
            origin: narrow(frame.origin),
            flags: kind | if frame.mirrored { MIRRORED } else { 0 },
            sides: frame.sides.map(narrow),
            lift: instance.lift,
        })
    }
}

/// A frame as the objects and the models of a scene see it: the camera, the projection that the caller made for it,
/// and the picture in pixels.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Viewed<'a> {
    /// The eye and the lens.
    pub(crate) camera: &'a Camera,
    /// The projection of the camera, as the caller made it.
    pub(crate) view_proj: Mat4,
    /// The picture, width and height in pixels.
    pub(crate) size: (u32, u32),
}

/// Which set of a scene a copy is of: the number of its [`Objects`], and how many sets before it have the same ones. Each
/// has marks of its own, because each has its own gone ones.
type SetKey = (u64, usize);

/// The GPU copy of one [`ObjectSet`].
struct SetGpu {
    key: SetKey,
    boxes: wgpu::Buffer,
    /// How many boxes there are in `boxes`.
    count: u32,
    /// The marks per box, in the order of `boxes`.
    marks: wgpu::Buffer,
    /// The marks that the buffer holds, for the boxes that have one: written again are only those that change, so
    /// that a map with hundreds of thousands of boxes costs what its marked ones cost.
    written: BTreeMap<usize, u32>,
    /// What the set had as gone when the marks were written.
    gone: Arc<BTreeSet<ObjectKey>>,
    /// The places of the markers.
    markers: Option<wgpu::Buffer>,
    /// The boxes the markers are over, in the order of `markers`.
    marker_of: Vec<usize>,
    /// The markers to draw: those of the boxes that are not hidden.
    shown_markers: Vec<Range<u32>>,
}

/// What one frame draws of a set.
struct Draw {
    /// Its index in [`ObjectsGpu::sets`].
    set: usize,
    /// Its index in the sets of the scene, which the models are chosen by.
    scene_set: usize,
    opacity: f32,
    boxes: InView,
}

/// The boxes of the tiles in view, as few ranges as there can be.
#[derive(Default)]
struct InView {
    roads: Vec<Range<u32>>,
    rest: Vec<Range<u32>>,
}

/// Draws the boxes of a scene; owns their GPU copies.
pub(crate) struct ObjectsGpu {
    layout: wgpu::BindGroupLayout,
    globals: wgpu::Buffer,
    bind_group: wgpu::BindGroup,
    /// Leaves the depth as it is, which is that of the ground.
    road: wgpu::RenderPipeline,
    /// Writes the depth only: a faded set hides its own back.
    depth_only: wgpu::RenderPipeline,
    colour: wgpu::RenderPipeline,
    marker: wgpu::RenderPipeline,
    sets: Vec<SetGpu>,
    marks: Marks,
    /// The instances that the last frame drew as their model, by set and index.
    drawn_as_models: BTreeSet<(usize, usize)>,
    /// The keys of the sets of the last frame, in their order: a set that took another one's place is marked again,
    /// also when the choice of models is equal by numbers.
    set_keys: Vec<SetKey>,
    draws: Vec<Draw>,
    uploads: u64,
}

impl ObjectsGpu {
    pub(crate) fn new(
        device: &wgpu::Device,
        format: wgpu::TextureFormat,
        depth: wgpu::TextureFormat,
    ) -> ObjectsGpu {
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("naves object bindings"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            }],
        });
        let globals = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("naves object globals"),
            size: size_of::<Globals>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("naves object bindings"),
            layout: &layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: globals.as_entire_binding(),
            }],
        });
        let make = Pipelines::new(device, &layout, format, depth);
        ObjectsGpu {
            layout,
            globals,
            bind_group,
            road: make.boxes(
                device,
                ("vs_box", "fs_box"),
                (false, wgpu::ColorWrites::ALL),
            ),
            depth_only: make.boxes(
                device,
                ("vs_box", "fs_box_depth"),
                (true, wgpu::ColorWrites::empty()),
            ),
            colour: make.boxes(device, ("vs_box", "fs_box"), (true, wgpu::ColorWrites::ALL)),
            marker: make.markers(device),
            sets: Vec::new(),
            marks: Marks::default(),
            drawn_as_models: BTreeSet::new(),
            set_keys: Vec::new(),
            draws: Vec::new(),
            uploads: 0,
        }
    }

    /// The bindings of the frame, which the models share with the boxes.
    pub(crate) fn globals_layout(&self) -> &wgpu::BindGroupLayout {
        &self.layout
    }

    /// How many sets have been sent to the GPU so far.
    pub(crate) fn uploads(&self) -> u64 {
        self.uploads
    }

    /// How many boxes the last frame drew: those of the tiles in view.
    pub(crate) fn boxes_drawn(&self) -> u64 {
        self.draws
            .iter()
            .flat_map(|draw| draw.boxes.roads.iter().chain(&draw.boxes.rest))
            .map(|range| u64::from(range.end - range.start))
            .sum()
    }

    /// Sends the sets that are new, the marks when they changed, and what the frame is seen with.
    pub(crate) fn prepare(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        scene: &Scene,
        view: Viewed<'_>,
        drawn_as_models: &BTreeSet<(usize, usize)>,
    ) {
        let Viewed {
            camera,
            view_proj,
            size,
        } = view;
        let keys = keys(&scene.objects);
        self.sets.retain(|gpu| keys.contains(&gpu.key));
        self.draws.clear();
        // the marks of a set are those of the place it is at, so a set that moved, or one that took the place of
        // another, is marked again, also when the choice is the same by numbers
        let changed = self.marks != scene.marks
            || self.drawn_as_models != *drawn_as_models
            || self.set_keys != keys;
        if changed {
            self.marks.clone_from(&scene.marks);
            self.drawn_as_models.clone_from(drawn_as_models);
            self.set_keys.clone_from(&keys);
        }
        // also of a set that is not drawn: its marks must not be old when it comes back
        for (index, (set, key)) in scene.objects.iter().zip(&keys).enumerate() {
            let known = self.sets.iter_mut().find(|gpu| gpu.key == *key);
            if let Some(gpu) = known.filter(|gpu| changed || gpu.gone != set.gone) {
                gpu.mark(queue, index, set, &self.marks, drawn_as_models);
            }
        }
        let aspect = f64::from(size.0.max(1)) / f64::from(size.1.max(1));
        for (index, (set, key)) in scene.objects.iter().zip(&keys).enumerate() {
            let ObjectSet {
                objects, opacity, ..
            } = set;
            if objects.instances().is_empty() || !set.is_drawn() {
                continue;
            }
            let known = self.sets.iter().position(|gpu| gpu.key == *key);
            let gpu_index = known.unwrap_or_else(|| {
                let mut gpu = SetGpu::new(device, *key, objects);
                gpu.mark(queue, index, set, &self.marks, drawn_as_models);
                self.sets.push(gpu);
                self.uploads += 1;
                self.sets.len() - 1
            });
            let count = self.sets.get(gpu_index).map_or(0, |gpu| gpu.count);
            self.draws.push(Draw {
                set: gpu_index,
                scene_set: index,
                opacity: opacity.min(1.0),
                boxes: in_view(camera, aspect, objects, count),
            });
        }
        if self.draws.is_empty() {
            return;
        }
        let globals = globals(scene, camera, view_proj, size);
        queue.write_buffer(&self.globals, 0, bytemuck::bytes_of(&globals));
    }

    pub(crate) fn paint(&self, pass: &mut wgpu::RenderPass<'_>, models: &ModelsGpu) {
        if self.draws.is_empty() {
            return;
        }
        pass.set_bind_group(0, &self.bind_group, &[]);
        // The road parts of all sets first, straight on the ground, where the game lays them: what is in front of the ground
        // is in front of the road. Without a depth of their own the later one is over the earlier one.
        pass.set_pipeline(&self.road);
        for (draw, gpu) in self.drawn() {
            gpu.paint(pass, draw.opacity, &draw.boxes.roads);
        }
        // the full sets: the models of a set first, so that the lines of a marked box stand on the walls of its model;
        // both write the depth, so the order between the sets is invisible
        for (draw, gpu) in self.drawn().filter(|(draw, _)| draw.opacity >= 1.0) {
            models.paint(
                pass,
                &self.bind_group,
                draw.scene_set,
                draw.opacity,
                ModelsPass::Colour,
            );
            // the models set a pipeline of their own
            pass.set_pipeline(&self.colour);
            gpu.paint(pass, draw.opacity, &draw.boxes.rest);
        }
        // the faded ones last, over what is behind them: the depth of the whole set first, so that it does not show its
        // own inside, then its colours, the models of the set before the boxes for the same reason as above
        for (draw, gpu) in self.drawn().filter(|(draw, _)| draw.opacity < 1.0) {
            pass.set_pipeline(&self.depth_only);
            gpu.paint(pass, draw.opacity, &draw.boxes.rest);
            models.paint(
                pass,
                &self.bind_group,
                draw.scene_set,
                draw.opacity,
                ModelsPass::Depth,
            );
            models.paint(
                pass,
                &self.bind_group,
                draw.scene_set,
                draw.opacity,
                ModelsPass::Colour,
            );
            pass.set_pipeline(&self.colour);
            gpu.paint(pass, draw.opacity, &draw.boxes.rest);
        }
        // after the boxes of all sets: a marker leaves no depth, and a box behind it would cover it
        pass.set_pipeline(&self.marker);
        for (draw, gpu) in self.drawn() {
            if let Some(places) = &gpu.markers {
                set_opacity(pass, draw.opacity);
                pass.set_vertex_buffer(0, places.slice(..));
                for range in &gpu.shown_markers {
                    pass.draw(0..MARKER_VERTICES, range.clone());
                }
            }
        }
    }

    /// What this frame draws, with the set it is of.
    fn drawn(&self) -> impl Iterator<Item = (&Draw, &SetGpu)> {
        self.draws
            .iter()
            .filter_map(|draw| Some((draw, self.sets.get(draw.set)?)))
    }
}

/// Sets how strongly the pipelines, which take it from the blend constant, draw.
pub(crate) fn set_opacity(pass: &mut wgpu::RenderPass<'_>, opacity: f32) {
    let opacity = f64::from(opacity);
    pass.set_blend_constant(wgpu::Color {
        r: opacity,
        g: opacity,
        b: opacity,
        a: 1.0,
    });
}

/// The keys of `sets`, in their order.
fn keys(sets: &[ObjectSet]) -> Vec<SetKey> {
    let ids = || sets.iter().map(|set| set.objects.id());
    let before = |index, id| ids().take(index).filter(|&other| other == id).count();
    ids()
        .enumerate()
        .map(|(index, id)| (id, before(index, id)))
        .collect()
}

impl SetGpu {
    fn new(device: &wgpu::Device, key: SetKey, objects: &Objects) -> SetGpu {
        // a buffer holds some millions of boxes; what does not fit is not drawn
        let limit = device.limits().max_buffer_size / size_of::<Packed>() as u64;
        let limit = usize::try_from(limit).unwrap_or(usize::MAX);
        let boxes: Vec<Packed> = objects
            .instances()
            .iter()
            .take(limit)
            .map(|instance| Packed::new(instance).unwrap_or_else(Packed::zeroed))
            .collect();
        let (marker_of, markers) = markers(objects.instances(), limit);
        let vertices = |label, contents: &[u8]| {
            device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some(label),
                contents,
                usage: wgpu::BufferUsages::VERTEX,
            })
        };
        SetGpu {
            key,
            boxes: vertices("naves boxes", bytemuck::cast_slice(&boxes)),
            count: u32::try_from(boxes.len()).unwrap_or(u32::MAX),
            // wgpu clears a new buffer: nothing is marked
            marks: device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("naves box marks"),
                size: (boxes.len() * size_of::<u32>()) as u64,
                usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }),
            written: BTreeMap::new(),
            gone: Arc::default(),
            markers: (!markers.is_empty())
                .then(|| vertices("naves box markers", bytemuck::cast_slice(&markers))),
            shown_markers: without(marker_of.len(), &[]),
            marker_of,
        }
    }

    /// Draws the boxes of `ranges` with the pipeline that is set.
    fn paint(&self, pass: &mut wgpu::RenderPass<'_>, opacity: f32, ranges: &[Range<u32>]) {
        set_opacity(pass, opacity);
        pass.set_vertex_buffer(0, self.boxes.slice(..));
        pass.set_vertex_buffer(1, self.marks.slice(..));
        for range in ranges {
            pass.draw(0..BOX_VERTICES, range.clone());
        }
    }

    /// Writes the marks of the boxes: those the scene marks, and the ones that step back for their model.
    fn mark(
        &mut self,
        queue: &wgpu::Queue,
        set_index: usize,
        set: &ObjectSet,
        marks: &Marks,
        drawn_as_models: &BTreeSet<(usize, usize)>,
    ) {
        let objects = &set.objects;
        self.gone.clone_from(&set.gone);
        let mut bits: BTreeMap<usize, u32> = BTreeMap::new();
        let hovered = marks.hovered.iter().map(|key| (key, HOVERED));
        let selected = marks.selected.iter().map(|key| (key, SELECTED));
        let hidden = || marks.hidden.iter().chain(set.gone.iter());
        // the selected ones after the hovered one: an object that is both is drawn as selected; one that is hidden is
        // not drawn at all
        let marked = hovered.chain(selected);
        for (key, mark) in marked.chain(hidden().map(|key| (key, HIDDEN))) {
            for index in objects.find(key) {
                bits.insert(index, mark);
            }
        }
        // the model of the object stands in its place: only the lines of a box that is marked are left
        let own = drawn_as_models.range((set_index, 0)..=(set_index, usize::MAX));
        for &(_, index) in own {
            let mark = bits.entry(index).or_insert(0);
            if *mark & HIDDEN == 0 {
                *mark |= MODEL;
            }
        }
        // only the boxes whose mark differs are written, a run at a time
        let count = usize::try_from(self.count).unwrap_or(usize::MAX);
        let mut wanted: BTreeMap<usize, u32> = BTreeMap::new();
        for (&index, &mark) in &bits {
            if index < count {
                wanted.insert(index, mark);
            }
        }
        for (start, values) in mark_runs(&self.written, &wanted) {
            let offset = u64::try_from(start.saturating_mul(size_of::<u32>())).unwrap_or(u64::MAX);
            queue.write_buffer(&self.marks, offset, bytemuck::cast_slice(&values));
        }
        self.written = wanted;
        let mut hidden: Vec<usize> = hidden()
            .flat_map(|key| objects.find(key))
            .filter_map(|index| self.marker_of.binary_search(&index).ok())
            .collect();
        hidden.sort_unstable();
        hidden.dedup();
        self.shown_markers = without(self.marker_of.len(), &hidden);
    }
}

/// Which of the first `limit` of `instances`, the ones that are drawn, get a marker, and where the markers are.
fn markers(instances: &[Instance], limit: usize) -> (Vec<usize>, Vec<[f32; 3]>) {
    instances
        .iter()
        .take(limit)
        .enumerate()
        .filter(|(_, instance)| instance.kind == StandInKind::Unknown)
        .filter_map(|(index, instance)| {
            let [.., a, b, c, d] = instance.corners()?;
            Some((index, narrow((a + b + c + d) / 4.0)))
        })
        .unzip()
}

/// The runs of marks that differ between what the buffer of a set holds and what the frame wants, each with the place of
/// its first box. Both are sparse, so this costs what the marked boxes cost, and two changes that lie far apart are two
/// short runs instead of one over everything between them.
fn mark_runs(
    written: &BTreeMap<usize, u32>,
    wanted: &BTreeMap<usize, u32>,
) -> Vec<(usize, Vec<u32>)> {
    let mut runs: Vec<(usize, Vec<u32>)> = Vec::new();
    let mut keys: BTreeSet<usize> = written.keys().copied().collect();
    keys.extend(wanted.keys().copied());
    for index in keys {
        let had = written.get(&index).copied().unwrap_or(0);
        let want = wanted.get(&index).copied().unwrap_or(0);
        if had == want {
            continue;
        }
        match runs.last_mut() {
            Some((start, values)) if start.saturating_add(values.len()) == index => {
                values.push(want);
            }
            _ => runs.push((index, vec![want])),
        }
    }
    runs
}

/// The numbers from 0 to `count` without the `hidden` ones, which are sorted, as ranges.
fn without(count: usize, hidden: &[usize]) -> Vec<Range<u32>> {
    let ends = hidden.iter().copied().chain([count]);
    let starts = [0].into_iter().chain(hidden.iter().map(|&at| at + 1));
    starts
        .zip(ends)
        .filter(|(start, end)| start < end)
        .filter_map(|(start, end)| Some(u32::try_from(start).ok()?..u32::try_from(end).ok()?))
        .collect()
}

/// The boxes of the tiles in view, of the first `count` boxes only.
fn in_view(camera: &Camera, aspect: f64, objects: &Objects, count: u32) -> InView {
    let mut seen = InView::default();
    for index in visible_tiles(camera, aspect, objects.tiles()) {
        let Some(tile) = objects.tiles().get(index) else {
            continue;
        };
        let (Ok(start), Ok(end)) = (
            u32::try_from(tile.range.start),
            u32::try_from(tile.range.end),
        ) else {
            break;
        };
        let end = end.min(count);
        if start >= end {
            continue;
        }
        let ranges = if tile.roads {
            &mut seen.roads
        } else {
            &mut seen.rest
        };
        match ranges.last_mut().filter(|last| last.end == start) {
            Some(last) => last.end = end,
            None => ranges.push(start..end),
        }
    }
    seen
}

fn globals(scene: &Scene, camera: &Camera, view_proj: Mat4, size: (u32, u32)) -> Globals {
    let (look, eye) = (&scene.look, camera.eye);
    let colour = |[r, g, b]: [f32; 3]| [r, g, b, 1.0];
    let point = |[x, y, z]: [f32; 3]| [x, y, z, 0.0];
    let eye_hi = eye.as_vec3();
    let sun = SUN_ELEVATION_DEG.to_radians();
    let scale = if look.scale.is_finite() && look.scale > 0.0 {
        look.scale
    } else {
        1.0
    };
    let pixels = |v: u32| f32::from(u16::try_from(v.max(1)).unwrap_or(u16::MAX));
    Globals {
        view_proj: view_proj.to_cols_array_2d(),
        eye_hi: point(eye_hi.to_array()),
        eye_lo: point(narrow(eye - eye_hi.as_dvec3())),
        // from the south, as the terrain
        sun: [0.0, -sun.cos(), sun.sin(), AMBIENT],
        screen: [pixels(size.0), pixels(size.1), scale, 0.0],
        road: {
            let (coarsening, cell_m) = scene.terrain.coarsening(camera);
            let numbers = [ROAD_LIFT_M, ROAD_NEAREST, coarsening, COARSE_LIFT * cell_m];
            numbers.map(|v| DVec3::splat(v).as_vec3().x)
        },
        kinds: [
            look.road,
            look.bridge,
            look.building,
            look.plant,
            look.prop,
            look.unknown,
        ]
        .map(colour),
        edge: colour(look.edge),
        selected: colour(look.selected),
        hovered: colour(look.hovered),
        marker: colour(look.marker),
        marker_edge: colour(look.marker_edge),
    }
}

fn narrow(v: DVec3) -> [f32; 3] {
    v.as_vec3().to_array()
}

/// What the pipelines have in common.
struct Pipelines {
    module: wgpu::ShaderModule,
    layout: wgpu::PipelineLayout,
    format: wgpu::TextureFormat,
    depth: wgpu::TextureFormat,
}

impl Pipelines {
    fn new(
        device: &wgpu::Device,
        bindings: &wgpu::BindGroupLayout,
        format: wgpu::TextureFormat,
        depth: wgpu::TextureFormat,
    ) -> Pipelines {
        Pipelines {
            module: device.create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some("naves objects"),
                source: wgpu::ShaderSource::Wgsl(
                    concat!(include_str!("globals.wgsl"), include_str!("objects.wgsl")).into(),
                ),
            }),
            layout: device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("naves objects"),
                bind_group_layouts: &[Some(bindings)],
                immediate_size: 0,
            }),
            format,
            depth,
        }
    }

    /// `entries`: the vertex and the fragment entry point, `writes`: whether the depth is written, and which colours.
    fn boxes(
        &self,
        device: &wgpu::Device,
        (vertex, fragment): (&str, &str),
        writes: (bool, wgpu::ColorWrites),
    ) -> wgpu::RenderPipeline {
        let buffers = [
            Some(wgpu::VertexBufferLayout {
                array_stride: size_of::<Packed>() as u64,
                step_mode: wgpu::VertexStepMode::Instance,
                attributes: &wgpu::vertex_attr_array![
                    0 => Float32x3, 1 => Uint32, 2 => Float32x3, 3 => Float32x3, 4 => Float32x3,
                    5 => Float32x4
                ],
            }),
            Some(wgpu::VertexBufferLayout {
                array_stride: size_of::<u32>() as u64,
                step_mode: wgpu::VertexStepMode::Instance,
                attributes: &wgpu::vertex_attr_array![6 => Uint32],
            }),
        ];
        self.make(device, (vertex, fragment), &buffers, writes)
    }

    fn markers(&self, device: &wgpu::Device) -> wgpu::RenderPipeline {
        let buffers = [Some(wgpu::VertexBufferLayout {
            array_stride: size_of::<[f32; 3]>() as u64,
            step_mode: wgpu::VertexStepMode::Instance,
            attributes: &wgpu::vertex_attr_array![0 => Float32x3],
        })];
        let writes = (false, wgpu::ColorWrites::ALL);
        self.make(device, ("vs_marker", "fs_marker"), &buffers, writes)
    }

    fn make(
        &self,
        device: &wgpu::Device,
        (vertex, fragment): (&str, &str),
        buffers: &[Option<wgpu::VertexBufferLayout<'_>>],
        (depth_write, colour_writes): (bool, wgpu::ColorWrites),
    ) -> wgpu::RenderPipeline {
        device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("naves objects"),
            layout: Some(&self.layout),
            vertex: wgpu::VertexState {
                module: &self.module,
                entry_point: Some(vertex),
                compilation_options: wgpu::PipelineCompilationOptions::default(),
                buffers,
            },
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleList,
                // the vertex shader drops the faces seen from behind: it knows which matrices mirror
                cull_mode: None,
                ..wgpu::PrimitiveState::default()
            },
            depth_stencil: Some(wgpu::DepthStencilState {
                format: self.depth,
                depth_write_enabled: Some(depth_write),
                depth_compare: Some(wgpu::CompareFunction::GreaterEqual),
                stencil: wgpu::StencilState::default(),
                bias: wgpu::DepthBiasState::default(),
            }),
            multisample: wgpu::MultisampleState::default(),
            fragment: Some(wgpu::FragmentState {
                module: &self.module,
                entry_point: Some(fragment),
                compilation_options: wgpu::PipelineCompilationOptions::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: self.format,
                    // the opacity of the set is the blend constant
                    blend: Some(wgpu::BlendState {
                        color: wgpu::BlendComponent {
                            src_factor: wgpu::BlendFactor::Constant,
                            dst_factor: wgpu::BlendFactor::OneMinusConstant,
                            operation: wgpu::BlendOperation::Add,
                        },
                        alpha: wgpu::BlendComponent::REPLACE,
                    }),
                    write_mask: colour_writes,
                })],
            }),
            multiview_mask: None,
            cache: None,
        })
    }
}

#[cfg(test)]
mod tests {
    use naves_core::heightmap::Heightmap;

    use super::*;
    use crate::Terrain;

    #[test]
    fn boxes_that_do_not_fit_into_the_buffer_are_not_drawn() {
        let size = 257;
        let terrain = Terrain::new(std::sync::Arc::new(Heightmap {
            size,
            cell_m: 1.0,
            h: vec![0.0; (size * size) as usize],
        }));
        // five in one tile and five in the next
        let boxes = (0..10_u8).map(|i| Instance {
            key: ObjectKey::Placed(i.into()),
            matrix: [
                [1.0, 0.0, 0.0, 0.0],
                [0.0, 0.0, 1.0, 0.0],
                [0.0, 1.0, 0.0, 0.0],
                [30.0 + 64.0 * f32::from(i / 5), 100.0, 0.0, 1.0],
            ],
            bbox_min: [-1.0; 3],
            bbox_max: [1.0; 3],
            kind: StandInKind::Prop,
            lift: [0.0; 4],
            model: None,
        });
        let objects = Objects::new(boxes.collect(), &terrain);
        let camera = Camera {
            eye: DVec3::new(62.0, 0.0, 10.0),
            ..Camera::default()
        };
        let drawn = |count| {
            let seen = in_view(&camera, 1.0, &objects, count);
            assert_eq!(seen.roads, []);
            seen.rest
                .iter()
                .map(|r| (r.start, r.end))
                .collect::<Vec<_>>()
        };
        assert_eq!(drawn(10), [(0, 10)]);
        assert_eq!(drawn(7), [(0, 7)]);
        assert_eq!(drawn(5), [(0, 5)]);
        assert_eq!(drawn(0), []);
    }

    #[test]
    fn a_box_that_does_not_fit_into_the_buffer_has_no_marker() {
        let of = |kind| Instance {
            key: ObjectKey::Placed(1),
            matrix: [
                [1.0, 0.0, 0.0, 0.0],
                [0.0, 0.0, 1.0, 0.0],
                [0.0, 1.0, 0.0, 0.0],
                [0.0, 0.0, 0.0, 1.0],
            ],
            bbox_min: [0.0; 3],
            bbox_max: [1.0; 3],
            kind,
            lift: [0.0; 4],
            model: None,
        };
        let boxes = [
            StandInKind::Prop,
            StandInKind::Unknown,
            StandInKind::Prop,
            StandInKind::Unknown,
        ];
        let boxes = boxes.map(of);
        for (limit, marked) in [(0, vec![]), (1, vec![]), (3, vec![1]), (4, vec![1, 3])] {
            let (of, places) = markers(&boxes, limit);
            assert_eq!(of, marked, "{limit}");
            assert_eq!(places.len(), marked.len());
        }
    }

    #[test]
    fn only_the_marks_that_changed_are_written() {
        let marks =
            |pairs: &[(usize, u32)]| pairs.iter().copied().collect::<BTreeMap<usize, u32>>();
        let runs = |written: &[(usize, u32)], wanted: &[(usize, u32)]| {
            mark_runs(&marks(written), &marks(wanted))
        };
        // nothing to write
        assert_eq!(runs(&[], &[]), [], "no mark, no write");
        assert_eq!(runs(&[(7, SELECTED)], &[(7, SELECTED)]), [], "unchanged");
        // one box, then two next to each other: one run each
        assert_eq!(
            runs(&[], &[(7, SELECTED)]),
            [(7, vec![SELECTED])],
            "one box"
        );
        assert_eq!(
            runs(&[], &[(7, SELECTED), (8, MODEL)]),
            [(7, vec![SELECTED, MODEL])],
            "two boxes in one run"
        );
        // a mark that left is written back to 0, and one that stays is not touched
        assert_eq!(
            runs(&[(7, SELECTED), (8, HIDDEN)], &[(7, SELECTED)]),
            [(8, vec![0])],
            "a mark that left"
        );
        // two changes far apart: two short runs, not one over all the boxes between them
        let far = 900_000;
        assert_eq!(
            runs(&[], &[(7, SELECTED), (far, SELECTED)]),
            [(7, vec![SELECTED]), (far, vec![SELECTED])],
            "one run per change"
        );
        assert_eq!(
            runs(&[(7, MODEL), (far, MODEL)], &[(7, SELECTED)]),
            [(7, vec![SELECTED]), (far, vec![0])],
            "the same the other way round"
        );
    }
}
