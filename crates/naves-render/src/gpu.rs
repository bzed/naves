// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The wgpu renderer: terrain tiles draped with one texture per map layer, drawn into any colour target (the
//! GUI's surface or an offscreen texture).

use std::collections::{BTreeMap, HashMap};
use std::future::Future;
use std::sync::Arc;
use std::task::{Context, Poll, Waker};

use bytemuck::{Pod, Zeroable};
use wgpu::util::DeviceExt;

use crate::models::ModelMesh;
use crate::models_gpu::ModelsGpu;
use crate::objects_gpu::{ObjectLook, ObjectsGpu, Viewed};
use crate::{Camera, Marks, ObjectSet, Terrain};

/// The most layers one scene can carry.
pub const MAX_LAYERS: usize = 8;
/// The fixed noon sun: its elevation above the horizon, from the south.
pub const SUN_ELEVATION_DEG: f32 = 50.0;
/// The light the shadow side gets, 0 to 1.
pub const AMBIENT: f32 = 0.35;
/// Where the depth buffer is cleared to: the reverse-Z projection puts the far plane at 0.
pub const DEPTH_CLEAR: f32 = 0.0;
/// The depth format the offscreen renderer uses.
const OFFSCREEN_DEPTH: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;
/// The colour format of the offscreen image: not sRGB, the values are written as they are.
const OFFSCREEN_COLOUR: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;
/// Cached meshes beyond this number are dropped when they are not in the current frame.
const CACHE_LIMIT: usize = 2048;
/// The nearest distance drawn, in metres.
pub(crate) const NEAR_M: f64 = 0.5;

/// The models that the scene holds, by the path that an instance names: those that the window has read so far.
pub type LoadedModels = Arc<BTreeMap<Arc<str>, Arc<ModelMesh>>>;

/// A whole-map picture, north up.
#[derive(Clone, Debug)]
pub struct Drape {
    /// The pixels (straight alpha), one per map cell or coarser.
    pub image: Arc<image::RgbaImage>,
    /// Changes whenever `image` does; the GPU copy is renewed only then.
    pub generation: u64,
}

/// What to draw.
#[derive(Debug)]
pub struct Scene {
    /// The tiled terrain.
    pub terrain: Terrain,
    /// The base picture.
    pub base: Drape,
    /// Layers over the base, at most [`MAX_LAYERS`]; more are ignored.
    pub layers: Vec<Drape>,
    /// Opacity per layer, 0 to 1; a missing entry counts as 1.
    pub opacities: Vec<f32>,
    /// The colour of the sky (the clear colour), each 0 to 1.
    pub sky: [f32; 3],
    /// The objects on the terrain, in sets that change apart from each other.
    pub objects: Vec<ObjectSet>,
    /// The colours of the objects.
    pub look: ObjectLook,
    /// The objects that are selected or under the pointer.
    pub marks: Marks,
    /// The models that an object may be drawn as; an object whose model is not here keeps its box.
    pub models: LoadedModels,
}

/// Why an offscreen render failed.
#[derive(Debug, thiserror::Error)]
pub enum RenderError {
    /// No graphics adapter (a GPU or a software one such as lavapipe) is available.
    #[error("no graphics adapter is available")]
    NoAdapter,
    /// The adapter did not give a device.
    #[error("cannot create the graphics device: {0}")]
    Device(String),
    /// The image size is zero or too large.
    #[error("the image size {0} x {1} cannot be rendered")]
    Size(u32, u32),
    /// Copying the picture back from the GPU failed.
    #[error("cannot read the picture back: {0}")]
    Readback(String),
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Globals {
    view_proj: [[f32; 4]; 4],
    opacity: [[f32; 4]; 2],
    sun: [f32; 4],
}

struct TileGpu {
    revision: u64,
    vertices: wgpu::Buffer,
    indices: wgpu::Buffer,
    count: u32,
}

struct DrapeGpu {
    generation: u64,
    view: wgpu::TextureView,
}

/// Draws a [`Scene`]; owns the GPU copies of tiles, drapes and objects.
pub struct Renderer {
    pipeline: wgpu::RenderPipeline,
    layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    globals: wgpu::Buffer,
    /// A 1 x 1 transparent picture for the unused layer slots.
    blank: wgpu::TextureView,
    base: Option<DrapeGpu>,
    layers: Vec<Option<DrapeGpu>>,
    bind_group: Option<wgpu::BindGroup>,
    tiles: HashMap<(u32, u32, u8), TileGpu>,
    /// The terrain the tiles were made from.
    terrain_id: u64,
    /// The tiles of the last `prepare`, in draw order; the index is the instance.
    draws: Vec<(u32, u32, u8)>,
    instances: Option<wgpu::Buffer>,
    uploads: u64,
    objects: ObjectsGpu,
    models: ModelsGpu,
}

impl Renderer {
    /// Builds the pipeline for a colour target of `format` and a depth buffer of `depth` (reverse-Z: cleared to
    /// [`DEPTH_CLEAR`], compared with "greater or equal").
    #[must_use]
    pub fn new(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        format: wgpu::TextureFormat,
        depth: wgpu::TextureFormat,
    ) -> Renderer {
        let layout = bind_layout(device);
        let pipeline = make_pipeline(device, &layout, format, depth);
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("naves drape sampler"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..wgpu::SamplerDescriptor::default()
        });
        let globals = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("naves globals"),
            size: size_of::<Globals>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let blank = upload_image(device, queue, &image::RgbaImage::new(1, 1)).0;
        let objects = ObjectsGpu::new(device, format, depth);
        let models = ModelsGpu::new(device, queue, objects.globals_layout(), format, depth);
        Renderer {
            pipeline,
            layout,
            sampler,
            globals,
            blank,
            base: None,
            layers: Vec::new(),
            bind_group: None,
            tiles: HashMap::new(),
            terrain_id: 0,
            draws: Vec::new(),
            instances: None,
            uploads: 0,
            objects,
            models,
        }
    }

    /// How many tile meshes, drapes and sets of objects have been sent to the GPU so far (for tests: changing only
    /// opacities, marks or the camera adds nothing).
    #[must_use]
    pub fn uploads(&self) -> u64 {
        self.uploads + self.objects.uploads() + self.models.uploads()
    }

    /// How many boxes the last frame drew: those of the tiles in view (for tests and measurements).
    #[must_use]
    pub fn boxes_drawn(&self) -> u64 {
        self.objects.boxes_drawn()
    }

    /// How many objects the last frame drew as their model.
    #[must_use]
    pub fn models_drawn(&self) -> u64 {
        self.models.models_drawn()
    }

    /// How many triangles those models had.
    #[must_use]
    pub fn triangles_drawn(&self) -> u64 {
        self.models.triangles_drawn()
    }

    /// Whether a wanted model is not on the card yet: another frame sends it.
    #[must_use]
    pub fn is_sending_models(&self) -> bool {
        self.models.is_sending_models()
    }

    /// How often a new instance buffer of the models went to the card (for tests: a camera move alone adds none).
    #[must_use]
    pub fn instance_writes(&self) -> u64 {
        self.models.instance_writes()
    }

    /// Brings the GPU up to date for this frame: uploads the tiles in view and the drapes whose generation changed,
    /// and writes the camera and the opacities.
    pub fn prepare(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        scene: &Scene,
        camera: &Camera,
        size: (u32, u32),
    ) {
        let max_dim = device.limits().max_texture_dimension_2d;
        let mut changed = self.sync_drape(device, queue, &scene.base, None, max_dim);
        let wanted = scene.layers.len().min(MAX_LAYERS);
        self.layers.resize_with(MAX_LAYERS, || None);
        for slot in 0..MAX_LAYERS {
            changed |= match scene.layers.get(slot).filter(|_| slot < wanted) {
                Some(layer) => self.sync_drape(device, queue, layer, Some(slot), max_dim),
                None => self.layers.get_mut(slot).and_then(Option::take).is_some(),
            };
        }
        if changed || self.bind_group.is_none() {
            self.bind_group = Some(self.make_bind_group(device));
        }

        let aspect = f64::from(size.0.max(1)) / f64::from(size.1.max(1));
        if self.terrain_id != scene.terrain.id() {
            // another terrain (a project was opened): its revisions start again, so the old meshes must not match
            self.tiles.clear();
            self.terrain_id = scene.terrain.id();
        }
        let draws = scene.terrain.select(camera, aspect);
        self.draws.clear();
        let mut instances: Vec<[f32; 4]> = Vec::new();
        for draw in &draws {
            let key = (draw.tile.0, draw.tile.1, draw.lod);
            let revision = scene.terrain.revision(draw.tile);
            if self.tiles.get(&key).is_none_or(|t| t.revision != revision) {
                let tile = upload_tile(device, &scene.terrain, draw.tile, draw.lod, revision);
                self.tiles.insert(key, tile);
                self.uploads += 1;
            }
            let offset = scene.terrain.tile_origin(draw.tile) - camera.eye;
            instances.push([narrow(offset.x), narrow(offset.y), narrow(offset.z), 0.0]);
            self.draws.push(key);
        }
        if self.tiles.len() > CACHE_LIMIT {
            let keep: std::collections::HashSet<_> = self.draws.iter().copied().collect();
            self.tiles.retain(|k, _| keep.contains(k));
        }
        self.instances = (!instances.is_empty()).then(|| {
            device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("naves tile offsets"),
                contents: bytemuck::cast_slice(&instances),
                usage: wgpu::BufferUsages::VERTEX,
            })
        });

        let far = scene.terrain.extent_m() * 2.0 + camera.eye.z.abs() + 1000.0;
        let view_proj = camera.view_proj(aspect, NEAR_M, far);
        let mut opacity = [[0.0_f32; 4]; 2];
        for slot in 0..MAX_LAYERS {
            let o = scene.opacities.get(slot).copied().unwrap_or(1.0);
            let o = if o.is_finite() {
                o.clamp(0.0, 1.0)
            } else {
                0.0
            };
            if let Some(cell) = opacity.get_mut(slot / 4).and_then(|v| v.get_mut(slot % 4)) {
                *cell = o;
            }
        }
        let el = SUN_ELEVATION_DEG.to_radians();
        // From the south: the sun stands in the south at noon on the northern hemisphere.
        let sun = [0.0, -el.cos(), el.sin(), AMBIENT];
        let globals = Globals {
            view_proj: view_proj.to_cols_array_2d(),
            opacity,
            sun,
        };
        queue.write_buffer(&self.globals, 0, bytemuck::bytes_of(&globals));
        // first the models, so that the boxes of the objects that are drawn as them step back in this frame
        self.models.prepare(device, queue, scene, camera, size);
        let view = Viewed {
            camera,
            view_proj,
            size,
        };
        self.objects
            .prepare(device, queue, scene, view, self.models.drawn());
    }

    /// Draws what `prepare` set up. The pass needs a colour target and a depth buffer cleared to [`DEPTH_CLEAR`].
    pub fn paint(&self, pass: &mut wgpu::RenderPass<'_>) {
        // without a tile in view there may still be an object against the sky
        if let (Some(bind_group), Some(instances)) = (&self.bind_group, &self.instances) {
            pass.set_pipeline(&self.pipeline);
            pass.set_bind_group(0, bind_group, &[]);
            pass.set_vertex_buffer(1, instances.slice(..));
            for (i, key) in self.draws.iter().enumerate() {
                let Some(tile) = self.tiles.get(key) else {
                    continue;
                };
                let Ok(i) = u32::try_from(i) else { break };
                pass.set_vertex_buffer(0, tile.vertices.slice(..));
                pass.set_index_buffer(tile.indices.slice(..), wgpu::IndexFormat::Uint32);
                pass.draw_indexed(0..tile.count, 0, i..i + 1);
            }
        }
        self.objects.paint(pass, &self.models);
    }

    /// Uploads `drape` into its slot when its generation is new; true when something was uploaded.
    fn sync_drape(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        drape: &Drape,
        slot: Option<usize>,
        max_dim: u32,
    ) -> bool {
        let current = match slot {
            None => &mut self.base,
            Some(i) => match self.layers.get_mut(i) {
                Some(s) => s,
                None => return false,
            },
        };
        if current
            .as_ref()
            .is_some_and(|c| c.generation == drape.generation)
        {
            return false;
        }
        let (w, h) = drape.image.dimensions();
        let (view, _) = if w > max_dim || h > max_dim {
            // Larger than the device allows: shrink to fit.
            let k = f64::from(max_dim) / f64::from(w.max(h));
            let small = image::imageops::resize(
                &*drape.image,
                scaled(w, k),
                scaled(h, k),
                image::imageops::FilterType::Triangle,
            );
            upload_image(device, queue, &small)
        } else {
            upload_image(device, queue, &drape.image)
        };
        *current = Some(DrapeGpu {
            generation: drape.generation,
            view,
        });
        self.uploads += 1;
        true
    }

    fn make_bind_group(&self, device: &wgpu::Device) -> wgpu::BindGroup {
        let view_of = |d: &Option<DrapeGpu>| match d {
            Some(d) => d.view.clone(),
            None => self.blank.clone(),
        };
        let base = view_of(&self.base);
        let layers: Vec<wgpu::TextureView> = (0..MAX_LAYERS)
            .map(|i| view_of(self.layers.get(i).unwrap_or(&None)))
            .collect();
        let mut entries = vec![
            wgpu::BindGroupEntry {
                binding: 0,
                resource: self.globals.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: wgpu::BindingResource::Sampler(&self.sampler),
            },
            wgpu::BindGroupEntry {
                binding: 2,
                resource: wgpu::BindingResource::TextureView(&base),
            },
        ];
        for (binding, view) in (3..).zip(&layers) {
            entries.push(wgpu::BindGroupEntry {
                binding,
                resource: wgpu::BindingResource::TextureView(view),
            });
        }
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("naves terrain bindings"),
            layout: &self.layout,
            entries: &entries,
        })
    }
}

fn bind_layout(device: &wgpu::Device) -> wgpu::BindGroupLayout {
    let texture_entry = |binding| wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::FRAGMENT,
        ty: wgpu::BindingType::Texture {
            sample_type: wgpu::TextureSampleType::Float { filterable: true },
            view_dimension: wgpu::TextureViewDimension::D2,
            multisampled: false,
        },
        count: None,
    };
    let mut entries = vec![
        wgpu::BindGroupLayoutEntry {
            binding: 0,
            visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Uniform,
                has_dynamic_offset: false,
                min_binding_size: None,
            },
            count: None,
        },
        wgpu::BindGroupLayoutEntry {
            binding: 1,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
            count: None,
        },
    ];
    entries.extend((2..=10).map(texture_entry));
    device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("naves terrain bindings"),
        entries: &entries,
    })
}

fn make_pipeline(
    device: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    format: wgpu::TextureFormat,
    depth: wgpu::TextureFormat,
) -> wgpu::RenderPipeline {
    let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("naves terrain"),
        source: wgpu::ShaderSource::Wgsl(include_str!("terrain.wgsl").into()),
    });
    let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("naves terrain layout"),
        bind_group_layouts: &[Some(layout)],
        immediate_size: 0,
    });
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("naves terrain"),
        layout: Some(&pipeline_layout),
        vertex: wgpu::VertexState {
            module: &module,
            entry_point: Some("vs_main"),
            compilation_options: wgpu::PipelineCompilationOptions::default(),
            buffers: &[
                Some(wgpu::VertexBufferLayout {
                    array_stride: 8 * 4,
                    step_mode: wgpu::VertexStepMode::Vertex,
                    attributes: &wgpu::vertex_attr_array![
                        0 => Float32x3, 1 => Float32x3, 2 => Float32x2
                    ],
                }),
                Some(wgpu::VertexBufferLayout {
                    array_stride: 4 * 4,
                    step_mode: wgpu::VertexStepMode::Instance,
                    attributes: &wgpu::vertex_attr_array![3 => Float32x4],
                }),
            ],
        },
        primitive: wgpu::PrimitiveState {
            topology: wgpu::PrimitiveTopology::TriangleList,
            // Skirts face outwards and the winding of a tile seen from below does not matter: draw both.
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
            module: &module,
            entry_point: Some("fs_main"),
            compilation_options: wgpu::PipelineCompilationOptions::default(),
            targets: &[Some(wgpu::ColorTargetState {
                format,
                blend: None,
                write_mask: wgpu::ColorWrites::ALL,
            })],
        }),
        multiview_mask: None,
        cache: None,
    })
}

fn scaled(n: u32, k: f64) -> u32 {
    // Rounded and at least 1; the value is at most `n`, so the conversion cannot fail.
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "a positive value no larger than n"
    )]
    let v = (f64::from(n) * k).round().max(1.0) as u32;
    v
}

#[expect(clippy::cast_possible_truncation, reason = "metres to the GPU's f32")]
fn narrow(v: f64) -> f32 {
    v as f32
}

fn upload_image(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    img: &image::RgbaImage,
) -> (wgpu::TextureView, wgpu::Texture) {
    let (w, h) = img.dimensions();
    let texture = device.create_texture_with_data(
        queue,
        &wgpu::TextureDescriptor {
            label: Some("naves drape"),
            size: wgpu::Extent3d {
                width: w.max(1),
                height: h.max(1),
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            // Never an sRGB format: egui's surface is not one and the values are written as they are.
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        },
        wgpu::util::TextureDataOrder::LayerMajor,
        if w == 0 || h == 0 {
            &[0, 0, 0, 0]
        } else {
            img.as_raw()
        },
    );
    (
        texture.create_view(&wgpu::TextureViewDescriptor::default()),
        texture,
    )
}

fn upload_tile(
    device: &wgpu::Device,
    terrain: &Terrain,
    tile: (u32, u32),
    lod: u8,
    revision: u64,
) -> TileGpu {
    let mesh = terrain.mesh(tile, lod);
    let mut data: Vec<f32> = Vec::with_capacity(mesh.positions.len() * 8);
    for ((p, n), uv) in mesh.positions.iter().zip(&mesh.normals).zip(&mesh.uv) {
        data.extend_from_slice(p);
        data.extend_from_slice(n);
        data.extend_from_slice(uv);
    }
    // wgpu rejects empty buffers' contents; a one-element buffer is never drawn (count 0).
    let empty = [0.0_f32; 8];
    let vertices = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
        label: Some("naves tile vertices"),
        contents: bytemuck::cast_slice(if data.is_empty() { &empty } else { &data }),
        usage: wgpu::BufferUsages::VERTEX,
    });
    let zero = [0_u32; 3];
    let indices = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
        label: Some("naves tile indices"),
        contents: bytemuck::cast_slice(if mesh.indices.is_empty() {
            &zero
        } else {
            &mesh.indices
        }),
        usage: wgpu::BufferUsages::INDEX,
    });
    TileGpu {
        revision,
        vertices,
        indices,
        count: u32::try_from(mesh.indices.len()).unwrap_or(0),
    }
}

/// A device without a window, for pictures written to a file and for tests.
pub struct OffscreenRenderer {
    device: wgpu::Device,
    queue: wgpu::Queue,
    renderer: Renderer,
    adapter: String,
}

impl OffscreenRenderer {
    /// Uses the best adapter (software ones too; `WGPU_BACKEND` and `VK_ICD_FILENAMES` choose, for example
    /// lavapipe) or fails with [`RenderError::NoAdapter`].
    ///
    /// # Errors
    /// No adapter, or no device.
    pub fn new() -> Result<Self, RenderError> {
        Self::with_descriptor(wgpu::InstanceDescriptor::new_without_display_handle_from_env())
    }

    /// Like [`OffscreenRenderer::new`] but only looks at `backends`; an empty set finds no adapter (for tests).
    ///
    /// # Errors
    /// No adapter, or no device.
    pub fn with_backends(backends: wgpu::Backends) -> Result<Self, RenderError> {
        let mut desc = wgpu::InstanceDescriptor::new_without_display_handle();
        desc.backends = backends;
        Self::with_descriptor(desc)
    }

    fn with_descriptor(desc: wgpu::InstanceDescriptor) -> Result<Self, RenderError> {
        let instance = wgpu::Instance::new(desc);
        let adapter = block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::None,
            force_fallback_adapter: false,
            compatible_surface: None,
            apply_limit_buckets: false,
        }))
        .map_err(|_| RenderError::NoAdapter)?;
        let (device, queue) = block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            label: Some("naves offscreen"),
            required_limits: adapter.limits(),
            ..wgpu::DeviceDescriptor::default()
        }))
        .map_err(|e| RenderError::Device(e.to_string()))?;
        let renderer = Renderer::new(&device, &queue, OFFSCREEN_COLOUR, OFFSCREEN_DEPTH);
        Ok(Self {
            device,
            queue,
            renderer,
            adapter: adapter.get_info().name,
        })
    }

    /// The name of the adapter in use, for example "llvmpipe" for the software one.
    #[must_use]
    pub fn adapter_name(&self) -> &str {
        &self.adapter
    }

    /// The renderer's upload counter.
    #[must_use]
    pub fn uploads(&self) -> u64 {
        self.renderer.uploads()
    }

    /// See [`Renderer::boxes_drawn`].
    #[must_use]
    pub fn boxes_drawn(&self) -> u64 {
        self.renderer.boxes_drawn()
    }

    /// See [`Renderer::models_drawn`].
    #[must_use]
    pub fn models_drawn(&self) -> u64 {
        self.renderer.models_drawn()
    }

    /// See [`Renderer::triangles_drawn`].
    #[must_use]
    pub fn triangles_drawn(&self) -> u64 {
        self.renderer.triangles_drawn()
    }

    /// See [`Renderer::is_sending_models`].
    #[must_use]
    pub fn is_sending_models(&self) -> bool {
        self.renderer.is_sending_models()
    }

    /// See [`Renderer::instance_writes`].
    #[must_use]
    pub fn instance_writes(&self) -> u64 {
        self.renderer.instance_writes()
    }

    /// Draws the scene into an RGBA picture of `size` (width, height).
    ///
    /// # Errors
    /// A size of zero or beyond the device's limit, or a failed read-back.
    pub fn render(
        &mut self,
        scene: &Scene,
        camera: &Camera,
        size: (u32, u32),
    ) -> Result<image::RgbaImage, RenderError> {
        let (w, h) = size;
        if w == 0 || h == 0 || w.max(h) > self.device.limits().max_texture_dimension_2d {
            return Err(RenderError::Size(w, h));
        }
        self.renderer
            .prepare(&self.device, &self.queue, scene, camera, size);
        let extent = wgpu::Extent3d {
            width: w,
            height: h,
            depth_or_array_layers: 1,
        };
        let texture_desc = |format, usage| wgpu::TextureDescriptor {
            label: Some("naves offscreen"),
            size: extent,
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage,
            view_formats: &[],
        };
        let colour = self.device.create_texture(&texture_desc(
            OFFSCREEN_COLOUR,
            wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        ));
        let depth = self.device.create_texture(&texture_desc(
            OFFSCREEN_DEPTH,
            wgpu::TextureUsages::RENDER_ATTACHMENT,
        ));
        let colour_view = colour.create_view(&wgpu::TextureViewDescriptor::default());
        let depth_view = depth.create_view(&wgpu::TextureViewDescriptor::default());
        let row_bytes = w.checked_mul(4).ok_or(RenderError::Size(w, h))?;
        let padded = row_bytes.next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
        let buffer_size = u64::from(padded) * u64::from(h);
        let readback = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("naves readback"),
            size: buffer_size,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("naves offscreen"),
            });
        {
            let [red, green, blue] = scene.sky.map(f64::from);
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("naves offscreen"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &colour_view,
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
                    view: &depth_view,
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
            self.renderer.paint(&mut pass);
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
        self.queue.submit([encoder.finish()]);
        self.read_back(&readback, (w, h), padded)
    }

    fn read_back(
        &self,
        readback: &wgpu::Buffer,
        size: (u32, u32),
        padded: u32,
    ) -> Result<image::RgbaImage, RenderError> {
        let (w, h) = size;
        let row_bytes = w * 4;
        let (tx, rx) = std::sync::mpsc::channel();
        readback.slice(..).map_async(wgpu::MapMode::Read, move |r| {
            // The receiver lives until we have the answer; a failed send means we gave up already.
            let _ = tx.send(r);
        });
        self.device
            .poll(wgpu::PollType::wait_indefinitely())
            .map_err(|e| RenderError::Readback(e.to_string()))?;
        rx.recv()
            .map_err(|e| RenderError::Readback(e.to_string()))?
            .map_err(|e| RenderError::Readback(e.to_string()))?;
        let mapped = readback
            .slice(..)
            .get_mapped_range()
            .map_err(|e| RenderError::Readback(e.to_string()))?;
        let mut pixels = Vec::with_capacity(row_bytes as usize * h as usize);
        for row in mapped.chunks(padded as usize).take(h as usize) {
            pixels.extend_from_slice(row.get(..row_bytes as usize).unwrap_or(&[]));
        }
        drop(mapped);
        readback.unmap();
        image::RgbaImage::from_raw(w, h, pixels)
            .ok_or_else(|| RenderError::Readback("the picture has the wrong size".into()))
    }
}

/// Renders `scene` as seen from `camera` into a picture without a window.
///
/// # Errors
/// [`RenderError::NoAdapter`] when there is no graphics adapter; see [`OffscreenRenderer::render`].
pub fn render_offscreen(
    scene: &Scene,
    camera: &Camera,
    size: (u32, u32),
) -> Result<image::RgbaImage, RenderError> {
    OffscreenRenderer::new()?.render(scene, camera, size)
}

/// Runs a future that finishes without outside help (wgpu's adapter and device requests do on native targets).
fn block_on<F: Future>(future: F) -> F::Output {
    let mut future = std::pin::pin!(future);
    let mut cx = Context::from_waker(Waker::noop());
    loop {
        if let Poll::Ready(v) = future.as_mut().poll(&mut cx) {
            return v;
        }
        std::thread::yield_now();
    }
}
