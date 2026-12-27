// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! A model of the game becomes checked data for the 3D view: the vertices, the surfaces and the textures, shrunk and
//! shared. No GPU.

use std::sync::Arc;

use dayzmake_core::render::{LayerImage, Layered, Scene, Surface, TextureMap, Triangle, UvSet};
use dayzmake_core::rvmat::UvTransform;
use image::{Rgba, RgbaImage};
use naves_render::{MAX_TEXTURE_SIDE, MeshError, ModelMesh, ModelTexture, SurfaceLook, TextureUse};

/// The difference that is allowed between two float test values.
const EPSILON: f32 = 1e-6;

/// The right triangle in the x/y plane that most tests use.
const FLAT: [[f32; 3]; 3] = [[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]];

/// Whether the two numbers are the same, up to the error of a float.
fn same(left: f32, right: f32) -> bool {
    (left - right).abs() < EPSILON
}

/// Whether the two rows are the same, up to the error of a float.
fn same_row(left: [f32; 3], right: [f32; 3]) -> bool {
    left.iter().zip(right).all(|(one, other)| same(*one, other))
}

/// What later tasks need: the window reads a mesh while the reader threads write others.
fn shared_across_threads<T: Send + Sync>() {}

/// A triangle facing up from the three points, with the uvs (0, 0), (1, 0) and (0, 1).
fn triangle(at: [[f32; 3]; 3], surface: usize) -> Triangle {
    Triangle::new(
        at,
        [[0.0, 1.0, 0.0]; 3],
        [[0.0, 0.0], [1.0, 0.0], [0.0, 1.0]],
        surface,
    )
}

/// A triangle facing up from three corners of a plane, each with its own uv.
fn plane(corners: [([f32; 3], [f32; 2]); 3], surface: usize) -> Triangle {
    Triangle::new(
        corners.map(|corner| corner.0),
        [[0.0, 1.0, 0.0]; 3],
        corners.map(|corner| corner.1),
        surface,
    )
}

/// Grey, for the scenes where the look does not matter.
fn grey() -> Surface {
    Surface::Colour([128, 128, 128, 255])
}

/// A one-colour surface of that colour.
fn colour(rgb: [u8; 3]) -> Surface {
    Surface::Colour([rgb[0], rgb[1], rgb[2], 255])
}

/// A picture of one colour.
fn picture(side: u32, rgb: [u8; 3]) -> Arc<RgbaImage> {
    Arc::new(RgbaImage::from_pixel(
        side,
        side,
        Rgba([rgb[0], rgb[1], rgb[2], 255]),
    ))
}

/// A picture of two solid halves, the left one `left` and the right one `right`, both opaque.
fn halves(width: u32, height: u32, left: [u8; 3], right: [u8; 3]) -> RgbaImage {
    RgbaImage::from_fn(width, height, |x, _| {
        if 2 * x < width {
            Rgba([left[0], left[1], left[2], 255])
        } else {
            Rgba([right[0], right[1], right[2], 255])
        }
    })
}

/// The levels that wgpu expects after the first of them: level `n` is `max(1, side >> n)`, and there are
/// `floor(log2(max side)) + 1` of them.
fn assert_levels(levels: &[RgbaImage]) {
    let Some(first) = levels.first() else {
        return;
    };
    let (width, height) = first.dimensions();
    let count = usize::try_from(width.max(height).bit_width()).unwrap_or(0);
    assert_eq!(
        levels.len(),
        count,
        "levels of a {width} x {height} picture"
    );
    for (n, level) in levels.iter().enumerate() {
        let n = u32::try_from(n).unwrap_or(u32::MAX);
        let expected = (
            width.checked_shr(n).unwrap_or(0).max(1),
            height.checked_shr(n).unwrap_or(0).max(1),
        );
        assert_eq!(
            level.dimensions(),
            expected,
            "level {n} of {width} x {height}"
        );
    }
}

/// The mesh of the scene, without moving it.
fn mesh(scene: &Scene) -> Result<ModelMesh, MeshError> {
    ModelMesh::from_scene(scene, [0.0; 3])
}

/// The texture a plain surface draws with; [`None`] for a layered surface.
fn plain(mesh: &ModelMesh, surface: usize) -> Option<TextureUse> {
    match &mesh.surfaces().get(surface)?.look {
        SurfaceLook::Plain(use_of) => Some(*use_of),
        SurfaceLook::Layers { .. } => None,
    }
}

/// The top left pixel of the first level of a texture.
fn pixel(mesh: &ModelMesh, texture: usize) -> Option<Rgba<u8>> {
    mesh.textures()
        .get(texture)?
        .levels()
        .first()?
        .get_pixel_checked(0, 0)
        .copied()
}

#[test]
fn points_are_moved_by_the_centre() {
    let scene = Scene::new(
        vec![triangle(
            [[1.0, 2.0, 3.0], [2.0, 2.0, 3.0], [1.0, 3.0, 3.0]],
            0,
        )],
        vec![grey()],
    );
    let mesh = ModelMesh::from_scene(&scene, [1.0, 1.0, 1.0]).unwrap();
    let first = mesh.vertices()[0].at;
    assert!(
        same(first[0], 0.0) && same(first[1], 1.0) && same(first[2], 2.0),
        "{first:?}"
    );
    let last = mesh.vertices()[2].at;
    assert!(
        same(last[0], 0.0) && same(last[1], 2.0) && same(last[2], 2.0),
        "{last:?}"
    );
}

#[test]
fn equal_corners_are_one_vertex() {
    // A square of two triangles; the shared corners have the same uv in both.
    let a = ([0.0, 0.0, 0.0], [0.0, 0.0]);
    let b = ([1.0, 0.0, 0.0], [1.0, 0.0]);
    let c = ([1.0, 1.0, 0.0], [1.0, 1.0]);
    let d = ([0.0, 1.0, 0.0], [0.0, 1.0]);
    let scene = Scene::new(
        vec![plane([a, b, c], 0), plane([a, c, d], 0)],
        vec![colour([200, 100, 50])],
    );
    let mesh = mesh(&scene).unwrap();
    assert_eq!(mesh.vertices().len(), 4);
    assert_eq!(mesh.indices().len(), 6);
    assert_eq!(mesh.triangles(), 2);
    assert_eq!(mesh.geometry_bytes(), 4 * 32 + 6 * 4);
    assert_eq!(mesh.surfaces().len(), 1);
    assert_eq!(mesh.surfaces()[0].range, 0..6);
}

#[test]
fn triangles_are_grouped_by_surface() {
    let scene = Scene::new(
        vec![triangle(FLAT, 1), triangle(FLAT, 0), triangle(FLAT, 1)],
        vec![colour([200, 0, 0]), grey(), colour([0, 200, 0])],
    );
    let mesh = mesh(&scene).unwrap();
    assert_eq!(mesh.surfaces().len(), 2);
    // The triangle of surface 0 comes first, then the two of surface 1.
    assert_eq!(mesh.surfaces()[0].range, 0..3);
    assert_eq!(mesh.surfaces()[1].range, 3..9);
    assert_eq!(
        pixel(&mesh, plain(&mesh, 0).unwrap().texture),
        Some(Rgba([200, 0, 0, 255]))
    );
    assert_eq!(
        pixel(&mesh, plain(&mesh, 1).unwrap().texture),
        Some(Rgba([128, 128, 128, 255]))
    );
    // The texture of the surface that no triangle uses is left out.
    assert_eq!(mesh.textures().len(), 2);
}

#[test]
fn a_colour_is_a_texture_of_one_pixel() {
    let scene = Scene::new(
        vec![triangle(FLAT, 0)],
        vec![Surface::Colour([10, 20, 30, 255])],
    );
    let mesh = mesh(&scene).unwrap();
    assert_eq!(mesh.textures().len(), 1);
    let texture = &mesh.textures()[0];
    assert_eq!(texture.levels().len(), 1);
    assert_eq!(texture.levels()[0].dimensions(), (1, 1));
    assert_eq!(
        *texture.levels()[0].get_pixel(0, 0),
        Rgba([10, 20, 30, 255])
    );
    assert_eq!(texture.bytes(), 4);
    assert!(texture.id() > 0, "a texture without an identity");
    assert!(!plain(&mesh, 0).unwrap().second_uv);
    assert!(same_row(plain(&mesh, 0).unwrap().u, [1.0, 0.0, 0.0]));
    assert!(same_row(plain(&mesh, 0).unwrap().v, [0.0, 1.0, 0.0]));
}

#[test]
fn a_large_texture_is_halved_to_256() {
    let red = [255, 0, 0];
    let blue = [0, 0, 255];
    let small = Arc::new(halves(8, 2, red, blue));
    let scene = Scene::new(
        vec![
            triangle(FLAT, 0),
            triangle(FLAT, 1),
            triangle(FLAT, 2),
            triangle(FLAT, 3),
            triangle(FLAT, 4),
        ],
        vec![
            Surface::Texture(Arc::new(halves(1024, 512, red, blue))),
            Surface::Texture(Arc::new(halves(100, 60, red, blue))),
            Surface::Texture(Arc::new(halves(192, 100, red, blue))),
            Surface::Texture(Arc::clone(&small)),
            // The same picture again: one texture for both surfaces.
            Surface::Texture(small),
        ],
    );
    let mesh = mesh(&scene).unwrap();
    assert_eq!(mesh.textures().len(), 4);
    let levels = mesh.textures()[0].levels();
    assert_eq!(levels[0].dimensions(), (MAX_TEXTURE_SIDE, 128));
    assert_levels(levels);
    // Each half of the picture keeps its colour, also after the shrinking.
    assert_eq!(*levels[0].get_pixel(0, 0), Rgba([255, 0, 0, 255]));
    assert_eq!(*levels[0].get_pixel(255, 127), Rgba([0, 0, 255, 255]));
    // 100 x 60 and 192 x 100 are not powers of two: 7 and 8 levels, as wgpu counts them.
    let uneven = mesh.textures()[1].levels();
    assert_levels(uneven);
    assert_eq!(uneven.len(), 7);
    assert_eq!(*uneven[1].get_pixel(0, 0), Rgba([255, 0, 0, 255]));
    assert_eq!(*uneven[1].get_pixel(49, 29), Rgba([0, 0, 255, 255]));
    let odd = mesh.textures()[2].levels();
    assert_levels(odd);
    assert_eq!(odd.len(), 8);
    // A picture that fits stays as it is; the bytes of all its levels add up.
    let small = mesh.textures()[3].levels();
    assert_eq!(small[0].dimensions(), (8, 2));
    assert_levels(small);
    assert_eq!(mesh.textures()[3].bytes(), 8 * 2 * 4 + 4 * 4 + 2 * 4 + 4);
}

#[test]
fn clear_pixels_give_no_dark_rim() {
    // One opaque white pixel and three clear black ones: the clear corners must not darken it.
    let mut image = RgbaImage::new(2, 2);
    image.put_pixel(0, 0, Rgba([255, 255, 255, 255]));
    let texture = ModelTexture::new(&image);
    assert_eq!(texture.levels().len(), 2);
    let smaller = &texture.levels()[1];
    assert_eq!(smaller.dimensions(), (1, 1));
    assert_eq!(*smaller.get_pixel(0, 0), Rgba([255, 255, 255, 64]));
}

#[test]
fn an_all_clear_block_keeps_its_colour() {
    // The sampler mixes a clear pixel with its neighbours in three dimensions, so it must not be black.
    let image = RgbaImage::from_pixel(2, 2, Rgba([10, 20, 30, 0]));
    let texture = ModelTexture::new(&image);
    let smaller = &texture.levels()[1];
    assert_eq!(*smaller.get_pixel(0, 0), Rgba([10, 20, 30, 0]));
}

#[test]
fn the_leftover_column_and_row_of_an_odd_side_are_halved_in() {
    // a picture of three pixels a side halves to one, and the third pixel belongs to no block of two: it must not be
    // dropped, and its part of the colour is a third
    let wide = |mut image: RgbaImage| {
        image.put_pixel(2, 0, Rgba([201, 102, 51, 255]));
        let texture = ModelTexture::new(&image);
        assert_eq!(texture.levels()[1].dimensions(), (1, 1));
        *texture.levels()[1].get_pixel(0, 0)
    };
    let black = |width, height| RgbaImage::from_pixel(width, height, Rgba([0, 0, 0, 255]));
    assert_eq!(wide(black(3, 1)), Rgba([67, 34, 17, 255]), "3 x 1");
    let mut tall = black(1, 3);
    tall.put_pixel(0, 2, Rgba([201, 102, 51, 255]));
    let texture = ModelTexture::new(&tall);
    assert_eq!(texture.levels()[1].dimensions(), (1, 1));
    assert_eq!(
        *texture.levels()[1].get_pixel(0, 0),
        Rgba([67, 34, 17, 255])
    );
}

#[test]
fn a_layer_keeps_the_colour_of_clear_pixels() {
    // A layer ignores the alpha of its picture, so it must keep the colour under a clear pixel.
    let clear = Arc::new(RgbaImage::from_pixel(8, 8, Rgba([0, 200, 100, 0])));
    let layered = Layered::new(
        [
            Some(TextureMap::new(
                LayerImage::Texture(clear),
                UvSet::First,
                UvTransform::IDENTITY,
            )),
            None,
            None,
            None,
        ],
        None,
    );
    let scene = Scene::new(
        vec![triangle(FLAT, 0)],
        vec![Surface::Layered(Box::new(layered))],
    );
    let mesh = mesh(&scene).unwrap();
    let SurfaceLook::Layers { layers, .. } = &mesh.surfaces()[0].look else {
        panic!("a layered surface is not layered");
    };
    let level = &mesh.textures()[layers[0].as_ref().unwrap().texture].levels()[1];
    assert_eq!(level.dimensions(), (4, 4));
    assert_eq!(*level.get_pixel(0, 0), Rgba([0, 200, 100, 255]));
}

#[test]
fn a_mask_keeps_the_colour_of_clear_pixels() {
    let clear = Arc::new(RgbaImage::from_pixel(8, 8, Rgba([250, 0, 0, 0])));
    let layered = Layered::new(
        [
            Some(TextureMap::new(
                LayerImage::Texture(picture(8, [255, 0, 0])),
                UvSet::First,
                UvTransform::IDENTITY,
            )),
            None,
            None,
            None,
        ],
        Some(TextureMap::new(
            LayerImage::Texture(clear),
            UvSet::First,
            UvTransform::IDENTITY,
        )),
    );
    let scene = Scene::new(
        vec![triangle(FLAT, 0)],
        vec![Surface::Layered(Box::new(layered))],
    );
    let mesh = mesh(&scene).unwrap();
    let SurfaceLook::Layers { mask, .. } = &mesh.surfaces()[0].look else {
        panic!("a layered surface is not layered");
    };
    let level = &mesh.textures()[mask.as_ref().unwrap().texture].levels()[1];
    assert_eq!(*level.get_pixel(0, 0), Rgba([250, 0, 0, 255]));
}

#[test]
fn a_picture_of_a_layer_and_of_a_plain_surface_is_two_textures() {
    // Clear for the plain surface, which cuts it out, and a colour for the layer, which ignores the alpha.
    let clear = Arc::new(RgbaImage::from_pixel(4, 4, Rgba([200, 100, 50, 0])));
    let layered = Layered::new(
        [
            Some(TextureMap::new(
                LayerImage::Texture(Arc::clone(&clear)),
                UvSet::First,
                UvTransform::IDENTITY,
            )),
            None,
            None,
            None,
        ],
        None,
    );
    let scene = Scene::new(
        vec![triangle(FLAT, 0), triangle(FLAT, 1)],
        vec![
            Surface::Texture(Arc::clone(&clear)),
            Surface::Layered(Box::new(layered)),
        ],
    );
    let mesh = mesh(&scene).unwrap();
    assert_eq!(mesh.textures().len(), 2, "one clear and one opaque");
    let SurfaceLook::Layers { layers, .. } = &mesh.surfaces()[1].look else {
        panic!("a layered surface is not layered");
    };
    let layer = layers[0].as_ref().unwrap();
    assert_eq!(
        pixel(&mesh, plain(&mesh, 0).unwrap().texture),
        Some(Rgba([200, 100, 50, 0]))
    );
    assert_eq!(pixel(&mesh, layer.texture), Some(Rgba([200, 100, 50, 255])));
}

#[test]
fn layers_keep_their_uv_set_and_transform() {
    let red = picture(2, [255, 0, 0]);
    let green = picture(2, [0, 255, 0]);
    let transform = UvTransform::new(
        [2.0, 4.0, 6.0],
        [1.5, 2.5, 3.5],
        [0.0, 0.0, 1.0],
        [0.25, 0.5, 0.75],
    );
    let layered = Layered::new(
        [
            Some(TextureMap::new(
                LayerImage::Texture(Arc::clone(&red)),
                UvSet::Second,
                transform,
            )),
            None,
            None,
            None,
        ],
        Some(TextureMap::new(
            LayerImage::Texture(green),
            UvSet::First,
            UvTransform::IDENTITY,
        )),
    );
    let scene = Scene::new(
        vec![triangle(FLAT, 0).with_second_uvs([[0.0, 0.0], [1.0, 1.0], [0.0, 1.0]])],
        vec![Surface::Layered(Box::new(layered))],
    );
    let mesh = mesh(&scene).unwrap();
    let SurfaceLook::Layers { layers, mask } = &mesh.surfaces()[0].look else {
        panic!("a layered surface is not layered");
    };
    let layer = layers[0].as_ref().unwrap();
    assert!(layer.second_uv);
    assert!(same_row(layer.u, [2.0, 1.5, 0.25]), "{:?}", layer.u);
    assert!(same_row(layer.v, [4.0, 2.5, 0.5]), "{:?}", layer.v);
    assert_eq!(
        pixel(&mesh, layer.texture),
        Some(Rgba([255, 0, 0, 255])),
        "the layer reads its own picture"
    );
    let mask = mask.as_ref().unwrap();
    assert!(!mask.second_uv);
    assert!(same_row(mask.u, [1.0, 0.0, 0.0]));
    assert!(same_row(mask.v, [0.0, 1.0, 0.0]));
    assert_eq!(pixel(&mesh, mask.texture), Some(Rgba([0, 255, 0, 255])));
}

#[test]
fn a_missing_first_layer_is_replaced() {
    let blue = picture(2, [0, 0, 255]);
    let layered = Layered::new(
        [
            None,
            Some(TextureMap::new(
                LayerImage::Texture(blue),
                UvSet::First,
                UvTransform::IDENTITY,
            )),
            None,
            None,
        ],
        None,
    );
    let scene = Scene::new(
        vec![triangle(FLAT, 0)],
        vec![Surface::Layered(Box::new(layered))],
    );
    let mesh = mesh(&scene).unwrap();
    let SurfaceLook::Layers { layers, mask } = &mesh.surfaces()[0].look else {
        panic!("a layered surface is not layered");
    };
    let first = layers[0].as_ref().unwrap();
    assert_eq!(pixel(&mesh, first.texture), Some(Rgba([0, 0, 255, 255])));
    assert!(mask.is_none());
}

#[test]
fn no_layer_is_grey() {
    // with a mask as well: it blends no layer, so its picture is not taken into the list
    let layered = Layered::new(
        [None, None, None, None],
        Some(TextureMap::new(
            LayerImage::Texture(picture(4, [255, 0, 0])),
            UvSet::First,
            UvTransform::IDENTITY,
        )),
    );
    let scene = Scene::new(
        vec![triangle(FLAT, 0)],
        vec![Surface::Layered(Box::new(layered))],
    );
    let mesh = mesh(&scene).unwrap();
    let use_of = plain(&mesh, 0).unwrap();
    assert_eq!(
        pixel(&mesh, use_of.texture),
        Some(Rgba([128, 128, 128, 255]))
    );
    assert_eq!(mesh.textures()[use_of.texture].levels().len(), 1);
    assert_eq!(mesh.textures().len(), 1, "the mask picture is not used");
}

/// A picture of one colour and one alpha everywhere.
fn clear(side: u32, rgba: [u8; 4]) -> Arc<RgbaImage> {
    Arc::new(RgbaImage::from_pixel(side, side, Rgba(rgba)))
}

/// A picture of one colour and the alpha `alpha` in its lower right pixel only.
fn one_opaque_pixel(alpha: u8) -> Arc<RgbaImage> {
    let mut image = RgbaImage::from_pixel(4, 4, Rgba([200, 100, 50, 0]));
    image.put_pixel(3, 3, Rgba([200, 100, 50, alpha]));
    Arc::new(image)
}

/// A picture whose alpha is the noise of a packed normal map, 57 to 209 and back, and never solid.
fn alpha_noise() -> Arc<RgbaImage> {
    Arc::new(RgbaImage::from_fn(16, 16, |x, y| {
        let step = u16::try_from(x * 16 + y).unwrap_or(0) % 152;
        let step = u8::try_from(step).unwrap_or(0);
        let alpha = if (x + y) % 2 == 0 {
            57 + step
        } else {
            209 - step
        };
        Rgba([128, 128, 255, alpha])
    }))
}

/// A cut-out picture: one solid pixel in the middle, the rest clear.
fn cut_out() -> Arc<RgbaImage> {
    let mut image = RgbaImage::from_pixel(16, 16, Rgba([40, 160, 40, 0]));
    image.put_pixel(7, 7, Rgba([40, 160, 40, 255]));
    Arc::new(image)
}

#[test]
fn a_model_that_is_see_through_everywhere_is_an_error() {
    // the surface of a river or of a lake: the shader leaves out every pixel, so its box says more than it does
    let scene = Scene::new(
        vec![triangle(FLAT, 0)],
        vec![Surface::Texture(clear(4, [200, 100, 50, 0]))],
    );
    assert!(matches!(
        ModelMesh::from_scene(&scene, [0.0; 3]),
        Err(MeshError::Invisible)
    ));
}

#[test]
fn one_solid_pixel_is_a_mesh() {
    let of = |alpha| {
        Scene::new(
            vec![triangle(FLAT, 0)],
            vec![Surface::Texture(one_opaque_pixel(alpha))],
        )
    };
    assert_eq!(mesh(&of(255)).unwrap().surfaces().len(), 1);
    // seven eighths is solid, one step below is not
    assert!(mesh(&of(224)).is_ok(), "224 is solid");
    assert!(matches!(mesh(&of(223)), Err(MeshError::Invisible)));
}

#[test]
fn a_picture_of_alpha_noise_is_see_through() {
    // the alpha of a packed normal map is noise around one half: not one pixel of it is solid
    let scene = Scene::new(
        vec![triangle(FLAT, 0)],
        vec![Surface::Texture(alpha_noise())],
    );
    assert!(matches!(mesh(&scene), Err(MeshError::Invisible)));
}

#[test]
fn a_cut_out_picture_is_a_mesh() {
    // a fence, a leaf or a net: mostly clear, with pixels that are not
    let scene = Scene::new(vec![triangle(FLAT, 0)], vec![Surface::Texture(cut_out())]);
    let mesh = mesh(&scene).unwrap();
    assert_eq!(mesh.surfaces().len(), 1);
}

#[test]
fn a_see_through_surface_beside_an_opaque_one_is_a_mesh() {
    let scene = Scene::new(
        vec![triangle(FLAT, 0), triangle(FLAT, 1)],
        vec![
            Surface::Texture(clear(4, [200, 100, 50, 0])),
            colour([10, 20, 30]),
        ],
    );
    let mesh = mesh(&scene).unwrap();
    assert_eq!(mesh.surfaces().len(), 2);
}

#[test]
fn a_clear_colour_is_see_through() {
    let scene = Scene::new(
        vec![triangle(FLAT, 0)],
        vec![Surface::Colour([10, 20, 30, 0])],
    );
    assert!(matches!(
        ModelMesh::from_scene(&scene, [0.0; 3]),
        Err(MeshError::Invisible)
    ));
}

#[test]
fn a_layered_surface_is_never_see_through() {
    // a layer ignores the alpha of its picture, so a `Multi` material draws though all its pictures are clear
    let layered = Layered::new(
        [
            Some(TextureMap::new(
                LayerImage::Texture(clear(4, [10, 20, 30, 0])),
                UvSet::First,
                UvTransform::IDENTITY,
            )),
            None,
            None,
            None,
        ],
        None,
    );
    let scene = Scene::new(
        vec![triangle(FLAT, 0)],
        vec![Surface::Layered(Box::new(layered))],
    );
    let mesh = mesh(&scene).unwrap();
    assert_eq!(mesh.surfaces().len(), 1);
}

/// A cut-out picture of 256 x 256: one opaque pixel in each block of 2 x 2, so that a picture whose levels are only
/// averaged draws a quarter of its pixels at the first level below the largest, a sixteenth at the next, and so on.
fn one_in_four() -> RgbaImage {
    RgbaImage::from_fn(256, 256, |x, y| {
        if x % 2 == 0 && y % 2 == 0 {
            Rgba([200, 100, 50, 255])
        } else {
            Rgba([200, 100, 50, 0])
        }
    })
}

/// The pixels of `level` that the shader draws, of a picture of `side` pixels a side.
fn drawn(level: &RgbaImage) -> usize {
    level.pixels().filter(|pixel| pixel.0[3] >= 128).count()
}

/// The pixels of `level`.
fn pixels_of(level: &RgbaImage) -> usize {
    usize::try_from(u64::from(level.width()) * u64::from(level.height())).unwrap_or(0)
}

#[test]
fn a_cut_out_picture_keeps_its_coverage_in_the_smaller_levels() {
    // a wire fence or a net: averaged, its smaller levels thin out to nothing and the model vanishes while its box
    // steps back, so each of them keeps the share of drawn pixels of the largest
    let texture = ModelTexture::cut_out(&one_in_four());
    let levels = texture.levels();
    assert_eq!(levels.len(), 9, "256 down to 1");
    let first = &levels[0];
    let share = (drawn(first), pixels_of(first));
    assert_eq!(share, (16_384, 65_536), "a quarter of the largest level");
    for (n, level) in levels.iter().enumerate().skip(1) {
        let (drawn, pixels) = (drawn(level), pixels_of(level));
        assert!(
            drawn * 4 >= pixels,
            "level {n} draws {drawn} of {pixels} pixels"
        );
    }
}

#[test]
fn a_mostly_solid_picture_keeps_its_levels() {
    // a wall with a few clear pixels is drawn almost everywhere at every level, so nothing is corrected
    let mut image = RgbaImage::from_pixel(64, 64, Rgba([200, 100, 50, 255]));
    for x in 0..6 {
        image.put_pixel(x, 0, Rgba([200, 100, 50, 0]));
    }
    assert_eq!(
        ModelTexture::cut_out(&image).levels(),
        ModelTexture::new(&image).levels()
    );
}

#[test]
fn a_picture_without_a_solid_pixel_keeps_its_levels() {
    // water, glass and smoke have no solid pixel: a model that shows such a picture beside a solid surface has it with
    // plain levels, although one that keeps its coverage would differ here
    let image = RgbaImage::from_fn(64, 64, |x, y| {
        let alpha = if x % 2 == 0 && y % 2 == 0 { 200 } else { 0 };
        Rgba([128, 128, 255, alpha])
    });
    let averaged = ModelTexture::new(&image);
    assert_ne!(ModelTexture::cut_out(&image).levels(), averaged.levels());
    let scene = Scene::new(
        vec![triangle(FLAT, 0), triangle(FLAT, 1)],
        vec![Surface::Texture(Arc::new(image)), grey()],
    );
    let mesh = mesh(&scene).unwrap();
    assert_eq!(mesh.textures()[0].levels(), averaged.levels());
}

#[test]
fn pictures_with_other_smaller_levels_are_not_the_same() {
    // the largest levels are equal, and only one of the two keeps its coverage below them
    let image = one_in_four();
    let (one, other) = (ModelTexture::cut_out(&image), ModelTexture::new(&image));
    assert_eq!(one.levels()[0], other.levels()[0]);
    assert_ne!(one.levels()[1], other.levels()[1]);
    assert!(!one.is_same_as(&other));
    assert_ne!(
        one.hash(),
        other.hash(),
        "each of them takes its own memory"
    );
    assert!(one.is_same_as(&ModelTexture::cut_out(&image)));
}

#[test]
fn a_layers_picture_keeps_its_levels() {
    // a layer ignores the alpha of its picture, which is made opaque before it is shrunk: nothing is corrected there
    let layered = Layered::new(
        [
            Some(TextureMap::new(
                LayerImage::Texture(Arc::new(one_in_four())),
                UvSet::First,
                UvTransform::IDENTITY,
            )),
            None,
            None,
            None,
        ],
        None,
    );
    let scene = Scene::new(
        vec![triangle(FLAT, 0)],
        vec![Surface::Layered(Box::new(layered))],
    );
    let mesh = mesh(&scene).unwrap();
    let texture = &mesh.textures()[0];
    assert_eq!(texture.levels().len(), 9);
    assert!(
        texture
            .levels()
            .iter()
            .all(|level| drawn(level) == pixels_of(level)),
        "a layer draws every level"
    );
}

#[test]
fn a_surface_that_is_not_there_is_an_error() {
    let scene = Scene::new(vec![triangle(FLAT, 3)], vec![grey()]);
    assert!(matches!(
        ModelMesh::from_scene(&scene, [0.0; 3]),
        Err(MeshError::BadSurface(3))
    ));
}

#[test]
fn a_point_that_is_not_a_number_is_an_error() {
    let nan = [[f32::NAN, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]];
    let scene = Scene::new(vec![triangle(nan, 0)], vec![grey()]);
    assert!(matches!(
        ModelMesh::from_scene(&scene, [0.0; 3]),
        Err(MeshError::NotFinite)
    ));
    // A texture coordinate of infinity is not usable either.
    let endless = Triangle::new(
        FLAT,
        [[0.0, 1.0, 0.0]; 3],
        [[f32::INFINITY, 0.0], [1.0, 0.0], [0.0, 1.0]],
        0,
    );
    let scene = Scene::new(vec![endless], vec![grey()]);
    assert!(matches!(
        ModelMesh::from_scene(&scene, [0.0; 3]),
        Err(MeshError::NotFinite)
    ));
}

#[test]
fn an_empty_scene_is_an_error() {
    assert!(matches!(
        ModelMesh::from_scene(&Scene::default(), [0.0; 3]),
        Err(MeshError::Empty)
    ));
}

#[test]
fn too_many_triangles_are_an_error() {
    let scene = Scene::new(vec![triangle(FLAT, 0); 1_000_001], vec![grey()]);
    assert!(matches!(
        ModelMesh::from_scene(&scene, [0.0; 3]),
        Err(MeshError::TooLarge)
    ));
}

#[test]
fn a_triangle_without_an_area_stands_up() {
    // All three corners in one point: neither a corner normal nor the normal of the face says where it looks.
    let point = [[0.0, 0.0, 0.0]; 3];
    let scene = Scene::new(
        vec![Triangle::new(
            point,
            [[0.0; 3]; 3],
            [[0.0, 0.0], [1.0, 0.0], [0.0, 1.0]],
            0,
        )],
        vec![grey()],
    );
    let mesh = mesh(&scene).unwrap();
    assert_eq!(mesh.vertices().len(), 3);
    for vertex in mesh.vertices() {
        assert_eq!(vertex.normal, [0, 127, 0, 0]);
    }
}

#[test]
fn a_zero_normal_is_the_one_of_the_face() {
    let scene = Scene::new(
        vec![Triangle::new(FLAT, [[0.0; 3]; 3], [[0.0; 2]; 3], 0)],
        vec![grey()],
    );
    let mesh = mesh(&scene).unwrap();
    assert_eq!(mesh.vertices().len(), 3);
    for vertex in mesh.vertices() {
        assert_eq!(vertex.normal, [0, 0, 127, 0]);
    }
}

#[test]
fn equal_textures_can_be_shared() {
    shared_across_threads::<ModelMesh>();
    shared_across_threads::<ModelTexture>();
    let pixels = RgbaImage::from_pixel(4, 4, Rgba([9, 8, 7, 255]));
    let one = Scene::new(
        vec![triangle(FLAT, 0)],
        vec![Surface::Texture(Arc::new(pixels.clone()))],
    );
    let two = Scene::new(
        vec![triangle(FLAT, 0)],
        vec![Surface::Texture(Arc::new(pixels))],
    );
    let mut one = mesh(&one).unwrap();
    let mut two = mesh(&two).unwrap();
    assert_ne!(one.id(), two.id());
    let mut known: Vec<Arc<ModelTexture>> = Vec::new();
    let mut intern = |texture: &Arc<ModelTexture>| {
        let found = known
            .iter()
            .find(|known| known.is_same_as(texture))
            .map(Arc::clone);
        if let Some(found) = found {
            return found;
        }
        known.push(Arc::clone(texture));
        Arc::clone(texture)
    };
    one.share(&mut intern);
    two.share(&mut intern);
    assert!(Arc::ptr_eq(&one.textures()[0], &two.textures()[0]));
    assert!(one.textures()[0].is_same_as(&two.textures()[0]));
    // A picture that differs in one pixel is another one.
    let mut changed = RgbaImage::from_pixel(4, 4, Rgba([9, 8, 7, 255]));
    changed.put_pixel(1, 2, Rgba([9, 8, 6, 255]));
    let other = ModelTexture::new(&changed);
    assert!(!one.textures()[0].is_same_as(&other));
    assert_ne!(one.textures()[0].id(), other.id());
}
