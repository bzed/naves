// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The models of a scene, drawn on a real device: they stand in the box of the object and show their shape and their
//! colours there.

use std::collections::BTreeMap;
use std::sync::Arc;

use dayzmake_core::render::{
    LayerImage, Layered, Scene as ModelScene, Surface, TextureMap, Triangle, UvSet,
};
use dayzmake_core::rvmat::UvTransform;
use image::{Rgba, RgbaImage};
use naves_render::{
    Camera, DVec3, Instance, LoadedModels, Marks, ModelMesh, ObjectKey, ObjectSet, Objects,
    OffscreenRenderer, StandInKind,
};

use super::objects::{
    GROUND, SIZE, block, from_the_south, is, is_ground, lit, look, pixel, scene_with,
};

/// The colour of each side of the L-shaped block; none of them is a colour of a mark or of the sky.
const TOP: [u8; 3] = [255, 255, 255];
const SOUTH: [u8; 3] = [255, 0, 0];
const NORTH: [u8; 3] = [0, 255, 0];
const WEST: [u8; 3] = [0, 0, 255];
const EAST: [u8; 3] = [255, 128, 0];
const INNER_X: [u8; 3] = [0, 128, 128];
const INNER_Z: [u8; 3] = [255, 0, 255];

/// The path the tests give the L-shaped block.
const HOUSE: &str = "house";

/// Up in model space, where x is right, y up and z forward.
const UP: [f32; 3] = [0.0, 1.0, 0.0];

/// Up on the map, for the normal of a model that stands unturned.
const MAP_UP: [f32; 3] = [0.0, 0.0, 1.0];

/// The colour of the flat ground of the tests.
const GROUND_COLOUR: [u8; 3] = [40, 90, 40];

/// The colour of the south wall alone, and of the tower: neither is a colour of a mark.
const WALL: [u8; 3] = [0, 128, 255];
const TOWER: [u8; 3] = [128, 128, 0];

/// `v` scaled to length 1.
fn unit(v: [f32; 3]) -> [f32; 3] {
    let length = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
    v.map(|c| c / length)
}

/// A colour from 0 to 255 as the shader takes it, from 0 to 1.
fn bright(rgb: [u8; 3]) -> [f32; 3] {
    rgb.map(|c| f32::from(c) / 255.0)
}

/// A colour from 0 to 1 as the bytes of a pixel.
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "the value is rounded and clamped to 0..=255 first"
)]
fn bytes(colour: [f32; 3]) -> [u8; 3] {
    colour.map(|v| (v * 255.0).round().clamp(0.0, 255.0) as u8)
}

/// `colour` as a model shows it facing `normal`: the light of the boxes, then the tone curve of dayzmake-core.
fn modelled(colour: [f32; 3], normal: [f32; 3]) -> [f32; 3] {
    lit(colour, normal).map(|v| {
        let v = (v / 255.0).clamp(0.0, 1.0);
        f32::midpoint(v, v.sqrt()) * 255.0
    })
}

/// `colour` with `share` of `other` mixed into it.
fn mixed(colour: [f32; 3], other: [f32; 3], share: f32) -> [f32; 3] {
    let mut mixed = colour;
    for (channel, other) in mixed.iter_mut().zip(other) {
        *channel += (other - *channel) * share;
    }
    mixed
}

/// The mean of a model colour and the ground, as a faded set draws it.
fn faded_model(colour: [f32; 3], normal: [f32; 3]) -> [f32; 3] {
    let mut mixed = modelled(colour, normal);
    for (channel, ground) in mixed.iter_mut().zip(lit(bright(GROUND_COLOUR), MAP_UP)) {
        *channel = f32::midpoint(*channel, ground);
    }
    mixed
}

/// A surface of one colour.
fn colour(rgb: [u8; 3]) -> Surface {
    Surface::Colour([rgb[0], rgb[1], rgb[2], 255])
}

/// Two triangles of the four corners in model space, with the normal `towards` and the texture coordinates (0, 0),
/// (`uv`, 0), (`uv`, `uv`) and (0, `uv`).
fn quad(corners: [[f32; 3]; 4], towards: [f32; 3], uv: f32, surface: usize) -> [Triangle; 2] {
    let [a, b, c, d] = corners;
    let normal = [unit(towards); 3];
    let uvs = [[0.0, 0.0], [uv, 0.0], [uv, uv], [0.0, uv]];
    [
        Triangle::new([a, b, c], normal, [uvs[0], uvs[1], uvs[2]], surface),
        Triangle::new([a, c, d], normal, [uvs[0], uvs[2], uvs[3]], surface),
    ]
}

/// The block of the brief: 8 × 4 × 8 m with the corner at +x and +z cut out, a different colour on each side and no
/// bottom, because it stands on the ground.
fn l_block() -> ModelScene {
    let mut triangles = Vec::new();
    // the top, in two quads around the notch
    triangles.extend(quad(
        [
            [-4.0, 4.0, -4.0],
            [0.0, 4.0, -4.0],
            [0.0, 4.0, 4.0],
            [-4.0, 4.0, 4.0],
        ],
        UP,
        1.0,
        0,
    ));
    triangles.extend(quad(
        [
            [0.0, 4.0, -4.0],
            [4.0, 4.0, -4.0],
            [4.0, 4.0, 0.0],
            [0.0, 4.0, 0.0],
        ],
        UP,
        1.0,
        0,
    ));
    // the walls
    triangles.extend(quad(
        [
            [-4.0, 0.0, -4.0],
            [4.0, 0.0, -4.0],
            [4.0, 4.0, -4.0],
            [-4.0, 4.0, -4.0],
        ],
        [0.0, 0.0, -1.0],
        1.0,
        1,
    ));
    triangles.extend(quad(
        [
            [-4.0, 0.0, 4.0],
            [0.0, 0.0, 4.0],
            [0.0, 4.0, 4.0],
            [-4.0, 4.0, 4.0],
        ],
        [0.0, 0.0, 1.0],
        1.0,
        2,
    ));
    triangles.extend(quad(
        [
            [-4.0, 0.0, -4.0],
            [-4.0, 0.0, 4.0],
            [-4.0, 4.0, 4.0],
            [-4.0, 4.0, -4.0],
        ],
        [-1.0, 0.0, 0.0],
        1.0,
        3,
    ));
    triangles.extend(quad(
        [
            [4.0, 0.0, -4.0],
            [4.0, 0.0, 0.0],
            [4.0, 4.0, 0.0],
            [4.0, 4.0, -4.0],
        ],
        [1.0, 0.0, 0.0],
        1.0,
        4,
    ));
    // the two faces of the notch
    triangles.extend(quad(
        [
            [0.0, 0.0, 0.0],
            [0.0, 0.0, 4.0],
            [0.0, 4.0, 4.0],
            [0.0, 4.0, 0.0],
        ],
        [1.0, 0.0, 0.0],
        1.0,
        5,
    ));
    triangles.extend(quad(
        [
            [0.0, 0.0, 0.0],
            [4.0, 0.0, 0.0],
            [4.0, 4.0, 0.0],
            [0.0, 4.0, 0.0],
        ],
        [0.0, 0.0, 1.0],
        1.0,
        6,
    ));
    let surfaces = [TOP, SOUTH, NORTH, WEST, EAST, INNER_X, INNER_Z].map(colour);
    ModelScene::new(triangles, surfaces.to_vec())
}

/// The four walls of a block of 8 × 4 × 8 m around the zero, the top and the bottom.
fn closed_block() -> ModelScene {
    let mut triangles = Vec::new();
    let walls = [
        (
            [
                [-4.0, 0.0, -4.0],
                [4.0, 0.0, -4.0],
                [4.0, 4.0, -4.0],
                [-4.0, 4.0, -4.0],
            ],
            [0.0, 0.0, -1.0],
            0,
        ),
        (
            [
                [-4.0, 0.0, 4.0],
                [4.0, 0.0, 4.0],
                [4.0, 4.0, 4.0],
                [-4.0, 4.0, 4.0],
            ],
            [0.0, 0.0, 1.0],
            1,
        ),
        (
            [
                [-4.0, 0.0, -4.0],
                [-4.0, 0.0, 4.0],
                [-4.0, 4.0, 4.0],
                [-4.0, 4.0, -4.0],
            ],
            [-1.0, 0.0, 0.0],
            1,
        ),
        (
            [
                [4.0, 0.0, -4.0],
                [4.0, 0.0, 4.0],
                [4.0, 4.0, 4.0],
                [4.0, 4.0, -4.0],
            ],
            [1.0, 0.0, 0.0],
            1,
        ),
    ];
    for (corners, towards, surface) in walls {
        triangles.extend(quad(corners, towards, 1.0, surface));
    }
    triangles.extend(quad(
        [
            [-4.0, 4.0, -4.0],
            [4.0, 4.0, -4.0],
            [4.0, 4.0, 4.0],
            [-4.0, 4.0, 4.0],
        ],
        UP,
        1.0,
        1,
    ));
    triangles.extend(quad(
        [
            [-4.0, 0.0, -4.0],
            [4.0, 0.0, -4.0],
            [4.0, 0.0, 4.0],
            [-4.0, 0.0, 4.0],
        ],
        [0.0, -1.0, 0.0],
        1.0,
        1,
    ));
    let surfaces = [SOUTH, [128, 128, 128]].map(colour);
    ModelScene::new(triangles, surfaces.to_vec())
}

/// The four corners of a plate of 8 × 8 m at 4 m over the ground, facing up.
fn plate() -> [[f32; 3]; 4] {
    [
        [-4.0, 4.0, -4.0],
        [4.0, 4.0, -4.0],
        [4.0, 4.0, 4.0],
        [-4.0, 4.0, 4.0],
    ]
}

/// A block of 2 × 2 × 2 m in its four walls and its top, grey, centred on x and z.
fn small_block() -> ModelScene {
    let mut triangles = Vec::new();
    let walls = [
        (
            [
                [-1.0, 0.0, -1.0],
                [1.0, 0.0, -1.0],
                [1.0, 2.0, -1.0],
                [-1.0, 2.0, -1.0],
            ],
            [0.0, 0.0, -1.0],
        ),
        (
            [
                [-1.0, 0.0, 1.0],
                [1.0, 0.0, 1.0],
                [1.0, 2.0, 1.0],
                [-1.0, 2.0, 1.0],
            ],
            [0.0, 0.0, 1.0],
        ),
        (
            [
                [-1.0, 0.0, -1.0],
                [-1.0, 0.0, 1.0],
                [-1.0, 2.0, 1.0],
                [-1.0, 2.0, -1.0],
            ],
            [-1.0, 0.0, 0.0],
        ),
        (
            [
                [1.0, 0.0, -1.0],
                [1.0, 0.0, 1.0],
                [1.0, 2.0, 1.0],
                [1.0, 2.0, -1.0],
            ],
            [1.0, 0.0, 0.0],
        ),
    ];
    for (corners, towards) in walls {
        triangles.extend(quad(corners, towards, 1.0, 0));
    }
    triangles.extend(quad(
        [
            [-1.0, 2.0, -1.0],
            [1.0, 2.0, -1.0],
            [1.0, 2.0, 1.0],
            [-1.0, 2.0, 1.0],
        ],
        UP,
        1.0,
        0,
    ));
    ModelScene::new(triangles, vec![colour([128, 128, 128])])
}

/// The south wall of a house alone: a plate of 8 × 4 m at model z = -4, so that the lines of its box lie on it.
fn south_wall() -> ModelScene {
    ModelScene::new(
        quad(
            [
                [-4.0, 0.0, -4.0],
                [4.0, 0.0, -4.0],
                [4.0, 4.0, -4.0],
                [-4.0, 4.0, -4.0],
            ],
            [0.0, 0.0, -1.0],
            1.0,
            0,
        )
        .to_vec(),
        vec![colour(WALL)],
    )
}

/// A closed block of 8 × 8 × 16 m: a tower that hides what stands behind it.
fn tower() -> ModelScene {
    let mut triangles = Vec::new();
    let walls = [
        (
            [
                [-4.0, 0.0, -4.0],
                [4.0, 0.0, -4.0],
                [4.0, 16.0, -4.0],
                [-4.0, 16.0, -4.0],
            ],
            [0.0, 0.0, -1.0],
        ),
        (
            [
                [-4.0, 0.0, 4.0],
                [4.0, 0.0, 4.0],
                [4.0, 16.0, 4.0],
                [-4.0, 16.0, 4.0],
            ],
            [0.0, 0.0, 1.0],
        ),
        (
            [
                [-4.0, 0.0, -4.0],
                [-4.0, 0.0, 4.0],
                [-4.0, 16.0, 4.0],
                [-4.0, 16.0, -4.0],
            ],
            [-1.0, 0.0, 0.0],
        ),
        (
            [
                [4.0, 0.0, -4.0],
                [4.0, 0.0, 4.0],
                [4.0, 16.0, 4.0],
                [4.0, 16.0, -4.0],
            ],
            [1.0, 0.0, 0.0],
        ),
    ];
    for (corners, towards) in walls {
        triangles.extend(quad(corners, towards, 1.0, 0));
    }
    triangles.extend(quad(
        [
            [-4.0, 16.0, -4.0],
            [4.0, 16.0, -4.0],
            [4.0, 16.0, 4.0],
            [-4.0, 16.0, 4.0],
        ],
        UP,
        1.0,
        0,
    ));
    triangles.extend(quad(
        [
            [-4.0, 0.0, -4.0],
            [4.0, 0.0, -4.0],
            [4.0, 0.0, 4.0],
            [-4.0, 0.0, 4.0],
        ],
        [0.0, -1.0, 0.0],
        1.0,
        0,
    ));
    ModelScene::new(triangles, vec![colour(TOWER)])
}

/// A model of about ten megabytes of geometry: `side` by `side` quads over 8 × 8 m.
fn big_model(side: u16) -> Arc<ModelMesh> {
    let step = 8.0 / f32::from(side);
    let mut triangles = Vec::new();
    for row in 0..side {
        for column in 0..side {
            let x = -4.0 + f32::from(column) * step;
            let z = -4.0 + f32::from(row) * step;
            triangles.extend(quad(
                [
                    [x, 4.0, z],
                    [x + step, 4.0, z],
                    [x + step, 4.0, z + step],
                    [x, 4.0, z + step],
                ],
                UP,
                1.0,
                0,
            ));
        }
    }
    mesh(&ModelScene::new(triangles, vec![colour([200, 100, 50])]))
}

/// The mesh of a model.
#[expect(
    clippy::expect_used,
    reason = "the model of the test is sound, and a broken one has to be loud"
)]
fn mesh(scene: &ModelScene) -> Arc<ModelMesh> {
    Arc::new(ModelMesh::from_scene(scene, [0.0; 3]).expect("the model of the test is sound"))
}

/// One side of the L-shaped block: its name, where its middle is, the direction it faces and its colour.
type Side = (&'static str, [f32; 3], [f32; 3], [u8; 3]);

/// The middle of each side of the L-shaped block, the direction that side faces in model space, and its colour.
fn sides() -> [Side; 7] {
    [
        ("top", [-2.0, 4.0, 0.0], UP, TOP),
        ("south", [0.0, 2.0, -4.0], [0.0, 0.0, -1.0], SOUTH),
        ("north", [-2.0, 2.0, 4.0], [0.0, 0.0, 1.0], NORTH),
        ("west", [-4.0, 2.0, 0.0], [-1.0, 0.0, 0.0], WEST),
        ("east", [4.0, 2.0, -2.0], [1.0, 0.0, 0.0], EAST),
        ("notch x", [0.0, 2.0, 2.0], [1.0, 0.0, 0.0], INNER_X),
        ("notch z", [2.0, 2.0, 0.0], [0.0, 0.0, 1.0], INNER_Z),
    ]
}

/// The models of a scene, loaded from these.
fn loaded(models: &[(&str, Arc<ModelMesh>)]) -> LoadedModels {
    let map: BTreeMap<Arc<str>, Arc<ModelMesh>> = models
        .iter()
        .map(|(path, mesh)| (Arc::from(*path), Arc::clone(mesh)))
        .collect();
    Arc::new(map)
}

/// `instance`, drawn as the model at `path` when that is loaded.
fn of(instance: Instance, path: &str) -> Instance {
    Instance {
        model: Some(Arc::from(path)),
        ..instance
    }
}

/// A house of the L-shaped block at `at`, turned by `heading` degrees.
fn house_at(id: u64, at: [f32; 3], heading: f32) -> Instance {
    of(
        block(id, StandInKind::Building, at, heading, [4.0, 4.0], 4.0),
        HOUSE,
    )
}

/// Where `at` of the model is on the map, for `instance`.
fn on_map(instance: &Instance, at: [f32; 3]) -> DVec3 {
    let column = |c: [f64; 4]| DVec3::new(c[0], c[1], c[2]);
    let [x, y, z, position] = instance.matrix.map(|c| c.map(f64::from)).map(column);
    position + x * f64::from(at[0]) + y * f64::from(at[1]) + z * f64::from(at[2])
}

/// The normal that `faces` of the model of `instance` has on the map, as the shader turns it.
fn turned(instance: &Instance, faces: [f32; 3]) -> DVec3 {
    let column = |c: [f32; 4]| DVec3::new(f64::from(c[0]), f64::from(c[1]), f64::from(c[2]));
    let [x, y, z, _] = instance.matrix.map(column);
    // the cofactor matrix turns a normal with the model, also when that is leaned, scaled or mirrored
    let cofactor = [y.cross(z), z.cross(x), x.cross(y)];
    let turned = cofactor[0] * f64::from(faces[0])
        + cofactor[1] * f64::from(faces[1])
        + cofactor[2] * f64::from(faces[2]);
    turned.normalize()
}

/// The camera at `eye` that looks at `at`.
fn looking(eye: DVec3, at: DVec3) -> Camera {
    let towards = (at - eye).normalize();
    Camera {
        eye,
        yaw: towards.x.atan2(towards.y),
        pitch: towards.z.asin(),
        ..Camera::default()
    }
}

/// 200 m south of the house and 35 m up, looking down at its south wall through a lens that keeps it large: far enough
/// that the box and its model are a few pixels apart, and the ground is still behind the house from there.
fn from_far_away() -> Camera {
    let at = DVec3::new(32.0, 28.0, f64::from(GROUND) + 2.0);
    let eye = DVec3::new(32.0, 32.0 - 200.0, f64::from(GROUND) + 35.0);
    Camera {
        fov_y: 10.0_f64.to_radians(),
        ..looking(eye, at)
    }
}

/// A camera 26 m above the middle of the 64 m map, looking down.
fn from_high_up() -> Camera {
    Camera {
        eye: DVec3::new(32.0, 32.0, 40.0),
        pitch: -89.0_f64.to_radians(),
        ..Camera::default()
    }
}

#[test]
#[ignore = "needs a Vulkan device"]
fn a_model_stands_in_its_box() {
    let mut house = house_at(1, [32.0, 32.0, GROUND], 30.0);
    // turned by 30 degrees, scaled by 1.5, leaned and mirrored
    let (sin, cos) = 30.0_f32.to_radians().sin_cos();
    house.matrix = [
        [-1.5 * cos, 1.5 * sin, 0.0, 0.0],
        [0.4, 0.0, 1.5, 0.0],
        [1.5 * sin, 1.5 * cos, 0.0, 0.0],
        [32.0, 32.0, GROUND, 1.0],
    ];
    let mut scene = scene_with(vec![house.clone()]);
    scene.models = loaded(&[(HOUSE, mesh(&l_block()))]);
    let Some(mut r) = super::gpu(OffscreenRenderer::new()) else {
        return;
    };
    for (name, middle, faces, rgb) in sides() {
        let normal = turned(&house, faces);
        let at = on_map(&house, middle);
        let camera = looking(at + normal * 25.0 + DVec3::new(4.0, -4.0, 3.0), at);
        let img = r.render(&scene, &camera, SIZE).unwrap();
        let p = pixel(&img, &camera, at);
        let want = modelled(bright(rgb), normal.as_vec3().to_array());
        assert!(is(p, want), "the {name} side is {p:?}, not {want:?}");
    }
    // the notch of the L has no volume: the ground shows through it, seen from its open side
    let mut notch = scene_with(vec![house_at(1, [32.0, 32.0, GROUND], 0.0)]);
    notch.models = loaded(&[(HOUSE, mesh(&l_block()))]);
    let floor = on_map(&house_at(1, [32.0, 32.0, GROUND], 0.0), [2.0, 0.0, 2.0]);
    let camera = looking(floor + DVec3::new(24.0, 6.0, 12.0), floor);
    let img = r.render(&notch, &camera, SIZE).unwrap();
    let p = pixel(&img, &camera, floor);
    assert!(is_ground(p), "the notch is empty: {p:?}");
}

#[test]
#[ignore = "needs a Vulkan device"]
fn a_loaded_model_replaces_its_box_and_an_absent_one_does_not() {
    let camera = from_the_south();
    let mut scene = scene_with(vec![house_at(1, [32.0, 32.0, GROUND], 0.0)]);
    scene.models = loaded(&[]);
    let Some(mut r) = super::gpu(OffscreenRenderer::new()) else {
        return;
    };
    let boxed = r.render(&scene, &camera, SIZE).unwrap();
    assert_eq!(r.models_drawn(), 0);
    let wall = pixel(&boxed, &camera, DVec3::new(32.0, 28.0, 12.0));
    assert!(
        is(wall, lit(look().building, [0.0, -1.0, 0.0])),
        "the box is a box: {wall:?}"
    );
    // the model is there: it takes the place of the box
    scene.models = loaded(&[(HOUSE, mesh(&l_block()))]);
    let drawn = r.render(&scene, &camera, SIZE).unwrap();
    assert_eq!(r.models_drawn(), 1);
    let wall = pixel(&drawn, &camera, DVec3::new(32.0, 28.0, 12.0));
    let model_wall = modelled(bright(SOUTH), [0.0, -1.0, 0.0]);
    assert!(is(wall, model_wall), "the model is drawn: {wall:?}");
    // an instance that names no model keeps its box, also with the models loaded
    let mut plain = scene_with(vec![block(
        1,
        StandInKind::Building,
        [32.0, 32.0, GROUND],
        0.0,
        [4.0, 4.0],
        4.0,
    )]);
    plain.models = loaded(&[(HOUSE, mesh(&l_block()))]);
    let shown = r.render(&plain, &camera, SIZE).unwrap();
    assert_eq!(r.models_drawn(), 0);
    assert_eq!(shown.as_raw(), boxed.as_raw(), "nothing of the model");
}

#[test]
#[ignore = "needs a Vulkan device"]
fn a_far_object_is_a_box() {
    let house = house_at(1, [32.0, 32.0, GROUND], 0.0);
    let mut scene = scene_with(vec![house.clone()]);
    scene.models = loaded(&[(HOUSE, mesh(&l_block()))]);
    let far = Camera {
        eye: DVec3::new(32.0, 32.0, f64::from(GROUND) + 300.0),
        pitch: -89.0_f64.to_radians(),
        ..Camera::default()
    };
    let Some(mut r) = super::gpu(OffscreenRenderer::new()) else {
        return;
    };
    // 26 m above, the box has 46 pixels on the screen: the model is drawn
    r.render(&scene, &from_high_up(), SIZE).unwrap();
    assert_eq!(r.models_drawn(), 1);
    let img = r.render(&scene, &far, SIZE).unwrap();
    // 8 m at 300 m are 5 pixels: its model would not be seen
    assert_eq!(r.models_drawn(), 0);
    let Some(mut fresh) = super::gpu(OffscreenRenderer::new()) else {
        return;
    };
    let mut without = scene_with(vec![house]);
    without.models = loaded(&[(HOUSE, mesh(&l_block()))]);
    let want = fresh.render(&without, &far, SIZE).unwrap();
    assert_eq!(r.models_drawn(), 0);
    assert_eq!(img.as_raw(), want.as_raw(), "a box, as before the model");
}

#[test]
#[ignore = "needs a Vulkan device"]
fn the_mask_blends_the_layers() {
    let layer = |rgb: [u8; 3]| {
        Some(TextureMap::new(
            LayerImage::Colour([rgb[0], rgb[1], rgb[2], 255]),
            UvSet::First,
            UvTransform::IDENTITY,
        ))
    };
    // black, red, green and blue, as the mask of a `Multi` material has them, each a quarter of the picture
    let mask = RgbaImage::from_fn(16, 16, |x, y| match (x < 8, y < 8) {
        (true, true) => Rgba([0, 0, 0, 255]),
        (false, true) => Rgba([255, 0, 0, 255]),
        (true, false) => Rgba([0, 255, 0, 255]),
        (false, false) => Rgba([0, 0, 255, 255]),
    });
    // read twice as large as the plate is
    let twice = UvTransform::new(
        [2.0, 0.0, 0.0],
        [0.0, 2.0, 0.0],
        [0.0, 0.0, 1.0],
        [0.0, 0.0, 0.0],
    );
    let mask = TextureMap::new(LayerImage::Texture(Arc::new(mask)), UvSet::First, twice);
    let surface = Surface::Layered(Box::new(Layered::new(
        [layer(SOUTH), layer(NORTH), layer(WEST), layer(EAST)],
        Some(mask),
    )));
    let house = house_at(1, [32.0, 32.0, GROUND], 0.0);
    let mut scene = scene_with(vec![house.clone()]);
    scene.models = loaded(&[(
        HOUSE,
        mesh(&ModelScene::new(
            quad(plate(), UP, 1.0, 0).to_vec(),
            vec![surface],
        )),
    )]);
    let camera = from_high_up();
    let Some(mut r) = super::gpu(OffscreenRenderer::new()) else {
        return;
    };
    let img = r.render(&scene, &camera, SIZE).unwrap();
    // the middle of each of the four blocks the mask shows over the plate
    for (u, v, rgb) in [
        (0.125, 0.125, SOUTH),
        (0.375, 0.125, NORTH),
        (0.125, 0.375, WEST),
        (0.375, 0.375, EAST),
    ] {
        let at = on_map(&house, [-4.0 + 8.0 * u, 4.0, -4.0 + 8.0 * v]);
        let p = pixel(&img, &camera, at);
        let want = modelled(bright(rgb), MAP_UP);
        assert!(is(p, want), "({u}, {v}) is {p:?}, not {want:?}");
    }
}

#[test]
#[ignore = "needs a Vulkan device"]
fn a_hole_in_a_texture_is_a_hole() {
    let picture = RgbaImage::from_fn(4, 4, |x, y| {
        if (1..3).contains(&x) && (1..3).contains(&y) {
            Rgba([0, 0, 0, 0])
        } else {
            Rgba([200, 100, 50, 255])
        }
    });
    let house = house_at(1, [32.0, 32.0, GROUND], 0.0);
    let mut scene = scene_with(vec![house.clone()]);
    scene.models = loaded(&[(
        HOUSE,
        mesh(&ModelScene::new(
            quad(plate(), UP, 1.0, 0).to_vec(),
            vec![Surface::Texture(Arc::new(picture))],
        )),
    )]);
    let camera = from_high_up();
    let Some(mut r) = super::gpu(OffscreenRenderer::new()) else {
        return;
    };
    let img = r.render(&scene, &camera, SIZE).unwrap();
    let felt = pixel(&img, &camera, on_map(&house, [-3.0, 4.0, -3.0]));
    let want = modelled(bright([200, 100, 50]), MAP_UP);
    assert!(is(felt, want), "the picture of the plate: {felt:?}");
    let hole = pixel(&img, &camera, on_map(&house, [0.0, 4.0, 0.0]));
    assert!(is_ground(hole), "the hole shows the ground: {hole:?}");
}

#[test]
#[ignore = "needs a Vulkan device"]
fn a_cut_out_picture_keeps_its_pixels_from_afar() {
    // a wire fence of one opaque pixel in each block of 2 x 2, on a plate about 32 pixels a side in the picture: a level
    // well below the largest is read there, and an averaged one would draw nothing while the box steps back
    let picture = RgbaImage::from_fn(256, 256, |x, y| {
        if x % 2 == 0 && y % 2 == 0 {
            Rgba([200, 100, 50, 255])
        } else {
            Rgba([200, 100, 50, 0])
        }
    });
    let house = house_at(1, [32.0, 32.0, GROUND], 0.0);
    let mut scene = scene_with(vec![house.clone()]);
    scene.models = loaded(&[(
        HOUSE,
        mesh(&ModelScene::new(
            quad(plate(), UP, 1.0, 0).to_vec(),
            vec![Surface::Texture(Arc::new(picture))],
        )),
    )]);
    // 14 m over the plate: its 8 m are 32 of the 64 pixels of the picture
    let middle = on_map(&house, [0.0, 4.0, 0.0]);
    let camera = looking(middle + DVec3::new(0.0, 0.0, 14.0), middle);
    let Some(mut r) = super::gpu(OffscreenRenderer::new()) else {
        return;
    };
    let img = r.render(&scene, &camera, SIZE).unwrap();
    assert_eq!(r.models_drawn(), 1, "the model is drawn");
    let want = modelled(bright([200, 100, 50]), MAP_UP);
    let (mut shown, mut other) = (0, 0);
    for x in -3_i8..4 {
        for y in -3_i8..4 {
            let at = [f32::from(x), 4.0, f32::from(y)];
            let p = pixel(&img, &camera, on_map(&house, at));
            if is(p, want) {
                shown += 1;
            } else if !is_ground(p) {
                other += 1;
            }
        }
    }
    assert!(
        shown >= 8,
        "the plate shows its colour at {shown} of 49 points and something else at {other}"
    );
}

#[test]
#[ignore = "needs a Vulkan device"]
fn the_light_is_that_of_the_boxes() {
    let white = quad(
        [
            [-4.0, 4.0, -4.0],
            [0.0, 4.0, -4.0],
            [0.0, 4.0, 4.0],
            [-4.0, 4.0, 4.0],
        ],
        UP,
        1.0,
        0,
    );
    let grey = quad(
        [
            [0.0, 4.0, -4.0],
            [4.0, 4.0, -4.0],
            [4.0, 4.0, 4.0],
            [0.0, 4.0, 4.0],
        ],
        UP,
        1.0,
        1,
    );
    let house = house_at(1, [32.0, 32.0, GROUND], 0.0);
    let mut scene = scene_with(vec![house.clone()]);
    scene.models = loaded(&[(
        HOUSE,
        mesh(&ModelScene::new(
            [white[0], white[1], grey[0], grey[1]].to_vec(),
            vec![colour(TOP), colour([128, 128, 128])],
        )),
    )]);
    let camera = from_high_up();
    let Some(mut r) = super::gpu(OffscreenRenderer::new()) else {
        return;
    };
    let img = r.render(&scene, &camera, SIZE).unwrap();
    let lit_white = pixel(&img, &camera, on_map(&house, [-2.0, 4.0, 0.0]));
    let want = modelled(bright(TOP), MAP_UP);
    assert!(is(lit_white, want), "the white side: {lit_white:?}");
    // the tone curve lifts it: it is lighter than the plain light of the boxes on white
    let plain = lit(bright(TOP), MAP_UP);
    assert!(
        f32::from(lit_white[0]) > plain[0] + 5.0,
        "the tone curve lifts the white side: {lit_white:?} over {plain:?}"
    );
    // and mid grey goes through it too
    let lit_grey = pixel(&img, &camera, on_map(&house, [2.0, 4.0, 0.0]));
    let want = modelled([0.5, 0.5, 0.5], MAP_UP);
    assert!(is(lit_grey, want), "the grey side: {lit_grey:?}");
}

#[test]
#[ignore = "needs a Vulkan device"]
fn a_selected_model_shows_the_lines_of_its_box_and_a_tint() {
    let house = house_at(1, [32.0, 32.0, GROUND], 0.0);
    let mut scene = scene_with(vec![house.clone()]);
    scene.models = loaded(&[(HOUSE, mesh(&l_block()))]);
    let camera = from_the_south();
    let Some(mut r) = super::gpu(OffscreenRenderer::new()) else {
        return;
    };
    let plain = r.render(&scene, &camera, SIZE).unwrap();
    let uploads = r.uploads();
    scene.marks.selected = vec![ObjectKey::Placed(1)];
    let marked = r.render(&scene, &camera, SIZE).unwrap();
    assert_eq!(r.uploads(), uploads, "a mark sends nothing");
    // the lines of the box stand in the colour of the mark, and they are all that is left of the box
    let line = bytes(look().selected);
    let count = |img: &RgbaImage| img.pixels().filter(|p| p.0[..3] == line).count();
    assert_eq!(count(&plain), 0, "an unmarked model has no lines");
    assert!(
        count(&marked) > 20,
        "{} pixels of the lines",
        count(&marked)
    );
    // the model itself is tinted a quarter of the way to the colour of the mark
    let top = pixel(&marked, &camera, on_map(&house, [-2.0, 4.0, 0.0]));
    let tint = mixed(bright(TOP), look().selected, 0.25);
    assert!(is(top, modelled(tint, MAP_UP)), "the tint: {top:?}");
    let untinted = pixel(&plain, &camera, on_map(&house, [-2.0, 4.0, 0.0]));
    assert_ne!(top, untinted, "the tint shows");
    // the faces of the box are not drawn: the wall shows the tinted model, not the tinted box
    let wall = pixel(&marked, &camera, DVec3::new(32.0, 28.0, 12.0));
    let want = modelled(
        mixed(bright(SOUTH), look().selected, 0.25),
        [0.0, -1.0, 0.0],
    );
    assert!(is(wall, want), "the south wall of the model: {wall:?}");
    let box_wall = lit(
        mixed(look().building, look().selected, 0.45),
        [0.0, -1.0, 0.0],
    );
    assert!(!is(wall, box_wall), "the box is not drawn: {wall:?}");
    scene.marks = Marks::default();
    let again = r.render(&scene, &camera, SIZE).unwrap();
    assert_eq!(plain.as_raw(), again.as_raw(), "nothing of the mark stays");
}

#[test]
#[ignore = "needs a Vulkan device"]
fn a_hovered_model_shows_the_lines_of_its_box_and_a_tint() {
    let house = house_at(1, [32.0, 32.0, GROUND], 0.0);
    let mut scene = scene_with(vec![house.clone()]);
    scene.models = loaded(&[(HOUSE, mesh(&l_block()))]);
    let camera = from_the_south();
    let Some(mut r) = super::gpu(OffscreenRenderer::new()) else {
        return;
    };
    let plain = r.render(&scene, &camera, SIZE).unwrap();
    let uploads = r.uploads();
    scene.marks.hovered = Some(ObjectKey::Placed(1));
    let marked = r.render(&scene, &camera, SIZE).unwrap();
    assert_eq!(r.uploads(), uploads, "a mark sends nothing");
    let line = bytes(look().hovered);
    let count = |img: &RgbaImage| img.pixels().filter(|p| p.0[..3] == line).count();
    assert_eq!(count(&plain), 0, "an unmarked model has no lines");
    assert!(
        count(&marked) > 20,
        "{} pixels of the lines",
        count(&marked)
    );
    let top = pixel(&marked, &camera, on_map(&house, [-2.0, 4.0, 0.0]));
    let tint = mixed(bright(TOP), look().hovered, 0.10);
    assert!(is(top, modelled(tint, MAP_UP)), "the tint: {top:?}");
    let untinted = pixel(&plain, &camera, on_map(&house, [-2.0, 4.0, 0.0]));
    assert_ne!(top, untinted, "the tint shows");
}

#[test]
#[ignore = "needs a Vulkan device"]
fn a_faded_model_does_not_show_its_inside() {
    let camera = from_the_south();
    let house = of(
        block(
            1,
            StandInKind::Building,
            [32.0, 32.0, GROUND],
            0.0,
            [4.0, 4.0],
            4.0,
        ),
        "closed",
    );
    let mut scene = scene_with(vec![house]);
    scene.models = loaded(&[("closed", mesh(&closed_block()))]);
    let Some(mut r) = super::gpu(OffscreenRenderer::new()) else {
        return;
    };
    let wall = DVec3::new(32.0, 28.0, 12.0);
    scene.objects[0].opacity = 1.0;
    let solid = pixel(&r.render(&scene, &camera, SIZE).unwrap(), &camera, wall);
    let want = modelled(bright(SOUTH), [0.0, -1.0, 0.0]);
    assert!(is(solid, want), "the wall of a full set: {solid:?}");
    scene.objects[0].opacity = 0.5;
    let half = pixel(&r.render(&scene, &camera, SIZE).unwrap(), &camera, wall);
    let want = faded_model(bright(SOUTH), [0.0, -1.0, 0.0]);
    assert!(
        is(half, want),
        "the inside of the model shows: {half:?} for {want:?}"
    );
    scene.objects[0].opacity = 0.0;
    let none = pixel(&r.render(&scene, &camera, SIZE).unwrap(), &camera, wall);
    assert!(is_ground(none), "nothing of the set: {none:?}");
}

#[test]
#[ignore = "needs a Vulkan device"]
fn one_model_in_two_sets_has_the_opacity_of_each() {
    let one = house_at(1, [20.0, 32.0, GROUND], 0.0);
    let other = house_at(2, [44.0, 32.0, GROUND], 0.0);
    let mut scene = scene_with(vec![one, other]);
    let objects = Arc::clone(&scene.objects[0].objects);
    // the same objects in two sets, each with the other one gone: the model is drawn at the strength of its set
    let mut full = ObjectSet::new(Arc::clone(&objects), 1.0);
    full.gone = Arc::new([ObjectKey::Placed(2)].into());
    let mut faded = ObjectSet::new(objects, 0.5);
    faded.gone = Arc::new([ObjectKey::Placed(1)].into());
    scene.objects = vec![full, faded];
    scene.models = loaded(&[(HOUSE, mesh(&l_block()))]);
    let camera = from_the_south();
    let Some(mut r) = super::gpu(OffscreenRenderer::new()) else {
        return;
    };
    let img = r.render(&scene, &camera, SIZE).unwrap();
    assert_eq!(r.models_drawn(), 2);
    let wall = modelled(bright(SOUTH), [0.0, -1.0, 0.0]);
    let first = pixel(&img, &camera, DVec3::new(20.0, 28.0, 12.0));
    assert!(is(first, wall), "the full set: {first:?}");
    let second = pixel(&img, &camera, DVec3::new(44.0, 28.0, 12.0));
    let want = faded_model(bright(SOUTH), [0.0, -1.0, 0.0]);
    assert!(is(second, want), "the faded set: {second:?} for {want:?}");
}

#[test]
#[ignore = "needs a Vulkan device"]
fn a_hidden_or_gone_model_is_not_drawn() {
    let known = house_at(1, [20.0, 32.0, GROUND], 0.0);
    let other = house_at(2, [44.0, 32.0, GROUND], 0.0);
    let camera = from_the_south();
    let Some(mut r) = super::gpu(OffscreenRenderer::new()) else {
        return;
    };
    let mut scene = scene_with(vec![known.clone(), other.clone()]);
    scene.models = loaded(&[(HOUSE, mesh(&l_block()))]);
    r.render(&scene, &camera, SIZE).unwrap();
    assert_eq!(r.models_drawn(), 2);
    let uploads = r.uploads();
    let alone = |left: Vec<Instance>| {
        let mut fresh = super::gpu(OffscreenRenderer::new())?;
        let mut scene = scene_with(left);
        scene.models = loaded(&[(HOUSE, mesh(&l_block()))]);
        fresh.render(&scene, &camera, SIZE).ok()
    };
    // hidden and selected: neither its model nor its box
    scene.marks.hidden = Some(ObjectKey::Placed(1));
    scene.marks.selected = vec![ObjectKey::Placed(1)];
    let img = r.render(&scene, &camera, SIZE).unwrap();
    assert_eq!(r.models_drawn(), 1);
    assert_eq!(r.uploads(), uploads, "hiding sends nothing");
    assert_eq!(img.as_raw(), alone(vec![other.clone()]).unwrap().as_raw());
    // gone, while the list without it is being made
    scene.marks = Marks::default();
    scene.objects[0].gone = Arc::new([ObjectKey::Placed(1)].into());
    let img = r.render(&scene, &camera, SIZE).unwrap();
    assert_eq!(r.models_drawn(), 1);
    assert_eq!(img.as_raw(), alone(vec![other]).unwrap().as_raw(), "gone");
}

#[test]
#[ignore = "needs a Vulkan device"]
fn a_model_that_left_the_scene_is_a_box_again() {
    let house = house_at(1, [32.0, 32.0, GROUND], 0.0);
    let camera = from_the_south();
    let Some(mut r) = super::gpu(OffscreenRenderer::new()) else {
        return;
    };
    let mut scene = scene_with(vec![house.clone()]);
    scene.models = loaded(&[(HOUSE, mesh(&l_block()))]);
    r.render(&scene, &camera, SIZE).unwrap();
    assert_eq!(r.models_drawn(), 1);
    scene.models = loaded(&[]);
    let left = r.render(&scene, &camera, SIZE).unwrap();
    assert_eq!(r.models_drawn(), 0);
    let Some(mut fresh) = super::gpu(OffscreenRenderer::new()) else {
        return;
    };
    let want = fresh
        .render(&scene_with(vec![house]), &camera, SIZE)
        .unwrap();
    assert_eq!(left.as_raw(), want.as_raw(), "the box is back");
}

#[test]
#[ignore = "needs a Vulkan device"]
fn models_are_sent_a_few_per_frame() {
    // ten megabytes of geometry each, sixteen a frame
    let paths = ["a", "b", "c"];
    let mut scene = scene_with(
        paths
            .iter()
            .zip([20.0, 32.0, 44.0])
            .map(|(path, x)| {
                of(
                    block(
                        1,
                        StandInKind::Building,
                        [x, 32.0, GROUND],
                        0.0,
                        [4.0, 4.0],
                        4.0,
                    ),
                    path,
                )
            })
            .collect(),
    );
    scene.models = Arc::new(
        paths
            .iter()
            .map(|path| (Arc::from(*path), big_model(263)))
            .collect(),
    );
    let camera = from_high_up();
    let Some(mut r) = super::gpu(OffscreenRenderer::new()) else {
        return;
    };
    let mut frames = 0;
    loop {
        r.render(&scene, &camera, SIZE).unwrap();
        frames += 1;
        if !r.is_sending_models() {
            break;
        }
        assert!(frames < 10, "the models are sent a few per frame");
    }
    assert!(
        frames > 1,
        "3 x 10 MiB with 16 MiB a frame need more than one frame, not {frames}"
    );
    assert!(!r.is_sending_models(), "nothing is left to send");
    assert_eq!(r.models_drawn(), 3, "all of them come in the end");
}

#[test]
#[ignore = "needs a Vulkan device"]
fn a_model_far_from_the_corner_of_the_map_does_not_shake() {
    // 8 km out an f32 has steps of 0.5 mm. Seen through a lens that shows 1 cm in 200 pixels, the edge of the model
    // has to stand where the f64 position of the camera puts it
    let hm = Arc::new(naves_core::heightmap::Heightmap {
        size: 1025,
        cell_m: 8.0,
        h: vec![10.0; 1025 * 1025],
    });
    let model = of(
        block(
            1,
            StandInKind::Building,
            [8000.5, 8000.5, GROUND],
            0.0,
            [1.0, 1.0],
            2.0,
        ),
        "block",
    );
    let mut scene = scene_with(vec![model]);
    scene.terrain = naves_render::Terrain::new(hm);
    scene.models = loaded(&[("block", mesh(&small_block()))]);
    scene.sky = [0.0, 1.0, 1.0];
    let Some(mut r) = super::gpu(OffscreenRenderer::new()) else {
        return;
    };
    let edge = DVec3::new(7999.5, 7999.5, 11.0);
    for step in 0..16_u8 {
        let camera = Camera {
            // 4 m before the wall and right of its edge, so that the wall round the corner is not in view
            eye: edge + DVec3::new(1e-3 + f64::from(step) * 1.1e-4, -4.0, 0.0),
            fov_y: 2.0 * (0.005_f64 / 4.0).atan(),
            ..Camera::default()
        };
        let img = r.render(&scene, &camera, SIZE).unwrap();
        let first = (0..SIZE.0).find(|&x| img.get_pixel(x, 100).0[..3] != [0, 255, 255]);
        let found = f64::from(first.expect("the model is in view"));
        assert!(found > 0.0, "the sky is left of the model");
        // 0.05 mm per pixel
        let expected = 100.0 + (edge.x - camera.eye.x) / 5e-5;
        assert!(
            (found - expected).abs() <= 1.5,
            "step {step}: the edge is at pixel {found}, not at {expected:.1}"
        );
    }
}

#[test]
#[ignore = "needs a Vulkan device"]
fn a_replaced_model_is_drawn() {
    // the model under the path is read again between two frames: the instance, the set and the marks stay the same
    let camera = from_the_south();
    let mut scene = scene_with(vec![house_at(1, [32.0, 32.0, GROUND], 0.0)]);
    scene.models = loaded(&[(HOUSE, mesh(&l_block()))]);
    let Some(mut r) = super::gpu(OffscreenRenderer::new()) else {
        return;
    };
    let before = r.render(&scene, &camera, SIZE).unwrap();
    let wall = DVec3::new(32.0, 28.0, 12.0);
    assert!(
        is(
            pixel(&before, &camera, wall),
            modelled(bright(SOUTH), [0.0, -1.0, 0.0])
        ),
        "the L-shaped block first"
    );
    scene.models = loaded(&[(HOUSE, mesh(&south_wall()))]);
    let after = r.render(&scene, &camera, SIZE).unwrap();
    assert_eq!(r.models_drawn(), 1, "the new model is drawn");
    let want = modelled(bright(WALL), [0.0, -1.0, 0.0]);
    let got = pixel(&after, &camera, wall);
    assert!(is(got, want), "the new model of the path: {got:?}");
}

#[test]
#[ignore = "needs a Vulkan device"]
fn the_models_of_two_paths_can_swap() {
    // the same two instances, the same choice, but the pictures under the two paths change places
    let camera = from_the_south();
    let paths = ["one", "two"];
    let instances = vec![
        of(
            block(
                1,
                StandInKind::Building,
                [24.0, 32.0, GROUND],
                0.0,
                [4.0, 4.0],
                4.0,
            ),
            paths[0],
        ),
        of(
            block(
                2,
                StandInKind::Building,
                [40.0, 32.0, GROUND],
                0.0,
                [4.0, 4.0],
                4.0,
            ),
            paths[1],
        ),
    ];
    let mut scene = scene_with(instances);
    let l = mesh(&l_block());
    let wall = mesh(&south_wall());
    scene.models = loaded(&[(paths[0], Arc::clone(&l)), (paths[1], Arc::clone(&wall))]);
    let Some(mut r) = super::gpu(OffscreenRenderer::new()) else {
        return;
    };
    let first = r.render(&scene, &camera, SIZE).unwrap();
    let left = DVec3::new(24.0, 28.0, 12.0);
    let right = DVec3::new(40.0, 28.0, 12.0);
    assert!(
        is(
            pixel(&first, &camera, left),
            modelled(bright(SOUTH), [0.0, -1.0, 0.0])
        ),
        "the L-shaped block on the left"
    );
    assert!(
        is(
            pixel(&first, &camera, right),
            modelled(bright(WALL), [0.0, -1.0, 0.0])
        ),
        "the wall on the right"
    );
    scene.models = loaded(&[(paths[0], wall), (paths[1], l)]);
    let second = r.render(&scene, &camera, SIZE).unwrap();
    let got = pixel(&second, &camera, left);
    let want = modelled(bright(WALL), [0.0, -1.0, 0.0]);
    assert!(is(got, want), "the wall on the left now: {got:?}");
    let got = pixel(&second, &camera, right);
    let want = modelled(bright(SOUTH), [0.0, -1.0, 0.0]);
    assert!(
        is(got, want),
        "the L-shaped block on the right now: {got:?}"
    );
}

#[test]
#[ignore = "needs a Vulkan device"]
fn a_camera_move_does_not_write_the_instances_again() {
    // two houses whose order by distance swaps while both stay in view: the same instances, another order
    let mut scene = scene_with(vec![
        house_at(1, [24.0, 32.0, GROUND], 0.0),
        house_at(2, [40.0, 32.0, GROUND], 0.0),
    ]);
    scene.models = loaded(&[(HOUSE, mesh(&l_block()))]);
    let west = looking(DVec3::new(26.0, 2.0, 30.0), DVec3::new(32.0, 32.0, 12.0));
    let east = looking(DVec3::new(38.0, 2.0, 30.0), DVec3::new(32.0, 32.0, 12.0));
    let Some(mut r) = super::gpu(OffscreenRenderer::new()) else {
        return;
    };
    let first = r.render(&scene, &west, SIZE).unwrap();
    assert_eq!(r.models_drawn(), 2);
    let writes = r.instance_writes();
    let second = r.render(&scene, &east, SIZE).unwrap();
    assert_eq!(r.models_drawn(), 2, "both are drawn from both sides");
    assert_eq!(
        r.instance_writes(),
        writes,
        "the same instances in another order"
    );
    assert_ne!(first.as_raw(), second.as_raw(), "the camera did move");
}

/// Which mark, how a scene says it, the colour of its lines, and how far it tints the model of the object.
type Mark = (&'static str, fn(&mut Marks), [u8; 3], f32);

#[test]
#[ignore = "needs a Vulkan device"]
fn the_lines_of_a_marked_model_stand_on_its_walls() {
    // the edges of the box of the south wall lie on that wall of the model: the lines have to show there, a little
    // inside the edge, because the line is a few pixels wide
    let inside = 0.15;
    let edges = [
        (
            "the top edge",
            DVec3::new(32.0, 28.0, f64::from(GROUND) + 4.0 - inside),
        ),
        (
            "the bottom edge",
            DVec3::new(32.0, 28.0, f64::from(GROUND) + inside),
        ),
    ];
    let mut cases: [Mark; 2] = [
        (
            "selected",
            |marks| marks.selected = vec![ObjectKey::Placed(1)],
            bytes(look().selected),
            0.25,
        ),
        (
            "hovered",
            |marks| marks.hovered = Some(ObjectKey::Placed(1)),
            bytes(look().hovered),
            0.10,
        ),
    ];
    let Some(mut r) = super::gpu(OffscreenRenderer::new()) else {
        return;
    };
    // the ground is behind the house from both cameras
    let behind = lit(bright(GROUND_COLOUR), MAP_UP);
    for (far, camera) in [("near", from_the_south()), ("200 m", from_far_away())] {
        for (opacity, set) in [(1.0, "a full set"), (0.45, "a faded set")] {
            for (name, marked, mark, share) in &mut cases {
                let mut scene = scene_with(vec![house_at(1, [32.0, 32.0, GROUND], 0.0)]);
                scene.models = loaded(&[(HOUSE, mesh(&south_wall()))]);
                scene.objects[0].opacity = opacity;
                marked(&mut scene.marks);
                let img = r.render(&scene, &camera, SIZE).unwrap();
                let line: [f32; 3] = mark.map(f32::from);
                let want = if opacity < 1.0 {
                    // the line of a faded set over the tinted model of the same set, which is over what is behind it
                    let model =
                        modelled(mixed(bright(WALL), bright(*mark), *share), [0.0, -1.0, 0.0]);
                    mixed(mixed(behind, model, opacity), line, opacity)
                } else {
                    line
                };
                for (edge, at) in edges {
                    let p = pixel(&img, &camera, at);
                    assert!(
                        is(p, want),
                        "{far}, {set}, {name}, {edge}: {p:?} for {want:?}"
                    );
                }
            }
        }
    }
}

#[test]
#[ignore = "needs a Vulkan device"]
fn a_marked_model_behind_another_house_shows_no_lines() {
    // a tower hides the marked house behind it: neither its lines nor its tint may come through
    let camera = from_the_south();
    let mut scene = scene_with(vec![
        of(
            block(
                1,
                StandInKind::Building,
                [32.0, 24.0, GROUND],
                0.0,
                [4.0, 4.0],
                16.0,
            ),
            "tower",
        ),
        house_at(2, [32.0, 48.0, GROUND], 0.0),
    ]);
    scene.models = loaded(&[("tower", mesh(&tower())), (HOUSE, mesh(&l_block()))]);
    scene.marks.selected = vec![ObjectKey::Placed(2)];
    let Some(mut r) = super::gpu(OffscreenRenderer::new()) else {
        return;
    };
    let img = r.render(&scene, &camera, SIZE).unwrap();
    assert_eq!(r.models_drawn(), 2);
    let line = bytes(look().selected);
    let count = img.pixels().filter(|p| p.0[..3] == line).count();
    assert_eq!(count, 0, "{count} pixels of the lines of the hidden house");
    // and what is in front of it is the tower
    let wall = DVec3::new(32.0, 24.0, 12.0);
    let got = pixel(&img, &camera, wall);
    let want = modelled(bright(TOWER), [0.0, -1.0, 0.0]);
    assert!(is(got, want), "the tower in front: {got:?}");
}

#[test]
#[ignore = "needs a Vulkan device"]
fn a_set_that_comes_forward_does_not_keep_the_marks_of_the_one_before_it() {
    // Two sets, each one house drawn as its model. Then one of them is off, then the two sets swap their places and
    // their strengths together: the same place, the second one, is drawn as a model before and after, but by another
    // set. The box of the house that is drawn must not be there, and the house that is off shows nothing.
    let one = house_at(1, [20.0, 32.0, GROUND], 0.0);
    let other = house_at(2, [44.0, 32.0, GROUND], 0.0);
    let camera = from_the_south();
    let Some(mut r) = super::gpu(OffscreenRenderer::new()) else {
        return;
    };
    let mut scene = scene_with(Vec::new());
    scene.models = loaded(&[(HOUSE, mesh(&l_block()))]);
    let objects = |boxes: Vec<Instance>| Arc::new(Objects::new(boxes, &scene.terrain));
    let (first, second) = (objects(vec![one]), objects(vec![other]));
    // `(set, strength)` for each place: the two lists differ in their order and in which one is drawn
    let sets = |places: [(&Arc<Objects>, f32); 2]| {
        places
            .map(|(objects, opacity)| ObjectSet::new(Arc::clone(objects), opacity))
            .to_vec()
    };
    scene.objects = sets([(&first, 1.0), (&second, 1.0)]);
    r.render(&scene, &camera, SIZE).unwrap();
    assert_eq!(r.models_drawn(), 2);
    // the first set is off: only the second one is drawn, as its model
    scene.objects = sets([(&first, 0.0), (&second, 1.0)]);
    r.render(&scene, &camera, SIZE).unwrap();
    assert_eq!(r.models_drawn(), 1);
    // the two sets change places, and their strengths with them: the second place is drawn again, now by the other
    // house
    scene.objects = sets([(&second, 0.0), (&first, 1.0)]);
    let img = r.render(&scene, &camera, SIZE).unwrap();
    assert_eq!(r.models_drawn(), 1);
    let wall = DVec3::new(20.0, 28.0, 12.0);
    let got = pixel(&img, &camera, wall);
    let want = modelled(bright(SOUTH), [0.0, -1.0, 0.0]);
    assert!(is(got, want), "the model of the house here: {got:?}");
    let Some(mut fresh) = super::gpu(OffscreenRenderer::new()) else {
        return;
    };
    let want = fresh.render(&scene, &camera, SIZE).unwrap();
    assert_eq!(img.as_raw(), want.as_raw(), "the same as a new renderer");
}
