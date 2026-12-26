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
    let big = Arc::new(RgbaImage::from_pixel(1024, 512, Rgba([1, 2, 3, 255])));
    let scene = Scene::new(
        vec![triangle(FLAT, 0), triangle(FLAT, 1), triangle(FLAT, 2)],
        vec![
            Surface::Texture(Arc::clone(&big)),
            Surface::Texture(Arc::new(RgbaImage::from_pixel(8, 2, Rgba([4, 5, 6, 255])))),
            // The same picture as the first surface: both read one texture.
            Surface::Texture(big),
        ],
    );
    let mesh = mesh(&scene).unwrap();
    assert_eq!(mesh.textures().len(), 2);
    let levels = mesh.textures()[0].levels();
    assert_eq!(levels[0].dimensions(), (MAX_TEXTURE_SIDE, 128));
    for pair in levels.windows(2) {
        let (wider, narrower) = (&pair[0], &pair[1]);
        let half = (
            wider.width().div_ceil(2).max(1),
            wider.height().div_ceil(2).max(1),
        );
        assert_eq!(narrower.dimensions(), half);
    }
    assert_eq!(levels.last().unwrap().dimensions(), (1, 1));
    // A picture that fits stays as it is.
    assert_eq!(mesh.textures()[1].levels()[0].dimensions(), (8, 2));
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
    let layered = Layered::new([None, None, None, None], None);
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
