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

/// The two ends of a wire piece: the transform applied to the model's points (0, 0.41, -25) and (0, 0.41, 25).
fn ends(piece: &WirePiece) -> [[f64; 3]; 2] {
    let t = piece.transform.map(f64::from);
    let col = |c: usize| [t[3 * c], t[3 * c + 1], t[3 * c + 2]];
    let (y, z, pos) = (col(1), col(2), [t[9], t[10], t[11]]);
    let at = |pz: f64| {
        let mut p = [0.0; 3];
        for i in 0..3 {
            p[i] = pos[i] + 0.41 * y[i] + pz * z[i];
        }
        p
    };
    [at(-25.0), at(25.0)]
}

fn dist(p: [f64; 3], q: [f64; 3]) -> f64 {
    (0..3).map(|i| (p[i] - q[i]).powi(2)).sum::<f64>().sqrt()
}

fn dot(u: [f64; 3], v: [f64; 3]) -> f64 {
    (0..3).map(|i| u[i] * v[i]).sum()
}

fn norm(u: [f64; 3]) -> f64 {
    dot(u, u).sqrt()
}

/// The points of `n` spans from `a` in eight directions, level (pitch 0) or at 15 degrees.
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

            let t = piece.transform.map(f64::from);
            let col = |c: usize| [t[3 * c], t[3 * c + 1], t[3 * c + 2]];
            let (x, y, z) = (col(0), col(1), col(2));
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
fn one_wire_is_on_the_map() {
    let (a, b) = ([0.0, 9.0, 0.0], [40.0, 9.0, 0.0]);
    let plain = wire_piece(a, b, false).expect("a piece");
    let on_map = wire_piece(a, b, true).expect("a piece");
    assert!(
        plain.model.ends_with("power_wire_50.p3d"),
        "{}",
        plain.model
    );
    assert!(
        on_map.model.ends_with("power_wire_50_main.p3d"),
        "{}",
        on_map.model
    );
}

#[test]
fn a_long_minor_span_is_one_piece() {
    let pieces = conductor([0.0, 9.0, 0.0], [126.0, 9.0, 0.0], LineClass::Minor, false);
    assert_eq!(pieces.len(), 1);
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
fn wire_height_subtracts_the_sag() {
    let level = |length: f64| ([0.0, 9.2, 0.0], [length, 9.2, 0.0]);
    let (a, b) = level(50.0);
    assert!((wire_height(a, b, LineClass::Minor, 0.5) - 8.38).abs() < 0.02);
    assert!((wire_height(a, b, LineClass::Minor, 0.0) - 9.2).abs() < 0.02);
    assert!((wire_height(a, b, LineClass::Minor, 1.0) - 9.2).abs() < 0.02);
    let (a, b) = level(90.0);
    assert!((wire_height(a, b, LineClass::Minor, 0.5) - 7.72).abs() < 0.02);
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
