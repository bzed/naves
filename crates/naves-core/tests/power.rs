// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The pole models and the wire pieces of the power lines: the attachment points of the game's models and the
//! transforms of the wires between them.

#![expect(
    clippy::indexing_slicing,
    reason = "test helpers index fixed-size arrays of known length"
)]

use naves_core::power::LineClass;
use naves_core::power::models::pole_model;
use naves_core::power::wires::{WirePiece, conductor, wire_height, wire_piece};

/// The world point of the model point (0, `py`, `pz`) of a piece.
fn world(piece: &WirePiece, py: f64, pz: f64) -> [f64; 3] {
    let t = piece.transform.map(f64::from);
    let (y, z) = ([t[3], t[4], t[5]], [t[6], t[7], t[8]]);
    let pos = [t[9], t[10], t[11]];
    std::array::from_fn(|i| pos[i] + py * y[i] + pz * z[i])
}

/// The two ends of a wire piece: the model's points (0, 0.41, -25) and (0, 0.41, 25) in the world.
fn ends(piece: &WirePiece) -> [[f64; 3]; 2] {
    [world(piece, 0.41, -25.0), world(piece, 0.41, 25.0)]
}

fn dist(p: [f64; 3], q: [f64; 3]) -> f64 {
    (0..3).map(|i| (p[i] - q[i]).powi(2)).sum::<f64>().sqrt()
}

fn dot(u: [f64; 3], v: [f64; 3]) -> f64 {
    (0..3).map(|i| u[i] * v[i]).sum()
}

fn cross(u: [f64; 3], v: [f64; 3]) -> [f64; 3] {
    [
        u[1] * v[2] - u[2] * v[1],
        u[2] * v[0] - u[0] * v[2],
        u[0] * v[1] - u[1] * v[0],
    ]
}

fn norm(u: [f64; 3]) -> f64 {
    dot(u, u).sqrt()
}

/// The columns (x, y, z) of a piece's transform.
fn columns(piece: &WirePiece) -> [[f64; 3]; 3] {
    let t = piece.transform.map(f64::from);
    [[t[0], t[1], t[2]], [t[3], t[4], t[5]], [t[6], t[7], t[8]]]
}

/// The points of spans from `a` in eight directions, level (pitch 0) or at 15 degrees.
fn spans(length: f64) -> Vec<([f64; 3], [f64; 3])> {
    let mut out = Vec::new();
    for pitch_deg in [0.0_f64, 15.0] {
        let pitch = pitch_deg.to_radians();
        for k in 0..8 {
            let heading = (f64::from(k) * 45.0).to_radians();
            let a = [0.0, 10.0, 0.0];
            let b = [
                length * pitch.cos() * heading.cos(),
                10.0 + length * pitch.sin(),
                length * pitch.cos() * heading.sin(),
            ];
            out.push((a, b));
        }
    }
    out
}

#[test]
fn a_wire_ends_at_its_attachment_points() {
    for length in [25.0, 50.0, 90.0] {
        for (a, b) in spans(length) {
            let piece = wire_piece(a, b, false).expect("a span of this length has a piece");
            let [end_a, end_b] = ends(&piece);
            assert!(dist(end_a, a) < 0.05, "end a {end_a:?} not at {a:?}");
            assert!(dist(end_b, b) < 0.05, "end b {end_b:?} not at {b:?}");

            let [x, y, z] = columns(&piece);
            let want = length / 50.0;
            for c in [x, y, z] {
                assert!(
                    (norm(c) - want).abs() < 1e-4,
                    "column {c:?} is not {want} long"
                );
            }
            assert!(dot(x, y).abs() < 1e-4 && dot(y, z).abs() < 1e-4 && dot(x, z).abs() < 1e-4);
            assert!(y[1] > 0.0, "the y column {y:?} must point up");
        }
    }
}

#[test]
fn the_columns_are_right_handed() {
    for length in [25.0, 50.0, 90.0] {
        for (a, b) in spans(length) {
            let piece = wire_piece(a, b, false).expect("a piece");
            let [x, y, z] = columns(&piece);
            // y x z = s * s * x_unit with s = length / 50, so cross(y, z) = s * x (the x column)
            let s = length / 50.0;
            let want = cross(y, z);
            for i in 0..3 {
                assert!(
                    (want[i] - s * x[i]).abs() < 1e-4,
                    "x {x:?} is not y x z of {y:?} and {z:?}"
                );
            }
        }
    }
}

#[test]
fn a_level_span_along_an_axis_has_no_negative_zero() {
    let negative_zero = (-0.0_f32).to_bits();
    for (a, b) in [
        ([0.0, 9.0, 0.0], [50.0, 9.0, 0.0]),
        ([0.0, 9.0, 0.0], [0.0, 9.0, 50.0]),
        ([0.0, 9.0, 0.0], [-50.0, 9.0, 0.0]),
        ([0.0, 9.0, 0.0], [0.0, 9.0, -50.0]),
    ] {
        let piece = wire_piece(a, b, false).expect("a piece");
        assert!(
            piece.transform.iter().all(|v| v.to_bits() != negative_zero),
            "negative zero in {:?}",
            piece.transform
        );
    }
}

#[test]
fn one_wire_is_on_the_map() {
    let (a, b) = ([0.0, 9.0, 0.0], [40.0, 9.0, 0.0]);
    let plain = wire_piece(a, b, false).expect("a piece");
    let on_map = wire_piece(a, b, true).expect("a piece");
    assert_eq!(
        plain.model,
        r"dz\structures_bliss\industrial\power\power_wire_50.p3d"
    );
    assert_eq!(
        on_map.model,
        r"dz\structures_bliss\industrial\power\power_wire_50_main.p3d"
    );
}

#[test]
fn a_long_minor_span_is_one_piece() {
    for length in [126.0, 130.0] {
        let pieces = conductor([0.0, 9.0, 0.0], [length, 9.0, 0.0], LineClass::Minor, false);
        assert_eq!(pieces.len(), 1, "a minor span of {length} m");
    }
}

#[test]
fn a_long_high_span_is_a_chain() {
    let (a, b) = ([0.0, 10.0, 0.0], [300.0, 10.0, 0.0]);
    let pieces = conductor(a, b, LineClass::High, false);
    assert_eq!(pieces.len(), 3);

    let ends: Vec<[[f64; 3]; 2]> = pieces.iter().map(ends).collect();
    for piece in &ends {
        let span = dist(piece[0], piece[1]);
        assert!(span <= 101.0, "piece of {span} m");
    }
    for pair in ends.windows(2) {
        assert!(
            dist(pair[0][1], pair[1][0]) < 0.05,
            "joints do not meet: {pair:?}"
        );
    }
    // the first joint lies a third of the way along the span, 6.67 m below the ends (4 * 7.5 * 1/3 * 2/3)
    let joint = ends[0][1];
    assert!((joint[0] - 100.0).abs() < 0.05, "joint at {joint:?}");
    assert!(
        (joint[1] - (10.0 - 6.67)).abs() < 0.05,
        "joint at {joint:?}"
    );
}

#[test]
fn a_sloped_chain_keeps_every_piece_within_101_m() {
    // 300 m at 15 degrees: three pieces would have joints 101.93 m apart, so the count rises
    let a = [0.0, 10.0, 0.0];
    let b = [
        300.0 * 15.0_f64.to_radians().cos(),
        10.0 + 300.0 * 15.0_f64.to_radians().sin(),
        0.0,
    ];
    let pieces = conductor(a, b, LineClass::High, false);
    assert!(pieces.len() >= 3);
    for piece in &pieces {
        let [end_a, end_b] = ends(piece);
        let span = dist(end_a, end_b);
        assert!(span <= 101.0 + 0.05, "piece of {span} m");
    }
    for pair in pieces.windows(2) {
        let [_, joint] = ends(&pair[0]);
        let [next, _] = ends(&pair[1]);
        assert!(dist(joint, next) < 0.05, "joints do not meet");
    }
}

#[test]
fn a_chain_subtracts_the_sag_of_its_pieces() {
    // 300 m level at 10 m: the joints lie at 3.33 m (a third and two thirds); each piece of 100 m sags 1.64 m more
    let (a, b) = ([0.0, 10.0, 0.0], [300.0, 10.0, 0.0]);
    assert!((wire_height(a, b, LineClass::High, 0.5) - 1.69).abs() < 0.03);
    assert!((wire_height(a, b, LineClass::High, 1.0 / 6.0) - 5.02).abs() < 0.03);
    assert!((wire_height(a, b, LineClass::High, 0.0) - 10.0).abs() < 0.03);
    assert!((wire_height(a, b, LineClass::High, 1.0) - 10.0).abs() < 0.03);
}

/// The curve of the transformed model of the pieces of a span from `a` to `b`: for each piece, the sagged points at
/// chord shares `u = i / 2000` (the model's z from -25 to 25, its sag along its y column), each as the horizontal
/// share of the way along the span (`tau`) and the height of the point.
fn curve(pieces: &[WirePiece], a: [f64; 3], b: [f64; 3]) -> Vec<(f64, f64)> {
    let (de, dn) = (b[0] - a[0], b[2] - a[2]);
    let horizontal_sq = de * de + dn * dn;
    let mut out = Vec::new();
    for piece in pieces {
        for i in 0..=2000 {
            let u = f64::from(i) / 2000.0;
            let pz = (2.0 * u - 1.0) * 25.0;
            let py = 0.41 - 0.82 * (1.0 - (pz / 25.0).powi(2));
            let w = world(piece, py, pz);
            let tau = ((w[0] - a[0]) * de + (w[2] - a[2]) * dn) / horizontal_sq;
            out.push((tau, w[1]));
        }
    }
    out
}

#[test]
fn the_height_is_the_curve_at_its_place_on_the_map() {
    // t is the horizontal share of the way along the span: the wire's height there is compared with the sagged
    // curve of the transformed model at the same place (the sampled point nearest to t), uphill and downhill
    for degrees in [15.0_f64, 30.0] {
        let pitch = degrees.to_radians();
        for (length, class) in [(90.0, LineClass::Minor), (300.0, LineClass::High)] {
            let (run, rise) = (length * pitch.cos(), length * pitch.sin());
            for uphill in [true, false] {
                let (a, b) = if uphill {
                    ([0.0, 10.0, 0.0], [run, 10.0 + rise, 0.0])
                } else {
                    ([0.0, 10.0 + rise, 0.0], [run, 10.0, 0.0])
                };
                let samples = curve(&conductor(a, b, class, false), a, b);
                for t in [0.1, 0.25, 0.5, 0.75, 0.9] {
                    let (tau, curve_height) = samples
                        .iter()
                        .copied()
                        .min_by(|p, q| (p.0 - t).abs().total_cmp(&(q.0 - t).abs()))
                        .expect("the curve has points");
                    let height = wire_height(a, b, class, t);
                    assert!(
                        (height - curve_height).abs() < 0.02,
                        "{degrees} degrees, {length} m, uphill {uphill}, t {t}: height {height} against \
                         the curve {curve_height} at the share {tau}"
                    );
                }
            }
        }
    }
}

#[test]
fn non_finite_heights_are_nan() {
    let (a, b) = ([0.0, 10.0, 0.0], [50.0, 10.0, 0.0]);
    assert!(wire_height([f64::NAN, 10.0, 0.0], b, LineClass::Minor, 0.5).is_nan());
    assert!(wire_height(a, [50.0, f64::INFINITY, 0.0], LineClass::Minor, 0.5).is_nan());
    assert!(wire_height(a, b, LineClass::High, f64::NAN).is_nan());
    let far = [f64::INFINITY, 10.0, 0.0];
    assert!(wire_height(a, far, LineClass::High, 0.5).is_nan());
    // no horizontal part: there is no place on the map for the wire
    assert!(wire_height([0.0, 0.0, 0.0], [0.0, 10.0, 0.0], LineClass::Minor, 0.5).is_nan());
}

#[test]
fn a_height_outside_the_span_is_nan() {
    let a = [0.0, 10.0, 0.0];
    // one piece, one piece of a high line, and a chain
    for (b, class) in [
        ([50.0, 12.0, 0.0], LineClass::Minor),
        ([50.0, 12.0, 0.0], LineClass::High),
        ([300.0, 10.0, 0.0], LineClass::High),
    ] {
        for t in [-0.5, -1e-9, 1.0 + 1e-9, 1.5] {
            let height = wire_height(a, b, class, t);
            assert!(height.is_nan(), "{b:?} {class:?} at {t}: {height}");
        }
        for t in [0.0, 1.0] {
            assert!(wire_height(a, b, class, t).is_finite(), "{b:?} at {t}");
        }
    }
}

#[test]
fn degenerate_wires_are_none() {
    let p = [3.0, 9.0, 4.0];
    assert!(wire_piece(p, p, false).is_none());
    assert!(wire_piece([0.0, 0.0, 0.0], [0.0, 10.0, 0.0], false).is_none());
    assert!(wire_piece([f64::NAN, 0.0, 0.0], [1.0, 0.0, 0.0], false).is_none());
    assert!(wire_piece([0.0, 0.0, 0.0], [f64::INFINITY, 0.0, 0.0], true).is_none());
    assert_eq!(
        conductor(
            [f64::NAN, 0.0, 0.0],
            [1.0, 0.0, 0.0],
            LineClass::High,
            false
        ),
        Vec::new()
    );
}

#[test]
fn the_table_finds_models_in_any_case() {
    assert!(pole_model("DZ/Structures_Bliss/Industrial/Power/Power_Pole_Wood5.p3d").is_some());
    assert!(
        pole_model("dz\\structures_bliss\\industrial\\power\\power_pole_wood4_a.P3D").is_some()
    );
    assert!(pole_model("x.p3d").is_none());
}

#[test]
fn the_model_paths_are_as_in_the_catalog() {
    let model = pole_model("DZ/Structures_Bliss/Industrial/Power/Power_Pole_Wood5.p3d")
        .expect("a table entry");
    assert_eq!(
        model.path,
        r"dz\structures_bliss\industrial\power\power_pole_wood5.p3d"
    );
}
