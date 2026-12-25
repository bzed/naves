// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The objects as boxes, drawn on a real device.

use std::sync::Arc;

use image::RgbaImage;
use naves_render::{
    AMBIENT, Camera, DVec3, Instance, ObjectKey, ObjectLook, ObjectSet, Objects, OffscreenRenderer,
    OverGround, SUN_ELEVATION_DEG, Scene, StandInKind,
};

use super::{flat_scene, gpu, near};

const SIZE: (u32, u32) = (200, 200);
const GROUND: f32 = 10.0;

/// A look with one plain colour per kind.
fn look() -> ObjectLook {
    ObjectLook {
        road: [0.2, 0.2, 0.2],
        bridge: [0.9, 0.9, 0.1],
        building: [0.8, 0.3, 0.1],
        plant: [0.1, 0.6, 0.1],
        prop: [0.1, 0.3, 0.8],
        unknown: [0.6, 0.6, 0.6],
        edge: [0.0, 0.0, 0.0],
        selected: [0.0, 1.0, 1.0],
        hovered: [1.0, 1.0, 0.0],
        marker: [1.0, 0.0, 0.0],
        marker_edge: [1.0, 1.0, 1.0],
        scale: 1.0,
    }
}

/// A box of `kind`, `half` metres to each side and `tall` high, at `at`, turned by `heading` degrees clockwise.
fn block(
    id: u64,
    kind: StandInKind,
    at: [f32; 3],
    heading: f32,
    half: [f32; 2],
    tall: f32,
) -> Instance {
    let (s, c) = heading.to_radians().sin_cos();
    Instance {
        key: ObjectKey::Placed(id),
        matrix: [
            [c, -s, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
            [s, c, 0.0, 0.0],
            [at[0], at[1], at[2], 1.0],
        ],
        bbox_min: [-half[0], 0.0, -half[1]],
        bbox_max: [half[0], tall, half[1]],
        kind,
        lift: [0.0; 4],
        over_ground: None,
    }
}

fn scene_with(instances: Vec<Instance>) -> Scene {
    let mut scene = flat_scene([40, 90, 40, 255]);
    let objects = Objects::new(instances, &scene.terrain);
    scene.objects = vec![ObjectSet {
        objects: Arc::new(objects),
        opacity: 1.0,
    }];
    scene.look = look();
    scene
}

/// From the south and above, looking at the middle of the 64 m map.
fn from_the_south() -> Camera {
    Camera {
        eye: DVec3::new(32.0, 2.0, 30.0),
        pitch: -30.0_f64.to_radians(),
        ..Camera::default()
    }
}

/// The pixel a point of the map is drawn at.
fn pixel(img: &RgbaImage, camera: &Camera, at: DVec3) -> [u8; 4] {
    let aspect = f64::from(img.width()) / f64::from(img.height());
    let clip = camera.view_proj(aspect, 0.5, 1000.0) * (at - camera.eye).as_vec3().extend(1.0);
    let (x, y) = (clip.x / clip.w, clip.y / clip.w);
    assert!(
        x.abs() < 1.0 && y.abs() < 1.0 && clip.w > 0.0,
        "{at} is not in view"
    );
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        clippy::cast_precision_loss,
        reason = "a small picture"
    )]
    let (x, y) = (
        (f32::midpoint(x, 1.0) * img.width() as f32) as u32,
        ((1.0 - y) / 2.0 * img.height() as f32) as u32,
    );
    img.get_pixel(x, y).0
}

/// `colour` as a surface facing `normal` shows it in the sun.
fn lit(colour: [f32; 3], normal: [f32; 3]) -> [f32; 3] {
    let el = SUN_ELEVATION_DEG.to_radians();
    let dot = (normal[2] * el.sin() - normal[1] * el.cos()).max(0.0);
    colour.map(|c| c * 255.0 * (AMBIENT + (1.0 - AMBIENT) * dot))
}

fn is(got: [u8; 4], want: [f32; 3]) -> bool {
    got.iter().zip(want).all(|(&g, w)| near(g, w))
}

fn is_ground(p: [u8; 4]) -> bool {
    is(
        p,
        lit([40.0 / 255.0, 90.0 / 255.0, 40.0 / 255.0], [0.0, 0.0, 1.0]),
    )
}

#[test]
#[ignore = "needs a Vulkan device"]
fn a_box_renders_at_its_transform() {
    // not square and turned: a wrong heading or swapped axes puts its colour elsewhere
    let house = block(
        1,
        StandInKind::Building,
        [32.0, 32.0, GROUND],
        30.0,
        [2.0, 9.0],
        4.0,
    );
    let scene = scene_with(vec![house.clone()]);
    let camera = from_the_south();
    let Some(mut r) = gpu(OffscreenRenderer::new()) else {
        return;
    };
    let img = r.render(&scene, &camera, SIZE).unwrap();
    let corners = house.corners().unwrap();
    let mid = |a: usize, b: usize| (corners[a] + corners[b]) / 2.0;
    let roof = pixel(&img, &camera, mid(4, 6));
    assert!(
        is(roof, lit(look().building, [0.0, 0.0, 1.0])),
        "roof {roof:?}"
    );
    // along the ridge, 3/4 of the way to the far end
    let far = mid(4, 6) + (mid(6, 7) - mid(4, 6)) * 0.75;
    let far = pixel(&img, &camera, far);
    assert!(
        is(far, lit(look().building, [0.0, 0.0, 1.0])),
        "far end {far:?}"
    );
    // the short wall towards the south: its outside faces the sun
    let wall = pixel(&img, &camera, mid(0, 5));
    let turn = 30.0_f32.to_radians();
    let normal = [-turn.sin(), -turn.cos(), 0.0];
    assert!(is(wall, lit(look().building, normal)), "wall {wall:?}");
    // where it would reach without the turn, or turned the other way, there is ground
    for (x, y) in [(33.5, 24.5), (36.0, 25.0)] {
        let p = pixel(&img, &camera, DVec3::new(x, y, 10.0));
        assert!(is_ground(p), "({x}, {y}) {p:?}");
    }
}

#[test]
#[ignore = "needs a Vulkan device"]
fn a_mirrored_box_shows_its_outside() {
    let mut house = block(
        1,
        StandInKind::Prop,
        [32.0, 32.0, GROUND],
        0.0,
        [6.0, 6.0],
        4.0,
    );
    house.matrix[0] = house.matrix[0].map(|v| -v);
    let camera = from_the_south();
    let Some(mut r) = gpu(OffscreenRenderer::new()) else {
        return;
    };
    let img = r.render(&scene_with(vec![house]), &camera, SIZE).unwrap();
    let roof = pixel(&img, &camera, DVec3::new(32.0, 32.0, 14.0));
    assert!(is(roof, lit(look().prop, [0.0, 0.0, 1.0])), "{roof:?}");
    let wall = pixel(&img, &camera, DVec3::new(32.0, 26.0, 12.0));
    assert!(is(wall, lit(look().prop, [0.0, -1.0, 0.0])), "{wall:?}");
}

#[test]
#[ignore = "needs a Vulkan device"]
fn the_ground_hides_a_box_and_a_box_hides_the_one_behind_it() {
    let below = block(
        1,
        StandInKind::Prop,
        [20.0, 32.0, 2.0],
        0.0,
        [4.0, 4.0],
        6.0,
    );
    let front = block(
        2,
        StandInKind::Building,
        [40.0, 28.0, GROUND],
        0.0,
        [5.0, 2.0],
        8.0,
    );
    let behind = block(
        3,
        StandInKind::Bridge,
        [40.0, 36.0, GROUND],
        0.0,
        [5.0, 2.0],
        2.0,
    );
    let camera = from_the_south();
    let Some(mut r) = gpu(OffscreenRenderer::new()) else {
        return;
    };
    let img = r
        .render(&scene_with(vec![behind, front, below]), &camera, SIZE)
        .unwrap();
    let sunk = pixel(&img, &camera, DVec3::new(20.0, 32.0, 10.0));
    assert!(is_ground(sunk), "{sunk:?}");
    let hidden = pixel(&img, &camera, DVec3::new(40.0, 34.0, 11.0));
    assert!(
        is(hidden, lit(look().building, [0.0, -1.0, 0.0])),
        "{hidden:?}"
    );
}

#[test]
#[ignore = "needs a Vulkan device"]
fn a_road_on_the_ground_is_not_swallowed_by_it() {
    // a flat sheet at the height of the ground, seen from close by and at a flat angle from far away
    let mut road = block(
        1,
        StandInKind::Road,
        [32.0, 32.0, GROUND],
        0.0,
        [5.0, 28.0],
        0.0,
    );
    road.bbox_max[1] = 0.0;
    let mut scene = scene_with(vec![road]);
    scene.look.edge = scene.look.road;
    let Some(mut r) = gpu(OffscreenRenderer::new()) else {
        return;
    };
    let want = lit(look().road, [0.0, 0.0, 1.0]);
    let far = Camera {
        eye: DVec3::new(32.0, -470.0, 60.0),
        pitch: (-50.0_f64 / 500.0).atan(),
        fov_y: 6.0_f64.to_radians(),
        ..Camera::default()
    };
    for camera in [from_the_south(), far] {
        let img = r.render(&scene, &camera, SIZE).unwrap();
        for y in [16.0, 24.0, 32.0, 45.0, 55.0] {
            let p = pixel(&img, &camera, DVec3::new(32.0, y, 10.0));
            assert!(is(p, want), "{} at y {y}: {p:?}", camera.eye);
        }
    }
}

#[test]
#[ignore = "needs a Vulkan device"]
fn a_lifted_road_part_follows_its_corners() {
    let mut road = block(
        1,
        StandInKind::Road,
        [32.0, 32.0, GROUND],
        0.0,
        [6.0, 10.0],
        0.0,
    );
    // the north end 8 m up
    road.lift = [0.0, 0.0, 8.0, 8.0];
    let camera = from_the_south();
    let Some(mut r) = gpu(OffscreenRenderer::new()) else {
        return;
    };
    let img = r.render(&scene_with(vec![road]), &camera, SIZE).unwrap();
    let p = pixel(&img, &camera, DVec3::new(32.0, 40.0, 10.0 + 8.0 * 0.9));
    let length = 20.0_f32.hypot(8.0);
    let normal = [0.0, -8.0 / length, 20.0 / length];
    assert!(is(p, lit(look().road, normal)), "{p:?}");
}

#[test]
#[ignore = "needs a Vulkan device"]
fn an_unknown_model_draws_a_marked_unit_box() {
    let cube = block(
        1,
        StandInKind::Unknown,
        [32.0, 14.0, GROUND],
        0.0,
        [0.5, 0.5],
        1.0,
    );
    let known = block(
        2,
        StandInKind::Prop,
        [40.0, 14.0, GROUND],
        0.0,
        [0.5, 0.5],
        1.0,
    );
    let camera = Camera {
        eye: DVec3::new(36.0, 2.0, 14.0),
        pitch: -14.0_f64.to_radians(),
        ..Camera::default()
    };
    let Some(mut r) = gpu(OffscreenRenderer::new()) else {
        return;
    };
    let img = r
        .render(&scene_with(vec![cube, known]), &camera, SIZE)
        .unwrap();
    let wall = pixel(&img, &camera, DVec3::new(32.0, 13.5, 10.5));
    assert!(is(wall, lit(look().unknown, [0.0, -1.0, 0.0])), "{wall:?}");
    // the marker is a diamond of a fixed size over the box: red inside, white at its rim, and nothing of it over
    // the box that is known
    let count = |half: std::ops::Range<u32>, colour: [u8; 3]| {
        half.flat_map(|x| (0..SIZE.1).map(move |y| (x, y)))
            .filter(|&(x, y)| img.get_pixel(x, y).0[..3] == colour)
            .count()
    };
    let (red, white) = (count(0..100, [255, 0, 0]), count(0..100, [255; 3]));
    assert!((40..200).contains(&red), "{red} red pixels");
    assert!((20..200).contains(&white), "{white} white pixels");
    assert_eq!(count(100..200, [255, 0, 0]) + count(100..200, [255; 3]), 0);
}

#[test]
#[ignore = "needs a Vulkan device"]
fn a_selected_box_and_a_hovered_one_stand_out_and_only_they() {
    let boxes: Vec<Instance> = [(1, 20.0), (2, 32.0), (3, 44.0)]
        .map(|(id, x)| {
            block(
                id,
                StandInKind::Prop,
                [x, 32.0, GROUND],
                0.0,
                [4.0, 4.0],
                4.0,
            )
        })
        .into();
    let mut scene = scene_with(boxes);
    let camera = from_the_south();
    let Some(mut r) = gpu(OffscreenRenderer::new()) else {
        return;
    };
    let roofs = |img: &RgbaImage| {
        [20.0, 32.0, 44.0].map(|x| pixel(img, &camera, DVec3::new(x, 32.0, 14.0)))
    };
    let plain = r.render(&scene, &camera, SIZE).unwrap();
    let uploads = r.uploads();
    scene.marks.selected = vec![ObjectKey::Placed(1)];
    scene.marks.hovered = Some(ObjectKey::Placed(3));
    let marked = r.render(&scene, &camera, SIZE).unwrap();
    let [before, after] = [roofs(&plain), roofs(&marked)];
    assert_ne!(before[0], after[0], "the selected one");
    assert_eq!(before[1], after[1], "the one between them");
    assert_ne!(before[2], after[2], "the hovered one");
    assert_ne!(after[0], after[2], "selected and hovered look different");
    scene.marks = naves_render::Marks::default();
    let again = r.render(&scene, &camera, SIZE).unwrap();
    assert_eq!(plain.as_raw(), again.as_raw(), "nothing of the marks stays");
    assert_eq!(
        r.uploads(),
        uploads,
        "the boxes are not sent again for a mark"
    );
}

#[test]
#[ignore = "needs a Vulkan device"]
fn a_hidden_box_is_not_drawn_and_nothing_is_sent_for_it() {
    let at = |id: u64, kind, x: f32| block(id, kind, [x, 32.0, GROUND], 0.0, [4.0, 4.0], 4.0);
    let known = at(1, StandInKind::Prop, 20.0);
    // each of these has a marker over it
    let unknown = at(2, StandInKind::Unknown, 32.0);
    let other = at(3, StandInKind::Unknown, 44.0);
    let camera = from_the_south();
    let Some(mut r) = gpu(OffscreenRenderer::new()) else {
        return;
    };
    let mut scene = scene_with(vec![known.clone(), unknown.clone(), other.clone()]);
    r.render(&scene, &camera, SIZE).unwrap();
    let uploads = r.uploads();
    let mut without = |hidden: u64, left: Vec<Instance>| {
        scene.marks.hidden = Some(ObjectKey::Placed(hidden));
        // also when it is selected
        scene.marks.selected = vec![ObjectKey::Placed(hidden)];
        let img = r.render(&scene, &camera, SIZE).unwrap();
        assert_eq!(r.uploads(), uploads, "the boxes are not sent again");
        let mut fresh = gpu(OffscreenRenderer::new()).unwrap();
        let want = fresh.render(&scene_with(left), &camera, SIZE).unwrap();
        assert!(img == want, "{hidden} leaves nothing");
    };
    without(1, vec![unknown.clone(), other.clone()]);
    without(2, vec![known.clone(), other.clone()]);
    without(3, vec![known.clone(), unknown.clone()]);
    scene.marks = naves_render::Marks::default();
    let again = r.render(&scene, &camera, SIZE).unwrap();
    let mut fresh = gpu(OffscreenRenderer::new()).unwrap();
    let all = fresh.render(&scene_with(vec![known, unknown, other]), &camera, SIZE);
    assert!(again == all.unwrap(), "it comes back");
}

#[test]
#[ignore = "needs a Vulkan device"]
fn a_faded_set_lets_the_ground_through_but_not_its_own_inside() {
    let front = block(
        1,
        StandInKind::Building,
        [32.0, 28.0, GROUND],
        0.0,
        [8.0, 2.0],
        8.0,
    );
    let behind = block(
        2,
        StandInKind::Bridge,
        [32.0, 36.0, GROUND],
        0.0,
        [8.0, 2.0],
        2.0,
    );
    let camera = from_the_south();
    let Some(mut r) = gpu(OffscreenRenderer::new()) else {
        return;
    };
    let mut scene = scene_with(vec![front.clone()]);
    scene.objects[0].opacity = 0.5;
    let alone = r.render(&scene, &camera, SIZE).unwrap();
    let mut scene = scene_with(vec![behind, front]);
    scene.objects[0].opacity = 0.5;
    let both = r.render(&scene, &camera, SIZE).unwrap();
    let wall = DVec3::new(32.0, 26.0, 14.5);
    let p = pixel(&alone, &camera, wall);
    let solid = lit(look().building, [0.0, -1.0, 0.0]);
    let ground = lit([40.0 / 255.0, 90.0 / 255.0, 40.0 / 255.0], [0.0, 0.0, 1.0]);
    let half = [0, 1, 2].map(|i| f32::midpoint(solid[i], ground[i]));
    assert!(is(p, half), "{p:?} for {half:?}");
    assert_eq!(
        p,
        pixel(&both, &camera, wall),
        "the box behind shows through"
    );
    scene.objects[0].opacity = 0.0;
    let none = r.render(&scene, &camera, SIZE).unwrap();
    assert!(is_ground(pixel(&none, &camera, wall)));
}

#[test]
#[ignore = "needs a Vulkan device"]
fn a_set_is_sent_once_and_only_its_tiles_in_view_are_drawn() {
    let near_by = block(
        1,
        StandInKind::Prop,
        [32.0, 32.0, GROUND],
        0.0,
        [2.0, 2.0],
        2.0,
    );
    let mut scene = scene_with(vec![near_by]);
    // the box of the second set is behind the camera
    let behind = block(
        2,
        StandInKind::Prop,
        [32.0, -40.0, GROUND],
        0.0,
        [2.0, 2.0],
        2.0,
    );
    scene.objects.push(ObjectSet {
        objects: Arc::new(Objects::new(vec![behind], &scene.terrain)),
        opacity: 1.0,
    });
    let camera = from_the_south();
    let Some(mut r) = gpu(OffscreenRenderer::new()) else {
        return;
    };
    r.render(&scene, &camera, SIZE).unwrap();
    assert_eq!(r.boxes_drawn(), 1);
    let uploads = r.uploads();
    let turned = Camera {
        yaw: std::f64::consts::PI,
        ..camera
    };
    r.render(&scene, &turned, SIZE).unwrap();
    assert_eq!(r.boxes_drawn(), 1, "now the other one");
    assert_eq!(r.uploads(), uploads, "turning the camera sends nothing");
    // one set is replaced: the other is kept
    let other = block(
        3,
        StandInKind::Prop,
        [30.0, 30.0, GROUND],
        0.0,
        [2.0, 2.0],
        2.0,
    );
    scene.objects[1].objects = Arc::new(Objects::new(vec![other], &scene.terrain));
    r.render(&scene, &camera, SIZE).unwrap();
    assert_eq!(r.boxes_drawn(), 2);
    assert_eq!(r.uploads(), uploads + 1);
}

#[test]
#[ignore = "needs a Vulkan device"]
fn a_box_far_from_the_corner_of_the_map_does_not_shake() {
    // 8 km out an f32 has steps of 0.5 mm. Seen through a lens that shows 1 cm in 200 pixels, the edge of the box has to
    // stand where the f64 position of the camera puts it
    let hm = Arc::new(naves_core::heightmap::Heightmap {
        size: 1025,
        cell_m: 8.0,
        h: vec![10.0; 1025 * 1025],
    });
    let mut scene = scene_with(vec![block(
        1,
        StandInKind::Building,
        [8000.5, 8000.5, GROUND],
        0.0,
        [1.0, 1.0],
        2.0,
    )]);
    scene.terrain = naves_render::Terrain::new(hm);
    scene.sky = [0.0, 1.0, 1.0];
    let Some(mut r) = gpu(OffscreenRenderer::new()) else {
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
        let found = f64::from(first.expect("the wall is in view"));
        assert!(found > 0.0, "the sky is left of the wall");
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
fn a_box_against_the_sky_is_drawn_with_no_ground_in_view() {
    let tower = block(
        1,
        StandInKind::Building,
        [32.0, 32.0, GROUND],
        0.0,
        [8.0, 2.0],
        60.0,
    );
    let scene = scene_with(vec![tower]);
    let camera = Camera {
        eye: DVec3::new(32.0, 2.0, 30.0),
        pitch: 35.0_f64.to_radians(),
        fov_y: 10.0_f64.to_radians(),
        ..Camera::default()
    };
    assert_eq!(scene.terrain.select(&camera, 1.0), []);
    let Some(mut r) = gpu(OffscreenRenderer::new()) else {
        return;
    };
    let img = r.render(&scene, &camera, SIZE).unwrap();
    let p = pixel(&img, &camera, DVec3::new(32.0, 30.0, 30.0 + 28.0 * 0.7));
    assert!(is(p, lit(look().building, [0.0, -1.0, 0.0])), "{p:?}");
}

/// `scene` on a terrain of `size` vertices a side, `cell` metres apart, with the heights `h`.
fn on_terrain(scene: &mut Scene, size: u32, cell_m: f32, h: impl Fn(u32, u32) -> f32) {
    let heights = (0..size).flat_map(|row| (0..size).map(move |col| (col, row)));
    scene.terrain = naves_render::Terrain::new(Arc::new(naves_core::heightmap::Heightmap {
        size,
        cell_m,
        h: heights.map(|(col, row)| h(col, row)).collect(),
    }));
}

#[test]
#[ignore = "needs a Vulkan device"]
fn the_ground_between_the_corners_of_a_road_part_does_not_hide_it() {
    let road = block(
        1,
        StandInKind::Road,
        [32.0, 32.0, GROUND],
        0.0,
        [5.0, 10.0],
        0.0,
    );
    let mut scene = scene_with(vec![road]);
    scene.look.edge = scene.look.road;
    // a ridge of 40 cm along the middle of the part, which its corners do not reach
    on_terrain(&mut scene, 65, 1.0, |col, row| {
        let on = (28..=36).contains(&col) && (25..=39).contains(&row);
        if on { GROUND + 0.4 } else { GROUND }
    });
    let want = lit(look().road, [0.0, 0.0, 1.0]);
    let Some(mut r) = gpu(OffscreenRenderer::new()) else {
        return;
    };
    let from = |y: f64, z: f64| Camera {
        eye: DVec3::new(32.0, y, z),
        pitch: ((10.0 - z) / (32.0 - y)).atan(),
        ..Camera::default()
    };
    // from above, at half a right angle and flat over the ground
    for camera in [from(31.0, 40.0), from(2.0, 40.0), from(2.0, 13.0)] {
        let img = r.render(&scene, &camera, SIZE).unwrap();
        for y in [23.0, 27.0, 32.0, 37.0] {
            let p = pixel(&img, &camera, DVec3::new(32.0, y, 10.0));
            assert!(is(p, want), "from {} at y {y}: {p:?}", camera.eye);
        }
    }
}

#[test]
#[ignore = "needs a Vulkan device"]
fn a_road_does_not_show_through_a_deck_or_a_ridge_over_it() {
    let road = block(
        1,
        StandInKind::Road,
        [32.0, 32.0, GROUND],
        0.0,
        [20.0, 28.0],
        0.0,
    );
    let deck = block(
        2,
        StandInKind::Bridge,
        [32.0, 20.0, GROUND + 0.6],
        0.0,
        [20.0, 4.0],
        0.1,
    );
    let mut scene = scene_with(vec![road, deck]);
    scene.look.edge = scene.look.road;
    on_terrain(&mut scene, 65, 1.0, |_, row| {
        if (40..=48).contains(&row) {
            GROUND + 1.0
        } else {
            GROUND
        }
    });
    // half a kilometre above, through a lens
    let camera = Camera {
        eye: DVec3::new(32.0, 31.0, 510.0),
        pitch: -89.0_f64.to_radians(),
        fov_y: 8.0_f64.to_radians(),
        ..Camera::default()
    };
    let Some(mut r) = gpu(OffscreenRenderer::new()) else {
        return;
    };
    let img = r.render(&scene, &camera, SIZE).unwrap();
    let over = pixel(&img, &camera, DVec3::new(32.0, 20.0, 10.7));
    assert!(is(over, lit(look().bridge, [0.0, 0.0, 1.0])), "{over:?}");
    let ridge = pixel(&img, &camera, DVec3::new(32.0, 44.0, 11.0));
    assert!(is_ground(ridge), "{ridge:?}");
    let road = pixel(&img, &camera, DVec3::new(32.0, 30.0, 10.0));
    assert!(is(road, lit(look().road, [0.0, 0.0, 1.0])), "{road:?}");
}

#[test]
#[ignore = "needs a Vulkan device"]
fn the_coarse_ground_far_away_does_not_hide_a_road() {
    let road = block(
        1,
        StandInKind::Road,
        [514.0, 514.0, GROUND],
        0.0,
        [60.0, 200.0],
        0.0,
    );
    let mut scene = scene_with(vec![road]);
    // every fourth vertex is 2 m up: that is all there is of the ground where it is drawn with every fourth one
    on_terrain(&mut scene, 257, 4.0, |col, row| {
        if col % 4 == 0 && row % 4 == 0 {
            GROUND + 2.0
        } else {
            GROUND
        }
    });
    let camera = Camera {
        eye: DVec3::new(514.0, 500.0, 2500.0),
        pitch: -89.0_f64.to_radians(),
        ..Camera::default()
    };
    let tiles = scene.terrain.select(&camera, 1.0);
    assert!(tiles.iter().all(|tile| tile.lod == 2), "{tiles:?}");
    let Some(mut r) = gpu(OffscreenRenderer::new()) else {
        return;
    };
    let img = r.render(&scene, &camera, SIZE).unwrap();
    let p = pixel(&img, &camera, DVec3::new(514.0, 514.0, 10.0));
    assert!(is(p, lit(look().road, [0.0, 0.0, 1.0])), "{p:?}");
}

#[test]
#[ignore = "needs a Vulkan device"]
fn the_marker_of_one_set_is_over_the_boxes_of_the_next() {
    let cube = block(
        1,
        StandInKind::Unknown,
        [32.0, 14.0, GROUND],
        0.0,
        [0.5, 0.5],
        1.0,
    );
    let wall = block(
        2,
        StandInKind::Building,
        [32.0, 30.0, GROUND],
        0.0,
        [20.0, 1.0],
        15.0,
    );
    let camera = Camera {
        // low enough that the wall stands right behind the marker
        eye: DVec3::new(32.0, 2.0, 11.5),
        ..Camera::default()
    };
    let Some(mut r) = gpu(OffscreenRenderer::new()) else {
        return;
    };
    let mut scene = scene_with(vec![cube]);
    scene.objects.push(ObjectSet {
        objects: Arc::new(Objects::new(vec![wall], &scene.terrain)),
        opacity: 1.0,
    });
    for opacity in [1.0, 0.5] {
        scene.objects[1].opacity = opacity;
        let img = r.render(&scene, &camera, SIZE).unwrap();
        let red = img.pixels().filter(|p| p.0[..3] == [255, 0, 0]).count();
        assert!(red >= 40, "{red} red pixels");
    }
}

#[test]
#[ignore = "needs a Vulkan device"]
fn a_low_box_on_a_road_is_drawn_over_it() {
    let Some(mut r) = gpu(OffscreenRenderer::new()) else {
        return;
    };
    // level, and rising and falling to the north
    for slope in [0.0_f32, 0.1, -0.1] {
        let mut road = block(
            1,
            StandInKind::Road,
            [32.0, 32.0, GROUND],
            0.0,
            [20.0, 28.0],
            0.0,
        );
        road.lift = [-28.0, -28.0, 28.0, 28.0].map(|y| y * slope);
        let mut plate = block(
            2,
            StandInKind::Prop,
            [32.0, 32.0, GROUND],
            0.0,
            [1.0, 1.0],
            0.05,
        );
        plate.over_ground = Some(OverGround {
            top_m: 0.05,
            slope: [0.0, slope],
        });
        let wall = block(
            3,
            StandInKind::Building,
            [32.0, 40.0, GROUND + 8.0 * slope],
            0.0,
            [4.0, 1.0],
            4.0,
        );
        let mut hidden = plate.clone();
        hidden.key = ObjectKey::Placed(4);
        hidden.matrix[3][1] = 45.0;
        hidden.matrix[3][2] = GROUND + 13.0 * slope;
        let mut scene = scene_with(vec![road, plate, wall, hidden]);
        scene.look.edge = scene.look.prop;
        on_terrain(&mut scene, 65, 1.0, |_, row| {
            let row = f32::from(u16::try_from(row).unwrap());
            GROUND + (row - 32.0) * slope
        });
        let prop = lit(look().prop, [0.0, 0.0, 1.0]);
        let from = |y: f64, z: f64| Camera {
            eye: DVec3::new(32.0, y, z),
            pitch: ((10.0 - z) / (32.0 - y)).atan(),
            fov_y: 20.0_f64.to_radians(),
            ..Camera::default()
        };
        // from above, at half a right angle and flat over the ground
        for camera in [from(31.0, 40.0), from(2.0, 40.0), from(2.0, 16.0)] {
            let img = r.render(&scene, &camera, SIZE).unwrap();
            let p = pixel(&img, &camera, DVec3::new(32.0, 32.0, 10.05));
            assert!(is(p, prop), "slope {slope} from {}: {p:?}", camera.eye);
        }
        // the way to the one behind the wall meets the wall higher up than what is raised shows through
        let camera = from(2.0, 18.0);
        let img = r.render(&scene, &camera, SIZE).unwrap();
        let behind = DVec3::new(32.0, 45.0, 10.05 + 13.0 * f64::from(slope));
        let p = pixel(&img, &camera, behind);
        assert!(
            is(p, lit(look().building, [0.0, -1.0, 0.0])),
            "slope {slope}: {p:?}"
        );
    }
}

/// A box at (32, `y`) that is `wide` metres to each side and stands `low` to `top` metres over the flat ground.
fn over_flat(id: u64, kind: StandInKind, y: f32, wide: f32, (low, top): (f32, f32)) -> Instance {
    let mut b = block(
        id,
        kind,
        [32.0, y, GROUND + low],
        0.0,
        [wide, wide],
        top - low,
    );
    b.over_ground = Some(OverGround {
        top_m: top,
        slope: [0.0; 2],
    });
    b
}

#[test]
#[ignore = "needs a Vulkan device"]
fn what_stands_on_a_low_box_is_drawn_over_it() {
    let Some(mut r) = gpu(OffscreenRenderer::new()) else {
        return;
    };
    let road = block(
        1,
        StandInKind::Road,
        [32.0, 32.0, GROUND],
        0.0,
        [20.0, 28.0],
        0.0,
    );
    let up = [0.0, 0.0, 1.0];
    let south = [0.0, -1.0, 0.0];
    for top in [0.55, 2.15] {
        for on_a_road in [false, true] {
            let mut boxes = vec![
                over_flat(2, StandInKind::Prop, 32.0, 1.0, (0.0, 0.15)),
                over_flat(3, StandInKind::Plant, 32.0, 0.5, (0.15, top)),
            ];
            if on_a_road {
                boxes.push(road.clone());
            }
            let mut scene = scene_with(boxes);
            // plain faces: the lines along the edges are not what this is about
            scene.look.scale = 0.1;
            for height in [30.0, 2.0] {
                let camera = Camera {
                    eye: DVec3::new(32.0, 12.0, 10.0 + height),
                    pitch: -(height / 20.0).atan(),
                    fov_y: 16.0_f64.to_radians(),
                    ..Camera::default()
                };
                let img = r.render(&scene, &camera, SIZE).unwrap();
                let at = |y: f64, z: f64| pixel(&img, &camera, DVec3::new(32.0, y, 10.0 + z));
                let what = format!("top {top}, from {height} m, road: {on_a_road}");
                if height > f64::from(top) + 1.0 {
                    let load = at(32.0, f64::from(top));
                    assert!(is(load, lit(look().plant, up)), "{what}: {load:?}");
                }
                let foot = at(31.5, 0.22);
                assert!(is(foot, lit(look().plant, south)), "{what}: {foot:?}");
                let pallet = at(31.2, 0.15);
                assert!(is(pallet, lit(look().prop, up)), "{what}: {pallet:?}");
                // the same load as it hangs at the pointer: a set of its own, seen through
                let hanging = scene.objects[0].objects.instances();
                let (load, rest): (Vec<_>, Vec<_>) = hanging
                    .iter()
                    .cloned()
                    .partition(|b| b.kind == StandInKind::Plant);
                let mut through = scene_with(rest);
                through.look = scene.look;
                through.objects.push(ObjectSet {
                    objects: Arc::new(Objects::new(load, &through.terrain)),
                    opacity: 0.6,
                });
                let img = r.render(&through, &camera, SIZE).unwrap();
                let foot = pixel(&img, &camera, DVec3::new(32.0, 31.5, 10.22));
                assert!(foot[1] > foot[2], "the plant's green: {what}: {foot:?}");
            }
        }
    }
}

#[test]
#[ignore = "needs a Vulkan device"]
fn the_ground_hides_the_buried_side_of_a_box_and_a_dip_no_box() {
    let Some(mut r) = gpu(OffscreenRenderer::new()) else {
        return;
    };
    let camera = Camera {
        eye: DVec3::new(32.0, 12.0, 13.0),
        pitch: -(3.0_f64 / 20.0).atan(),
        fov_y: 10.0_f64.to_radians(),
        ..Camera::default()
    };
    // 2 m deep in the ground
    for top in [0.3, 5.0] {
        let mut scene = scene_with(vec![over_flat(
            1,
            StandInKind::Prop,
            34.0,
            2.0,
            (-2.0, top),
        )]);
        scene.look.scale = 0.1;
        let img = r.render(&scene, &camera, SIZE).unwrap();
        let buried = pixel(&img, &camera, DVec3::new(32.0, 32.0, 9.8));
        assert!(is_ground(buried), "top {top}: {buried:?}");
        let side = pixel(&img, &camera, DVec3::new(32.0, 32.0, 10.15));
        let want = lit(look().prop, [0.0, -1.0, 0.0]);
        assert!(is(side, want), "top {top}: {side:?}");
    }
    // a road part 12 cm over the ground, and a plank under it
    let mut scene = scene_with(vec![
        over_flat(1, StandInKind::Prop, 32.0, 1.0, (0.0, 0.05)),
        block(
            2,
            StandInKind::Road,
            [32.0, 32.0, GROUND + 0.12],
            0.0,
            [20.0, 28.0],
            0.0,
        ),
    ]);
    scene.look.scale = 0.1;
    let img = r.render(&scene, &camera, SIZE).unwrap();
    let plank = pixel(&img, &camera, DVec3::new(32.0, 32.0, 10.05));
    assert!(is(plank, lit(look().prop, [0.0, 0.0, 1.0])), "{plank:?}");
}
