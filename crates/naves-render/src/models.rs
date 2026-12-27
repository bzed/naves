// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! A model of the game as the data that the 3D view sends to the graphics card: its vertices, its triangles sorted by
//! surface, and its textures, shrunk to at most [`MAX_TEXTURE_SIDE`] pixels a side and with all their levels down to
//! one pixel.
//!
//! The scene comes from game files and from mods and is untrusted: a point or a texture coordinate that is not a
//! number, a surface that is not there and a model with too many triangles are errors, nothing panics.

use std::collections::{BTreeMap, HashMap};
use std::fmt;
use std::ops::Range;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use dayzmake_core::render::{LayerImage, Layered, Scene, Surface, TextureMap, Triangle, UvSet};
use image::{Rgba, RgbaImage};

/// The largest side of a texture, in pixels.
pub const MAX_TEXTURE_SIDE: u32 = 256;

/// The most triangles that a model of the view may have.
const MAX_TRIANGLES: usize = 1_000_000;

/// The colour of a surface without a picture.
const GREY: [u8; 4] = [128, 128, 128, 255];

/// The alpha from which a pixel is solid: seven eighths of the way to opaque. A picture without a single one of them is
/// see-through everywhere or holds no colour, as the picture of water, glass or smoke does.
const SOLID: u8 = 224;

/// The alpha from which the shader draws a pixel: one half, the cut of its alpha test. What is below is left out.
const DRAWN: u8 = 128;

/// The normal of a corner that has none of its own and whose face has none either: straight up.
const UP: [f32; 3] = [0.0, 1.0, 0.0];

/// The start value of the FNV-1a hash.
const FNV_OFFSET: u64 = 0xcbf2_9ce4_8422_2325;

/// The factor of each step of the FNV-1a hash.
const FNV_PRIME: u64 = 0x0000_0100_0000_01b3;

/// The number the next [`ModelMesh`] and [`ModelTexture`] get as their identity (a counter, nothing else is shared).
static NEXT_ID: AtomicU64 = AtomicU64::new(1);

/// One corner of a triangle, as the graphics card takes it.
#[repr(C)]
#[derive(Clone, Copy, Debug, bytemuck::Pod, bytemuck::Zeroable)]
pub struct ModelVertex {
    /// The point, relative to the centre of the model, in metres.
    pub at: [f32; 3],
    /// The normal, each axis -127 for -1 and 127 for 1; the fourth value is 0.
    pub normal: [i8; 4],
    /// The texture coordinates of the first set.
    pub uv: [f32; 2],
    /// The texture coordinates of the second set, which the layers of a `Multi` material read.
    pub uv2: [f32; 2],
}

/// A picture of a model with all its levels, from the largest down to one pixel.
pub struct ModelTexture {
    /// Unique among the textures of the process.
    id: u64,
    /// The hash of the sides and pixels of the levels, for telling pictures apart quickly.
    hash: u64,
    /// The picture, halved again and again; the first level is at most [`MAX_TEXTURE_SIDE`] pixels a side.
    levels: Vec<RgbaImage>,
}

impl ModelTexture {
    /// The picture of `image`, shrunk to at most [`MAX_TEXTURE_SIDE`] pixels a side, with all levels down to
    /// 1 x 1. A picture without a pixel is grey, like a texture that is missing.
    #[must_use]
    pub fn new(image: &RgbaImage) -> ModelTexture {
        ModelTexture::build(image, false)
    }

    /// The picture of a cut-out `image` (a wire fence, a net, the branches of a tree): as [`ModelTexture::new`], and
    /// every level below the largest keeps the share of drawn pixels that the largest one draws.
    ///
    /// Averaging the alpha of a thin cut-out lets its smaller levels fall below the cut of the shader and draw nothing
    /// at all, so the model would vanish where one of those levels is read and its box would show through. Only a
    /// picture that a plain surface reads is made this way: water, glass, layers and masks keep their levels as they
    /// are.
    #[must_use]
    pub fn cut_out(image: &RgbaImage) -> ModelTexture {
        ModelTexture::build(image, true)
    }

    /// The levels of `image`, and whether they keep its coverage.
    fn build(image: &RgbaImage, keep_coverage: bool) -> ModelTexture {
        let mut largest = if image.width() == 0 || image.height() == 0 {
            RgbaImage::from_pixel(1, 1, Rgba(GREY))
        } else {
            image.clone()
        };
        while largest.width() > MAX_TEXTURE_SIDE || largest.height() > MAX_TEXTURE_SIDE {
            largest = halve(&largest);
        }
        let mut levels = vec![largest];
        while let Some(last) = levels.last() {
            if last.width() <= 1 && last.height() <= 1 {
                break;
            }
            let smaller = halve(last);
            levels.push(smaller);
        }
        if keep_coverage {
            keep_the_coverage(&mut levels);
        }
        let hash = hash_of(&levels);
        ModelTexture {
            id: NEXT_ID.fetch_add(1, Ordering::Relaxed),
            hash,
            levels,
        }
    }

    /// Its identity, unique among the textures of the process.
    #[must_use]
    pub const fn id(&self) -> u64 {
        self.id
    }

    /// The picture from the largest level down to one pixel.
    #[must_use]
    pub fn levels(&self) -> &[RgbaImage] {
        &self.levels
    }

    /// The hash of the sides and pixels of the levels: a picture is looked up by it quickly, and
    /// [`ModelTexture::is_same_as`] tells the ones it collides with apart.
    #[must_use]
    pub const fn hash(&self) -> u64 {
        self.hash
    }

    /// The bytes that the levels take, as they go to the graphics card.
    #[must_use]
    pub fn bytes(&self) -> u64 {
        let mut total = 0_u64;
        for level in &self.levels {
            let bytes = u64::try_from(level.as_raw().len()).unwrap_or(u64::MAX);
            total = total.saturating_add(bytes);
        }
        total
    }

    /// Whether `other` draws the same picture. Compares the hash first, then the pixels of all levels: two pictures with
    /// the same largest level differ below it when only one of them keeps its coverage.
    #[must_use]
    pub fn is_same_as(&self, other: &ModelTexture) -> bool {
        self.hash == other.hash && self.levels == other.levels
    }
}

impl fmt::Debug for ModelTexture {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // Not the pixels: a texture is a hundred kilobytes of them.
        f.debug_struct("ModelTexture")
            .field("id", &self.id)
            .field("size", &self.levels.first().map(RgbaImage::dimensions))
            .field("levels", &self.levels.len())
            .finish_non_exhaustive()
    }
}

/// A picture and how the triangles of a surface read it.
#[derive(Clone, Copy, Debug)]
pub struct TextureUse {
    /// The index into [`ModelMesh::textures`].
    pub texture: usize,
    /// Whether the triangles read [`ModelVertex::uv2`] instead of [`ModelVertex::uv`].
    pub second_uv: bool,
    /// The row that gives the first coordinate: `(aside.x, up.x, pos.x)` of the transform of the material.
    pub u: [f32; 3],
    /// The row that gives the second coordinate: `(aside.y, up.y, pos.y)` of the transform of the material.
    pub v: [f32; 3],
}

/// What the triangles of a surface look like.
#[derive(Clone, Debug)]
pub enum SurfaceLook {
    /// One picture for the whole surface, with the first uv set.
    Plain(TextureUse),
    /// Up to four pictures that a mask blends, as a `Multi` material has them.
    Layers {
        /// The layers, the first where the mask is black; a layer that is [`None`] is left out.
        layers: [Option<TextureUse>; 4],
        /// The picture whose red, green and blue channels blend to the second, third and fourth layer.
        mask: Option<TextureUse>,
    },
}

/// The triangles of one surface of a model.
#[derive(Clone, Debug)]
pub struct MeshSurface {
    /// The range of [`ModelMesh::indices`] that the triangles of the surface take.
    pub range: Range<u32>,
    /// What they look like.
    pub look: SurfaceLook,
}

/// The triangles of a model, sorted by surface, with the textures that they read.
pub struct ModelMesh {
    /// Unique among the meshes of the process.
    id: u64,
    vertices: Vec<ModelVertex>,
    indices: Vec<u32>,
    surfaces: Vec<MeshSurface>,
    textures: Vec<Arc<ModelTexture>>,
}

impl ModelMesh {
    /// The mesh of a model.
    ///
    /// `centre`: what is taken off every point of the scene, so that the matrix of an instance applies.
    ///
    /// # Errors
    ///
    /// [`MeshError::Empty`] for a scene without a triangle, [`MeshError::BadSurface`] for a triangle that names a
    /// surface the scene does not have, [`MeshError::NotFinite`] for a point or a texture coordinate that is not a
    /// number, [`MeshError::TooLarge`] for a model with more than 1,000,000 triangles, and [`MeshError::Invisible`]
    /// for one without a single solid pixel in its pictures.
    pub fn from_scene(scene: &Scene, centre: [f32; 3]) -> Result<ModelMesh, MeshError> {
        if scene.triangles.is_empty() {
            return Err(MeshError::Empty);
        }
        if scene.triangles.len() > MAX_TRIANGLES {
            return Err(MeshError::TooLarge);
        }
        // The triangles of each surface that is used, in the order they come.
        let mut by_surface: BTreeMap<usize, Vec<&Triangle>> = BTreeMap::new();
        for triangle in &scene.triangles {
            if triangle.surface >= scene.surfaces.len() {
                return Err(MeshError::BadSurface(triangle.surface));
            }
            by_surface
                .entry(triangle.surface)
                .or_default()
                .push(triangle);
        }

        let mut textures = Textures::default();
        let mut vertices: Vec<ModelVertex> = Vec::new();
        let mut indices: Vec<u32> = Vec::new();
        let mut merged: HashMap<VertexKey, u32> = HashMap::new();
        let mut surfaces = Vec::with_capacity(by_surface.len());
        let [cx, cy, cz] = centre;

        for (&index, triangles) in &by_surface {
            let start = u32::try_from(indices.len()).map_err(|_| MeshError::TooLarge)?;
            let Some(surface) = scene.surfaces.get(index) else {
                return Err(MeshError::BadSurface(index));
            };
            for triangle in triangles {
                let face = face_normal(triangle.positions);
                let corners = triangle
                    .positions
                    .into_iter()
                    .zip(triangle.normals)
                    .zip(triangle.uvs)
                    .zip(triangle.second_uvs);
                for (((position, normal), uv), uv2) in corners {
                    let [x, y, z] = position;
                    let at = [x - cx, y - cy, z - cz];
                    if !at.iter().chain(&uv).chain(&uv2).all(|v| v.is_finite()) {
                        return Err(MeshError::NotFinite);
                    }
                    // A normal that is not usable is the one of the face; without either, straight up.
                    let normal = narrow(unit(normal).or(face).unwrap_or(UP));
                    let key = VertexKey {
                        at: at.map(f32::to_bits),
                        normal,
                        uv: uv.map(f32::to_bits),
                        uv2: uv2.map(f32::to_bits),
                    };
                    let corner = if let Some(&corner) = merged.get(&key) {
                        corner
                    } else {
                        let corner =
                            u32::try_from(vertices.len()).map_err(|_| MeshError::TooLarge)?;
                        vertices.push(ModelVertex {
                            at,
                            normal,
                            uv,
                            uv2,
                        });
                        merged.insert(key, corner);
                        corner
                    };
                    indices.push(corner);
                }
            }
            let end = u32::try_from(indices.len()).map_err(|_| MeshError::TooLarge)?;
            surfaces.push(MeshSurface {
                range: start..end,
                look: look(surface, &mut textures),
            });
        }

        if !surfaces
            .iter()
            .any(|surface| shows(surface, &textures.list))
        {
            return Err(MeshError::Invisible);
        }

        Ok(ModelMesh {
            id: NEXT_ID.fetch_add(1, Ordering::Relaxed),
            vertices,
            indices,
            surfaces,
            textures: textures.list,
        })
    }

    /// Its identity, unique among the meshes of the process.
    #[must_use]
    pub const fn id(&self) -> u64 {
        self.id
    }

    /// The corners of all triangles, each one once.
    #[must_use]
    pub fn vertices(&self) -> &[ModelVertex] {
        &self.vertices
    }

    /// Three indexes into [`ModelMesh::vertices`] for each triangle, the triangles of a surface together.
    #[must_use]
    pub fn indices(&self) -> &[u32] {
        &self.indices
    }

    /// The surfaces that have triangles, in the order of their range.
    #[must_use]
    pub fn surfaces(&self) -> &[MeshSurface] {
        &self.surfaces
    }

    /// The pictures that a surface uses; a picture that several surfaces use is one entry, and one that a surface uses
    /// both plain and as a layer or a mask is two.
    #[must_use]
    pub fn textures(&self) -> &[Arc<ModelTexture>] {
        &self.textures
    }

    /// How many triangles the mesh has.
    #[must_use]
    pub fn triangles(&self) -> u64 {
        u64::try_from(self.indices.len() / 3).unwrap_or(u64::MAX)
    }

    /// The bytes that the vertices and the indices take, as they go to the graphics card.
    #[must_use]
    pub fn geometry_bytes(&self) -> u64 {
        let vertices = self.vertices.len().saturating_mul(size_of::<ModelVertex>());
        let indices = self.indices.len().saturating_mul(size_of::<u32>());
        let vertices = u64::try_from(vertices).unwrap_or(u64::MAX);
        let indices = u64::try_from(indices).unwrap_or(u64::MAX);
        vertices.saturating_add(indices)
    }

    /// Replaces each texture by what `same` gives for it.
    pub fn share(&mut self, mut same: impl FnMut(&Arc<ModelTexture>) -> Arc<ModelTexture>) {
        for texture in &mut self.textures {
            *texture = same(texture);
        }
    }
}

impl fmt::Debug for ModelMesh {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // Not the vertices and not the textures: a model is a hundred thousand of them.
        f.debug_struct("ModelMesh")
            .field("id", &self.id)
            .field("vertices", &self.vertices.len())
            .field("indices", &self.indices.len())
            .field("surfaces", &self.surfaces)
            .field("textures", &self.textures.len())
            .finish_non_exhaustive()
    }
}

/// Why a scene does not make a mesh.
#[derive(Debug, thiserror::Error)]
pub enum MeshError {
    /// The scene has no triangle.
    #[error("the model has no triangle")]
    Empty,
    /// A triangle names a surface that the scene does not have.
    #[error("a triangle names the surface {0}, which the model does not have")]
    BadSurface(usize),
    /// A point or a texture coordinate is not a finite number.
    #[error("the model has a point or a texture coordinate that is not a number")]
    NotFinite,
    /// The model has more triangles than the view can take.
    #[error("the model has more than 1,000,000 triangles")]
    TooLarge,
    /// Nothing of the model is drawn: not one of the pictures of its surfaces that have triangles has a solid pixel, so
    /// they are see-through everywhere or hold no colour at all. The surface of a river, a lake or a pond is like that,
    /// and its box says more than it does.
    #[error("the model has no solid pixel in its pictures: they are see-through or hold no colour")]
    Invisible,
}

/// The bits of a vertex, for finding the corners that are the same.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct VertexKey {
    at: [u32; 3],
    normal: [i8; 4],
    uv: [u32; 2],
    uv2: [u32; 2],
}

/// The pictures of one model, each one once.
#[derive(Default)]
struct Textures {
    /// The textures, in the order they are used first.
    list: Vec<Arc<ModelTexture>>,
    /// The index of each picture that the scene holds as an [`Arc`]: by its address and by whether its alpha counts.
    shared: Vec<(Arc<RgbaImage>, bool, usize)>,
    /// The index of the 1 x 1 texture of each colour.
    colours: BTreeMap<[u8; 4], usize>,
}

impl Textures {
    /// The index of the picture of a layer or of a mask, whose alpha does not count.
    fn of_layer(&mut self, image: &LayerImage) -> usize {
        match image {
            LayerImage::Texture(picture) => self.of_picture(picture, true),
            LayerImage::Colour(colour) => self.of_colour(*colour),
            // An image of a kind that this build does not know is grey.
            _ => self.of_colour(GREY),
        }
    }

    /// The index of the texture of a picture; a picture that the surface uses more than once is made once.
    ///
    /// `opaque` for a layer or a mask: their alpha does not count, so their picture is made opaque first, which keeps
    /// the colour under a clear pixel and gives a picture used both ways two textures.
    fn of_picture(&mut self, picture: &Arc<RgbaImage>, opaque: bool) -> usize {
        let same = |(known, known_opaque, _): &&(Arc<RgbaImage>, bool, usize)| {
            *known_opaque == opaque && Arc::ptr_eq(known, picture)
        };
        if let Some((_, _, index)) = self.shared.iter().find(same) {
            return *index;
        }
        let texture = match (opaque, has_a_solid_pixel(picture)) {
            // a layer or a mask draws its whole picture, and a picture of water, glass or smoke is left to the box
            (true, _) => ModelTexture::new(&opaque_picture(picture)),
            (false, false) => ModelTexture::new(picture),
            // a cut-out picture keeps its coverage in the levels below the largest, so that its model stays visible
            // from afar
            (false, true) => ModelTexture::cut_out(picture),
        };
        let index = self.list.len();
        self.list.push(Arc::new(texture));
        self.shared.push((Arc::clone(picture), opaque, index));
        index
    }

    /// The index of the 1 x 1 texture of a colour.
    fn of_colour(&mut self, colour: [u8; 4]) -> usize {
        if let Some(index) = self.colours.get(&colour) {
            return *index;
        }
        let index = self.list.len();
        let picture = RgbaImage::from_pixel(1, 1, Rgba(colour));
        self.list.push(Arc::new(ModelTexture::new(&picture)));
        self.colours.insert(colour, index);
        index
    }
}

/// What the triangles of a surface look like, and the pictures that they need.
fn look(surface: &Surface, textures: &mut Textures) -> SurfaceLook {
    match surface {
        Surface::Colour(colour) => SurfaceLook::Plain(plain(textures.of_colour(*colour))),
        Surface::Texture(picture) => SurfaceLook::Plain(plain(textures.of_picture(picture, false))),
        Surface::Layered(layered) => layered_look(layered, textures),
        // A surface of a kind that this build does not know is grey.
        _ => SurfaceLook::Plain(plain(textures.of_colour(GREY))),
    }
}

/// Whether `surface` can show a pixel: a layered one always, because a layer ignores the alpha of its picture, and a
/// plain one when its picture has a solid pixel.
fn shows(surface: &MeshSurface, textures: &[Arc<ModelTexture>]) -> bool {
    match &surface.look {
        SurfaceLook::Layers { .. } => true,
        SurfaceLook::Plain(use_of) => textures
            .get(use_of.texture)
            .and_then(|texture| texture.levels.first())
            .is_some_and(has_a_solid_pixel),
    }
}

/// Whether `picture` has a pixel that is at least [`SOLID`]. A cut-out picture has them; a picture whose alpha is noise
/// around one half has none, which is what makes it water, glass or smoke.
fn has_a_solid_pixel(picture: &RgbaImage) -> bool {
    picture.pixels().any(|pixel| {
        let [_, _, _, alpha] = pixel.0;
        alpha >= SOLID
    })
}

/// The look of a `Multi` material: its layers and the mask that blends them.
fn layered_look(layered: &Layered, textures: &mut Textures) -> SurfaceLook {
    let mut layers: [Option<TextureUse>; 4] = [None; 4];
    for (slot, layer) in layers.iter_mut().zip(&layered.layers) {
        *slot = layer.as_ref().map(|map| use_of(map, textures));
    }
    // Without any layer the surface is grey, and a mask would blend nothing; a missing first layer is replaced by the
    // first one that is there.
    let Some(first) = layers.iter().flatten().next().copied() else {
        return SurfaceLook::Plain(plain(textures.of_colour(GREY)));
    };
    if let Some(slot) = layers.first_mut()
        && slot.is_none()
    {
        *slot = Some(first);
    }
    let mask = layered.mask.as_ref().map(|map| use_of(map, textures));
    SurfaceLook::Layers { layers, mask }
}

/// How the shader reads a picture of a layer.
fn use_of(map: &TextureMap, textures: &mut Textures) -> TextureUse {
    let [aside_first, aside_second, _] = map.transform.aside;
    let [up_first, up_second, _] = map.transform.up;
    let [pos_first, pos_second, _] = map.transform.pos;
    TextureUse {
        texture: textures.of_layer(&map.image),
        second_uv: matches!(map.uv_set, UvSet::Second),
        u: [aside_first, up_first, pos_first],
        v: [aside_second, up_second, pos_second],
    }
}

/// A texture that the whole surface reads, with the first uv set and no transform.
const fn plain(texture: usize) -> TextureUse {
    TextureUse {
        texture,
        second_uv: false,
        u: [1.0, 0.0, 0.0],
        v: [0.0, 1.0, 0.0],
    }
}

/// The direction that the face of `p` looks at, with length 1; [`None`] for a face without an area.
fn face_normal(p: [[f32; 3]; 3]) -> Option<[f32; 3]> {
    let [a, b, c] = p;
    unit(cross(subtract(b, a), subtract(c, a)))
}

/// `a - b`.
fn subtract(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    let [ax, ay, az] = a;
    let [bx, by, bz] = b;
    [ax - bx, ay - by, az - bz]
}

/// The cross product of `a` and `b`.
fn cross(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    let [ax, ay, az] = a;
    let [bx, by, bz] = b;
    [ay * bz - az * by, az * bx - ax * bz, ax * by - ay * bx]
}

/// The direction of `v` with length 1; [`None`] for a zero or non-finite vector.
fn unit(v: [f32; 3]) -> Option<[f32; 3]> {
    let [x, y, z] = v;
    let length = (x * x + y * y + z * z).sqrt();
    if length > 0.0 && length.is_finite() {
        Some([x / length, y / length, z / length])
    } else {
        None
    }
}

/// The normal as the vertex buffer holds it: each axis -127 to 127 for -1 to 1, and 0 in the fourth place.
fn narrow(normal: [f32; 3]) -> [i8; 4] {
    let [x, y, z] = normal;
    [narrow_axis(x), narrow_axis(y), narrow_axis(z), 0]
}

/// One axis of a normal, rounded and clamped to the range of the vertex format.
#[expect(
    clippy::cast_possible_truncation,
    reason = "the value is rounded and clamped to -127..=127 first"
)]
fn narrow_axis(value: f32) -> i8 {
    (value * 127.0).round().clamp(-127.0, 127.0) as i8
}

/// The picture with every pixel opaque, as a layer or a mask reads it: their alpha does not count.
fn opaque_picture(image: &RgbaImage) -> RgbaImage {
    RgbaImage::from_fn(image.width(), image.height(), |x, y| {
        match image.get_pixel_checked(x, y) {
            Some(pixel) => {
                let [red, green, blue, _] = pixel.0;
                Rgba([red, green, blue, 255])
            }
            None => Rgba(GREY),
        }
    })
}

/// Makes each of `levels` below the first draw the share of its pixels that the first one draws.
///
/// A thin cut-out averages down to a level whose every pixel is below [`DRAWN`], and then the shader draws nothing of
/// the model where that level is read. The correction leaves the colours alone and takes the level as the averaging
/// made it, so that the errors of the halving do not add up: the share of the largest level is spread over the level's
/// own pixels, the alpha that the last of them needs to be drawn is found, and every alpha is scaled up by just enough
/// to bring that one to [`DRAWN`]. A level that already draws the share (or is clear everywhere, or is drawn
/// everywhere) is left as it is.
fn keep_the_coverage(levels: &mut [RgbaImage]) {
    let Some((first, smaller)) = levels.split_first_mut() else {
        return;
    };
    let (mut drawn, mut total) = (0_u64, 0_u64);
    for pixel in first.pixels() {
        total += 1;
        if pixel.0[3] >= DRAWN {
            drawn += 1;
        }
    }
    if drawn == 0 || total == 0 {
        return;
    }
    for level in smaller {
        let pixels = u64::from(level.width()) * u64::from(level.height());
        // the share of the largest level, in the pixels of this one, rounded, and at least the one pixel
        let needed = drawn.saturating_mul(pixels).saturating_add(total / 2) / total;
        let cut = alpha_of_the_needed(level, needed.max(1));
        if cut == 0 || cut >= DRAWN {
            continue;
        }
        for pixel in level.pixels_mut() {
            let [red, green, blue, alpha] = pixel.0;
            // ceil(alpha * DRAWN / cut): the pixel at `cut` reaches DRAWN, and what is above it is drawn as well
            let up = u32::from(alpha) * u32::from(DRAWN) + u32::from(cut) - 1;
            let up = up / u32::from(cut);
            pixel.0 = [
                red,
                green,
                blue,
                u8::try_from(up.min(255)).unwrap_or(u8::MAX),
            ];
        }
    }
}

/// The alpha of the `needed`-th pixel of `level`, counting from the most opaque one down.
fn alpha_of_the_needed(level: &RgbaImage, needed: u64) -> u8 {
    let mut bins = [0_u64; 256];
    for pixel in level.pixels() {
        if let Some(bin) = bins.get_mut(usize::from(pixel.0[3])) {
            *bin += 1;
        }
    }
    let mut counted = 0_u64;
    for alpha in (0..=255).rev() {
        counted += bins.get(alpha).copied().unwrap_or(0);
        if counted >= needed {
            return u8::try_from(alpha).unwrap_or(0);
        }
    }
    0
}

/// `image` at half its sides (at least one pixel), each pixel the mean of its block.
///
/// The sides are `side / 2`, the way wgpu counts its levels (`max(1, side >> n)`), and the last block of an odd side
/// takes the leftover column or row in, so that no pixel is left out. The colours are weighted by their alpha, so that
/// a clear corner does not darken a picture at its rim; a block that is clear everywhere keeps its plain colour,
/// because the sampler mixes it with its neighbours.
fn halve(image: &RgbaImage) -> RgbaImage {
    let (width, height) = image.dimensions();
    let (columns, rows) = ((width / 2).max(1), (height / 2).max(1));
    let mut smaller = RgbaImage::new(columns, rows);
    for (x, y, pixel) in smaller.enumerate_pixels_mut() {
        let right = if x + 1 == columns { width } else { 2 * x + 2 };
        let bottom = if y + 1 == rows { height } else { 2 * y + 2 };
        let (mut weighted_red, mut weighted_green, mut weighted_blue) = (0_u32, 0_u32, 0_u32);
        let (mut red, mut green, mut blue) = (0_u32, 0_u32, 0_u32);
        let mut alpha = 0_u32;
        let mut count = 0_u32;
        for row in 2 * y..bottom {
            for column in 2 * x..right {
                let Some(source) = image.get_pixel_checked(column, row) else {
                    continue;
                };
                let [r, g, b, a] = source.0;
                let weight = u32::from(a);
                weighted_red += u32::from(r) * weight;
                weighted_green += u32::from(g) * weight;
                weighted_blue += u32::from(b) * weight;
                red += u32::from(r);
                green += u32::from(g);
                blue += u32::from(b);
                alpha += weight;
                count += 1;
            }
        }
        *pixel = if alpha == 0 {
            Rgba([mean(red, count), mean(green, count), mean(blue, count), 0])
        } else {
            Rgba([
                mean(weighted_red, alpha),
                mean(weighted_green, alpha),
                mean(weighted_blue, alpha),
                mean(alpha, count),
            ])
        };
    }
    smaller
}

/// `sum` divided by `count`, rounded to the nearest whole number; 0 without a count.
fn mean(sum: u32, count: u32) -> u8 {
    let rounded = sum
        .saturating_add(count / 2)
        .checked_div(count)
        .unwrap_or(0);
    u8::try_from(rounded).unwrap_or(u8::MAX)
}

/// The hash of the sides and the pixels of the levels of a picture.
fn hash_of(levels: &[RgbaImage]) -> u64 {
    levels.iter().fold(FNV_OFFSET, |hash, level| {
        let hash = fnv(hash, level.width().to_le_bytes());
        let hash = fnv(hash, level.height().to_le_bytes());
        fnv(hash, level.as_raw().iter().copied())
    })
}

/// The FNV-1a hash of `bytes`, after `hash`.
fn fnv(hash: u64, bytes: impl IntoIterator<Item = u8>) -> u64 {
    let mut hash = hash;
    for byte in bytes {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(FNV_PRIME);
    }
    hash
}
