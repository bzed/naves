// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The renderer draws on a real Vulkan device (lavapipe in CI). The drawing tests are `#[ignore]`d and run with
//! `--ignored` (`make test` does so when `NAVES_GPU_TESTS=1`). Without an adapter they print `SKIP` and pass,
//! unless `NAVES_GPU_TESTS=1` says that CI must have one: then they fail.

use std::sync::Arc;

use image::{Rgba, RgbaImage};
use naves_core::heightmap::Heightmap;
use naves_render::{
    AMBIENT, Camera, Drape, Marks, ObjectLook, OffscreenRenderer, RenderError, SUN_ELEVATION_DEG,
    Scene, Terrain, render_offscreen,
};

/// The boxes that stand for the objects. In this target, not one of its own, because `make test` runs the drawing
/// tests with `--test gpu`.
#[path = "gpu/objects.rs"]
mod objects;

/// The models that stand in those boxes.
#[path = "gpu/models.rs"]
mod models;

const SIZE: (u32, u32) = (64, 64);

fn flat_scene(base: [u8; 4]) -> Scene {
    let hm = Arc::new(Heightmap {
        size: 65,
        cell_m: 1.0,
        h: vec![10.0; 65 * 65],
    });
    Scene {
        terrain: Terrain::new(hm),
        base: Drape {
            image: Arc::new(RgbaImage::from_pixel(8, 8, Rgba(base))),
            generation: 1,
        },
        layers: Vec::new(),
        opacities: Vec::new(),
        sky: [0.0, 0.0, 0.0],
        objects: Vec::new(),
        look: ObjectLook::default(),
        marks: Marks::default(),
        models: naves_render::LoadedModels::default(),
    }
}

fn from_above() -> Camera {
    Camera {
        eye: glam::DVec3::new(32.0, 32.0, 80.0),
        pitch: -89.0_f64.to_radians(),
        ..Camera::default()
    }
}

#[expect(
    clippy::print_stderr,
    clippy::panic,
    reason = "the skip message and the failure are the point"
)]
/// `None` (with a message) when there is no adapter and CI does not demand one.
fn gpu<T>(result: Result<T, RenderError>) -> Option<T> {
    match result {
        Ok(v) => Some(v),
        Err(RenderError::NoAdapter) if std::env::var("NAVES_GPU_TESTS").as_deref() != Ok("1") => {
            eprintln!("SKIP: no Vulkan adapter (set NAVES_GPU_TESTS=1 to make this a failure)");
            None
        }
        Err(e) => panic!("{e}"),
    }
}

fn centre(img: &RgbaImage) -> [u8; 4] {
    img.get_pixel(img.width() / 2, img.height() / 2).0
}

fn light() -> f32 {
    AMBIENT + (1.0 - AMBIENT) * SUN_ELEVATION_DEG.to_radians().sin()
}

fn near(got: u8, want: f32) -> bool {
    (f32::from(got) - want).abs() <= 6.0
}

#[test]
#[ignore = "needs a Vulkan device"]
fn a_flat_map_renders_its_base_colour() {
    let Some(img) = gpu(render_offscreen(
        &flat_scene([200, 100, 50, 255]),
        &from_above(),
        SIZE,
    )) else {
        return;
    };
    let p = centre(&img);
    let l = light();
    assert!(near(p[0], 200.0 * l), "{p:?} light {l}");
    assert!(near(p[1], 100.0 * l), "{p:?}");
    assert!(near(p[2], 50.0 * l), "{p:?}");
}

#[test]
#[ignore = "needs a Vulkan device"]
fn a_layer_at_half_opacity_blends() {
    let mut scene = flat_scene([200, 100, 50, 255]);
    scene.layers.push(Drape {
        image: Arc::new(RgbaImage::from_pixel(8, 8, Rgba([0, 0, 255, 255]))),
        generation: 1,
    });
    scene.opacities = vec![0.5];
    let Some(img) = gpu(render_offscreen(&scene, &from_above(), SIZE)) else {
        return;
    };
    let p = centre(&img);
    let l = light();
    // the light falls on the blended colour, not only on the base
    assert!(near(p[0], 200.0 * l * 0.5), "{p:?}");
    assert!(near(p[1], 100.0 * l * 0.5), "{p:?}");
    assert!(near(p[2], (50.0 * 0.5 + 255.0 * 0.5) * l), "{p:?}");
}

#[test]
#[ignore = "needs a Vulkan device"]
fn a_slope_under_an_opaque_layer_is_lit_differently_from_flat_ground() {
    let layer = Drape {
        image: Arc::new(RgbaImage::from_pixel(8, 8, Rgba([100, 100, 100, 255]))),
        generation: 1,
    };
    let mut flat = flat_scene([0, 0, 0, 255]);
    flat.layers.push(layer.clone());
    flat.opacities = vec![1.0];
    // rises to the north at 0.5 m per metre: it faces the sun in the south
    let mut slope = flat_scene([0, 0, 0, 255]);
    let hm = Heightmap {
        size: 65,
        cell_m: 1.0,
        h: (0..65_u8)
            .flat_map(|row| std::iter::repeat_n(f32::from(row) * 0.5, 65))
            .collect(),
    };
    slope.terrain = Terrain::new(Arc::new(hm));
    slope.layers.push(layer);
    slope.opacities = vec![1.0];
    let Some(flat_img) = gpu(render_offscreen(&flat, &from_above(), SIZE)) else {
        return;
    };
    let slope_img = render_offscreen(&slope, &from_above(), SIZE).unwrap();
    let (f, s) = (centre(&flat_img)[0], centre(&slope_img)[0]);
    assert!(near(f, 100.0 * light()), "flat ground {f}");
    assert!(
        s > f + 10,
        "the slope facing the sun must be brighter under the layer: flat {f}, slope {s}"
    );
}

#[test]
#[ignore = "needs a Vulkan device"]
fn fading_a_layer_uploads_nothing() {
    let mut scene = flat_scene([200, 100, 50, 255]);
    scene.layers.push(Drape {
        image: Arc::new(RgbaImage::from_pixel(8, 8, Rgba([0, 0, 255, 255]))),
        generation: 1,
    });
    scene.opacities = vec![1.0];
    let Some(mut r) = gpu(OffscreenRenderer::new()) else {
        return;
    };
    let full = r.render(&scene, &from_above(), SIZE).unwrap();
    let uploads = r.uploads();
    assert!(uploads > 0);
    scene.opacities = vec![0.0];
    let none = r.render(&scene, &from_above(), SIZE).unwrap();
    assert_eq!(r.uploads(), uploads);
    assert_ne!(centre(&full), centre(&none));
    // A new generation of the layer does upload.
    scene.layers[0].generation = 2;
    r.render(&scene, &from_above(), SIZE).unwrap();
    assert_eq!(r.uploads(), uploads + 1);
}

#[test]
#[ignore = "needs a Vulkan device"]
fn the_map_is_north_up_on_the_screen() {
    let mut scene = flat_scene([0, 0, 0, 255]);
    // The top half of the picture is red, the bottom half blue.
    let mut img = RgbaImage::from_pixel(8, 8, Rgba([0, 0, 255, 255]));
    for y in 0..4 {
        for x in 0..8 {
            img.put_pixel(x, y, Rgba([255, 0, 0, 255]));
        }
    }
    scene.base.image = Arc::new(img);
    let Some(img) = gpu(render_offscreen(&scene, &from_above(), SIZE)) else {
        return;
    };
    let (top, bottom) = (img.get_pixel(32, 16).0, img.get_pixel(32, 48).0);
    assert!(top[0] > 100 && top[2] < 20, "{top:?}");
    assert!(bottom[2] > 100 && bottom[0] < 20, "{bottom:?}");
}

#[test]
#[ignore = "needs a Vulkan device"]
#[expect(clippy::print_stdout, reason = "shows which adapter ran the tests")]
fn the_adapter_is_named() {
    let Some(r) = gpu(OffscreenRenderer::new()) else {
        return;
    };
    // Shown with --nocapture: which adapter this run used (lavapipe in CI, the GPU on a desktop).
    println!("adapter: {}", r.adapter_name());
    assert_ne!(r.adapter_name(), "");
}

#[test]
#[ignore = "needs a Vulkan device"]
fn the_same_scene_renders_the_same_bytes() {
    let scene = flat_scene([20, 200, 90, 255]);
    let Some(a) = gpu(render_offscreen(&scene, &from_above(), SIZE)) else {
        return;
    };
    let b = render_offscreen(&scene, &from_above(), SIZE).unwrap();
    assert_eq!(a.as_raw(), b.as_raw());
}

#[test]
fn without_an_adapter_offscreen_says_so() {
    let err = OffscreenRenderer::with_backends(wgpu::Backends::empty()).err();
    assert!(matches!(err, Some(RenderError::NoAdapter)), "{err:?}");
}

#[test]
#[ignore = "needs a Vulkan device"]
fn a_new_terrain_of_the_same_size_replaces_the_old_one_in_the_cache() {
    let layer = Drape {
        image: Arc::new(RgbaImage::from_pixel(8, 8, Rgba([100, 100, 100, 255]))),
        generation: 1,
    };
    let mut scene = flat_scene([0, 0, 0, 255]);
    scene.layers.push(layer);
    scene.opacities = vec![1.0];
    let Some(mut r) = gpu(OffscreenRenderer::new()) else {
        return;
    };
    let flat = r.render(&scene, &from_above(), SIZE).unwrap();
    let uploads = r.uploads();
    // a project that was opened in its place: the same size, another ground (it faces the sun)
    scene.terrain = Terrain::new(Arc::new(Heightmap {
        size: 65,
        cell_m: 1.0,
        h: (0..65_u8)
            .flat_map(|row| std::iter::repeat_n(f32::from(row) * 0.5, 65))
            .collect(),
    }));
    let slope = r.render(&scene, &from_above(), SIZE).unwrap();
    assert!(r.uploads() > uploads, "the old meshes were reused");
    assert_ne!(flat.as_raw(), slope.as_raw(), "the old terrain is drawn");
}

#[test]
#[ignore = "needs a Vulkan device"]
fn a_size_of_zero_is_refused() {
    let Some(mut renderer) = gpu(OffscreenRenderer::new()) else {
        return;
    };
    let scene = flat_scene([200, 100, 50, 255]);
    for size in [(0, 64), (64, 0)] {
        assert!(matches!(
            renderer.render(&scene, &from_above(), size),
            Err(RenderError::Size(..))
        ));
    }
}

#[test]
#[ignore = "needs a Vulkan device"]
fn a_picture_wider_than_the_device_allows_is_shrunk_to_fit() {
    // wider than any device's texture limit, one row high
    let mut scene = flat_scene([0, 0, 0, 255]);
    scene.base = Drape {
        image: Arc::new(RgbaImage::from_pixel(70_000, 2, Rgba([200, 100, 50, 255]))),
        generation: 1,
    };
    let Some(img) = gpu(render_offscreen(&scene, &from_above(), SIZE)) else {
        return;
    };
    let p = centre(&img);
    assert!(near(p[0], 200.0 * light()), "{p:?}");
    assert!(near(p[2], 50.0 * light()), "{p:?}");
}

#[test]
#[ignore = "needs a Vulkan device"]
fn an_opacity_that_is_not_a_number_hides_the_layer() {
    let mut scene = flat_scene([200, 100, 50, 255]);
    scene.layers.push(Drape {
        image: Arc::new(RgbaImage::from_pixel(8, 8, Rgba([0, 0, 255, 255]))),
        generation: 1,
    });
    scene.opacities = vec![f32::NAN];
    let Some(img) = gpu(render_offscreen(&scene, &from_above(), SIZE)) else {
        return;
    };
    let p = centre(&img);
    assert!(near(p[0], 200.0 * light()), "the base shows: {p:?}");
}
