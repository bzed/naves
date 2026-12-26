// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The pick over the terrain and the objects, and the tiles of the objects. No GPU.

use std::sync::Arc;

use naves_core::heightmap::Heightmap;
use naves_core::objects::ObjectId;
use naves_render::{
    Camera, DVec3, Ground, Hit, Instance, ObjectKey, ObjectSet, Objects, Picked, Ray, StandInKind,
    Terrain, pick, visible_tiles,
};

fn terrain(size: u32, cell_m: f32, f: impl Fn(f32, f32) -> f32) -> Terrain {
    let h = (0..size)
        .flat_map(|row| (0..size).map(move |col| (col, row)))
        .map(|(col, row)| f(coord(col) * cell_m, coord(row) * cell_m))
        .collect();
    Terrain::new(Arc::new(Heightmap { size, cell_m, h }))
}

/// `v` as a coordinate; the test grids are small.
fn coord(v: u32) -> f32 {
    f32::from(u16::try_from(v).unwrap_or(u16::MAX))
}

fn flat() -> Terrain {
    terrain(257, 2.0, |_, _| 10.0)
}

/// A box of `half` metres to the east and north and from 0 to `tall` up, standing at `at`, not turned: model x is
/// east, model y up, model z north.
fn block(id: u64, at: [f32; 3], half: f32, tall: f32) -> Instance {
    Instance {
        key: ObjectKey::Placed(id),
        matrix: [
            [1.0, 0.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
            [0.0, 1.0, 0.0, 0.0],
            [at[0], at[1], at[2], 1.0],
        ],
        bbox_min: [-half, 0.0, -half],
        bbox_max: [half, tall, half],
        kind: StandInKind::Building,
        lift: [0.0; 4],
        model: None,
    }
}

fn ray(from: [f64; 3], to: [f64; 3]) -> Ray {
    let origin = DVec3::from_array(from);
    Ray {
        origin,
        dir: (DVec3::from_array(to) - origin).normalize(),
    }
}

/// `objects` as a set that is not faded.
fn opaque(objects: Objects) -> ObjectSet {
    ObjectSet::new(objects, 1.0)
}

fn picked(ray: &Ray, terrain: &Terrain, instances: Vec<Instance>) -> Option<Picked> {
    pick(ray, terrain, &[opaque(Objects::new(instances, terrain))])
}

fn placed(id: u64) -> Hit {
    Hit::Object(ObjectKey::Placed(id))
}

#[test]
fn a_ray_hits_a_box_before_the_terrain_behind_it() {
    let t = flat();
    let r = ray([100.0, 100.0, 40.0], [130.0, 100.0, 10.0]);
    let got = picked(&r, &t, vec![block(1, [115.0, 100.0, 10.0], 2.0, 30.0)]).unwrap();
    assert_eq!(got.hit, placed(1));
    assert!((got.at.x - 113.0).abs() < 1e-6, "{got:?}");
    assert!((got.t - (got.at - r.origin).length()).abs() < 1e-9);
    let ground = got.ground.expect("the terrain behind the box");
    assert!((ground.x - 130.0).abs() < 1e-6, "{ground:?}");
}

#[test]
fn the_nearest_hit_wins() {
    let t = flat();
    let r = ray([100.0, 100.0, 40.0], [160.0, 100.0, 10.0]);
    // the farther one first in the list, and in another tile
    let got = picked(
        &r,
        &t,
        vec![
            block(2, [145.0, 100.0, 10.0], 2.0, 30.0),
            block(1, [120.0, 100.0, 10.0], 2.0, 30.0),
        ],
    )
    .unwrap();
    assert_eq!(got.hit, placed(1));
    // the terrain before a box wins too
    let down = ray([100.0, 100.0, 40.0], [100.0, 100.0, 10.0]);
    let got = picked(&down, &t, vec![block(1, [100.0, 100.0, -20.0], 2.0, 5.0)]).unwrap();
    assert_eq!(got.hit, Hit::Terrain);
    assert!((got.at.z - 10.0).abs() < 1e-9);
}

#[test]
fn a_ray_over_the_horizon_hits_nothing() {
    let t = flat();
    let r = ray([100.0, 100.0, 40.0], [130.0, 100.0, 50.0]);
    assert_eq!(
        picked(&r, &t, vec![block(1, [115.0, 100.0, 10.0], 2.0, 5.0)]),
        None
    );
}

#[test]
fn a_box_is_hit_also_with_no_terrain_behind_it() {
    let t = flat();
    let r = ray([100.0, 100.0, 40.0], [130.0, 100.0, 50.0]);
    let got = picked(&r, &t, vec![block(1, [115.0, 100.0, 40.0], 2.0, 20.0)]).unwrap();
    assert_eq!((got.hit, got.ground), (placed(1), None));
}

#[test]
fn a_ray_from_inside_a_box_does_not_hit_it() {
    let t = flat();
    let r = ray([100.0, 100.0, 15.0], [130.0, 100.0, 10.0]);
    let house = block(1, [100.0, 100.0, 10.0], 8.0, 12.0);
    let behind = block(2, [120.0, 100.0, 10.0], 1.0, 20.0);
    let got = picked(&r, &t, vec![house, behind]).unwrap();
    assert_eq!(got.hit, placed(2), "{got:?}");
}

#[test]
fn a_box_on_the_ground_wins_over_the_ground() {
    let t = flat();
    let down = ray([100.0, 100.0, 40.0], [101.0, 100.0, 10.0]);
    // flat, and a little under the ground
    let mut road = block(1, [101.0, 100.0, 9.97], 5.0, 0.0);
    road.kind = StandInKind::Road;
    let got = picked(&down, &t, vec![road.clone()]).unwrap();
    assert_eq!(got.hit, placed(1), "{got:?}");
    // what is not a road part and lies well under the ground is not hit (a road part is, by its footprint)
    road.kind = StandInKind::Prop;
    road.matrix[3][2] = 9.0;
    assert_eq!(picked(&down, &t, vec![road]).unwrap().hit, Hit::Terrain);
}

#[test]
fn a_lifted_road_part_is_hit_where_it_follows_the_slope() {
    // a slope that rises 1 m in 4 m to the east, a road part 20 m long along it
    let t = terrain(257, 2.0, |x, _| x / 4.0);
    let mut road = block(1, [200.0, 100.0, 50.0], 3.0, 0.2);
    road.kind = StandInKind::Road;
    road.bbox_min = [-10.0, 0.0, -3.0];
    road.bbox_max = [10.0, 0.2, 3.0];
    // the corners in the order (min x, min z), (max x, min z), (max x, max z), (min x, max z)
    road.lift = [-2.5, 2.5, 2.5, -2.5];
    for x in [191.0_f64, 200.0, 209.0] {
        let z = x / 4.0;
        let down = ray([x, 100.0, 90.0], [x, 100.0, z]);
        let got = picked(&down, &t, vec![road.clone()]).unwrap();
        assert_eq!(got.hit, placed(1), "at {x}: {got:?}");
        assert!((got.at.z - (z + 0.2)).abs() < 1e-4, "at {x}: {got:?}");
    }
    // level, above the low end and below the high one: a box over the lowest and highest corner would be hit
    let over = ray([150.0, 100.0, 50.0], [195.0, 100.0, 50.0]);
    let got = picked(&over, &t, vec![road]).unwrap();
    assert_eq!(got.hit, placed(1));
    assert!(
        got.at.x > 199.0,
        "it is hit where it rises to the ray: {got:?}"
    );
}

#[test]
fn a_turned_and_scaled_box_is_hit_where_it_is() {
    let t = flat();
    // yawed 90 degrees (model z is east) and twice the size: 8 m east-west, 2 m north-south
    let mut b = block(1, [100.0, 100.0, 10.0], 1.0, 5.0);
    b.bbox_min = [-0.5, 0.0, -2.0];
    b.bbox_max = [0.5, 5.0, 2.0];
    b.matrix = [
        [0.0, -2.0, 0.0, 0.0],
        [0.0, 0.0, 2.0, 0.0],
        [2.0, 0.0, 0.0, 0.0],
        [100.0, 100.0, 10.0, 1.0],
    ];
    let at = |x: f64, y: f64| ray([x, y, 60.0], [x, y, 0.0]);
    assert_eq!(
        picked(&at(103.5, 100.0), &t, vec![b.clone()]).unwrap().hit,
        placed(1)
    );
    assert_eq!(
        picked(&at(100.0, 101.5), &t, vec![b]).unwrap().hit,
        Hit::Terrain
    );
}

#[test]
fn boxes_that_cannot_be_used_are_left_out() {
    let t = flat();
    let good = block(1, [100.0, 100.0, 10.0], 2.0, 5.0);
    let mut singular = good.clone();
    singular.matrix[1] = [0.0; 4];
    let mut nan = good.clone();
    nan.matrix[3][0] = f32::NAN;
    let mut unbounded = good.clone();
    unbounded.bbox_max[1] = f32::INFINITY;
    let mut lifted = good.clone();
    lifted.lift[2] = f32::NAN;
    let objects = Objects::new(vec![singular, nan, unbounded, lifted], &t);
    assert_eq!(objects.instances(), []);
    let down = ray([100.0, 100.0, 40.0], [100.0, 100.0, 10.0]);
    assert_eq!(
        pick(&down, &t, &[opaque(objects)]).unwrap().hit,
        Hit::Terrain
    );
    let not_a_ray = Ray {
        origin: DVec3::new(f64::NAN, 0.0, 0.0),
        dir: DVec3::X,
    };
    assert_eq!(
        pick(&not_a_ray, &t, &[opaque(Objects::new(vec![good], &t))]),
        None
    );
}

#[test]
fn a_box_that_reaches_out_of_its_tile_is_found() {
    // tiles of 128 m; a long box in the western tile reaching far into the next ones
    let t = flat();
    let mut long = block(1, [100.0, 100.0, 10.0], 1.0, 5.0);
    long.bbox_min = [-90.0, 0.0, -1.0];
    long.bbox_max = [200.0, 5.0, 1.0];
    let down = ray([290.0, 100.0, 40.0], [290.0, 100.0, 10.0]);
    assert_eq!(picked(&down, &t, vec![long]).unwrap().hit, placed(1));
}

#[test]
fn a_built_object_is_named_by_its_id() {
    let t = flat();
    let id: ObjectId = "road/12:1-5/4".parse().unwrap();
    let mut b = block(0, [100.0, 100.0, 10.0], 2.0, 5.0);
    b.key = ObjectKey::Built(id.clone());
    let down = ray([100.0, 100.0, 40.0], [100.0, 100.0, 10.0]);
    let got = picked(&down, &t, vec![b]).unwrap();
    assert_eq!(got.hit, Hit::Object(ObjectKey::Built(id)));
}

#[test]
fn culling_drops_tiles_outside_the_frustum() {
    let t = flat();
    let objects = Objects::new(
        vec![
            block(1, [100.0, 400.0, 10.0], 2.0, 5.0),
            block(2, [101.0, 401.0, 10.0], 2.0, 5.0),
            block(3, [100.0, 20.0, 10.0], 2.0, 5.0),
        ],
        &t,
    );
    assert_eq!(objects.tiles().len(), 2);
    // standing between the two groups, looking north
    let camera = Camera {
        eye: DVec3::new(100.0, 200.0, 20.0),
        ..Camera::default()
    };
    let seen: Vec<&ObjectKey> = visible_tiles(&camera, 1.5, objects.tiles())
        .into_iter()
        .flat_map(|i| &objects.instances()[objects.tiles()[i].range.clone()])
        .map(|instance| &instance.key)
        .collect();
    assert_eq!(seen, [&ObjectKey::Placed(1), &ObjectKey::Placed(2)]);
}

#[test]
fn many_boxes_are_all_in_the_index_and_picked() {
    let t = terrain(2049, 4.0, |_, _| 0.0);
    let boxes: Vec<Instance> = (0..100_000_u32)
        .map(|i| {
            let (col, row) = (coord(i % 400), coord(i / 400));
            block(
                u64::from(i),
                [col * 20.0 + 10.0, row * 30.0 + 10.0, 0.0],
                3.0,
                8.0,
            )
        })
        .collect();
    let objects = Objects::new(boxes, &t);
    assert_eq!(objects.instances().len(), 100_000);
    let total: usize = objects.tiles().iter().map(|tile| tile.range.len()).sum();
    assert_eq!(total, 100_000);
    // grazing the whole map, over the roofs until the box at the end
    let r = ray([0.0, 10.0, 30.0], [7990.0, 10.0, 7.0]);
    let got = pick(&r, &t, &[opaque(objects)]).unwrap();
    assert!(matches!(got.hit, Hit::Object(_)), "{got:?}");
}

/// Flat at 10 m with a bump of 1 m at (200, 100), and a road part 20 m long over it whose corners are on the flat.
fn bump_and_road() -> (Terrain, Instance) {
    let t = terrain(257, 2.0, |x, y| {
        10.0 + (1.0 - (x - 200.0).abs().max((y - 100.0).abs()) / 8.0).max(0.0)
    });
    let mut road = block(1, [200.0, 100.0, 10.0], 3.0, 0.05);
    road.bbox_min = [-10.0, 0.0, -3.0];
    road.bbox_max = [10.0, 0.05, 3.0];
    road.kind = StandInKind::Road;
    (t, road)
}

#[test]
fn a_road_part_under_a_bump_of_the_ground_is_still_picked() {
    let (t, road) = bump_and_road();
    // straight down on the top of the bump, and grazing onto its side
    for r in [
        ray([200.0, 100.0, 60.0], [200.0, 100.0, 11.0]),
        ray([150.0, 100.0, 13.0], [197.0, 100.0, 10.625]),
    ] {
        let got = picked(&r, &t, vec![road.clone()]).unwrap();
        assert_eq!(got.hit, placed(1), "{got:?}");
        let ground = got.ground.unwrap();
        assert_eq!(got.at, ground, "the point is the one of the ground");
        assert!(got.at.z > 10.05, "above the box: {got:?}");
    }
    // beside the road the ground is the ground
    let beside = ray([200.0, 104.0, 60.0], [200.0, 104.0, 10.5]);
    assert_eq!(
        picked(&beside, &t, vec![road.clone()]).unwrap().hit,
        Hit::Terrain
    );
    // what is not a road part does not reach up through the ground
    let mut house = road.clone();
    house.kind = StandInKind::Building;
    let down = ray([200.0, 100.0, 60.0], [200.0, 100.0, 11.0]);
    assert_eq!(picked(&down, &t, vec![house]).unwrap().hit, Hit::Terrain);
    // and a box in front still wins
    let over = block(2, [200.0, 100.0, 20.0], 2.0, 2.0);
    assert_eq!(picked(&down, &t, vec![road, over]).unwrap().hit, placed(2));
}

#[test]
fn an_object_outside_the_map_is_in_the_nearest_tile_and_picked() {
    let t = flat();
    let objects = Objects::new(
        vec![
            block(1, [-40.0, 100.0, 10.0], 2.0, 5.0),
            block(2, [600.0, 600.0, 10.0], 2.0, 5.0),
        ],
        &t,
    );
    assert_eq!(objects.instances().len(), 2);
    let sets = [opaque(objects)];
    for (id, x, y) in [(1, -40.0, 100.0), (2, 600.0, 600.0)] {
        let down = ray([x, y, 40.0], [x, y, 0.0]);
        let got = pick(&down, &t, &sets).unwrap();
        assert_eq!((got.hit, got.ground), (placed(id), None));
    }
}

#[test]
fn a_tile_is_seen_when_only_the_reach_of_an_instance_is_in_view() {
    let t = flat();
    let mut long = block(1, [20.0, 20.0, 10.0], 1.0, 5.0);
    long.bbox_min = [-1.0, 0.0, -1.0];
    // its middle is in the south-western tile (below 128 m), its end far to the east
    long.bbox_max = [200.0, 5.0, 1.0];
    let objects = Objects::new(vec![long], &t);
    // standing south of the end, looking north: the tile's own square is behind and to the left
    let camera = Camera {
        eye: DVec3::new(200.0, -10.0, 12.0),
        fov_y: 30.0_f64.to_radians(),
        ..Camera::default()
    };
    assert_eq!(visible_tiles(&camera, 1.0, objects.tiles()), [0]);
}

#[test]
fn the_nearest_of_several_sets_is_picked() {
    let t = flat();
    let low = Objects::new(vec![block(1, [100.0, 100.0, 10.0], 2.0, 2.0)], &t);
    let tall = Objects::new(vec![block(2, [100.0, 100.0, 10.0], 2.0, 5.0)], &t);
    let down = ray([100.0, 100.0, 40.0], [100.0, 100.0, 10.0]);
    let (low, tall) = (opaque(low), opaque(tall));
    for sets in [[low.clone(), tall.clone()], [tall, low]] {
        assert_eq!(pick(&down, &t, &sets).unwrap().hit, placed(2));
    }
    // a road part under the ground point is found in a later set too
    let (bump, road) = bump_and_road();
    let road = opaque(Objects::new(vec![road], &bump));
    let over = ray([200.0, 100.0, 40.0], [200.0, 100.0, 10.0]);
    let alone = pick(&over, &bump, std::slice::from_ref(&road)).unwrap().hit;
    assert_eq!(
        pick(&over, &bump, &[opaque(Objects::default()), road])
            .unwrap()
            .hit,
        alone
    );
    assert_ne!(alone, Hit::Terrain);
}

#[test]
fn a_road_part_is_picked_where_it_is_drawn_over_the_ground() {
    let (t, road) = bump_and_road();
    // the side of the bump is 40 cm high here, and beside the part: the ray meets the ground before the part, which is
    // drawn over it
    let r = ray([180.0, 87.0, 12.4], [195.0, 97.8, 10.05]);
    let ground = t.pick(&r).unwrap();
    assert!(
        ground.y < 97.0,
        "the ground is met beside the part: {ground}"
    );
    let got = picked(&r, &t, vec![road.clone()]).unwrap();
    assert_eq!(got.hit, placed(1), "{got:?}");
    assert_eq!(got.at, ground, "and the point is the one of the ground");
    // not where the ground is higher than that
    let mut deep = road;
    deep.matrix[3][2] = 9.0;
    assert_eq!(picked(&r, &t, vec![deep]).unwrap().hit, Hit::Terrain);
}

#[test]
fn of_road_parts_over_each_other_the_last_is_picked() {
    // they lie on the ground in the game, whatever their boxes say: the one drawn last is seen
    let part = |id: u64, x: f32, z: f32, half: f32| {
        let mut part = block(id, [x, 100.0, z], half, 0.0);
        part.kind = StandInKind::Road;
        part
    };
    // the ground at 10 m: over the parts, so that they are found by the ground point, between them and under them
    let t = flat();
    let down = ray([125.0, 100.0, 40.0], [125.0, 100.0, 10.0]);
    for z in [8.9, 9.95, 10.1] {
        let low = part(1, 124.0, z, 5.0);
        let high = part(2, 120.0, z + 0.1, 12.0);
        for (parts, last) in [
            ([low.clone(), high.clone()], 2),
            ([high.clone(), low.clone()], 1),
        ] {
            let got = picked(&down, &t, parts.to_vec()).unwrap();
            assert_eq!(got.hit, placed(last), "{z}");
            // also of two sets
            let sets = parts.map(|part| opaque(Objects::new(vec![part], &t)));
            let got = pick(&down, &t, &sets).unwrap();
            assert_eq!(got.hit, placed(last), "{z}");
        }
        // with its middle in the next tile (a tile is 128 m) it is drawn after those of this one
        let next = part(3, 135.0, z - 0.1, 12.0);
        let got = picked(&down, &t, vec![next, low.clone()]).unwrap();
        assert_eq!(got.hit, placed(3), "{z}");
    }
    // one that is drawn comes before one that the ground covers
    let seen = part(4, 124.0, 9.9, 5.0);
    let covered = part(5, 124.0, 8.0, 5.0);
    let got = picked(&down, &t, vec![seen, covered]).unwrap();
    assert_eq!(got.hit, placed(4));
}

#[test]
fn a_road_part_does_not_cover_what_is_behind_it_and_not_under_it() {
    // the part spans a hollow 0.8 m deep: in the game it lies in there, and the thing behind it is seen over it
    let t = terrain(257, 2.0, |x, _| {
        if (190.0..=210.0).contains(&x) {
            9.2
        } else {
            10.0
        }
    });
    let mut road = block(1, [200.0, 200.0, 10.0], 12.0, 0.0);
    road.kind = StandInKind::Road;
    let crate_ = over_flat(2, 206.0, 0.5, (-0.8, -0.2));
    let r = ray([170.0, 200.0, 16.0], [205.5, 200.0, 9.6]);
    let on_the_road = (r.origin.z - 10.0) / -r.dir.z;
    let got = picked(&r, &t, vec![road.clone(), crate_]).unwrap();
    assert_eq!(got.hit, placed(2));
    assert!(got.t > on_the_road, "behind the box of the part: {got:?}");
    // beside it the part is picked, at its box
    let r = ray([170.0, 203.0, 16.0], [205.5, 203.0, 9.6]);
    let got = picked(&r, &t, vec![road]).unwrap();
    assert!((got.at.z - 10.0).abs() < 1e-6, "{got:?}");
    assert_eq!((got.hit, got.kind), (placed(1), Some(StandInKind::Road)));
}

#[test]
fn a_road_part_is_picked_against_the_sky() {
    let t = flat();
    let mut road = block(1, [510.0, 100.0, 10.0], 12.0, 0.0);
    road.kind = StandInKind::Road;
    // the end of the part reaches out of the map, which ends at 512 m
    let down = ray([500.0, 100.0, 40.0], [520.0, 100.0, 10.0]);
    let got = picked(&down, &t, vec![road.clone()]).unwrap();
    assert_eq!((got.hit, got.ground), (placed(1), None));
    // and what stands behind it is seen
    let post = block(2, [518.0, 100.0, 0.0], 0.5, 9.9);
    let through = ray([500.0, 100.0, 40.0], [518.0, 100.0, 9.9]);
    let got = picked(&through, &t, vec![post, road]).unwrap();
    assert_eq!((got.hit, got.ground), (placed(2), None));
}

#[test]
fn the_instances_of_an_object_are_found_by_its_key() {
    let t = flat();
    let at = |id, x| block(id, [x, 100.0, 10.0], 2.0, 5.0);
    // two instances of one object, in different tiles
    let objects = Objects::new(
        vec![at(5, 400.0), at(9, 20.0), at(5, 30.0), at(1, 200.0)],
        &t,
    );
    let of = |id| -> Vec<f32> {
        objects
            .find(&ObjectKey::Placed(id))
            .map(|i| objects.instances()[i].matrix[3][0])
            .collect()
    };
    assert_eq!(of(5), [30.0, 400.0]);
    assert_eq!(of(9), [20.0]);
    assert_eq!(of(2), [0.0; 0]);
}

#[test]
fn a_pick_says_the_kind_of_the_box_and_whether_the_face_looks_up() {
    let t = flat();
    let house = || block(1, [100.0, 100.0, 10.0], 5.0, 8.0);
    let face = |from: [f64; 3], to: [f64; 3], instance: Instance| {
        let found = picked(&ray(from, to), &t, vec![instance]).unwrap();
        (found.kind, found.up)
    };
    let building = Some(StandInKind::Building);
    let top = face([100.0, 90.0, 40.0], [100.0, 100.0, 18.0], house());
    assert_eq!(top, (building, true));
    let side = face([100.0, 60.0, 16.0], [100.0, 100.0, 14.0], house());
    assert_eq!(side, (building, false));
    // mirrored: what is the top on the map stays the top
    let mut mirrored = house();
    mirrored.matrix[0][0] = -1.0;
    let top = face([100.0, 90.0, 40.0], [100.0, 100.0, 18.0], mirrored);
    assert_eq!(top, (building, true));
    // on its side (model x up): the face that was a side is the top now
    let mut lying = house();
    lying.matrix[0] = [0.0, 0.0, 1.0, 0.0];
    lying.matrix[1] = [-1.0, 0.0, 0.0, 0.0];
    let top = face([96.0, 90.0, 40.0], [96.0, 100.0, 15.0], lying);
    assert_eq!(top, (building, true));
    // the ground, and a road part by its footprint
    let ground = picked(&ray([50.0, 50.0, 40.0], [60.0, 60.0, 10.0]), &t, vec![]).unwrap();
    assert_eq!((ground.kind, ground.up), (None, false));
    let mut road = block(2, [100.0, 100.0, 9.0], 5.0, 0.0);
    road.kind = StandInKind::Road;
    let down = ray([100.0, 90.0, 40.0], [100.0, 100.0, 10.0]);
    let found = picked(&down, &t, vec![road]).unwrap();
    assert_eq!(found.hit, placed(2));
    assert_eq!(found.kind, Some(StandInKind::Road));
}

/// A road part of 40 m to each side and a box of 1 m by 1 m by 5 cm on it, at (200, 200) on the ground `t` that rises
/// `slope` metres per metre to the east.
fn road_and_low_box(t: &Terrain, slope: f32) -> Vec<Instance> {
    let z = |x: f32| DVec3::splat(t.height(f64::from(x), 200.0)).as_vec3().x;
    let mut road = block(1, [200.0, 200.0, z(200.0)], 40.0, 0.0);
    road.kind = StandInKind::Road;
    road.lift = [-40.0, 40.0, 40.0, -40.0].map(|x| x * slope);
    let mut plate = block(2, [200.0, 200.0, z(200.0)], 0.5, 0.05);
    plate.kind = StandInKind::Prop;
    vec![road, plate]
}

#[test]
fn a_low_box_on_a_road_is_picked() {
    for slope in [0.0, 0.1, -0.1] {
        let t = terrain(257, 2.0, |x, _| 100.0 + x * slope);
        let ground = |x: f64| t.height(x, 200.0);
        let parts = road_and_low_box(&t, slope);
        let on = [200.0, 200.0, ground(200.0) + 0.05];
        // from above, at half a right angle, and flat over the ground from both sides
        for (from, up) in [(199.0, 30.0), (170.0, 30.0), (150.0, 4.0), (250.0, 4.0)] {
            let r = ray([from, 200.0, ground(from) + up], on);
            let got = picked(&r, &t, parts.clone()).unwrap();
            assert_eq!(got.hit, placed(2), "slope {slope} from {from}: {got:?}");
            assert_eq!(got.kind, Some(StandInKind::Prop));
            // beside it the road is the road
            let beside = [on[0], 203.0, on[2] - 0.05];
            let r = ray([from, 200.0, ground(from) + up], beside);
            assert_eq!(picked(&r, &t, parts.clone()).unwrap().hit, placed(1));
        }
    }
}

#[test]
fn a_low_box_behind_a_building_is_not_picked() {
    let t = flat();
    let mut boxes = road_and_low_box(&t, 0.0);
    boxes.push(block(3, [190.0, 200.0, 10.0], 3.0, 5.0));
    let r = ray([150.0, 200.0, 14.0], [200.0, 200.0, 10.05]);
    assert_eq!(picked(&r, &t, boxes).unwrap().hit, placed(3));
}

#[test]
fn a_box_just_under_the_ground_is_not_picked_through_it() {
    let t = flat();
    let sunk = over_flat(1, 200.0, 0.5, (-0.1, -0.02));
    assert_eq!(
        seen_from_the_west(&t, &[sunk], [200.0, 200.0, 9.98]),
        [(); 3].map(|()| Some(Hit::Terrain))
    );
}

/// A box of `half` metres to each side at (`x`, 200), from `low` to `top` metres over the flat ground at 10 m.
fn over_flat(id: u64, x: f32, half: f32, (low, top): (f32, f32)) -> Instance {
    let mut b = block(id, [x, 200.0, 10.0 + low], half, top - low);
    b.kind = StandInKind::Prop;
    b
}

/// What is picked at the point `at`, seen from the west: steep, at half a right angle and flat over the ground.
fn seen_from_the_west(t: &Terrain, boxes: &[Instance], at: [f64; 3]) -> [Option<Hit>; 3] {
    [(1.0, 30.0), (30.0, 30.0), (30.0, 3.0)].map(|(back, up)| {
        let r = ray([at[0] - back, at[1], at[2] + up], at);
        picked(&r, t, boxes.to_vec()).map(|p| p.hit)
    })
}

/// The placed model `id` from all three.
fn hits(id: u64) -> [Option<Hit>; 3] {
    [id; 3].map(|id| Some(placed(id)))
}

#[test]
fn what_stands_on_a_low_box_is_picked() {
    let t = flat();
    let road = road_and_low_box(&t, 0.0).remove(0);
    let pallet = over_flat(2, 200.0, 0.6, (0.0, 0.15));
    // a crate, one more pallet as it hangs at the pointer, and a cupboard
    for top in [0.55, 0.3, 2.15] {
        let load = over_flat(3, 200.2, 0.3, (0.15, top));
        // a wall right behind the pallet, on the ground
        let wall = over_flat(4, 201.7, 1.0, (0.0, 3.0));
        for boxes in [
            vec![pallet.clone(), load.clone(), wall.clone()],
            vec![road.clone(), pallet.clone(), load.clone(), wall.clone()],
        ] {
            let at = |x: f64, z: f64| seen_from_the_west(&t, &boxes, [x, 200.0, 10.0 + z]);
            assert_eq!(at(200.0, f64::from(top)), hits(3), "on {top}");
            // its lower part, 3 cm over the pallet, and the pallet before it
            assert_eq!(at(199.9, 0.18)[1..], hits(3)[1..], "of {top}");
            assert_eq!(at(199.5, 0.15), hits(2), "before {top}");
            // the pallet does not cover the foot of the wall beside it, nor the wall the pallet
            let beside = |x: f64, z: f64| seen_from_the_west(&t, &boxes, [x, 200.5, 10.0 + z]);
            assert_eq!(beside(200.7, 0.27)[1..], hits(4)[1..]);
            assert_eq!(beside(200.58, 0.15), hits(2));
        }
    }
}

#[test]
fn a_low_box_on_the_ground_under_a_road_part_is_picked() {
    // the part spans a dip: it lies 15 cm over the ground, and higher than the box
    let t = flat();
    let mut road = road_and_low_box(&t, 0.0).remove(0);
    road.matrix[3][2] = 10.12;
    let boxes = [road, over_flat(2, 200.0, 0.5, (0.0, 0.05))];
    let got = seen_from_the_west(&t, &boxes, [200.0, 200.0, 10.05]);
    assert_eq!(got, hits(2));
    // and one on level ground under a road part that falls by 1 % away from the eye
    let mut boxes = road_and_low_box(&t, 0.0);
    boxes[0].lift = [-1.0, 1.0, 1.0, -1.0].map(|side: f32| side * -0.4);
    let got = seen_from_the_west(&t, &boxes, [200.0, 200.0, 10.05]);
    assert_eq!(got, hits(2));
}

#[test]
fn the_buried_side_of_a_box_is_not_picked_through_the_ground() {
    let t = flat();
    // a slab and a house, both 2 m deep in the ground
    for top in [0.3, 6.0] {
        let boxes = [over_flat(1, 200.0, 2.0, (-2.0, top))];
        for (z, want) in [(-0.1, Hit::Terrain), (-0.3, Hit::Terrain), (0.1, placed(1))] {
            let got = seen_from_the_west(&t, &boxes, [198.0, 200.0, 10.0 + z]);
            assert_eq!(
                got[1..],
                [Some(want.clone()), Some(want)],
                "{top}: {z} m up the side"
            );
        }
    }
}

/// What is picked of `boxes`, whichever is first in the list, at `at` seen from `eye`.
fn in_any_order(t: &Terrain, boxes: &[Instance], eye: [f64; 3], at: [f64; 3]) -> [Option<Hit>; 2] {
    let r = ray(eye, at);
    let backwards = boxes.iter().rev().cloned().collect();
    [boxes.to_vec(), backwards].map(|boxes| picked(&r, t, boxes).map(|p| p.hit))
}

#[test]
fn at_walking_height_the_foot_of_a_thing_is_picked_before_what_is_behind_it() {
    let t = flat();
    let pallet = over_flat(2, 200.0, 0.6, (0.0, 0.15));
    let crate_on_it = over_flat(3, 200.2, 0.3, (0.15, 0.55));
    let on_the_ground = over_flat(4, 200.2, 0.3, (0.0, 0.6));
    let wall = over_flat(5, 202.0, 1.0, (0.0, 3.0));
    for up in [1.5, 1.6, 1.8] {
        let eye = [192.0, 200.0, 10.0 + up];
        // the crate on the pallet, from 1 cm over it, and the pallet before and under it
        let boxes = [pallet.clone(), crate_on_it.clone(), wall.clone()];
        let at = |x: f64, z: f64| in_any_order(&t, &boxes, eye, [x, 200.0, 10.0 + z]);
        for z in [0.16, 0.3, 0.45] {
            assert_eq!(at(199.9, z), [3; 2].map(|id| Some(placed(id))), "{up}, {z}");
        }
        assert_eq!(at(199.7, 0.15), [2; 2].map(|id| Some(placed(id))), "{up}");
        assert_eq!(at(199.4, 0.1), [2; 2].map(|id| Some(placed(id))), "{up}");
        // the crate before the wall
        let boxes = [on_the_ground.clone(), wall.clone()];
        let at = |x: f64, y: f64, z: f64| in_any_order(&t, &boxes, eye, [x, y, 10.0 + z]);
        for z in [0.02, 0.2, 0.4] {
            let foot = at(199.9, 200.0, z);
            assert_eq!(foot, [4; 2].map(|id| Some(placed(id))), "{up}, {z}");
            let beside = at(201.0, 200.8, z);
            assert_eq!(beside, [5; 2].map(|id| Some(placed(id))), "{up}, {z}");
        }
    }
}

#[test]
fn a_crate_before_a_house_on_higher_ground_is_picked() {
    // 0.2 m higher from the front of the house on
    let t = terrain(1025, 0.5, |x, _| if x > 201.0 { 10.2 } else { 10.0 });
    let mut house = block(1, [205.0, 200.0, 10.2], 4.0, 6.0);
    house.bbox_min[1] = -1.0;
    let crate_ = block(2, [199.7, 200.0, 10.0], 0.3, 0.4);
    let boxes = [house, crate_];
    let eye = [170.0, 200.0, 13.0];
    for z in [0.05, 0.2, 0.35] {
        let got = in_any_order(&t, &boxes, eye, [199.4, 200.0, 10.0 + z]);
        assert_eq!(got, [2; 2].map(|id| Some(placed(id))), "{z}");
    }
}

#[test]
fn what_stands_on_a_deck_over_a_bank_is_picked() {
    // a bank of 30 % under the middle of the deck, and level ground at both ends
    let t = terrain(1025, 0.5, |x, _| 10.6 + 0.3 * (x - 200.0).clamp(-2.0, 2.0));
    let mut deck = block(1, [200.0, 200.0, 13.6], 10.0, 0.0);
    deck.bbox_min[1] = -0.5;
    deck.kind = StandInKind::Bridge;
    let car = block(2, [207.0, 200.0, 13.6], 1.0, 1.5);
    let plank = block(3, [207.0, 203.0, 13.6], 0.5, 0.05);
    let boxes = [deck, car, plank];
    for eye in [[180.0, 200.0, 20.0], [180.0, 200.0, 15.4]] {
        let at = |at: [f64; 3]| in_any_order(&t, &boxes, eye, at);
        for z in [0.02, 0.3, 1.4] {
            let car = at([206.0, 200.0, 13.6 + z]);
            assert_eq!(car, [2; 2].map(|id| Some(placed(id))), "{z}");
        }
        let plank = at([207.0, 203.0, 13.65]);
        assert_eq!(plank, [3; 2].map(|id| Some(placed(id))));
        let deck = at([203.0, 200.0, 13.6]);
        assert_eq!(deck, [1; 2].map(|id| Some(placed(id))));
    }
}

#[test]
fn ground_that_is_higher_than_the_foot_of_a_house_hides_it() {
    // the house stands in a hollow 30 cm deep
    let t = terrain(1025, 0.5, |x, _| if x < 199.0 { 10.3 } else { 10.0 });
    let house = block(1, [204.0, 200.0, 10.0], 4.0, 6.0);
    let at = |z: f64| {
        let r = ray([170.0, 200.0, 12.3], [200.0, 200.0, 10.0 + z]);
        picked(&r, &t, vec![house.clone()]).unwrap().hit
    };
    assert_eq!(at(0.05), Hit::Terrain);
    assert_eq!(at(0.15), Hit::Terrain);
    assert_eq!(at(0.4), placed(1));
}

#[test]
fn of_boxes_with_one_front_the_one_drawn_last_is_picked() {
    // tiles of 128 m: two of the boxes have the middle in the first one and one in the second. All have their south side
    // and their west side in the same planes
    let t = flat();
    let of = |id: u64, long: f32| {
        let mut b = block(id, [120.0, 100.0, 10.0], 1.0, 4.0);
        b.bbox_max[0] = long;
        b
    };
    let (short, other, long) = (of(1, 2.0), of(2, 3.0), of(3, 40.0));
    // reaches far to the west, so that the way enters the second tile first
    let mut far = of(4, 30.0);
    far.bbox_min[0] = -60.0;
    far.matrix[3][0] = 160.0;
    far.matrix[3][1] = 120.0;
    let south = ray([120.0, 60.0, 30.0], [120.0, 99.0, 12.0]);
    let west = ray([60.0, 100.0, 30.0], [119.0, 100.0, 12.0]);
    for r in [south, west] {
        let hit = |boxes: &[&Instance]| {
            let boxes = boxes.iter().map(|&b| b.clone()).collect();
            picked(&r, &t, boxes).unwrap().hit
        };
        assert_eq!(hit(&[&short, &other]), placed(2));
        assert_eq!(hit(&[&other, &short]), placed(1));
        // the later tile is drawn later, wherever its boxes are in the list
        assert_eq!(hit(&[&long, &far, &short, &other]), placed(3));
        assert_eq!(hit(&[&short, &far, &long]), placed(3));
        // of several sets the last one, and the faded ones after the others
        let set =
            |b: &Instance, opacity| ObjectSet::new(Objects::new(vec![b.clone()], &t), opacity);
        for (first, second, last) in [(1.0, 1.0, 2), (0.5, 0.5, 2), (1.0, 0.5, 2), (0.5, 1.0, 1)] {
            for boxes in [[&short, &other], [&other, &short]] {
                let sets = [set(boxes[0], first), set(boxes[1], second)];
                let want = &boxes[last - 1].key;
                let got = pick(&r, &t, &sets).unwrap().hit;
                assert_eq!(got, Hit::Object(want.clone()), "{first}, {second}");
            }
        }
        // what is nearer is picked whatever is drawn last
        let mut nearer = of(5, 2.0);
        nearer.bbox_min = [-1.01, 0.0, -1.01];
        assert_eq!(hit(&[&nearer, &short]), placed(5));
        let sets = [set(&nearer, 1.0), set(&short, 0.5)];
        assert_eq!(pick(&r, &t, &sets).unwrap().hit, placed(5));
    }
}

#[test]
fn what_is_gone_is_not_picked() {
    let t = flat();
    let of = |instances: Vec<Instance>, gone: &[u64]| {
        let mut set = opaque(Objects::new(instances, &t));
        set.gone = std::sync::Arc::new(gone.iter().map(|&id| ObjectKey::Placed(id)).collect());
        [set]
    };
    let down = ray([100.0, 100.0, 40.0], [100.0, 100.0, 10.0]);
    let house = block(1, [100.0, 100.0, 10.0], 2.0, 5.0);
    let chest = block(2, [100.0, 100.0, 10.0], 1.0, 1.0);
    let hit = |sets: &[ObjectSet]| pick(&down, &t, sets).unwrap().hit;
    let both = vec![house, chest];
    assert_eq!(hit(&of(both.clone(), &[])), placed(1));
    // what is in it or behind it is picked instead
    assert_eq!(hit(&of(both.clone(), &[1])), placed(2));
    assert_eq!(hit(&of(both, &[1, 2])), Hit::Terrain);
    // a road part, where it is drawn and under the ground
    for z in [10.0, 8.0] {
        let [lower, upper] = [3, 4].map(|id| {
            let mut road = block(id, [100.0, 100.0, z], 5.0, 0.0);
            road.kind = StandInKind::Road;
            road
        });
        let roads = vec![lower, upper];
        assert_eq!(hit(&of(roads.clone(), &[])), placed(4), "{z}");
        assert_eq!(hit(&of(roads.clone(), &[4])), placed(3), "{z}");
        assert_eq!(hit(&of(roads, &[3, 4])), Hit::Terrain, "{z}");
    }
}

#[test]
fn a_set_that_is_not_drawn_is_not_picked() {
    let t = flat();
    let down = ray([100.0, 100.0, 40.0], [100.0, 100.0, 10.0]);
    let house = block(1, [100.0, 100.0, 10.0], 2.0, 5.0);
    // a road part that the ray meets before the ground, and one that is under it
    let [over, under] = [10.1, 8.0].map(|z| {
        let mut road = block(2, [100.0, 100.0, z], 5.0, 0.0);
        road.kind = StandInKind::Road;
        road
    });
    for instance in [house, over, under] {
        let key = Hit::Object(instance.key.clone());
        let objects = std::sync::Arc::new(Objects::new(vec![instance], &t));
        for (opacity, want) in [
            (1.0, &key),
            (0.01, &key),
            (0.0, &Hit::Terrain),
            (-1.0, &Hit::Terrain),
            (f32::NAN, &Hit::Terrain),
        ] {
            let sets = [ObjectSet::new(objects.clone(), opacity)];
            let hit = pick(&down, &t, &sets).unwrap().hit;
            assert_eq!(&hit, want, "{key:?} at {opacity}");
        }
    }
}
