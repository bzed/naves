// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The models of a scene on the GPU: a copy of each mesh and each picture that the frame draws as a model, and one
//! indexed, instanced draw per surface of a mesh and run of instances of one set.
//!
//! Only what [`choose_models`] wants comes to the card, a few megabytes per frame, and what the scene does not hold any
//! more leaves it again. The limits of the device are checked here, because wgpu panics on a buffer or a picture that
//! is too large, and a model is data from a game folder: nothing of it is trusted.

use std::collections::{BTreeMap, BTreeSet};
use std::ops::Range;
use std::sync::Arc;

use bytemuck::{Pod, Zeroable};
use wgpu::util::DeviceExt;

use crate::choose::{Chosen, TRIANGLE_BUDGET, choose_models};
use crate::models::{MeshSurface, ModelMesh, ModelTexture, ModelVertex, SurfaceLook, TextureUse};
use crate::objects::Marks;
use crate::objects_gpu::{HOVERED, SELECTED, set_opacity};
use crate::{Camera, LoadedModels, Scene};

/// The most bytes of models and their pictures that one frame sends to the card.
const BYTES_PER_FRAME: u64 = 16 * 1024 * 1024;

/// The 1 x 1 picture of a slot that a surface does not use: mid grey, as a texture that is missing.
const GREY: [u8; 4] = [128, 128, 128, 255];

/// The pictures of a surface: the plain one or the first layer, the three other layers, and the mask of the layers.
const SLOTS: usize = 5;

/// What the shader gets per instance.
#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
struct Packed {
    /// The columns of the matrix that takes a point of the model to the map.
    right: [f32; 4],
    up: [f32; 4],
    forward: [f32; 4],
    /// The position of the model on the map, in metres.
    at: [f32; 4],
    /// The mark bits of the instance, then padding.
    marks: [u32; 4],
}

/// How the shader reads one picture of a surface.
#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
struct MapUse {
    /// The row that gives the first coordinate: `(aside.x, up.x, pos.x)`.
    u: [f32; 4],
    /// The row that gives the second coordinate: `(aside.y, up.y, pos.y)`.
    v: [f32; 4],
    /// x: 1 when there is a picture in this slot, y: 1 when it reads the second uv set.
    flags: [u32; 4],
}

impl MapUse {
    /// The slot of a picture, or an empty one where the surface has none.
    fn of(use_of: Option<&TextureUse>) -> MapUse {
        match use_of {
            Some(use_of) => MapUse {
                u: [use_of.u[0], use_of.u[1], use_of.u[2], 0.0],
                v: [use_of.v[0], use_of.v[1], use_of.v[2], 0.0],
                flags: [1, u32::from(use_of.second_uv), 0, 0],
            },
            None => MapUse {
                u: [0.0; 4],
                v: [0.0; 4],
                flags: [0; 4],
            },
        }
    }
}

/// The uniform of one surface: see `models.wgsl`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
struct Look {
    maps: [MapUse; SLOTS],
    /// x: 1 for a surface that blends layers.
    kind: [u32; 4],
}

impl Look {
    /// The uniform of `surface`.
    fn of(surface: &MeshSurface) -> Look {
        let mut maps = [MapUse::of(None); SLOTS];
        let mut kind = [0; 4];
        match &surface.look {
            SurfaceLook::Plain(use_of) => maps[0] = MapUse::of(Some(use_of)),
            SurfaceLook::Layers { layers, mask } => {
                kind[0] = 1;
                for (slot, layer) in maps.iter_mut().zip(layers) {
                    *slot = MapUse::of(layer.as_ref());
                }
                maps[SLOTS - 1] = MapUse::of(mask.as_ref());
            }
        }
        Look { maps, kind }
    }
}

/// The index of the picture that the shader reads out of slot `slot` of `surface`, into the textures of the mesh.
fn picture_of(surface: &MeshSurface, slot: usize) -> Option<usize> {
    let use_of = match (&surface.look, slot) {
        (SurfaceLook::Plain(use_of), 0) => Some(*use_of),
        (SurfaceLook::Layers { layers, .. }, 0..=3) => layers.get(slot).copied().flatten(),
        (SurfaceLook::Layers { mask, .. }, 4) => *mask,
        _ => None,
    }?;
    Some(use_of.texture)
}

/// One picture of a model on the card.
struct TextureGpu {
    view: wgpu::TextureView,
}

/// One surface of a model on the card: which triangles, and what they look like.
struct SurfaceGpu {
    range: Range<u32>,
    bind_group: wgpu::BindGroup,
}

/// One model on the card.
struct ModelGpu {
    vertices: wgpu::Buffer,
    indices: wgpu::Buffer,
    surfaces: Vec<SurfaceGpu>,
    triangles: u64,
}

/// One model's instances of one set, next to each other in the instance buffer.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Group {
    /// The index of the set in the sets of the scene.
    set: usize,
    /// The [`ModelMesh::id`] of the model that its instances draw.
    model: u64,
    /// Where its instances are in the instance buffer.
    instances: Range<u32>,
}

/// Which pass of a faded set draws the models.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ModelsPass {
    /// The depth of the shape only: a faded set does not show its own inside.
    Depth,
    /// The colours.
    Colour,
}

/// Draws the models of a scene; owns their GPU copies.
pub(crate) struct ModelsGpu {
    surface_layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    /// The picture of the slots that a surface does not use.
    blank: wgpu::TextureView,
    depth_only: wgpu::RenderPipeline,
    colour: wgpu::RenderPipeline,
    textures: BTreeMap<u64, TextureGpu>,
    models: BTreeMap<u64, ModelGpu>,
    /// The models that the device cannot take: they stay boxes and are not tried again.
    refused: BTreeSet<u64>,
    marks: Marks,
    /// The [`Objects`](crate::Objects) of the sets that the last frame had: a new list of them is not the old one.
    sets: Vec<u64>,
    /// What the last frame drew as its model, by set, mesh and index: a model that was read again under the same path
    /// is another list, and so are two paths that swap their meshes.
    listed: Vec<(usize, u64, usize)>,
    groups: Vec<Group>,
    instances: Option<wgpu::Buffer>,
    /// The instances that are drawn as their model, by set and index: their boxes step back.
    drawn: BTreeSet<(usize, usize)>,
    drawn_objects: u64,
    drawn_triangles: u64,
    sending: bool,
    uploads: u64,
    instance_writes: u64,
}

impl ModelsGpu {
    /// The pipelines and the layouts, which do not change. `globals` is the bind group of the frame, which the boxes
    /// and the models share.
    pub(crate) fn new(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        globals: &wgpu::BindGroupLayout,
        format: wgpu::TextureFormat,
        depth: wgpu::TextureFormat,
    ) -> ModelsGpu {
        let surface = surface_layout(device);
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("naves models"),
            bind_group_layouts: &[Some(globals), Some(&surface)],
            immediate_size: 0,
        });
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("naves models"),
            source: wgpu::ShaderSource::Wgsl(
                concat!(include_str!("globals.wgsl"), include_str!("models.wgsl")).into(),
            ),
        });
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("naves model sampler"),
            // no picture of a model is clamped: what goes over an edge comes in on the other side
            address_mode_u: wgpu::AddressMode::Repeat,
            address_mode_v: wgpu::AddressMode::Repeat,
            address_mode_w: wgpu::AddressMode::Repeat,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Linear,
            ..wgpu::SamplerDescriptor::default()
        });
        let blank = device
            .create_texture_with_data(
                queue,
                &texture_descriptor(1, 1, 1),
                wgpu::util::TextureDataOrder::LayerMajor,
                &GREY,
            )
            .create_view(&wgpu::TextureViewDescriptor::default());
        ModelsGpu {
            surface_layout: surface,
            sampler,
            blank,
            depth_only: pipeline(
                device,
                &layout,
                &module,
                format,
                depth,
                wgpu::ColorWrites::empty(),
            ),
            colour: pipeline(
                device,
                &layout,
                &module,
                format,
                depth,
                wgpu::ColorWrites::ALL,
            ),
            textures: BTreeMap::new(),
            models: BTreeMap::new(),
            refused: BTreeSet::new(),
            marks: Marks::default(),
            sets: Vec::new(),
            listed: Vec::new(),
            groups: Vec::new(),
            instances: None,
            drawn: BTreeSet::new(),
            drawn_objects: 0,
            drawn_triangles: 0,
            sending: false,
            uploads: 0,
            instance_writes: 0,
        }
    }

    /// How many models and pictures have been sent to the card so far.
    pub(crate) fn uploads(&self) -> u64 {
        self.uploads
    }

    /// How often a new instance buffer went to the card (for tests: a camera move alone adds none).
    pub(crate) fn instance_writes(&self) -> u64 {
        self.instance_writes
    }

    /// How many objects the last frame drew as their model.
    pub(crate) fn models_drawn(&self) -> u64 {
        self.drawn_objects
    }

    /// How many triangles those models had.
    pub(crate) fn triangles_drawn(&self) -> u64 {
        self.drawn_triangles
    }

    /// Whether a model that the scene holds is wanted and not on the card yet: another frame would send it.
    pub(crate) fn is_sending_models(&self) -> bool {
        self.sending
    }

    /// The instances that the last frame drew as their model: their boxes step back.
    pub(crate) fn drawn(&self) -> &BTreeSet<(usize, usize)> {
        &self.drawn
    }

    /// Brings the card up to date for this frame: sends what is wanted, drops what left, and writes the instances when
    /// the choice or the marks changed.
    pub(crate) fn prepare(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        scene: &Scene,
        camera: &Camera,
        size: (u32, u32),
    ) {
        self.drop_what_left(&scene.models);
        let limits = device.limits();
        // what is on the card decides what may be drawn, so a model that comes now is drawn in this frame
        let mut chosen = self.choose(scene, camera, size);
        if self.send(device, queue, scene, &chosen.wanted, &limits) {
            chosen = self.choose(scene, camera, size);
        }
        self.sending = chosen.wanted.iter().any(|path| {
            scene.models.get(path).is_some_and(|mesh| {
                !self.models.contains_key(&mesh.id()) && !self.refused.contains(&mesh.id())
            })
        });
        // The instances are written again only when the list of what the frame draws changes: the same instances with
        // the same meshes are that list in whatever order the camera sees them by distance, while a mesh that was read
        // again under the same path, or two paths that swap their meshes, are another one.
        let mut listed = self.listed(scene, &chosen);
        // what one buffer of the device cannot hold keeps its box, the end of the choice first; the groups and counts
        // follow what is left
        cut_to_one_buffer(&mut listed, &limits);
        let sets: Vec<u64> = scene.objects.iter().map(|set| set.objects.id()).collect();
        if self.marks == scene.marks && self.sets == sets && self.listed == listed {
            return;
        }
        self.marks.clone_from(&scene.marks);
        self.rebuild(device, scene, &listed);
        self.listed = listed;
        self.sets = sets;
    }

    /// Draws the models of `set` with the pipeline that is set in `kind`, and with the strength of its set.
    pub(crate) fn paint(
        &self,
        pass: &mut wgpu::RenderPass<'_>,
        globals: &wgpu::BindGroup,
        set: usize,
        opacity: f32,
        kind: ModelsPass,
    ) {
        let Some(instances) = &self.instances else {
            return;
        };
        if !self.groups.iter().any(|group| group.set == set) {
            return;
        }
        pass.set_pipeline(match kind {
            ModelsPass::Depth => &self.depth_only,
            ModelsPass::Colour => &self.colour,
        });
        pass.set_bind_group(0, globals, &[]);
        pass.set_vertex_buffer(1, instances.slice(..));
        set_opacity(pass, opacity);
        for group in self.groups.iter().filter(|group| group.set == set) {
            let Some(model) = self.models.get(&group.model) else {
                continue;
            };
            pass.set_vertex_buffer(0, model.vertices.slice(..));
            pass.set_index_buffer(model.indices.slice(..), wgpu::IndexFormat::Uint32);
            for surface in &model.surfaces {
                pass.set_bind_group(1, &surface.bind_group, &[]);
                pass.draw_indexed(surface.range.clone(), 0, group.instances.clone());
            }
        }
    }

    /// Which instances the frame draws as their model, with what is on the card now.
    fn choose(&self, scene: &Scene, camera: &Camera, size: (u32, u32)) -> Chosen {
        let on_card = |path: &str| -> Option<u64> {
            let mesh = scene.models.get(path)?;
            self.models
                .contains_key(&mesh.id())
                .then(|| mesh.triangles())
        };
        choose_models(
            camera,
            size,
            &scene.objects,
            &scene.marks,
            &on_card,
            TRIANGLE_BUDGET,
        )
    }

    /// The instances that this frame draws as their model, each with its set and the mesh that it shows, in the order
    /// of the choice.
    fn listed(&self, scene: &Scene, chosen: &Chosen) -> Vec<(usize, u64, usize)> {
        let mut listed: Vec<(usize, u64, usize)> = Vec::new();
        for &(set, index) in &chosen.drawn {
            let Some(instance) = scene
                .objects
                .get(set)
                .and_then(|group| group.objects.instances().get(index))
            else {
                continue;
            };
            let Some(mesh) = instance
                .model
                .as_ref()
                .and_then(|path| scene.models.get(path))
            else {
                continue;
            };
            if !self.models.contains_key(&mesh.id()) {
                continue;
            }
            listed.push((set, mesh.id(), index));
        }
        listed
    }

    /// Sends the wanted models that are not on the card yet, in their order, up to [`BYTES_PER_FRAME`] and at least
    /// one; true when one was sent.
    fn send(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        scene: &Scene,
        wanted: &[Arc<str>],
        limits: &wgpu::Limits,
    ) -> bool {
        let mut sent = 0_u64;
        let mut any = false;
        for path in wanted {
            let Some(mesh) = scene.models.get(path) else {
                continue;
            };
            if self.models.contains_key(&mesh.id()) || self.refused.contains(&mesh.id()) {
                continue;
            }
            if !fits(mesh, limits) {
                self.refused.insert(mesh.id());
                continue;
            }
            let bytes = self.bytes_to_send(mesh);
            if any && sent.saturating_add(bytes) > BYTES_PER_FRAME {
                break;
            }
            any = true;
            sent = sent.saturating_add(bytes);
            self.upload(device, queue, mesh);
        }
        any
    }

    /// The bytes that `mesh` takes on the card, without the pictures that are there already.
    fn bytes_to_send(&self, mesh: &ModelMesh) -> u64 {
        let mut bytes = mesh.geometry_bytes();
        for texture in mesh.textures() {
            if !self.textures.contains_key(&texture.id()) {
                bytes = bytes.saturating_add(texture.bytes());
            }
        }
        bytes
    }

    /// Sends `mesh` with the pictures that are not on the card yet.
    fn upload(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, mesh: &Arc<ModelMesh>) {
        for texture in mesh.textures() {
            if self.textures.contains_key(&texture.id()) {
                continue;
            }
            let view = upload_texture(device, queue, texture);
            self.textures.insert(texture.id(), TextureGpu { view });
            self.uploads += 1;
        }
        let vertices = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("naves model vertices"),
            contents: bytemuck::cast_slice(mesh.vertices()),
            usage: wgpu::BufferUsages::VERTEX,
        });
        let indices = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("naves model indices"),
            contents: bytemuck::cast_slice(mesh.indices()),
            usage: wgpu::BufferUsages::INDEX,
        });
        let mut surfaces = Vec::with_capacity(mesh.surfaces().len());
        for surface in mesh.surfaces() {
            let bind_group = self.surface_bind_group(device, mesh, surface);
            surfaces.push(SurfaceGpu {
                range: surface.range.clone(),
                bind_group,
            });
        }
        self.models.insert(
            mesh.id(),
            ModelGpu {
                vertices,
                indices,
                surfaces,
                triangles: mesh.triangles(),
            },
        );
        self.uploads += 1;
    }

    /// The bindings of the pictures and of the transform of one surface.
    fn surface_bind_group(
        &self,
        device: &wgpu::Device,
        mesh: &ModelMesh,
        surface: &MeshSurface,
    ) -> wgpu::BindGroup {
        let look = Look::of(surface);
        let uniform = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("naves model look"),
            contents: bytemuck::bytes_of(&look),
            usage: wgpu::BufferUsages::UNIFORM,
        });
        let views: Vec<wgpu::TextureView> = (0..SLOTS)
            .map(|slot| {
                picture_of(surface, slot)
                    .and_then(|index| mesh.textures().get(index))
                    .and_then(|texture| self.textures.get(&texture.id()))
                    .map_or_else(|| self.blank.clone(), |texture| texture.view.clone())
            })
            .collect();
        let mut entries = vec![wgpu::BindGroupEntry {
            binding: 0,
            resource: uniform.as_entire_binding(),
        }];
        entries.extend(
            views
                .iter()
                .enumerate()
                .map(|(index, view)| wgpu::BindGroupEntry {
                    binding: u32::try_from(index).unwrap_or(u32::MAX).saturating_add(1),
                    resource: wgpu::BindingResource::TextureView(view),
                }),
        );
        entries.push(wgpu::BindGroupEntry {
            binding: u32::try_from(SLOTS).unwrap_or(0).saturating_add(1),
            resource: wgpu::BindingResource::Sampler(&self.sampler),
        });
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("naves model bindings"),
            layout: &self.surface_layout,
            entries: &entries,
        })
    }

    /// Writes the instances of what this frame draws, in the order of the sets and of the models.
    fn rebuild(&mut self, device: &wgpu::Device, scene: &Scene, listed: &[(usize, u64, usize)]) {
        let selected: BTreeSet<&crate::ObjectKey> = scene.marks.selected.iter().collect();
        let hovered = scene.marks.hovered.as_ref();
        let mut groups: Vec<Group> = Vec::new();
        let mut packed: Vec<Packed> = Vec::with_capacity(listed.len());
        let mut drawn: BTreeSet<(usize, usize)> = BTreeSet::new();
        for &(set, model, index) in listed {
            let Some(instance) = scene
                .objects
                .get(set)
                .and_then(|group| group.objects.instances().get(index))
            else {
                continue;
            };
            let start = u32::try_from(packed.len()).unwrap_or(u32::MAX);
            let mut marks = 0_u32;
            if selected.contains(&instance.key) {
                marks |= SELECTED;
            }
            if hovered == Some(&instance.key) {
                marks |= HOVERED;
            }
            packed.push(Packed {
                right: instance.matrix[0],
                up: instance.matrix[1],
                forward: instance.matrix[2],
                at: instance.matrix[3],
                marks: [marks, 0, 0, 0],
            });
            drawn.insert((set, index));
            let end = u32::try_from(packed.len()).unwrap_or(u32::MAX);
            match groups.last_mut() {
                Some(last) if last.set == set && last.model == model => last.instances.end = end,
                _ => groups.push(Group {
                    set,
                    model,
                    instances: start..end,
                }),
            }
        }
        self.drawn_triangles = groups
            .iter()
            .map(|group| {
                let count = u64::from(group.instances.end.saturating_sub(group.instances.start));
                count.saturating_mul(
                    self.models
                        .get(&group.model)
                        .map_or(0, |model| model.triangles),
                )
            })
            .sum();
        self.drawn_objects = u64::try_from(packed.len()).unwrap_or(u64::MAX);
        if packed.is_empty() {
            self.instances = None;
        } else {
            self.instance_writes = self.instance_writes.saturating_add(1);
            self.instances = Some(
                device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                    label: Some("naves model instances"),
                    contents: bytemuck::cast_slice(&packed),
                    usage: wgpu::BufferUsages::VERTEX,
                }),
            );
        }
        self.groups = groups;
        self.drawn = drawn;
    }

    /// Drops the models and the pictures that the scene does not hold any more, also while no set is drawn.
    fn drop_what_left(&mut self, models: &LoadedModels) {
        let mut meshes: BTreeSet<u64> = BTreeSet::new();
        let mut pictures: BTreeSet<u64> = BTreeSet::new();
        for mesh in models.values() {
            meshes.insert(mesh.id());
            for texture in mesh.textures() {
                pictures.insert(texture.id());
            }
        }
        self.models.retain(|id, _| meshes.contains(id));
        self.textures.retain(|id, _| pictures.contains(id));
        self.refused.retain(|id| meshes.contains(id));
    }
}

/// The bindings of a surface: the transform of its pictures, the five pictures and the sampler.
fn surface_entries() -> Vec<wgpu::BindGroupLayoutEntry> {
    let mut entries = vec![wgpu::BindGroupLayoutEntry {
        binding: 0,
        visibility: wgpu::ShaderStages::FRAGMENT,
        ty: wgpu::BindingType::Buffer {
            ty: wgpu::BufferBindingType::Uniform,
            has_dynamic_offset: false,
            min_binding_size: None,
        },
        count: None,
    }];
    entries.extend((1..=SLOTS).map(|binding| wgpu::BindGroupLayoutEntry {
        binding: u32::try_from(binding).unwrap_or(u32::MAX),
        visibility: wgpu::ShaderStages::FRAGMENT,
        ty: wgpu::BindingType::Texture {
            sample_type: wgpu::TextureSampleType::Float { filterable: true },
            view_dimension: wgpu::TextureViewDimension::D2,
            multisampled: false,
        },
        count: None,
    }));
    entries.push(wgpu::BindGroupLayoutEntry {
        binding: u32::try_from(SLOTS).unwrap_or(u32::MAX).saturating_add(1),
        visibility: wgpu::ShaderStages::FRAGMENT,
        ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
        count: None,
    });
    entries
}

fn surface_layout(device: &wgpu::Device) -> wgpu::BindGroupLayout {
    device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("naves model bindings"),
        entries: &surface_entries(),
    })
}

fn pipeline(
    device: &wgpu::Device,
    layout: &wgpu::PipelineLayout,
    module: &wgpu::ShaderModule,
    format: wgpu::TextureFormat,
    depth: wgpu::TextureFormat,
    writes: wgpu::ColorWrites,
) -> wgpu::RenderPipeline {
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("naves models"),
        layout: Some(layout),
        vertex: wgpu::VertexState {
            module,
            entry_point: Some("vs_model"),
            compilation_options: wgpu::PipelineCompilationOptions::default(),
            buffers: &[
                Some(wgpu::VertexBufferLayout {
                    array_stride: size_of::<ModelVertex>() as u64,
                    step_mode: wgpu::VertexStepMode::Vertex,
                    attributes: &wgpu::vertex_attr_array![
                        0 => Float32x3, 1 => Snorm8x4, 2 => Float32x2, 3 => Float32x2
                    ],
                }),
                Some(wgpu::VertexBufferLayout {
                    array_stride: size_of::<Packed>() as u64,
                    step_mode: wgpu::VertexStepMode::Instance,
                    attributes: &wgpu::vertex_attr_array![
                        4 => Float32x4, 5 => Float32x4, 6 => Float32x4, 7 => Float32x4, 8 => Uint32
                    ],
                }),
            ],
        },
        primitive: wgpu::PrimitiveState {
            topology: wgpu::PrimitiveTopology::TriangleList,
            // the winding of a model of a mod is not reliable: both sides are drawn, and the shader turns the normal
            cull_mode: None,
            ..wgpu::PrimitiveState::default()
        },
        depth_stencil: Some(wgpu::DepthStencilState {
            format: depth,
            depth_write_enabled: Some(true),
            depth_compare: Some(wgpu::CompareFunction::GreaterEqual),
            stencil: wgpu::StencilState::default(),
            bias: wgpu::DepthBiasState::default(),
        }),
        multisample: wgpu::MultisampleState::default(),
        fragment: Some(wgpu::FragmentState {
            module,
            entry_point: Some("fs_model"),
            compilation_options: wgpu::PipelineCompilationOptions::default(),
            targets: &[Some(wgpu::ColorTargetState {
                format,
                // the strength of the set is the blend constant, as for the boxes
                blend: Some(wgpu::BlendState {
                    color: wgpu::BlendComponent {
                        src_factor: wgpu::BlendFactor::Constant,
                        dst_factor: wgpu::BlendFactor::OneMinusConstant,
                        operation: wgpu::BlendOperation::Add,
                    },
                    alpha: wgpu::BlendComponent::REPLACE,
                }),
                write_mask: writes,
            })],
        }),
        multiview_mask: None,
        cache: None,
    })
}

fn texture_descriptor(width: u32, height: u32, levels: u32) -> wgpu::TextureDescriptor<'static> {
    wgpu::TextureDescriptor {
        label: Some("naves model picture"),
        size: wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
        mip_level_count: levels,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        // never an sRGB format: the colours of a model are written as they are
        format: wgpu::TextureFormat::Rgba8Unorm,
        usage: wgpu::TextureUsages::TEXTURE_BINDING,
        view_formats: &[],
    }
}

/// Sends `texture` with all its levels.
fn upload_texture(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    texture: &ModelTexture,
) -> wgpu::TextureView {
    let levels = texture.levels();
    let (width, height) = levels.first().map_or((1, 1), image::RgbaImage::dimensions);
    let mut data: Vec<u8> = Vec::new();
    for level in levels {
        data.extend_from_slice(level.as_raw());
    }
    if data.is_empty() {
        data.extend_from_slice(&GREY);
    }
    device
        .create_texture_with_data(
            queue,
            &texture_descriptor(
                width.max(1),
                height.max(1),
                u32::try_from(levels.len().max(1)).unwrap_or(1),
            ),
            wgpu::util::TextureDataOrder::LayerMajor,
            &data,
        )
        .create_view(&wgpu::TextureViewDescriptor::default())
}

/// Cuts `listed` to the instances that one buffer of the device holds, and sorts them, so that each model of a set is
/// one run of instances. The list comes in the order of the choice, so what is cut is the least urgent, never a marked
/// one before others; it keeps its box.
fn cut_to_one_buffer(listed: &mut Vec<(usize, u64, usize)>, limits: &wgpu::Limits) {
    let packed = u64::try_from(size_of::<Packed>()).unwrap_or(u64::MAX);
    let hold = usize::try_from(limits.max_buffer_size / packed).unwrap_or(usize::MAX);
    listed.truncate(hold);
    listed.sort_unstable();
}

/// Whether `mesh` can go to the card: its buffers and its pictures are within the limits of the device.
fn fits(mesh: &ModelMesh, limits: &wgpu::Limits) -> bool {
    let vertices = mesh
        .vertices()
        .len()
        .saturating_mul(size_of::<ModelVertex>());
    let indices = mesh.indices().len().saturating_mul(size_of::<u32>());
    let bytes = u64::try_from(vertices.saturating_add(indices)).unwrap_or(u64::MAX);
    if bytes > limits.max_buffer_size {
        return false;
    }
    mesh.textures().iter().all(|texture| {
        texture.levels().first().is_none_or(|level| {
            let (width, height) = level.dimensions();
            width.max(height) <= limits.max_texture_dimension_2d
        })
    })
}

#[cfg(test)]
mod tests {
    use dayzmake_core::render::{Scene as ModelScene, Surface, Triangle};

    use super::*;

    /// The mesh of one triangle of one colour.
    fn triangle() -> ModelMesh {
        let scene = ModelScene::new(
            vec![Triangle::new(
                [[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]],
                [[0.0, 0.0, 1.0]; 3],
                [[0.0, 0.0], [1.0, 0.0], [0.0, 1.0]],
                0,
            )],
            vec![Surface::Colour([200, 100, 50, 255])],
        );
        let Ok(mesh) = ModelMesh::from_scene(&scene, [0.0; 3]) else {
            panic!("the mesh of the test is sound");
        };
        mesh
    }

    #[test]
    fn only_the_instances_that_one_buffer_holds_are_drawn() {
        // a device whose instance buffer takes three instances
        let limits = wgpu::Limits {
            max_buffer_size: 3 * u64::try_from(size_of::<Packed>()).unwrap_or(1),
            ..wgpu::Limits::default()
        };
        // in the order of the choice: the marked one first, whose set is the last
        let listed = [(1, 2, 1), (0, 1, 1), (0, 1, 0), (1, 2, 0)];
        let mut cut = listed.to_vec();
        cut_to_one_buffer(&mut cut, &limits);
        assert_eq!(
            cut,
            [(0, 1, 0), (0, 1, 1), (1, 2, 1)],
            "the marked one stays, the last of the choice does not fit, and each model is one run"
        );
        // what fits is left as it is
        let mut room = listed.to_vec();
        cut_to_one_buffer(&mut room, &wgpu::Limits::default());
        assert_eq!(room, [(0, 1, 0), (0, 1, 1), (1, 2, 0), (1, 2, 1)]);
    }

    #[test]
    fn a_model_beyond_the_limits_of_the_device_keeps_its_box() {
        let mesh = triangle();
        assert!(fits(&mesh, &wgpu::Limits::default()));
        // a device whose buffers are smaller than the geometry of the model
        let small = wgpu::Limits {
            max_buffer_size: 8,
            ..wgpu::Limits::default()
        };
        assert!(!fits(&mesh, &small), "a buffer that is too large");
        // and one whose pictures have to be smaller than the one of the colour
        let flat = wgpu::Limits {
            max_texture_dimension_2d: 0,
            ..wgpu::Limits::default()
        };
        assert!(!fits(&mesh, &flat), "a picture that is too large");
    }
}
