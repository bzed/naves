// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
//
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The synthetic building models of the tests: a house of 10 m by 6 m around its zero, made of boxes, with the doors
//! and the floors a test gives it. Shared by the tests of the catalogue and of the building stage in the build; no file
//! of the game is read.

#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    dead_code,
    reason = "helpers of the tests: not every test binary uses every one, and they fail loudly"
)]

use naves_core::buildings::{Entrance, Shape};
use naves_export::building_catalog::shape::{Meshes, meshes, shape_of};
use naves_formats::odol::synthetic::{SyntheticMesh, SyntheticSelection, model_bytes_with_meshes};

/// A box from the lower to the upper corner (x, y, z).
#[derive(Clone, Copy)]
pub struct Block(pub [f32; 3], pub [f32; 3]);

const FACES: [[u16; 4]; 6] = [
    [0, 1, 3, 2],
    [4, 6, 7, 5],
    [0, 4, 5, 1],
    [2, 3, 7, 6],
    [0, 2, 6, 4],
    [1, 5, 7, 3],
];

/// Adds `block` as eight vertices and six faces; gives the vertices and the faces it added.
pub fn add_block(mesh: &mut SyntheticMesh, block: Block) -> (Vec<u16>, Vec<u16>) {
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
pub fn collision(walls: &[Block], doors: &[(&str, Block)]) -> SyntheticMesh {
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
pub fn roadway(floors: &[[f32; 5]]) -> Option<SyntheticMesh> {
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
pub fn house(walls: &[Block], doors: &[(&str, Block)], floors: &[[f32; 5]]) -> Meshes {
    let bytes = model_bytes_with_meshes(
        Some(&collision(walls, doors)),
        roadway(floors).as_ref(),
        [0.0; 3],
        false,
    );
    meshes(&bytes).unwrap().unwrap()
}

/// A wall 0.2 m thick from (x0, z0) to (x1, z1), 1 m into the ground and 3 m high.
pub fn wall(x0: f32, z0: f32, x1: f32, z1: f32) -> Block {
    Block(
        [x0.min(x1) - 0.1, -1.0, z0.min(z1) - 0.1],
        [x0.max(x1) + 0.1, 3.0, z0.max(z1) + 0.1],
    )
}

/// A door 1 m wide and 2 m high in a wall along x, with its middle at (x, z) and its lower edge at `sill`.
pub fn door(x: f32, z: f32, sill: f32) -> Block {
    Block([x - 0.5, sill, z - 0.05], [x + 0.5, sill + 2.0, z + 0.05])
}

pub fn roof(x0: f32, z0: f32, x1: f32, z1: f32) -> Block {
    Block([x0, 2.8, z0], [x1, 3.2, z1])
}

/// The walls of a house of 10 m x 6 m around zero, with a gap of 1 m in the middle of the south wall
/// (z = -3) and, if `north`, one in the north wall.
pub fn walls(north: bool) -> Vec<Block> {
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

pub const FLOOR: [f32; 5] = [-4.9, -2.9, 4.9, 2.9, 0.1];

pub fn close(a: f64, b: f64, within: f64) -> bool {
    (a - b).abs() <= within
}

pub fn is_at(entrance: &Entrance, at: (f64, f64), dir: (f64, f64), within: f64) -> bool {
    close(entrance.at.0, at.0, within)
        && close(entrance.at.1, at.1, within)
        && close(entrance.dir.0, dir.0, 1e-6)
        && close(entrance.dir.1, dir.1, 1e-6)
}

pub fn shape(walls: &[Block], doors: &[(&str, Block)], floors: &[[f32; 5]]) -> Shape {
    shape_of(&house(walls, doors, floors)).unwrap()
}
