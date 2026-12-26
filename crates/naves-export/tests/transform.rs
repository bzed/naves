// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The one transform of an object: what the world file gets and what the 3D view draws.

#![expect(
    clippy::indexing_slicing,
    reason = "matrices and vectors of fixed size, read by their indices"
)]

mod kept;

use dayzmake_core::measure::{Anchor, ModelShape, Placement, measure_whole, placement_height};
use naves_core::catalog::testing::synthetic_catalog;
use naves_core::edits::objects::{HeightMode, ObjectEdits};
use naves_core::forestry::FOREST_PRESET;
use naves_core::heightmap::Heightmap;
use naves_core::objects::{PlacedObject, piece_transform, piece_transform_pitched};
use naves_core::rocks::ROCK_PRESET;
use naves_core::vegetation::TREE_PRESET;
use naves_export::build::has_own_origin;
use naves_export::transform::{
    Orientation, object_matrix, object_transform, orientation_of, placed_height, roll_of_bank,
};
use naves_export::vegetation_stage::{Tilt, plant_transform};
use naves_formats::odol::synthetic::boxed_model_bytes;
use naves_formats::wrp8::{EditableWorld, WorldObject};

fn object(yaw_deg: f64, scale: f64) -> PlacedObject {
    PlacedObject {
        id: None,
        model: "dz\\rocks\\rock.p3d".to_string(),
        x: 1234.5,
        y: 678.25,
        yaw: yaw_deg.to_radians(),
        scale,
    }
}

fn free(pitch_deg: f64, roll_deg: f64) -> Orientation {
    Orientation::Free {
        pitch_rad: pitch_deg.to_radians(),
        roll_rad: roll_deg.to_radians(),
    }
}

fn bits(t: [f32; 12]) -> [u32; 12] {
    t.map(f32::to_bits)
}

#[test]
fn yaw_only_equals_the_old_piece_transform() {
    for yaw in [0.0, 30.0, 90.0, 180.0, 271.3, 359.9, -45.0] {
        for scale in [0.5, 1.0, 2.5] {
            let o = object(yaw, scale);
            let old = bits(piece_transform(&o, 42.5));
            for orientation in [Orientation::Upright, free(0.0, 0.0)] {
                assert_eq!(bits(object_transform(&o, 42.5, orientation, None)), old);
            }
            // pitch alone is the transform of a piece of track, a lean that of a plant
            assert_eq!(
                bits(object_transform(&o, 42.5, free(7.0, 0.0), None)),
                bits(piece_transform_pitched(&o, 42.5, 7.0_f64.to_radians()))
            );
            let tilt = Tilt {
                angle: 0.1,
                azimuth: 2.0,
            };
            assert_eq!(
                bits(object_transform(&o, 42.5, Orientation::Leaning(tilt), None)),
                bits(plant_transform(&o, 42.5, tilt))
            );
            // the centre moves the position as the build always has
            let centre = [1.5, 2.0, 3.5];
            assert_eq!(
                bits(object_transform(
                    &o,
                    42.5,
                    Orientation::Upright,
                    Some(centre)
                )),
                bits(kept::to_centre(piece_transform(&o, 42.5), centre))
            );
        }
    }
}

/// `v` (model space: x right, y up, z forward) turned by roll about z, then pitch about x (nose up), then yaw
/// (clockwise from north), in world axes (east, height, north). Written out here, apart from the code under test.
fn turn(v: [f64; 3], yaw_deg: f64, pitch_deg: f64, roll_deg: f64) -> [f64; 3] {
    let (sr, cr) = roll_deg.to_radians().sin_cos();
    // right side down: the right axis goes down
    let [x, y, z] = [v[0] * cr + v[1] * sr, v[1] * cr - v[0] * sr, v[2]];
    let (sp, cp) = pitch_deg.to_radians().sin_cos();
    // nose up: the forward axis goes up
    let [x, y, z] = [x, y * cp + z * sp, z * cp - y * sp];
    let (sy, cy) = yaw_deg.to_radians().sin_cos();
    [x * cy + z * sy, y, z * cy - x * sy]
}

fn close(a: [f64; 3], b: [f64; 3], what: &str) {
    assert!(
        a.iter().zip(b).all(|(a, b)| (a - b).abs() < 1e-3),
        "{what}: {a:?} is not {b:?}"
    );
}

/// `matrix` (columns) applied to the point `v`.
fn apply(matrix: [[f32; 4]; 4], v: [f64; 3]) -> [f64; 3] {
    let v = [v[0], v[1], v[2], 1.0];
    std::array::from_fn(|row| {
        matrix
            .iter()
            .zip(v)
            .map(|(column, v)| f64::from(column[row]) * v)
            .sum()
    })
}

#[test]
fn the_wrp_writer_and_the_view_agree() {
    const CENTRE: [f32; 3] = [1.5, 2.0, -3.5];
    const GROUND: f32 = 42.5;
    // (yaw, pitch, roll, scale); the height offset is in `GROUND`
    let cases = [
        (0.0, 30.0, 0.0, 1.0),
        (0.0, 0.0, 30.0, 1.0),
        (90.0, 20.0, -40.0, 2.0),
        (217.0, -35.0, 110.0, 0.5),
        (300.0, 0.0, 0.0, 1.5),
    ];
    let objects: Vec<WorldObject> = cases
        .iter()
        .enumerate()
        .map(|(i, &(yaw, pitch, roll, scale))| WorldObject {
            transform: object_transform(
                &object(yaw, scale),
                GROUND,
                free(pitch, roll),
                Some(CENTRE),
            ),
            id: i32::try_from(i + 1).unwrap(),
            model: "dz\\rocks\\rock.p3d".to_string(),
        })
        .collect();
    let world = EditableWorld {
        land_range_x: 1,
        land_range_y: 1,
        terrain_range_x: 2,
        terrain_range_y: 2,
        cell_size: 10.0,
        elevation: vec![0.0; 4],
        material_index: vec![0],
        materials: vec![String::new()],
        objects,
    };
    let mut bytes = Vec::new();
    world.write(&mut bytes).unwrap();
    let decoded = EditableWorld::read(&mut bytes.as_slice()).unwrap();
    assert_eq!(decoded.objects.len(), cases.len());
    let centre = CENTRE.map(f64::from);
    for (object, &(yaw, pitch, roll, scale)) in decoded.objects.iter().zip(&cases) {
        let t = object.transform.map(f64::from);
        // the author's zero, the corners of a box around it and a point off every axis
        for author in [
            [0.0, 0.0, 0.0],
            [2.0, 0.0, 0.0],
            [0.0, 3.0, 0.0],
            [0.0, 0.0, 4.0],
            [-1.0, 5.0, 2.0],
        ] {
            // a binarized model counts its points from the bounding centre
            let local: [f64; 3] = std::array::from_fn(|i| author[i] - centre[i]);
            // what the engine does with the bytes: position + columns * point, in (east, height, north)
            let in_world: [f64; 3] = std::array::from_fn(|row| {
                t[9 + row] + t[row] * local[0] + t[3 + row] * local[1] + t[6 + row] * local[2]
            });
            let turned = turn(author, yaw, pitch, roll);
            let wanted = [
                1234.5 + scale * turned[0],
                f64::from(GROUND) + scale * turned[1],
                678.25 + scale * turned[2],
            ];
            let what = format!("yaw {yaw} pitch {pitch} roll {roll} scale {scale} at {author:?}");
            close(in_world, wanted, &what);
            // the view's axes are east, north, up
            close(
                apply(object_matrix(&object.transform), local),
                [wanted[0], wanted[2], wanted[1]],
                &what,
            );
        }
    }
}

#[test]
fn extreme_rotations_stay_orthonormal() {
    let angles = [
        -180.0, -135.0, -90.0, -1e-9, 0.0, 45.0, 90.0, 179.999, 180.0,
    ];
    for yaw in [0.0, 90.0, 233.0] {
        for pitch in angles {
            for roll in angles {
                let t = object_transform(&object(yaw, 2.0), 0.0, free(pitch, roll), None)
                    .map(f64::from);
                let axis = |i: usize| [t[i * 3], t[i * 3 + 1], t[i * 3 + 2]];
                let dot =
                    |a: [f64; 3], b: [f64; 3]| a.iter().zip(b).map(|(a, b)| a * b).sum::<f64>();
                for i in 0..3 {
                    for j in 0..3 {
                        let want = if i == j { 4.0 } else { 0.0 };
                        assert!(
                            (dot(axis(i), axis(j)) - want).abs() < 1e-5,
                            "yaw {yaw} pitch {pitch} roll {roll}: {t:?}"
                        );
                    }
                }
                // not mirrored: x cross y is z
                let (x, y) = (axis(0), axis(1));
                let cross = [
                    x[1] * y[2] - x[2] * y[1],
                    x[2] * y[0] - x[0] * y[2],
                    x[0] * y[1] - x[1] * y[0],
                ];
                assert!((dot(cross, axis(2)) - 8.0).abs() < 1e-4, "{t:?}");
            }
        }
    }
}

#[test]
fn the_height_of_an_upright_object_agrees_with_the_core() {
    const CENTRE: [f32; 3] = [0.5, 2.25, -1.0];
    // the box in model space, around the bounding centre
    let (min, max) = ([-2.0, -1.75, -3.0], [2.0, 1.75, 3.0]);
    let shape = ModelShape::read(&boxed_model_bytes(min, max, CENTRE)).unwrap();
    let measured = measure_whole(&shape);
    let ground = 100.0_f32;
    for scale in [0.5_f32, 1.0, 2.0] {
        let height = |anchor| {
            placement_height(&shape, &measured, Placement::WorldFile, anchor, scale).unwrap()
        };
        let t = object_transform(
            &object(123.0, f64::from(scale)),
            ground,
            Orientation::Upright,
            Some(CENTRE),
        );
        // the author's zero is on the ground
        assert!((t[10] - (ground + height(Anchor::AuthorZero))).abs() < 1e-4);
        // and the lowest point of the box lies where the core says it would have to be lifted from
        let low = apply(object_matrix(&t), [0.0, f64::from(min[1]), 0.0])[2];
        let lift = height(Anchor::LowestPoint) - height(Anchor::AuthorZero);
        assert!(
            (low + f64::from(lift) - f64::from(ground)).abs() < 1e-4,
            "scale {scale}: {low} + {lift}"
        );
    }
}

#[test]
fn a_placed_model_stands_on_the_height_the_game_reads() {
    // one cell of 10 m whose corners are not on one plane
    let hm = Heightmap {
        size: 2,
        cell_m: 10.0,
        h: vec![0.0, 10.0, 10.0, 0.0],
    };
    // bilinear has 5 m in the middle, the game's diagonal 10 m
    let on_ground = placed_height(&hm, 5.0, 5.0, HeightMode::Ground, 0.5);
    assert!((on_ground - 10.0).abs() < 1e-6, "{on_ground}");
    let raised = placed_height(&hm, 5.0, 5.0, HeightMode::Offset(3.0), 0.5);
    assert!((raised - 11.5).abs() < 1e-6, "{raised}");
}

#[test]
fn road_parts_and_bridges_are_upright_and_profile_pieces_keep_their_pitch() {
    let catalog = synthetic_catalog();
    let c = Some(&catalog);
    let part = catalog.junctions().next().unwrap().model.clone();
    let bridge = catalog.bridges()[0].model.clone();
    for model in [&part, &bridge] {
        for preset in [None, Some("road")] {
            assert_eq!(
                orientation_of(preset, model, c, 0.1, 0.2),
                Orientation::Upright,
                "{preset:?} {model}"
            );
        }
        for preset in ["rail", "water", "water-2"] {
            let want = Orientation::Free {
                pitch_rad: 0.1,
                roll_rad: 0.0,
            };
            assert_eq!(orientation_of(Some(preset), model, c, 0.1, 0.0), want);
        }
    }
    let rock = Orientation::Free {
        pitch_rad: 0.1,
        roll_rad: 0.2,
    };
    assert_eq!(
        orientation_of(None, "dz\\rocks\\rock.p3d", c, 0.1, 0.2),
        rock
    );
    // a house needs no catalogue, and nothing but a profile turns it
    let house = r"DZ\structures\residential\houses\house_1w01.p3d";
    for (preset, catalog) in [(None, c), (None, None), (Some("road"), None)] {
        assert_eq!(
            orientation_of(preset, house, catalog, 0.1, 0.2),
            Orientation::Upright
        );
    }
    // without a catalogue no model is a part of it
    assert_eq!(orientation_of(None, &part, None, 0.1, 0.2), rock);
}

/// What stands on the height of its author's zero gets its centre added whatever its model is, also a road part that
/// the user put in the place of a tree.
#[test]
fn what_leans_is_positioned_by_the_zero_of_its_author() {
    let catalog = synthetic_catalog();
    let part = catalog.junctions().next().unwrap().model.clone();
    assert!(has_own_origin(Some(&catalog), Some("road"), &part));
    for preset in [TREE_PRESET, FOREST_PRESET, ROCK_PRESET] {
        assert!(
            !has_own_origin(Some(&catalog), Some(preset), &part),
            "{preset}"
        );
    }
}

fn model_entry(extra: &str) -> String {
    format!(
        "format = 1\nnext_id = 2\n\n[[model]]\nid = 1\nmodel = \"dz\\\\rock.p3d\"\nat = [47.5, 12.9]\n\
         yaw_deg = 0.0\n{extra}"
    )
}

#[test]
fn nan_pitch_is_a_read_error() {
    for (field, value) in [
        ("pitch_deg", "nan"),
        ("pitch_deg", "181.0"),
        ("roll_deg", "inf"),
        ("roll_deg", "-180.5"),
    ] {
        let error = ObjectEdits::parse(&model_entry(&format!("{field} = {value}\n")))
            .unwrap_err()
            .to_string();
        assert!(
            error.contains("model 1") && error.contains(field),
            "{field} = {value}: {error}"
        );
    }
    let edits = ObjectEdits::parse(&model_entry("pitch_deg = -180.0\nroll_deg = 180.0\n")).unwrap();
    assert!((edits.models[0].pitch_deg + 180.0).abs() < 1e-9);
    assert!((edits.models[0].roll_deg - 180.0).abs() < 1e-9);
}

#[test]
fn zero_pitch_roll_are_not_written() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("edits/objects.toml");
    let flat = ObjectEdits::parse(&model_entry("")).unwrap();
    flat.save(dir.path()).unwrap();
    let written = std::fs::read_to_string(&file).unwrap();
    assert!(
        !written.contains("pitch_deg") && !written.contains("roll_deg"),
        "{written}"
    );
    // loading and saving again changes no byte
    ObjectEdits::load(dir.path())
        .unwrap()
        .save(dir.path())
        .unwrap();
    assert_eq!(std::fs::read_to_string(&file).unwrap(), written);

    let tilted = ObjectEdits::parse(&model_entry("pitch_deg = 5.0\nroll_deg = -2.5\n")).unwrap();
    tilted.save(dir.path()).unwrap();
    assert_eq!(ObjectEdits::load(dir.path()).unwrap(), tilted);
}

#[test]
fn a_tilted_piece_lies_in_the_plane_of_its_ground() {
    let object = PlacedObject {
        id: None,
        model: "m".to_string(),
        x: 100.0,
        y: 200.0,
        yaw: 0.7,
        scale: 0.8,
    };
    let (pitch, bank) = (0.6_f64, 0.35_f64);
    assert_eq!(roll_of_bank(pitch, 0.0).to_bits(), 0.0_f64.to_bits());
    let turned = Orientation::Free {
        pitch_rad: pitch,
        roll_rad: roll_of_bank(pitch, bank),
    };
    let t = object_transform(&object, 42.5, turned, None).map(f64::from);
    let axis = |i: usize| [t[i], t[i + 1], t[i + 2]];
    let (right, up, forward) = (axis(0), axis(3), axis(6));
    let dot = |a: [f64; 3], b: [f64; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
    for (a, b) in [(right, up), (up, forward), (forward, right)] {
        assert!(dot(a, b).abs() < 1e-6, "{t:?}");
    }
    for a in [right, up, forward] {
        assert!((dot(a, a).sqrt() - 0.8).abs() < 1e-6, "{t:?}");
    }
    // the plane rises by the pitch along the heading and by the bank for every metre to the right of it on the map
    let (sin, cos) = 0.7_f64.sin_cos();
    let rise = |x: f64, z: f64| -(up[0] * x + up[2] * z) / up[1];
    assert!((rise(sin, cos) - pitch.tan()).abs() < 1e-6);
    assert!((rise(cos, -sin) - bank).abs() < 1e-6);
    // and the heading on the map is the object's own
    assert!((forward[0].atan2(forward[2]) - 0.7).abs() < 1e-6);
}
