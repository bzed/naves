// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The model table of the forest objects and how a model sits on a slope.

#![expect(
    clippy::cast_possible_truncation,
    clippy::expect_used,
    reason = "test helper code; failing loudly is the point"
)]

use naves_core::forestry::models::{FOREST_MODELS, ForestModel, ObjectKind, forest_model, seat_of};
use naves_core::heightmap::Heightmap;
use naves_core::objects::{Tilt, leaned_axes};
use naves_core::seat::{ModelBox, Seat, seat_leaning, seat_upright};

const SIZE: u32 = 64;
const CELL: f64 = 4.0;
/// The place the models stand at, in the middle of the map.
const AT: (f64, f64) = (101.0, 123.0);
const HEIGHT: f64 = 50.0;
const TOLERANCE: f64 = 0.01;

/// A plane of `HEIGHT` at `AT` that rises by `east` and `north` metres per metre.
fn plane(east: f64, north: f64) -> Heightmap {
    let h = (0..SIZE)
        .flat_map(|row| (0..SIZE).map(move |col| (col, row)))
        .map(|(col, row)| {
            let x = f64::from(col) * CELL - AT.0;
            let y = f64::from(row) * CELL - AT.1;
            (HEIGHT + x * east + y * north) as f32
        })
        .collect();
    Heightmap {
        size: SIZE,
        cell_m: CELL as f32,
        h,
    }
}

fn model(name: &str) -> &'static ForestModel {
    FOREST_MODELS
        .iter()
        .find(|m| m.path.ends_with(&format!("\\{name}.p3d")))
        .expect("the model is in the table")
}

fn close(a: f64, b: f64, tolerance: f64) {
    assert!((a - b).abs() <= tolerance, "{a} is not {b}");
}

fn slope(deg: f64) -> f64 {
    deg.to_radians().tan()
}

#[test]
fn the_table_is_found_in_any_case_and_with_either_slash() {
    let found = forest_model("DZ/Structures/Residential/Misc/Misc_DeerStand1.p3d").unwrap();
    assert_eq!(found.kind, ObjectKind::Stand);
    assert_eq!(found.loot_class, Some("Land_Misc_DeerStand1"));
    assert!(forest_model("dz\\structures\\residential\\misc\\nothing.p3d").is_none());
    for m in &FOREST_MODELS {
        assert_eq!(forest_model(m.path).map(|f| f.path), Some(m.path));
        assert_eq!(m.path, m.path.to_ascii_lowercase());
    }
    let loot: Vec<_> = FOREST_MODELS.iter().filter_map(|m| m.loot_class).collect();
    assert_eq!(
        loot,
        [
            "Land_Misc_DeerStand1",
            "Land_Misc_DeerStand2",
            "Land_Misc_FeedShack"
        ]
    );
}

#[test]
fn on_flat_ground_the_zero_is_on_the_ground() {
    let hm = plane(0.0, 0.0);
    for m in &FOREST_MODELS {
        for yaw in [0.0, 1.0, 4.0] {
            let seat = seat_of(m, AT, yaw, &hm);
            close(seat.zero_m, HEIGHT, TOLERANCE);
            close(seat.buried_m, 0.0, TOLERANCE);
            assert_eq!(seat.tilt, Tilt::default(), "{}", m.path);
        }
    }
}

#[test]
fn a_stand_on_12_degrees_does_not_hang() {
    let stand = model("misc_deerstand1");
    // yaw 0: the model's z, where the ladder is, points north
    for rise in [slope(12.0), -slope(12.0)] {
        let seat = seat_of(stand, AT, 0.0, &plane(0.0, rise));
        close(seat.zero_m, HEIGHT - 0.125, 0.02);
        close(seat.buried_m, 0.415, 0.02);
        assert_eq!(seat.tilt, Tilt::default());
    }
}

#[test]
fn a_shack_across_the_slope_is_buried_too_deep() {
    let shack = model("misc_feedshack");
    for rise in [slope(12.0), -slope(12.0)] {
        let across = seat_of(shack, AT, 0.0, &plane(rise, 0.0));
        assert!(across.buried_m > 0.6, "{}", across.buried_m);
        let along = seat_of(shack, AT, 0.0, &plane(0.0, rise));
        close(along.buried_m, 0.473, TOLERANCE);
    }
}

#[test]
fn the_outline_turns_clockwise() {
    let shack = model("misc_feedshack");
    let outline = shack.shape.outline(AT, std::f64::consts::FRAC_PI_2, 1.0);
    let north = outline.iter().map(|c| c.1).fold(f64::MIN, f64::max);
    let south = outline.iter().map(|c| c.1).fold(f64::MAX, f64::min);
    // the long end with the ladder, x = -5.378, is now to the north
    close(north - AT.1, 5.378, TOLERANCE);
    close(AT.1 - south, 2.244, TOLERANCE);
    let east = outline.iter().map(|c| c.0).fold(f64::MIN, f64::max);
    close(east - AT.0, 2.227, TOLERANCE);
    let twice = shack.shape.outline(AT, 0.0, 2.0);
    close(twice[0].0 - AT.0, -10.756, TOLERANCE);
}

#[test]
fn a_wood_pile_keeps_its_zero_on_the_ground() {
    let pile = model("misc_woodpile_forest1");
    let seat = seat_of(pile, AT, 0.0, &plane(slope(12.0), 0.0));
    close(seat.zero_m, HEIGHT, TOLERANCE);
    close(seat.buried_m, 1.243 * slope(12.0), TOLERANCE);
    assert_eq!(seat.tilt, Tilt::default());
}

#[test]
fn an_anthill_leans_by_at_most_15_degrees() {
    let hill = model("forest_anthill");
    let gentle = seat_of(hill, AT, 0.0, &plane(slope(10.0), 0.0));
    close(gentle.tilt.angle, 10.0_f64.to_radians(), 1e-4);
    // the ground rises to the east, so the anthill leans to the west
    close(gentle.tilt.azimuth, 270.0_f64.to_radians(), 1e-4);
    let steep = seat_of(hill, AT, 0.0, &plane(0.0, -slope(30.0)));
    close(steep.tilt.angle, 15.0_f64.to_radians(), 1e-9);
    close(steep.tilt.azimuth, 0.0, 1e-4);
}

/// The world position (east, up, north) of the model point `p` of a model seated by `seat`.
fn world(seat: &Seat, yaw: f64, scale: f64, p: [f64; 3]) -> [f64; 3] {
    let axes = leaned_axes(yaw, scale, seat.tilt);
    let mut out = [AT.0, seat.zero_m, AT.1];
    for (axis, value) in axes.iter().zip(p) {
        for (o, a) in out.iter_mut().zip(axis) {
            *o += a * value;
        }
    }
    out
}

#[test]
fn a_leaning_rock_has_no_hanging_edge() {
    let rock = ModelBox {
        min: [-3.0, -0.5, -3.0],
        max: [3.0, 3.5, 3.0],
    };
    let rise = slope(40.0);
    for (east, north) in [(rise, 0.0), (0.0, -rise), (rise * 0.6, rise * 0.8)] {
        for (yaw, scale) in [(0.0, 1.0), (2.3, 1.7)] {
            let hm = plane(east, north);
            let seat = seat_leaning(&rock, AT, yaw, scale, 25.0_f64.to_radians(), 0.0, &hm);
            close(seat.tilt.angle, 25.0_f64.to_radians(), 1e-9);
            assert!(seat.zero_m < HEIGHT);
            let mut touching = f64::MAX;
            for (x, z) in [(-2.1, -2.1), (2.1, -2.1), (2.1, 2.1), (-2.1, 2.1)] {
                let c = world(&seat, yaw, scale, [x, -0.5, z]);
                let gap = hm.sample_game(c[0], c[2]) - c[1];
                assert!(gap >= -TOLERANCE, "hangs by {gap}");
                touching = touching.min(gap);
            }
            // it is not lowered further than the lowest corner needs
            close(touching, 0.0, TOLERANCE);
            assert!(seat.buried_m > 0.0);
        }
    }
}

#[test]
fn a_leaning_model_is_sunk_on_flat_ground() {
    let rock = ModelBox {
        min: [-3.0, -0.1, -2.0],
        max: [3.0, 3.5, 2.0],
    };
    let seat = seat_leaning(&rock, AT, 0.7, 1.0, 0.4, 0.5, &plane(0.0, 0.0));
    close(seat.zero_m, HEIGHT - 0.5, TOLERANCE);
    close(seat.buried_m, 0.5, TOLERANCE);
    assert_eq!(seat.tilt, Tilt::default());
}

#[test]
fn a_place_at_the_edge_of_the_map_does_not_panic() {
    let hm = plane(0.1, 0.1);
    let far = f64::from(SIZE) * CELL;
    let empty = Heightmap {
        size: 0,
        cell_m: 4.0,
        h: Vec::new(),
    };
    for at in [(0.0, 0.0), (-50.0, far + 50.0), (far, far), (f64::NAN, 1.0)] {
        for m in &FOREST_MODELS {
            let _ = seat_of(m, at, 1.0, &hm);
            let _ = seat_of(m, at, 1.0, &empty);
        }
        let _ = seat_leaning(&model("forest_anthill").shape, at, 1.0, 1.0, 0.4, 0.1, &hm);
        let _ = seat_upright(&model("misc_feedrack").shape, at, 1.0, &empty);
    }
}
