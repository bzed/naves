// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Outline, foundation and entrances of building models, on synthetic models made of boxes.

#![expect(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "helpers of the tests"
)]

use std::time::Instant;

use dayzmake_core::index::files::{
    FileEntry, FileIndexOptions, ReadEntriesOptions, files, read_entries,
};
use dayzmake_core::warning::Warnings;
use naves_core::buildings::{Entrance, EntranceKind, Shape};
use naves_export::building_catalog::shape::{Mesh, Meshes, Selection, meshes, shape_of};
use naves_export::tools::Tools;
use naves_formats::odol::synthetic::{SyntheticMesh, SyntheticSelection, model_bytes_with_meshes};

/// A box from the lower to the upper corner (x, y, z).
#[derive(Clone, Copy)]
struct Block([f32; 3], [f32; 3]);

const FACES: [[u16; 4]; 6] = [
    [0, 1, 3, 2],
    [4, 6, 7, 5],
    [0, 4, 5, 1],
    [2, 3, 7, 6],
    [0, 2, 6, 4],
    [1, 5, 7, 3],
];

/// Adds `block` as eight vertices and six faces; gives the vertices and the faces it added.
fn add_block(mesh: &mut SyntheticMesh, block: Block) -> (Vec<u16>, Vec<u16>) {
    let first = u16::try_from(mesh.vertices.len()).unwrap();
    let first_face = u16::try_from(mesh.faces.len()).unwrap();
    for corner in 0..8_usize {
        mesh.vertices.push(std::array::from_fn(|axis| {
            if corner & (1 << axis) == 0 {
                block.0[axis]
            } else {
                block.1[axis]
            }
        }));
    }
    mesh.faces
        .extend(FACES.map(|face| face.map(|v| v + first).to_vec()));
    (
        (first..first + 8).collect(),
        (first_face..first_face + 6).collect(),
    )
}

/// The collision mesh of `walls` and the named `doors`: every box is a component, a door also has a selection.
fn collision(walls: &[Block], doors: &[(&str, Block)]) -> SyntheticMesh {
    let mut mesh = SyntheticMesh::default();
    let named = walls.iter().map(|b| (None, *b));
    let named = named.chain(doors.iter().map(|(n, b)| (Some(*n), *b)));
    for (i, (door, block)) in named.enumerate() {
        let (vertices, faces) = add_block(&mut mesh, block);
        mesh.selections.push(SyntheticSelection {
            name: format!("Component{:02}", i + 1),
            faces,
            vertices: Vec::new(),
        });
        if let Some(name) = door {
            mesh.selections.push(SyntheticSelection {
                name: name.to_string(),
                faces: Vec::new(),
                vertices,
            });
        }
    }
    mesh
}

/// Level floors: (x from, z from, x to, z to, height).
fn roadway(floors: &[[f32; 5]]) -> Option<SyntheticMesh> {
    let mut mesh = SyntheticMesh::default();
    for [x0, z0, x1, z1, y] in floors {
        let first = u16::try_from(mesh.vertices.len()).unwrap();
        mesh.vertices.extend([
            [*x0, *y, *z0],
            [*x0, *y, *z1],
            [*x1, *y, *z1],
            [*x1, *y, *z0],
        ]);
        mesh.faces.push((first..first + 4).collect());
    }
    (!floors.is_empty()).then_some(mesh)
}

/// The meshes of a model of boxes, read from the bytes of a model file.
fn house(walls: &[Block], doors: &[(&str, Block)], floors: &[[f32; 5]]) -> Meshes {
    let bytes = model_bytes_with_meshes(
        Some(&collision(walls, doors)),
        roadway(floors).as_ref(),
        [0.0; 3],
        false,
    );
    meshes(&bytes).unwrap().unwrap()
}

/// A wall 0.2 m thick from (x0, z0) to (x1, z1), 1 m into the ground and 3 m high.
fn wall(x0: f32, z0: f32, x1: f32, z1: f32) -> Block {
    Block(
        [x0.min(x1) - 0.1, -1.0, z0.min(z1) - 0.1],
        [x0.max(x1) + 0.1, 3.0, z0.max(z1) + 0.1],
    )
}

/// A door 1 m wide and 2 m high in a wall along x, with its middle at (x, z) and its lower edge at `sill`.
fn door(x: f32, z: f32, sill: f32) -> Block {
    Block([x - 0.5, sill, z - 0.05], [x + 0.5, sill + 2.0, z + 0.05])
}

fn roof(x0: f32, z0: f32, x1: f32, z1: f32) -> Block {
    Block([x0, 2.8, z0], [x1, 3.2, z1])
}

/// The walls of a house of 10 m x 6 m around zero, with a gap of 1 m in the middle of the south wall
/// (z = -3) and, if `north`, one in the north wall.
fn walls(north: bool) -> Vec<Block> {
    let mut all = vec![
        wall(-5.0, -3.0, -5.0, 3.0),
        wall(5.0, -3.0, 5.0, 3.0),
        wall(-5.0, -3.0, -0.6, -3.0),
        wall(0.6, -3.0, 5.0, -3.0),
        roof(-5.1, -3.1, 5.1, 3.1),
    ];
    if north {
        all.extend([wall(-5.0, 3.0, -0.6, 3.0), wall(0.6, 3.0, 5.0, 3.0)]);
    } else {
        all.push(wall(-5.0, 3.0, 5.0, 3.0));
    }
    all
}

const FLOOR: [f32; 5] = [-4.9, -2.9, 4.9, 2.9, 0.1];

fn close(a: f64, b: f64, within: f64) -> bool {
    (a - b).abs() <= within
}

fn is_at(entrance: &Entrance, at: (f64, f64), dir: (f64, f64), within: f64) -> bool {
    close(entrance.at.0, at.0, within)
        && close(entrance.at.1, at.1, within)
        && close(entrance.dir.0, dir.0, 1e-6)
        && close(entrance.dir.1, dir.1, 1e-6)
}

fn shape(walls: &[Block], doors: &[(&str, Block)], floors: &[[f32; 5]]) -> Shape {
    shape_of(&house(walls, doors, floors)).unwrap()
}

#[test]
fn a_door_faces_out() {
    let shape = shape(&walls(false), &[("Doors1", door(0.0, -3.0, 0.1))], &[FLOOR]);

    let [entrance] = &shape.entrances[..] else {
        panic!("{:?}", shape.entrances);
    };
    assert!(
        is_at(entrance, (0.0, -3.0), (0.0, -1.0), 0.01),
        "{entrance:?}"
    );
    assert_eq!(entrance.kind, EntranceKind::Door);
    assert!(close(entrance.width, 1.0, 0.01), "{entrance:?}");
    assert!(close(entrance.sill, 0.1, 1e-6), "{entrance:?}");
    assert!(!entrance.stairs);
    assert!(shape.enterable);
    assert!(close(shape.floor.unwrap(), 0.1, 1e-6), "{shape:?}");
    // the outline is that of the walls
    assert!(close(shape.rect.half.0, 5.1, 1e-3), "{:?}", shape.rect);
    assert!(close(shape.rect.half.1, 3.1, 1e-3), "{:?}", shape.rect);
    assert_eq!(shape.outline.len(), 4);
}

#[test]
fn two_doors_on_two_sides() {
    let doors = [
        ("door_front", door(0.0, -3.0, 0.1)),
        ("vrata2", door(0.0, 3.0, 0.1)),
    ];
    let shape = shape(&walls(true), &doors, &[FLOOR]);

    assert_eq!(shape.entrances.len(), 2, "{:?}", shape.entrances);
    assert!(is_at(&shape.entrances[0], (0.0, -3.0), (0.0, -1.0), 0.01));
    assert!(is_at(&shape.entrances[1], (0.0, 3.0), (0.0, 1.0), 0.01));
}

#[test]
fn the_leaves_of_a_double_door_are_one_entrance() {
    let mut walls = walls(false);
    walls[2] = wall(-5.0, -3.0, -1.1, -3.0);
    walls[3] = wall(1.1, -3.0, 5.0, -3.0);
    // the game's models have a selection for each leaf, and some also one for both together
    let doors = [
        ("doors1", door(-0.5, -3.0, 0.1)),
        ("doors2", door(0.5, -3.0, 0.1)),
        ("doorstwin1", Block([-1.0, 0.1, -3.05], [1.0, 2.1, -2.95])),
    ];
    let shape = shape(&walls, &doors, &[FLOOR]);

    let [entrance] = &shape.entrances[..] else {
        panic!("{:?}", shape.entrances);
    };
    assert!(
        is_at(entrance, (0.0, -3.0), (0.0, -1.0), 0.01),
        "{entrance:?}"
    );
    assert!(close(entrance.width, 2.0, 0.01), "{entrance:?}");
}

#[test]
fn doors_of_two_storeys_stay_two_entrances() {
    let mut walls = walls(false);
    walls.push(Block([-5.1, 3.0, 2.9], [5.1, 6.0, 3.1]));
    walls.push(Block([-5.1, 3.0, -3.1], [-0.6, 6.0, -2.9]));
    walls.push(Block([0.6, 3.0, -3.1], [5.1, 6.0, -2.9]));
    walls.push(Block([-5.1, 3.0, -3.1], [-4.9, 6.0, 3.1]));
    walls.push(Block([4.9, 3.0, -3.1], [5.1, 6.0, 3.1]));
    let doors = [
        ("doors1", door(0.0, -3.0, 0.1)),
        ("doors2", door(0.0, -3.0, 3.3)),
    ];
    let shape = shape(&walls, &doors, &[FLOOR]);

    assert_eq!(shape.entrances.len(), 2, "{:?}", shape.entrances);
}

#[test]
fn an_inner_door_is_no_entrance() {
    let mut walls = walls(false);
    walls.extend([wall(0.0, -3.0, 0.0, 0.4), wall(0.0, 1.6, 0.0, 3.0)]);
    // the gap in the south wall is closed, the only door is between the two rooms
    walls.push(wall(-0.6, -3.0, 0.6, -3.0));
    let inner = Block([-0.05, 0.1, 0.5], [0.05, 2.1, 1.5]);
    let shape = shape(&walls, &[("doors1", inner)], &[FLOOR]);

    assert_eq!(shape.entrances, []);
    assert!(!shape.enterable);
}

#[test]
fn an_open_side_is_an_opening() {
    // a shed without its south wall
    let mut walls = walls(false);
    walls.drain(2..4);
    let shape = shape(&walls, &[], &[FLOOR]);

    let [entrance] = &shape.entrances[..] else {
        panic!("{:?}", shape.entrances);
    };
    assert_eq!(entrance.kind, EntranceKind::Opening);
    assert!(
        is_at(entrance, (0.0, -3.0), (0.0, -1.0), 0.3),
        "{entrance:?}"
    );
    assert!(close(entrance.width, 9.8, 0.3), "{entrance:?}");
    assert!(close(entrance.sill, 0.1, 1e-6), "{entrance:?}");
    assert!(shape.enterable);
}

#[test]
fn a_roof_on_posts_is_open_on_every_side() {
    let post = |x: f32, z: f32| wall(x, z, x, z);
    let shed = [
        post(-5.0, -3.0),
        post(5.0, -3.0),
        post(-5.0, 3.0),
        post(5.0, 3.0),
        roof(-5.1, -3.1, 5.1, 3.1),
    ];
    let shape = shape(&shed, &[], &[[-5.0, -3.0, 5.0, 3.0, 0.1]]);

    let mut sides: Vec<(i32, i32)> = Vec::new();
    for e in &shape.entrances {
        for side in [(1, 0), (0, 1), (-1, 0), (0, -1)] {
            let (x, z) = (f64::from(side.0), f64::from(side.1));
            if close(e.dir.0, x, 1e-6) && close(e.dir.1, z, 1e-6) {
                sides.push(side);
                // on that side of the shed, not in its middle
                let out = e.at.0 * x + e.at.1 * z;
                assert!(out > 2.5, "{e:?}");
            }
        }
    }
    sides.sort_unstable();
    assert_eq!(sides, [(-1, 0), (0, -1), (0, 1), (1, 0)], "{shape:?}");
}

#[test]
fn a_shed_turned_against_the_axes_keeps_its_open_side() {
    // the shed of `an_open_side_is_an_opening`, turned by 40 degrees
    let mut walls = walls(false);
    walls.drain(2..4);
    let mut meshes = house(&walls, &[], &[FLOOR]);
    let (sin, cos) = 40.0_f32.to_radians().sin_cos();
    let road = meshes.roadway.as_mut().unwrap();
    for p in meshes
        .collision
        .positions
        .iter_mut()
        .chain(&mut road.positions)
    {
        *p = [p[0] * cos - p[2] * sin, p[1], p[0] * sin + p[2] * cos];
    }
    let shape = shape_of(&meshes).unwrap();

    let [entrance] = &shape.entrances[..] else {
        panic!("{:?}", shape.entrances);
    };
    let (sin, cos) = 40.0_f64.to_radians().sin_cos();
    let (x, z) = (entrance.at.0 - 3.0 * sin, entrance.at.1 + 3.0 * cos);
    assert!(x.hypot(z) < 0.4, "{entrance:?}");
    assert!(close(entrance.dir.0, sin, 1e-3), "{entrance:?}");
    assert!(close(entrance.dir.1, -cos, 1e-3), "{entrance:?}");
}

#[test]
fn a_porch_is_no_opening_into_the_house() {
    let mut walls = walls(false);
    // a roof on two posts in front of the door
    walls.extend([
        wall(-2.0, -5.0, -2.0, -5.0),
        wall(2.0, -5.0, 2.0, -5.0),
        roof(-2.1, -5.1, 2.1, -3.0),
    ]);
    let floors = [FLOOR, [-2.0, -5.0, 2.0, -3.1, 0.0]];
    let shape = shape(&walls, &[("doors1", door(0.0, -3.0, 0.1))], &floors);

    let [entrance] = &shape.entrances[..] else {
        panic!("{:?}", shape.entrances);
    };
    assert_eq!(entrance.kind, EntranceKind::Door);
    // the floor of the porch is not the one of the house
    assert!(close(shape.floor.unwrap(), 0.1, 1e-6), "{shape:?}");
}

#[test]
fn a_hall_with_a_small_room_keeps_its_open_side() {
    let mut walls = walls(false);
    walls.drain(2..4);
    // a room of 2 m in the west end, with a door to the hall
    walls.extend([wall(-3.0, -3.0, -3.0, -0.6), wall(-3.0, 0.6, -3.0, 3.0)]);
    walls.push(wall(-5.0, -3.0, -3.0, -3.0));
    let room = Block([-3.05, 0.1, -0.5], [-2.95, 2.1, 0.5]);
    let shape = shape(&walls, &[("doors1", room)], &[FLOOR]);

    assert!(
        shape
            .entrances
            .iter()
            .any(|e| e.kind == EntranceKind::Opening && close(e.dir.1, -1.0, 1e-6)),
        "{:?}",
        shape.entrances
    );
}

#[test]
fn a_locked_block_has_no_entrance() {
    let block = [Block([-5.0, -1.0, -3.0], [5.0, 6.0, 3.0])];
    let shape = shape(&block, &[], &[]);

    assert_eq!(shape.entrances, []);
    assert!(!shape.enterable);
    assert_eq!(shape.floor, None);
}

#[test]
fn a_niche_shows_the_front_of_a_locked_house_but_leads_nowhere() {
    // solid but for a niche of 0.6 m in the south side
    let block = [
        Block([-5.0, -1.0, -2.4], [5.0, 2.8, 3.0]),
        Block([-5.0, -1.0, -3.0], [-0.8, 2.8, -2.4]),
        Block([0.8, -1.0, -3.0], [5.0, 2.8, -2.4]),
        Block([-5.0, 2.6, -3.0], [5.0, 3.2, 3.0]),
    ];
    let niche = [-0.8, -3.0, 0.8, -2.4, 0.1];
    let shape = shape(&block, &[], &[niche]);

    let [entrance] = &shape.entrances[..] else {
        panic!("{:?}", shape.entrances);
    };
    assert_eq!(entrance.kind, EntranceKind::Opening);
    assert!(close(entrance.dir.1, -1.0, 1e-6), "{entrance:?}");
    assert!(!shape.enterable);
}

#[test]
fn of_two_floors_on_each_other_the_upper_one_counts() {
    let doors = [("doors1", door(0.0, -3.0, 0.1))];
    let mut under = FLOOR;
    under[4] = -0.1;
    let shape = shape(&walls(false), &doors, &[under, FLOOR]);
    assert!(close(shape.floor.unwrap(), 0.1, 1e-6), "{shape:?}");
}

#[test]
fn stairs_are_seen() {
    let steps = [
        Block([-0.8, -1.0, -3.4], [0.8, 0.6, -3.1]),
        Block([-0.8, -1.0, -3.7], [0.8, 0.3, -3.4]),
    ];
    let floor = [-4.9, -2.9, 4.9, 2.9, 0.9];
    let treads = [[-0.8, -3.4, 0.8, -3.1, 0.6], [-0.8, -3.7, 0.8, -3.4, 0.3]];
    let doors = [("doors1", door(0.0, -3.0, 0.9))];
    let mut with_steps = walls(false);
    with_steps.extend(steps);

    let stairs = shape(&with_steps, &doors, &[floor, treads[0], treads[1]]);
    let none = shape(&walls(false), &doors, &[floor]);

    assert_eq!(stairs.entrances.len(), 1, "{:?}", stairs.entrances);
    assert!(stairs.entrances[0].stairs);
    assert!(close(stairs.entrances[0].sill, 0.9, 1e-6));
    assert_eq!(none.entrances.len(), 1, "{:?}", none.entrances);
    assert!(!none.entrances[0].stairs);
}

#[test]
fn a_door_to_nowhere_does_not_make_a_house_enterable() {
    let shape = shape(&walls(false), &[("doors1", door(0.0, -3.0, 0.1))], &[]);

    assert_eq!(shape.entrances.len(), 1);
    assert!(!shape.enterable);
}

#[test]
fn the_foundation_is_depth_not_height() {
    let deep = [Block([-5.0, -2.5, -3.0], [5.0, 4.0, 3.0])];
    let floating = [Block([-5.0, 0.2, -3.0], [5.0, 4.0, 3.0])];

    let shape_deep = shape(&deep, &[], &[]);
    assert!(close(shape_deep.height, 4.0, 1e-6));
    assert!(close(shape_deep.depth, 2.5, 1e-6));
    assert!(close(shape(&floating, &[], &[]).depth, 0.0, 1e-9));
}

#[test]
fn an_auto_centred_model_is_lifted() {
    let centre = [2.0, 1.5, -4.0];
    let moved = |mut mesh: SyntheticMesh| {
        for p in &mut mesh.vertices {
            for (c, by) in p.iter_mut().zip(centre) {
                *c -= by;
            }
        }
        mesh
    };
    let doors = [("doors1", door(0.0, -3.0, 0.1))];
    let bytes = model_bytes_with_meshes(
        Some(&moved(collision(&walls(false), &doors))),
        roadway(&[FLOOR]).map(moved).as_ref(),
        centre,
        true,
    );
    let meshes = meshes(&bytes).unwrap().unwrap();
    let shape = shape_of(&meshes).unwrap();

    assert!(close(f64::from(meshes.lift), 1.5, 1e-6));
    assert!(close(shape.height, 3.2, 1e-5), "{shape:?}");
    assert!(close(shape.depth, 1.0, 1e-5), "{shape:?}");
    assert!(close(shape.rect.centre.0, 0.0, 1e-5), "{shape:?}");
    assert!(close(shape.rect.centre.1, 0.0, 1e-5), "{shape:?}");
    assert_eq!(shape.entrances.len(), 1);
    assert!(is_at(&shape.entrances[0], (0.0, -3.0), (0.0, -1.0), 0.01));
    assert!(close(shape.floor.unwrap(), 0.1, 1e-5), "{shape:?}");
    assert!(shape.enterable);
}

#[test]
fn a_garden_gate_is_no_entrance() {
    let fence = [
        wall(-5.0, -3.0, -0.6, -3.0),
        wall(0.6, -3.0, 5.0, -3.0),
        wall(-5.0, 3.0, 5.0, 3.0),
    ];
    let shape = shape(&fence, &[("gate1", door(0.0, -3.0, 0.0))], &[]);

    assert_eq!(shape.entrances, []);
}

#[test]
fn what_is_no_building_has_no_shape() {
    let of = |walls: &[Block]| shape_of(&house(walls, &[], &[]));

    // all above 2.5 m, all under 0.3 m, under 9 m2, under 1.8 m
    assert_eq!(of(&[Block([-5.0, 2.6, -3.0], [5.0, 4.0, 3.0])]), None);
    assert_eq!(of(&[Block([-5.0, -4.0, -3.0], [5.0, 0.2, 3.0])]), None);
    assert_eq!(of(&[Block([-1.0, 0.0, -1.0], [1.0, 4.0, 1.0])]), None);
    assert_eq!(of(&[Block([-5.0, 0.0, -3.0], [5.0, 1.7, 3.0])]), None);
}

#[test]
fn a_model_without_a_collision_mesh_is_none() {
    let floor = roadway(&[FLOOR]);
    let bytes = model_bytes_with_meshes(None, floor.as_ref(), [0.0; 3], false);
    assert_eq!(meshes(&bytes).unwrap(), None);
    assert!(meshes(b"not a model").is_err());
}

#[test]
fn a_mesh_with_a_bad_index_is_an_error() {
    let mut mesh = collision(&walls(false), &[]);
    mesh.faces[3] = vec![0, 1, 60_000];
    let good = collision(&walls(false), &[]);
    let read = |geometry: &SyntheticMesh, road: &SyntheticMesh| {
        meshes(&model_bytes_with_meshes(
            Some(geometry),
            Some(road),
            [0.0; 3],
            false,
        ))
    };
    assert!(read(&good, &good).is_ok());
    assert!(read(&mesh, &good).is_err());
    assert!(read(&good, &mesh).is_err());
    let mut mesh = good.clone();
    mesh.selections[0].vertices = vec![60_000];
    assert!(read(&mesh, &good).is_err());
}

#[test]
fn not_a_number_is_an_error() {
    for bad in [f32::NAN, f32::INFINITY, 1e30] {
        let mut mesh = collision(&walls(false), &[]);
        mesh.vertices[5][1] = bad;
        let bytes = model_bytes_with_meshes(Some(&mesh), None, [0.0; 3], false);
        assert!(meshes(&bytes).is_err(), "{bad}");
    }
    let mesh = collision(&walls(false), &[]);
    let bytes = model_bytes_with_meshes(Some(&mesh), None, [0.0, 1e30, 0.0], true);
    assert!(meshes(&bytes).is_err());
}

#[test]
fn hostile_meshes_give_none_and_no_panic() {
    let good = house(&walls(false), &[("doors1", door(0.0, -3.0, 0.1))], &[FLOOR]);
    let with = |change: &dyn Fn(&mut Meshes)| {
        let mut meshes = good.clone();
        change(&mut meshes);
        shape_of(&meshes)
    };
    assert!(with(&|_| {}).is_some());
    assert_eq!(with(&|m| m.collision.positions[0][0] = f32::NAN), None);
    assert_eq!(with(&|m| m.collision.positions[0][2] = 1e30), None);
    assert_eq!(with(&|m| m.lift = f32::NAN), None);
    // finite, but far larger than any building: no grid is made for it
    assert_eq!(with(&|m| m.collision.positions[0][0] = -900.0), None);
    assert_eq!(with(&|m| m.collision.positions[0][1] = -900.0), None);
    // indices that point nowhere are passed over
    let odd = with(&|m| {
        m.collision.triangles[0] = [0, 1, u32::MAX];
        m.collision.selections.push(Selection {
            name: "doors9".to_string(),
            vertices: vec![u32::MAX, 0, 1],
            triangles: vec![u32::MAX],
        });
        m.roadway.as_mut().unwrap().triangles.push([u32::MAX; 3]);
    });
    assert!(odd.is_some());
    let empty = Meshes {
        collision: Mesh::default(),
        roadway: None,
        lift: 0.0,
    };
    assert_eq!(shape_of(&empty), None);
}

/// Whether the study's filter takes the model with this path, in lower case, for a building.
fn is_building(path: &str) -> bool {
    const FOLDERS: [&str; 14] = [
        "walls",
        "roads",
        "rail",
        "ruins",
        "signs",
        "wrecks",
        "underground",
        "furniture",
        "proxy",
        "lamp",
        "lamps",
        "bridge",
        "bridges",
        "data",
    ];
    const PARTS: [&str; 22] = [
        "platform",
        "_wall",
        "fence",
        "pole",
        "lamp",
        "bridge",
        "pier",
        "pavement",
        "sidewalk",
        "stair_",
        "stair.",
        "stairs_",
        "stairs.",
        "scaffold",
        "pipe",
        "tank_",
        "roadblock",
        "barrier",
        "sandbag",
        "camonet",
        "pit",
        "hesco",
    ];
    path.starts_with(r"dz\structures")
        && !path.split('\\').any(|folder| FOLDERS.contains(&folder))
        && !PARTS.iter().any(|part| path.contains(part))
}

/// The figures of `docs/research/2026-12-24-buildings-study.md`, section 3.
#[test]
#[ignore = "needs the DayZ Server"]
#[expect(
    clippy::print_stdout,
    reason = "a measurement on the real install, run by hand"
)]
fn the_install_has_the_studys_entrances() {
    /// The study's program also asked for a least number of cells at the edge of an opening, and an edge of a
    /// single row did not reach it at 1.2 m. We find these; so many models have no other way in.
    const SINGLE_ROW: usize = 17;

    let server = Tools::locate().unwrap().dayz_server;
    let options = FileIndexOptions::new(5_000_000)
        .with_extensions(["p3d"])
        .without_mod_folders();
    let mut found: Vec<FileEntry> =
        files(&server, "vanilla", &options, &mut Warnings::new()).unwrap();
    found.retain(|file| is_building(&file.path.to_ascii_lowercase()));

    let (mut buildings, mut with_door, mut only_opening) = (0, 0, 0);
    let mut times = Vec::new();
    for some in found.chunks(60) {
        for (file, bytes) in read_entries(&server, some, &ReadEntriesOptions::default()) {
            let start = Instant::now();
            let meshes = meshes(&bytes.unwrap()).unwrap();
            let shape = meshes.as_ref().and_then(shape_of);
            times.push((start.elapsed(), file.path.clone()));
            let Some(shape) = shape.filter(|s| s.rect.half.0 <= 75.0) else {
                continue;
            };
            buildings += 1;
            if shape.entrances.iter().any(|e| e.kind == EntranceKind::Door) {
                with_door += 1;
            } else if !shape.entrances.is_empty() {
                only_opening += 1;
            }
            if file
                .path
                .to_ascii_lowercase()
                .ends_with(r"\village_pub.p3d")
            {
                assert_eq!(shape.entrances.len(), 3, "{:?}", shape.entrances);
            }
        }
    }
    times.sort();
    println!("{buildings} buildings, {with_door} with a door, {only_opening} with only an opening");
    println!("time: {:?}, {:?}", times[times.len() / 2], times.last());
    assert!((309..=319).contains(&with_door), "{with_door}");
    let as_the_study = only_opening - SINGLE_ROW;
    assert!((172..=192).contains(&as_the_study), "{as_the_study}");
}

#[test]
#[ignore = "regenerates files under fuzz/corpus/building_shape"]
fn write_the_fuzz_seeds() {
    let dir =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fuzz/corpus/building_shape");
    std::fs::create_dir_all(&dir).unwrap();
    let doors = [("doors1", door(0.0, -3.0, 0.1))];
    let with_door = collision(&walls(false), &doors);
    let mut shed = walls(false);
    shed.drain(2..4);
    let shed = collision(&shed, &[]);
    let floor = roadway(&[FLOOR]);
    let bytes = |mesh| model_bytes_with_meshes(Some(mesh), floor.as_ref(), [0.0, 1.0, 0.0], true);
    let mut far = with_door.clone();
    far.vertices[0][0] = 1e30;
    for (name, bytes) in [
        ("door_valid", bytes(&with_door)),
        ("shed_valid", bytes(&shed)),
        ("far_out", bytes(&far)),
        ("cut_short", bytes(&shed)[..900].to_vec()),
    ] {
        std::fs::write(dir.join(name), bytes).unwrap();
    }
}
