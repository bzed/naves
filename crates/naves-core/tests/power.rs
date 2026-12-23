// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The pole models and the wire pieces of the power lines: the attachment points of the game's models and the
//! transforms of the wires between them.

#![expect(
    clippy::indexing_slicing,
    clippy::expect_used,
    clippy::panic,
    reason = "test helpers index slices of known length and fail loudly"
)]

use naves_core::heightmap::{Heightmap, MapGeo};
use naves_core::power::LineClass;
use naves_core::power::lines::{LineSite, PowerLine, SiteKind, power_lines};
use naves_core::power::models::pole_model;
use naves_core::power::poles::{Arm, Pole, PoleGround, PowerNet, place_poles};
use naves_core::power::wires::{WirePiece, conductor, wire_height, wire_piece};
use naves_core::project::Project;
use naves_core::surround::{BuiltLine, KeepKind, KeptShape, LineKind, Outline, Surroundings};
use naves_formats::osm::{Node, OsmData, Way};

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
    // the first joint lies a third of the way along the span, 4 m below the ends (4 * 4.5 * 1/3 * 2/3)
    let joint = ends[0][1];
    assert!((joint[0] - 100.0).abs() < 0.05, "joint at {joint:?}");
    assert!((joint[1] - (10.0 - 4.0)).abs() < 0.05, "joint at {joint:?}");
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
fn a_chain_follows_its_curve_between_the_joints() {
    // 300 m level at 10 m: the joints lie at 6 m (a third and two thirds); each piece of 100 m sags 0.5 m more
    let (a, b) = ([0.0, 10.0, 0.0], [300.0, 10.0, 0.0]);
    assert!((wire_height(a, b, LineClass::High, 1.0 / 6.0) - 7.5).abs() < 0.01);
    assert!((wire_height(a, b, LineClass::High, 0.0) - 10.0).abs() < 0.01);
    assert!((wire_height(a, b, LineClass::High, 1.0) - 10.0).abs() < 0.01);
}

#[test]
fn a_300_m_span_sags_4_5_m() {
    let (a, b) = ([0.0, 10.0, 0.0], [300.0, 10.0, 0.0]);
    let middle = wire_height(a, b, LineClass::High, 0.5);
    assert!((middle - 5.5).abs() < 0.01, "{middle}");
}

/// The end of a span of `length` that rises by `percent` of its horizontal part, from (0, 10, 0).
fn sloped(length: f64, percent: f64) -> [f64; 3] {
    let run = length / (percent / 100.0).hypot(1.0);
    [run, 10.0 + run * percent / 100.0, 0.0]
}

/// The point of the curve of a large line at the share `t` of the way from `a` to `b`, with a sag of `share` of
/// the span.
fn on_curve(a: [f64; 3], b: [f64; 3], share: f64, t: f64) -> [f64; 3] {
    let mut p: [f64; 3] = std::array::from_fn(|i| a[i] + t * (b[i] - a[i]));
    p[1] -= 4.0 * share * dist(a, b) * t * (1.0 - t);
    p
}

#[test]
fn a_piece_of_a_large_line_ends_on_its_points() {
    for degrees in [0.0_f64, 15.0, 30.0] {
        let pitch = degrees.to_radians();
        for length in [40.0, 100.0, 150.0, 300.0, 332.0] {
            let a = [0.0, 10.0, 0.0];
            let b = [length * pitch.cos(), 10.0 + length * pitch.sin(), 0.0];
            let pieces = conductor(a, b, LineClass::High, false);
            let count = f64::from(u32::try_from(pieces.len()).expect("few pieces"));
            for (i, piece) in pieces.iter().enumerate() {
                let i = f64::from(u32::try_from(i).expect("few pieces"));
                let [from, to] = ends(piece);
                let want_from = on_curve(a, b, 0.015, i / count);
                let want_to = on_curve(a, b, 0.015, (i + 1.0) / count);
                assert!(
                    dist(from, want_from) < 0.01 && dist(to, want_to) < 0.01,
                    "{degrees} degrees, {length} m, piece {i}: {from:?}..{to:?} not {want_from:?}..{want_to:?}"
                );
                // width and length as ever, the height by the sag of the curve over the piece
                let chord = dist(from, to);
                let flat = (to[0] - from[0]) / chord;
                let [wide, high, along] = columns(piece).map(norm);
                let height = 0.015 * length / (count * count) * flat / 0.82;
                assert!((wide - chord / 50.0).abs() < 1e-4 && (along - chord / 50.0).abs() < 1e-4);
                assert!(
                    (high - height).abs() < 1e-4,
                    "{degrees} degrees, {length} m: height scale {high}, not {height}"
                );
            }
        }
    }
}

/// The world direction of the wire at the start (`z` = -25) or end (`z` = 25) of a piece, from the parabola of the
/// model: y = 0.41 - 0.82 (1 - (z/25)^2).
fn tangent(piece: &WirePiece, z: f64) -> [f64; 3] {
    let [_, y, along] = columns(piece);
    let slope = 0.82 * 2.0 * z / 625.0;
    std::array::from_fn(|i| along[i] + slope * y[i])
}

/// The largest turn between neighbouring pieces at their joint, in degrees.
fn worst_turn(pieces: &[WirePiece]) -> f64 {
    assert!(pieces.len() > 1, "a chain");
    pieces
        .windows(2)
        .map(|pair| {
            let (u, v) = (tangent(&pair[0], 25.0), tangent(&pair[1], -25.0));
            (dot(u, v) / (norm(u) * norm(v)))
                .clamp(-1.0, 1.0)
                .acos()
                .to_degrees()
        })
        .fold(0.0, f64::max)
}

#[test]
fn the_joints_of_a_chain_are_smooth() {
    let a = [0.0, 10.0, 0.0];
    for length in [150.0, 300.0, 332.0] {
        for percent in [0.0, 20.0] {
            let turn = worst_turn(&conductor(
                a,
                sloped(length, percent),
                LineClass::High,
                false,
            ));
            assert!(turn < 0.5, "{length} m at {percent} %: {turn} degrees");
        }
    }
}

/// The old chain: pieces of at most 101 m, evenly scaled, on a curve with a sag of 2.5 % of the span.
#[test]
fn an_evenly_scaled_chain_has_a_kink() {
    let a = [0.0, 10.0, 0.0];
    for (length, pieces, least) in [(150.0, 2_u32, 1.5), (300.0, 3, 3.0), (332.0, 4, 3.0)] {
        let b = [length, 10.0, 0.0];
        let chain: Vec<WirePiece> = (0..pieces)
            .map(|i| {
                let at = |k: u32| on_curve(a, b, 0.025, f64::from(k) / f64::from(pieces));
                wire_piece(at(i), at(i + 1), false).expect("a piece")
            })
            .collect();
        let turn = worst_turn(&chain);
        assert!(turn > least, "{length} m: only {turn} degrees");
    }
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
fn wire_height_is_the_lowest_of_the_transforms() {
    // the parabolas of the model through the transforms, against wire_height at the same place on the map
    let a = [0.0, 10.0, 0.0];
    for length in [60.0, 100.0, 150.0, 300.0, 332.0] {
        for percent in [-30.0, -20.0, 0.0, 2.5, 20.0, 30.0] {
            let b = sloped(length, percent);
            let samples = curve(&conductor(a, b, LineClass::High, false), a, b);
            let mut lowest = f64::INFINITY;
            for pair in samples.windows(2) {
                let [(t0, h0), (t1, h1)] = [pair[0], pair[1]];
                lowest = lowest.min(h0).min(h1);
                let t = f64::midpoint(t0, t1);
                if !(0.0..=1.0).contains(&t) {
                    continue;
                }
                let height = wire_height(a, b, LineClass::High, t);
                assert!(
                    (height - f64::midpoint(h0, h1)).abs() < 0.01,
                    "{length} m at {percent} %, t {t}: {height} against {h0}"
                );
            }
            let least = (0..=4000)
                .map(|i| wire_height(a, b, LineClass::High, f64::from(i) / 4000.0))
                .fold(f64::INFINITY, f64::min);
            assert!(
                (least - lowest).abs() < 0.01,
                "{length} m at {percent} %: lowest {least}, the pieces {lowest}"
            );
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

// --- lines from OpenStreetMap ---------------------------------------------------------------------------------

fn frame() -> MapGeo {
    MapGeo::new(&Project::new("P", 47.55, 12.975, 2000.0)).expect("a frame")
}

/// Synthetic OpenStreetMap data, placed in map metres.
#[derive(Default, Clone)]
struct Scene(OsmData);

impl Scene {
    fn put(&mut self, id: i64, x: f64, y: f64, tags: &[(&str, &str)]) {
        let (lat, lon) = frame().to_geo(x, y).expect("a place");
        self.0.nodes.insert(
            id,
            Node {
                id,
                lat,
                lon,
                tags: tags
                    .iter()
                    .map(|(k, v)| ((*k).to_string(), (*v).to_string()))
                    .collect(),
            },
        );
    }

    fn node(&mut self, id: i64, x: f64, y: f64) {
        self.put(id, x, y, &[]);
    }

    fn pole(&mut self, id: i64, x: f64, y: f64) {
        self.put(id, x, y, &[("power", "pole")]);
    }

    fn way(&mut self, id: i64, power: &str, nodes: &[i64]) {
        self.0.ways.insert(
            id,
            Way {
                id,
                nodes: nodes.to_vec(),
                tags: [("power".to_string(), power.to_string())].into(),
            },
        );
    }

    fn minor(&mut self, id: i64, nodes: &[i64]) {
        self.way(id, "minor_line", nodes);
    }

    fn lines(&self) -> Vec<PowerLine> {
        power_lines(&self.0, &frame())
    }
}

fn ids(line: &PowerLine) -> Vec<String> {
    line.sites.iter().map(|s| s.id.to_string()).collect()
}

fn kinds(line: &PowerLine) -> Vec<SiteKind> {
    line.sites.iter().map(|s| s.kind).collect()
}

fn lengths(line: &PowerLine) -> Vec<f64> {
    line.sites
        .windows(2)
        .map(|w| (w[1].at.0 - w[0].at.0).hypot(w[1].at.1 - w[0].at.1))
        .collect()
}

fn near(site: &LineSite, x: f64, y: f64) -> bool {
    (site.at.0 - x).hypot(site.at.1 - y) < 0.01
}

fn only(mut lines: Vec<PowerLine>) -> PowerLine {
    assert_eq!(lines.len(), 1, "{lines:#?}");
    lines.remove(0)
}

fn all_ids(lines: &[PowerLine]) -> Vec<String> {
    lines.iter().flat_map(ids).collect()
}

#[test]
fn mapped_poles_are_sites() {
    let mut s = Scene::default();
    s.pole(1, 100.0, 100.0);
    s.pole(2, 140.0, 100.0);
    s.pole(3, 180.0, 100.0);
    s.minor(10, &[1, 2, 3]);
    let line = only(s.lines());
    assert_eq!(line.class, LineClass::Minor);
    assert_eq!(line.way, 10);
    assert_eq!(
        ids(&line),
        ["power/node/1/0", "power/node/2/0", "power/node/3/0"]
    );
    assert_eq!(
        kinds(&line),
        [SiteKind::End, SiteKind::Mapped, SiteKind::End]
    );
    assert!(near(&line.sites[1], 140.0, 100.0));
}

/// A line of 2 x 40 m that turns by `degrees` at its untagged middle node.
fn turned(degrees: f64) -> PowerLine {
    let mut s = Scene::default();
    let turn = degrees.to_radians();
    s.node(1, 100.0, 100.0);
    s.node(2, 140.0, 100.0);
    s.node(3, 140.0 + 40.0 * turn.cos(), 100.0 + 40.0 * turn.sin());
    s.minor(10, &[1, 2, 3]);
    only(s.lines())
}

#[test]
fn an_untagged_straight_node_is_none() {
    assert_eq!(ids(&turned(4.0)), ["power/node/1/0", "power/node/3/0"]);
}

#[test]
fn an_untagged_bend_is_one() {
    let line = turned(6.0);
    assert_eq!(kinds(&line), [SiteKind::End, SiteKind::Bend, SiteKind::End]);
    assert_eq!(line.sites[1].id.to_string(), "power/node/2/0");
}

#[test]
fn a_297_m_span_of_a_small_line_gets_three_poles() {
    let mut s = Scene::default();
    s.pole(1, 100.0, 100.0);
    s.pole(2, 397.0, 100.0);
    s.minor(10, &[1, 2]);
    let line = only(s.lines());
    assert_eq!(
        ids(&line),
        [
            "power/node/1/0",
            "power/way/10/after/1/1",
            "power/way/10/after/1/2",
            "power/way/10/after/1/3",
            "power/node/2/0"
        ]
    );
    assert_eq!(
        kinds(&line),
        [
            SiteKind::End,
            SiteKind::Added,
            SiteKind::Added,
            SiteKind::Added,
            SiteKind::End
        ]
    );
    for span in lengths(&line) {
        assert!((span - 74.25).abs() < 0.01, "a span of {span} m");
    }
}

#[test]
fn a_300_m_span_of_a_large_line_gets_none() {
    let mut s = Scene::default();
    s.node(1, 100.0, 100.0);
    s.node(2, 400.0, 100.0);
    s.way(10, "line", &[1, 2]);
    let line = only(s.lines());
    assert_eq!(line.class, LineClass::High);
    assert_eq!(line.sites.len(), 2);
}

#[test]
fn crowded_poles_are_thinned() {
    let mut s = Scene::default();
    let nodes: Vec<i64> = (0..10).collect();
    for &i in &nodes {
        #[expect(clippy::cast_precision_loss, reason = "a small test index")]
        let x = 100.0 + 12.0 * i as f64;
        s.pole(i, x, 100.0);
    }
    s.minor(10, &nodes);
    let line = only(s.lines());
    let spans = lengths(&line);
    // every span is at least 20 m, or the end of the line is at one side
    for (i, span) in spans.iter().enumerate() {
        assert!(
            *span >= 20.0 - 0.01 || i + 1 == spans.len(),
            "a span of {span} m in {spans:?}"
        );
    }
    assert_eq!(line.sites.len(), 6, "{spans:?}");
    assert_eq!(ids(&line)[1], "power/node/2/0");
}

#[test]
fn a_crowded_pole_at_a_bend_stays() {
    let mut s = Scene::default();
    s.pole(1, 100.0, 100.0);
    s.pole(2, 112.0, 100.0);
    s.pole(3, 112.0, 112.0);
    s.pole(4, 112.0, 124.0);
    s.minor(10, &[1, 2, 3, 4]);
    let line = only(s.lines());
    assert!(
        ids(&line).contains(&"power/node/2/0".to_string()),
        "{line:?}"
    );
}

#[test]
fn two_ways_make_one_line() {
    let mut s = Scene::default();
    s.pole(1, 100.0, 100.0);
    s.pole(2, 140.0, 100.0);
    s.pole(3, 180.0, 100.0);
    s.minor(20, &[1, 2]);
    s.minor(10, &[3, 2]);
    let line = only(s.lines());
    assert_eq!(line.way, 10);
    assert_eq!(
        ids(&line),
        ["power/node/1/0", "power/node/2/0", "power/node/3/0"]
    );
    assert_eq!(line.sites[1].kind, SiteKind::Mapped);
}

#[test]
fn three_ends_make_a_joint() {
    let mut s = Scene::default();
    s.pole(1, 200.0, 200.0);
    s.pole(2, 160.0, 200.0);
    s.pole(3, 240.0, 200.0);
    s.pole(4, 200.0, 240.0);
    s.minor(10, &[2, 1]);
    s.minor(20, &[1, 3]);
    s.minor(30, &[4, 1]);
    let lines = s.lines();
    assert_eq!(lines.len(), 3);
    for (line, way) in lines.iter().zip([10, 20, 30]) {
        assert_eq!(line.way, way);
        let joint = line
            .sites
            .iter()
            .find(|s| s.kind == SiteKind::Joint)
            .expect("a joint");
        assert_eq!(joint.id.to_string(), format!("power/node/1/way/{way}/0"));
        assert!(near(joint, 200.0, 200.0));
    }
}

#[test]
fn a_branch_in_the_middle_of_a_way_makes_a_joint() {
    let mut s = Scene::default();
    s.pole(1, 100.0, 200.0);
    s.pole(2, 140.0, 200.0);
    s.pole(3, 180.0, 200.0);
    s.pole(4, 140.0, 240.0);
    s.minor(10, &[1, 2, 3]);
    s.minor(20, &[4, 2]);
    let lines = s.lines();
    assert_eq!(lines.len(), 3);
    let joints: Vec<String> = all_ids(&lines)
        .into_iter()
        .filter(|id| id.starts_with("power/node/2/"))
        .collect();
    // the two pieces of way 10 at the joint have their own ids
    assert_eq!(
        joints,
        [
            "power/node/2/way/10/0",
            "power/node/2/way/10/1",
            "power/node/2/way/20/0"
        ]
    );
}

#[test]
fn a_small_line_at_a_tower_is_a_joint() {
    let mut s = Scene::default();
    s.pole(1, 100.0, 200.0);
    s.put(2, 140.0, 200.0, &[("power", "tower")]);
    s.pole(3, 180.0, 200.0);
    s.pole(4, 140.0, 240.0);
    s.way(10, "line", &[1, 2, 3]);
    s.minor(20, &[4, 2]);
    let lines = s.lines();
    // the large line is cut there too
    assert_eq!(lines.len(), 3);
    assert_eq!(
        lines.iter().map(|l| l.class).collect::<Vec<_>>(),
        [LineClass::Minor, LineClass::High, LineClass::High]
    );
    for line in &lines {
        assert!(kinds(line).contains(&SiteKind::Joint), "{line:?}");
    }
}

#[test]
fn a_line_over_the_edge_is_cut() {
    let size = frame().map_size_m();
    let mut s = Scene::default();
    s.node(1, -50.0, 100.0);
    s.pole(2, 40.0, 100.0);
    s.node(3, size + 50.0, 100.0);
    s.minor(10, &[1, 2, 3]);
    let line = only(s.lines());
    let first = line.sites.first().expect("a site");
    let last = line.sites.last().expect("a site");
    assert_eq!(
        (first.kind, last.kind),
        (SiteKind::MapEdge, SiteKind::MapEdge)
    );
    assert_eq!(first.id.to_string(), "power/way/10/edge/2/0");
    assert_eq!(last.id.to_string(), "power/way/10/edge/2/1");
    assert!(near(first, 1.0, 100.0), "{first:?}");
    assert!(near(last, size - 1.0, 100.0), "{last:?}");
    for site in &line.sites {
        assert!((1.0 - 0.01..=size - 1.0 + 0.01).contains(&site.at.0));
    }
}

#[test]
fn a_mapped_pole_near_the_edge_takes_the_place_of_the_cut() {
    // the cut 1 m inside the edge lies 1.7 m from the last pole: no second pole beside it (on the Berchtesgaden
    // example two poles stood 1.3 m apart, with wires between them)
    let size = frame().map_size_m();
    let mut s = Scene::default();
    s.pole(1, size - 40.0, 100.0);
    s.pole(2, size - 2.7, 100.0);
    s.node(3, size + 50.0, 100.0);
    s.minor(10, &[1, 2, 3]);
    let line = only(s.lines());
    assert_eq!(ids(&line), ["power/node/1/0", "power/node/2/0"]);
    assert_eq!(kinds(&line), [SiteKind::End, SiteKind::MapEdge]);
}

#[test]
fn a_far_edge_keeps_its_own_pole() {
    let size = frame().map_size_m();
    let mut s = Scene::default();
    s.pole(1, size - 80.0, 100.0);
    s.pole(2, size - 30.0, 100.0);
    s.node(3, size + 50.0, 100.0);
    s.minor(10, &[1, 2, 3]);
    let line = only(s.lines());
    assert_eq!(
        ids(&line),
        ["power/node/1/0", "power/node/2/0", "power/way/10/edge/2/0"]
    );
}

#[test]
fn a_line_that_leaves_the_map_and_comes_back_is_two_lines() {
    let mut s = Scene::default();
    s.pole(1, 40.0, 100.0);
    s.node(2, -40.0, 120.0);
    s.pole(3, 40.0, 140.0);
    s.minor(10, &[1, 2, 3]);
    let lines = s.lines();
    assert_eq!(lines.len(), 2);
    for line in &lines {
        assert!(kinds(line).contains(&SiteKind::MapEdge));
        assert!(line.sites.iter().all(|s| s.at.0 >= 1.0 - 0.01));
    }
}

#[test]
fn a_line_that_only_crosses_a_corner_is_kept() {
    // both nodes outside, the segment between them on the map
    let mut s = Scene::default();
    s.node(1, -20.0, 60.0);
    s.node(2, 60.0, -20.0);
    s.minor(10, &[1, 2]);
    let line = only(s.lines());
    assert_eq!(kinds(&line), [SiteKind::MapEdge, SiteKind::MapEdge]);
}

#[test]
fn a_joint_outside_the_map_joins_nothing() {
    let mut s = Scene::default();
    s.node(1, -30.0, 200.0);
    s.pole(2, 40.0, 200.0);
    s.pole(3, 40.0, 240.0);
    s.pole(4, 40.0, 160.0);
    s.minor(10, &[2, 1]);
    s.minor(20, &[3, 1]);
    s.minor(30, &[4, 1]);
    let lines = s.lines();
    assert_eq!(lines.len(), 3);
    for line in &lines {
        assert_eq!(line.sites.len(), 2);
        assert!(!kinds(line).contains(&SiteKind::Joint), "{line:?}");
        assert!(kinds(line).contains(&SiteKind::MapEdge), "{line:?}");
    }
}

#[test]
fn a_ring_without_a_joint_starts_and_ends_at_one_pole() {
    let mut s = Scene::default();
    s.node(4, 100.0, 100.0);
    s.node(2, 160.0, 100.0);
    s.node(3, 160.0, 160.0);
    s.node(1, 100.0, 160.0);
    s.minor(10, &[4, 2, 3, 1, 4]);
    let line = only(s.lines());
    let got = ids(&line);
    assert_eq!(got.len(), 5, "{got:?}");
    assert_eq!(got.first().map(String::as_str), Some("power/node/1/0"));
    assert_eq!(got.first(), got.last());
    assert!(lengths(&line).iter().all(|l| *l > 1.0));
}

#[test]
fn a_loop_at_a_joint_has_a_site_between() {
    // a gentle loop: no node of it bends by more than 5 degrees except the one at the joint
    let mut s = Scene::default();
    let count = 100_u32;
    let nodes: Vec<i64> = (0..count).map(i64::from).collect();
    for i in 0..count {
        let a = f64::from(i) / f64::from(count) * std::f64::consts::TAU;
        s.node(i64::from(i), 300.0 + 30.0 * a.cos(), 300.0 + 30.0 * a.sin());
    }
    let mut ring = nodes.clone();
    ring.push(0);
    s.minor(10, &ring);
    let alone = only(s.lines());
    assert!(alone.sites.len() >= 3, "{alone:?}");
    assert!(lengths(&alone).iter().all(|l| *l > 1.0));

    s.pole(500, 390.0, 300.0);
    s.minor(20, &[0, 500]);
    let lines = s.lines();
    for line in &lines {
        assert!(line.sites.len() >= 2);
        assert!(lengths(line).iter().all(|l| *l > 1.0), "{line:?}");
    }
}

#[test]
fn a_way_that_crosses_itself_has_a_joint() {
    let mut s = Scene::default();
    s.pole(1, 100.0, 100.0);
    s.pole(2, 140.0, 140.0);
    s.pole(3, 180.0, 140.0);
    s.pole(4, 180.0, 100.0);
    s.pole(6, 100.0, 180.0);
    s.minor(10, &[1, 2, 3, 4, 2, 6]);
    let lines = s.lines();
    assert_eq!(lines.len(), 3, "{lines:#?}");
    let mut joint: Vec<String> = all_ids(&lines)
        .into_iter()
        .filter(|id| id.starts_with("power/node/2/"))
        .collect();
    joint.sort();
    assert_eq!(
        joint,
        [
            "power/node/2/way/10/0",
            "power/node/2/way/10/1",
            "power/node/2/way/10/2",
            "power/node/2/way/10/3"
        ]
    );
}

#[test]
fn two_ways_sharing_both_ends_make_a_ring() {
    let mut s = Scene::default();
    s.pole(1, 100.0, 100.0);
    s.pole(2, 160.0, 100.0);
    s.pole(3, 130.0, 140.0);
    s.pole(4, 130.0, 60.0);
    s.minor(10, &[1, 3, 2]);
    s.minor(20, &[1, 4, 2]);
    let line = only(s.lines());
    assert_eq!(line.sites.len(), 5);
    assert_eq!(line.sites.first(), line.sites.last());
}

#[test]
fn a_way_mapped_twice_is_one_line() {
    let mut s = Scene::default();
    s.pole(1, 100.0, 100.0);
    s.pole(2, 160.0, 100.0);
    s.minor(10, &[1, 2]);
    s.minor(20, &[2, 1]);
    let line = only(s.lines());
    assert_eq!((line.way, line.sites.len()), (10, 2));
}

#[test]
fn odd_ways_make_no_empty_span() {
    let mut s = Scene::default();
    s.pole(1, 100.0, 100.0);
    s.pole(2, 160.0, 100.0);
    // 0.3 m beside node 2
    s.node(3, 160.3, 100.0);
    s.pole(4, 220.0, 100.0);
    s.node(5, 300.0, 300.0);
    s.node(6, 300.1, 300.0);
    // a node twice, a repeated point, one node, a way without length, a closed way of two nodes
    s.minor(10, &[1, 1, 2, 3, 4]);
    s.minor(20, &[5]);
    s.minor(30, &[5, 6]);
    s.minor(40, &[]);
    s.minor(50, &[1, 2, 1]);
    let line = only(no_empty_span(s.lines()));
    assert_eq!(
        ids(&line),
        ["power/node/1/0", "power/node/2/0", "power/node/4/0"]
    );

    // two poles at one spot and a node 0.3 m beside them, between them in the way
    let mut s = Scene::default();
    s.pole(1, 100.0, 100.0);
    s.pole(2, 100.0, 100.0);
    s.node(3, 100.3, 100.0);
    s.minor(10, &[1, 3, 2]);
    assert_eq!(no_empty_span(s.lines()), Vec::new());
    s.pole(7, 60.0, 100.0);
    s.pole(8, 140.0, 100.0);
    s.minor(10, &[7, 1, 3, 2, 8]);
    let line = only(no_empty_span(s.lines()));
    assert_eq!(
        ids(&line),
        ["power/node/7/0", "power/node/1/0", "power/node/8/0"]
    );
}

fn no_empty_span(lines: Vec<PowerLine>) -> Vec<PowerLine> {
    for line in &lines {
        assert!(line.sites.len() >= 2, "{line:?}");
        assert!(lengths(line).iter().all(|l| *l >= 0.5), "{line:?}");
    }
    lines
}

#[test]
fn close_nodes_in_a_row_do_not_collapse() {
    // 40 nodes every 0.4 m, numbered upwards and downwards along the way
    for upwards in [true, false] {
        let mut s = Scene::default();
        let nodes: Vec<i64> = (0..40).collect();
        for &i in &nodes {
            let along = if upwards { i } else { 39 - i };
            #[expect(clippy::cast_precision_loss, reason = "a small test index")]
            let x = 100.0 + 0.4 * along as f64;
            s.node(i, x, 100.0);
        }
        s.minor(10, &nodes);
        let line = only(no_empty_span(s.lines()));
        let length: f64 = lengths(&line).iter().sum();
        assert!(length > 14.0, "{length} m are left of 15.6 m");
    }
}

#[test]
fn a_pole_and_a_joint_keep_their_ids() {
    // node 1 is a plain node 0.3 m beside the joint 9 and beside the pole 8
    let mut s = Scene::default();
    s.node(1, 200.3, 200.0);
    s.node(9, 200.0, 200.0);
    s.pole(2, 160.0, 200.0);
    s.pole(3, 240.0, 200.0);
    s.pole(4, 200.0, 240.0);
    s.minor(10, &[2, 9]);
    s.minor(20, &[9, 1, 3]);
    s.minor(30, &[4, 9]);
    let lines = no_empty_span(s.lines());
    assert_eq!(lines.len(), 3);
    for line in &lines {
        assert!(
            ids(line)
                .iter()
                .any(|id| id.starts_with("power/node/9/way/")),
            "{line:?}"
        );
    }

    let mut s = Scene::default();
    s.pole(2, 160.0, 200.0);
    s.node(1, 200.3, 200.0);
    s.pole(8, 200.0, 200.0);
    s.pole(3, 240.0, 200.0);
    s.minor(10, &[2, 8, 1, 3]);
    assert_eq!(
        ids(&only(s.lines())),
        ["power/node/2/0", "power/node/8/0", "power/node/3/0"]
    );
}

/// Nodes from `first` on along a curve from (`x`, `y`), `step` m apart, turning by `degrees` at each.
fn curve_nodes(
    s: &mut Scene,
    first: i64,
    count: i64,
    step: f64,
    degrees: f64,
    (mut x, mut y): (f64, f64),
    pole: bool,
) -> Vec<(f64, f64)> {
    let mut heading = 0.0_f64;
    let mut out = Vec::new();
    for id in first..first + count {
        if pole {
            s.pole(id, x, y);
        } else {
            s.node(id, x, y);
        }
        out.push((x, y));
        x += step * heading.cos();
        y += step * heading.sin();
        heading += degrees.to_radians();
    }
    out
}

/// How far `p` is from the line through the sites.
fn off(line: &PowerLine, p: (f64, f64)) -> f64 {
    line.sites
        .windows(2)
        .map(|w| {
            let (a, b) = (w[0].at, w[1].at);
            let (dx, dy) = (b.0 - a.0, b.1 - a.1);
            let t = (((p.0 - a.0) * dx + (p.1 - a.1) * dy) / (dx * dx + dy * dy)).clamp(0.0, 1.0);
            (p.0 - a.0 - t * dx).hypot(p.1 - a.1 - t * dy)
        })
        .fold(f64::INFINITY, f64::min)
}

#[test]
fn a_gradual_curve_keeps_its_shape() {
    // 4 degrees at each node: every second one has turned by 8 since the last pole. All of a span of length L
    // lies within 5 degrees of its first stretch, so it is at most L * tan(5) / 2 from the chord: with L up to
    // 24 m that is 1.05 m
    let mut s = Scene::default();
    let nodes = curve_nodes(&mut s, 1, 24, 12.0, 4.0, (100.0, 100.0), false);
    s.minor(10, &(1..=24).collect::<Vec<_>>());
    let line = only(s.lines());
    for p in nodes {
        assert!(off(&line, p) < 1.05, "{p:?} is {} m off", off(&line, p));
    }
    assert!(lengths(&line).iter().all(|l| *l < 24.1), "{line:?}");
}

#[test]
fn thinning_does_not_cut_a_curve() {
    // poles every 3 m, turning by 4.5 degrees each
    let mut s = Scene::default();
    let nodes = curve_nodes(&mut s, 1, 21, 3.0, 4.5, (100.0, 100.0), true);
    s.minor(10, &(1..=21).collect::<Vec<_>>());
    let line = only(s.lines());
    for p in nodes {
        assert!(off(&line, p) < 0.5, "{p:?} is {} m off", off(&line, p));
    }
}

#[test]
fn a_zigzag_does_not_add_up() {
    let mut s = Scene::default();
    for i in 0..12_i64 {
        #[expect(clippy::cast_precision_loss, reason = "a small test index")]
        let x = 100.0 + 20.0 * i as f64;
        let y = if i % 2 == 0 {
            100.0
        } else {
            100.0 + 20.0 * 4.0_f64.to_radians().tan()
        };
        // headings +4 and -4 degrees in turn: the first stretch and every second one go up
        s.node(i, x, y);
    }
    // headings 4, -4, 4, ...: turns of 8 degrees are real bends
    s.minor(10, &(0..12).collect::<Vec<_>>());
    assert_eq!(only(s.lines()).sites.len(), 12);
    // headings 0, 4, 0, 4, ...: turns of 4 degrees
    let mut s = Scene::default();
    let (mut x, mut y) = (100.0, 100.0);
    for i in 0..12_i64 {
        s.node(i, x, y);
        let heading = if i % 2 == 0 {
            0.0
        } else {
            4.0_f64.to_radians()
        };
        x += 5.0 * f64::cos(heading);
        y += 5.0 * f64::sin(heading);
    }
    s.minor(10, &(0..12).collect::<Vec<_>>());
    assert_eq!(only(s.lines()).sites.len(), 2);
}

#[test]
fn added_sites_beside_the_edge_have_their_own_numbers() {
    let size = frame().map_size_m();
    let mut s = Scene::default();
    s.node(1, -50.0, 100.0);
    s.pole(2, 200.0, 100.0);
    s.node(3, 200.0, size + 50.0);
    s.minor(10, &[1, 2, 3]);
    let got = ids(&only(s.lines()));
    // 199 m from the edge to the pole: two sites, named after the node before them, which is off the map
    assert_eq!(
        got[..4],
        [
            "power/way/10/edge/2/0",
            "power/way/10/after/1/1",
            "power/way/10/after/1/2",
            "power/node/2/0"
        ]
    );
    assert_eq!(got[4], "power/way/10/after/2/1", "{got:?}");
}

#[test]
fn a_pole_just_inside_the_edge_ends_the_line_there() {
    let mut s = Scene::default();
    s.pole(1, 80.0, 100.0);
    s.pole(2, 1.3, 100.0);
    s.node(3, -50.0, 100.0);
    s.minor(10, &[1, 2, 3]);
    let line = only(s.lines());
    assert_eq!(ids(&line), ["power/node/1/0", "power/node/2/0"]);
    assert_eq!(kinds(&line), [SiteKind::End, SiteKind::MapEdge]);
}

#[test]
fn a_crowded_pole_beside_a_joint_goes() {
    let mut s = Scene::default();
    for (id, x) in [(1, 200.0), (2, 212.0), (3, 224.0), (4, 260.0)] {
        s.pole(id, x, 200.0);
    }
    s.pole(5, 160.0, 200.0);
    s.pole(6, 200.0, 240.0);
    s.minor(10, &[1, 2, 3, 4]);
    s.minor(20, &[5, 1]);
    s.minor(30, &[6, 1]);
    let lines = s.lines();
    assert_eq!(
        ids(&lines[0]),
        ["power/node/1/way/10/0", "power/node/3/0", "power/node/4/0"]
    );
}

#[test]
fn a_crowded_pole_beside_the_edge_goes() {
    let mut s = Scene::default();
    s.node(1, -40.0, 100.0);
    for (id, x) in [(2, 3.0), (3, 13.0), (4, 25.0), (5, 70.0)] {
        s.pole(id, x, 100.0);
    }
    s.minor(10, &[1, 2, 3, 4, 5]);
    assert_eq!(
        ids(&only(s.lines())),
        ["power/node/2/0", "power/node/4/0", "power/node/5/0"]
    );
}

#[test]
fn the_line_ends_at_the_last_mapped_pole_before_the_edge() {
    let mut s = Scene::default();
    s.node(1, -40.0, 100.0);
    for (id, x) in [(2, 3.0), (3, 18.0), (4, 60.0)] {
        s.pole(id, x, 100.0);
    }
    s.minor(10, &[1, 2, 3, 4]);
    let line = only(s.lines());
    assert_eq!(
        ids(&line),
        ["power/node/2/0", "power/node/3/0", "power/node/4/0"]
    );
    assert_eq!(
        kinds(&line),
        [SiteKind::MapEdge, SiteKind::Mapped, SiteKind::End]
    );
}

#[test]
fn a_bend_near_the_edge_ends_the_line_where_no_pole_is_near() {
    let mut s = Scene::default();
    s.pole(1, 60.0, 100.0);
    s.node(2, 6.0, 100.0);
    s.node(3, -40.0, 150.0);
    s.minor(10, &[1, 2, 3]);
    let line = only(s.lines());
    assert_eq!(ids(&line), ["power/node/1/0", "power/node/2/0"]);
    assert_eq!(kinds(&line), [SiteKind::End, SiteKind::MapEdge]);
}

#[test]
fn a_mapped_pole_ends_the_line_before_a_nearer_bend() {
    let mut s = Scene::default();
    s.pole(1, 60.0, 100.0);
    s.pole(2, 15.0, 100.0);
    s.node(3, 6.0, 100.0);
    s.node(4, -40.0, 150.0);
    s.minor(10, &[1, 2, 3, 4]);
    let line = only(s.lines());
    assert_eq!(ids(&line), ["power/node/1/0", "power/node/2/0"]);
    assert_eq!(kinds(&line), [SiteKind::End, SiteKind::MapEdge]);
}

#[test]
fn a_crowded_tower_stays() {
    let mut s = Scene::default();
    for (id, x) in [(1, 100.0), (2, 112.0), (3, 124.0)] {
        s.put(id, x, 100.0, &[("power", "tower")]);
    }
    s.way(10, "line", &[1, 2, 3]);
    assert_eq!(only(s.lines()).sites.len(), 3);
}

#[test]
fn a_node_that_cannot_be_placed_cuts_the_way() {
    let mut s = Scene::default();
    s.pole(1, 100.0, 100.0);
    s.pole(2, 140.0, 100.0);
    s.pole(3, 180.0, 100.0);
    s.pole(4, 220.0, 100.0);
    s.pole(5, 260.0, 100.0);
    s.minor(10, &[1, 2, 3, 4, 5]);
    s.0.nodes.get_mut(&3).expect("a node").lat = f64::NAN;
    let lines = s.lines();
    assert_eq!(lines.len(), 2);
    s.0.nodes.remove(&3);
    assert_eq!(s.lines(), lines);
}

#[test]
fn ids_do_not_depend_on_other_ways() {
    let mut s = Scene::default();
    s.pole(1, 100.0, 100.0);
    s.pole(2, 300.0, 100.0);
    s.node(3, 300.0, 300.0);
    s.minor(50, &[1, 2, 3]);
    let before = only(s.lines());
    s.pole(100, 500.0, 500.0);
    s.pole(101, 540.0, 500.0);
    s.minor(5, &[100, 101]);
    let after = s.lines();
    assert!(after.contains(&before), "{after:#?}");
}

#[test]
fn reversing_ways_changes_nothing() {
    let size = frame().map_size_m();
    let mut s = Scene::default();
    s.pole(1, 100.0, 200.0);
    s.pole(2, 400.0, 200.0);
    s.node(3, 500.0, 320.0);
    s.node(4, size + 60.0, 320.0);
    s.minor(10, &[1, 2, 3, 4]);
    s.pole(5, 400.0, 100.0);
    s.minor(20, &[2, 5]);
    // a ring, and a long span that passes a straight node where two ways meet
    s.node(11, 600.0, 600.0);
    s.node(12, 700.0, 600.0);
    s.node(13, 700.0, 700.0);
    s.minor(30, &[11, 12, 13, 11]);
    s.pole(21, 100.0, 700.0);
    s.node(22, 250.0, 700.0);
    s.pole(23, 450.0, 700.0);
    s.minor(40, &[21, 22]);
    s.minor(41, &[23, 22]);
    curve_nodes(&mut s, 50, 12, 12.0, 4.0, (100.0, 800.0), false);
    s.minor(50, &(50..62).collect::<Vec<_>>());
    let lines = s.lines();
    let mut unique = all_ids(&lines);
    unique.sort();
    unique.dedup();
    // only the closing site of the ring repeats an id
    assert_eq!(unique.len() + 1, all_ids(&lines).len(), "{lines:#?}");
    for mask in 1..64_u32 {
        let mut t = s.clone();
        for (bit, way) in t.0.ways.values_mut().enumerate() {
            if mask & (1 << bit) != 0 {
                way.nodes.reverse();
            }
        }
        assert_eq!(t.lines(), lines, "reversed {mask:b}");
    }
}

#[test]
fn cables_are_ignored() {
    let mut s = Scene::default();
    s.pole(1, 100.0, 100.0);
    s.pole(2, 160.0, 100.0);
    s.way(10, "cable", &[1, 2]);
    assert_eq!(s.lines(), Vec::new());
}

// --- where the poles stand ------------------------------------------------------------------------------------

const WOOD5_PATH: &str = "dz\\structures_bliss\\industrial\\power\\power_pole_wood5.p3d";
const END_PATH: &str = "dz\\structures_bliss\\industrial\\power\\power_pole_wood5_end.p3d";
const J_PATH: &str = "dz\\structures_bliss\\industrial\\power\\power_pole_wood5_j.p3d";

/// A heightmap over the whole map with the height of `of` at each vertex.
fn terrain(of: impl Fn(f64, f64) -> f64) -> Heightmap {
    let size = 512_u32;
    let cell = frame().map_size_m() / f64::from(size - 1);
    #[expect(clippy::cast_possible_truncation, reason = "a test height")]
    let h = (0..size)
        .flat_map(|row| (0..size).map(move |col| (col, row)))
        .map(|(col, row)| of(f64::from(col) * cell, f64::from(row) * cell) as f32)
        .collect();
    #[expect(clippy::cast_possible_truncation, reason = "a test cell")]
    let cell_m = cell as f32;
    Heightmap { size, cell_m, h }
}

fn poles_on(lines: &[PowerLine], surroundings: &Surroundings, heightmap: &Heightmap) -> PowerNet {
    let ground = PoleGround {
        surroundings,
        heightmap,
        map_size_m: frame().map_size_m(),
        scale_h: 1.0,
    };
    place_poles(lines, &ground)
}

fn poles(lines: &[PowerLine], surroundings: &Surroundings) -> PowerNet {
    poles_on(lines, surroundings, &terrain(|_, _| 100.0))
}

fn kept(kind: KeepKind, outline: Outline) -> KeptShape {
    KeptShape {
        kind,
        outline,
        trees_m: 9.0,
        bushes_m: 9.0,
        way: None,
        crown_air_m: None,
    }
}

fn square(kind: KeepKind, x0: f64, y0: f64, x1: f64, y1: f64) -> Surroundings {
    Surroundings {
        lines: Vec::new(),
        kept: vec![kept(
            kind,
            Outline::Ring {
                outer: vec![(x0, y0), (x1, y0), (x1, y1), (x0, y1)],
                holes: Vec::new(),
            },
        )],
    }
}

fn strip_of(kind: KeepKind, line: &[(f64, f64)], half_m: f64) -> KeptShape {
    kept(
        kind,
        Outline::Strip {
            line: line.to_vec(),
            half_m,
        },
    )
}

/// A road of 6 m as OpenStreetMap draws it and as it was built.
fn road(original: &[(f64, f64)], built: &[(f64, f64)]) -> Surroundings {
    Surroundings {
        lines: vec![BuiltLine {
            id: "r".into(),
            kind: LineKind::Road,
            original: original.to_vec(),
            built: vec![built.to_vec()],
            half_width_m: 3.0,
        }],
        kept: vec![strip_of(KeepKind::Road, built, 3.0)],
    }
}

/// Mapped poles of one small line, as way 10.
fn straight(places: &[(f64, f64)]) -> Vec<PowerLine> {
    let mut s = Scene::default();
    let mut nodes = Vec::new();
    for (i, &(x, y)) in (1_i64..).zip(places) {
        s.pole(i, x, y);
        nodes.push(i);
    }
    s.minor(10, &nodes);
    s.lines()
}

fn along_x(from: f64, step: f64, count: u32, y: f64) -> Vec<(f64, f64)> {
    (0..count)
        .map(|i| (from + step * f64::from(i), y))
        .collect()
}

fn pole_ids(net: &PowerNet) -> Vec<String> {
    net.poles.iter().map(|p| p.id.to_string()).collect()
}

fn pole<'a>(net: &'a PowerNet, id: &str) -> &'a Pole {
    net.poles
        .iter()
        .find(|p| p.id.to_string() == id)
        .unwrap_or_else(|| panic!("no pole {id} in {:?}", pole_ids(net)))
}

fn heading(yaw: f64) -> (f64, f64) {
    (yaw.sin(), yaw.cos())
}

fn faces(p: &Pole, to: (f64, f64)) -> bool {
    let l = to.0.hypot(to.1);
    let (x, y) = heading(p.yaw);
    (x * to.0 + y * to.1) / l > 0.999
}

fn gap(a: (f64, f64), b: (f64, f64)) -> f64 {
    (a.0 - b.0).hypot(a.1 - b.1)
}

/// Every span joins two different poles at least 0.5 m apart, and the ids are unique.
fn sound(net: &PowerNet) {
    let mut ids = pole_ids(net);
    ids.sort();
    ids.dedup();
    assert_eq!(ids.len(), net.poles.len(), "{:?}", pole_ids(net));
    for span in &net.spans {
        let (a, b) = (&net.poles[span.from.0], &net.poles[span.to.0]);
        assert!(gap(a.at, b.at) >= 0.5, "{span:?}");
    }
    for (i, p) in net.poles.iter().enumerate() {
        assert!(
            net.spans.iter().any(|s| s.from.0 == i || s.to.0 == i),
            "{p:?} has no wire"
        );
    }
}

#[test]
fn free_poles_stay_at_their_nodes() {
    let lines = straight(&[(100.0, 100.0), (140.0, 100.0), (180.0, 100.0)]);
    let net = poles(&lines, &Surroundings::default());
    sound(&net);
    assert_eq!(
        pole_ids(&net),
        ["power/node/1/0", "power/node/2/0", "power/node/3/0"]
    );
    let models: Vec<&str> = net.poles.iter().map(|p| p.model.as_str()).collect();
    assert_eq!(models, [END_PATH, WOOD5_PATH, END_PATH]);
    for (p, x) in net.poles.iter().zip([100.0, 140.0, 180.0]) {
        assert!(gap(p.at, (x, 100.0)) < 0.01 && !p.moved && !p.added);
        assert!((p.foot_m - 100.0).abs() < 1e-3);
    }
    assert!(faces(&net.poles[0], (1.0, 0.0)));
    assert!(faces(&net.poles[2], (-1.0, 0.0)));
    assert_eq!(net.spans.len(), 2);
    assert!(
        net.spans
            .iter()
            .all(|s| s.wired && s.way == 10 && s.from.1 == Arm::Main && s.to.1 == Arm::Main)
    );
    assert_eq!((net.dropped, net.interruptions.len()), (0, 0));
    // the conductors of the middle pole, 9.2 m above the foot, across the line
    let wires = net.poles[1]
        .conductors(Arm::Main, net.poles[0].at)
        .expect("a model");
    assert!((wires[1][1] - 109.204).abs() < 1e-3, "{wires:?}");
    assert!((wires[0][2] - 101.38).abs() < 1e-3, "{wires:?}");
    assert!((wires[2][2] - 98.58).abs() < 1e-3, "{wires:?}");
    assert_eq!(
        net.poles[1].conductors(Arm::LowerPlus, net.poles[0].at),
        None
    );
}

#[test]
fn a_pole_on_a_road_moves_along_the_line() {
    let lines = straight(&[(100.0, 100.0), (140.0, 100.0), (180.0, 100.0)]);
    let across = [(140.0, 50.0), (140.0, 150.0)];
    let net = poles(&lines, &road(&across, &across));
    sound(&net);
    let p = pole(&net, "power/node/2/0");
    assert!(p.moved);
    assert!((p.at.1 - 100.0).abs() < 0.01, "{p:?}");
    assert!((p.at.0 - 140.0).abs() >= 4.2, "{p:?}");
    assert_eq!((net.poles.len(), net.dropped), (3, 0));
}

#[test]
fn a_line_on_a_road_moves_beside_it() {
    let lines = straight(&[(100.0, 500.0), (400.0, 500.0)]);
    let along = [(50.0, 500.0), (450.0, 500.0)];
    let net = poles(&lines, &road(&along, &along));
    sound(&net);
    assert_eq!(net.poles.len(), 5);
    assert_eq!((net.dropped, net.interruptions.len()), (0, 0));
    for p in &net.poles {
        assert!((p.at.1 - 500.0).abs() >= 4.2, "{p:?}");
        assert!(
            (p.at.1 - 500.0) * (net.poles[0].at.1 - 500.0) > 0.0,
            "{p:?} is on the other side"
        );
    }
}

#[test]
fn a_line_on_a_road_takes_the_freer_side() {
    let lines = straight(&[(100.0, 500.0), (400.0, 500.0)]);
    let along = [(50.0, 500.0), (450.0, 500.0)];
    // a house on each side: on the north side along most of the line, on the south side along its start
    for (north, south) in [(400.0, 130.0), (130.0, 400.0)] {
        let mut s = road(&along, &along);
        s.merge(square(KeepKind::Building, 90.0, 503.0, north, 520.0));
        s.merge(square(KeepKind::Building, 90.0, 480.0, south, 497.0));
        let net = poles(&lines, &s);
        let side = if north > south { -1.0 } else { 1.0 };
        let last = net.poles.iter().max_by(|a, b| a.at.0.total_cmp(&b.at.0));
        assert!((last.expect("poles").at.1 - 500.0) * side > 4.0, "{net:#?}");
    }
}

#[test]
fn a_line_beside_a_moved_road_stays_on_its_side() {
    let lines = straight(&[(100.0, 503.0), (180.0, 503.0), (260.0, 503.0)]);
    let net = poles(
        &lines,
        &road(
            &[(50.0, 500.0), (350.0, 500.0)],
            &[(50.0, 506.0), (350.0, 506.0)],
        ),
    );
    sound(&net);
    assert_eq!((net.poles.len(), net.dropped), (3, 0));
    for p in &net.poles {
        assert!(p.moved && p.at.1 > 510.0, "{p:?}");
    }
}

#[test]
fn a_pole_in_a_lake_is_dropped_or_ends_the_line() {
    // 50 m of water under one of the poles, 40 m apart
    let lines = straight(&along_x(100.0, 40.0, 5, 100.0));
    let net = poles(
        &lines,
        &square(KeepKind::WaterBank, 155.0, 75.0, 205.0, 125.0),
    );
    sound(&net);
    assert_eq!(
        (
            net.poles.len(),
            net.spans.len(),
            net.dropped,
            net.interruptions.len()
        ),
        (4, 3, 1, 0)
    );

    // 200 m of water
    let lines = straight(&along_x(100.0, 80.0, 6, 100.0));
    let net = poles(
        &lines,
        &square(KeepKind::WaterBank, 200.0, 50.0, 400.0, 150.0),
    );
    sound(&net);
    assert_eq!(
        pole_ids(&net),
        [
            "power/node/1/0",
            "power/node/2/0",
            "power/node/5/0",
            "power/node/6/0"
        ]
    );
    assert_eq!((net.spans.len(), net.dropped), (2, 2));
    assert_eq!(net.interruptions.len(), 1);
    assert_eq!(net.interruptions[0].way, 10);
    assert!(net.poles.iter().all(|p| p.model == END_PATH), "{net:#?}");
    assert!(faces(&net.poles[1], (-1.0, 0.0)) && faces(&net.poles[2], (1.0, 0.0)));
}

#[test]
fn an_interruption_that_leaves_one_pole_drops_it() {
    let lines = straight(&[(100.0, 100.0), (150.0, 100.0)]);
    let net = poles(
        &lines,
        &square(KeepKind::WaterBank, 125.0, 50.0, 200.0, 150.0),
    );
    assert_eq!(
        (
            net.poles.len(),
            net.spans.len(),
            net.dropped,
            net.interruptions.len()
        ),
        (0, 0, 2, 1)
    );
}

#[test]
fn a_pole_keeps_3_m_from_a_rail_bed() {
    let lines = straight(&[(100.0, 100.0), (140.0, 100.0), (180.0, 100.0)]);
    let s = Surroundings {
        lines: Vec::new(),
        kept: vec![strip_of(
            KeepKind::RailBed,
            &[(141.0, 50.0), (141.0, 150.0)],
            1.5,
        )],
    };
    let net = poles(&lines, &s);
    let p = pole(&net, "power/node/2/0");
    assert!((p.at.0 - 141.0).abs() >= 1.5 + 3.0 + 0.2, "{p:?}");
    assert!((p.at.0 - 141.0).abs() < 7.0, "{p:?}");
}

#[test]
fn a_pole_avoids_a_placed_model() {
    let lines = straight(&[(100.0, 100.0), (140.0, 100.0), (180.0, 100.0)]);
    let net = poles(
        &lines,
        &square(KeepKind::PlacedModel, 138.0, 98.0, 142.0, 102.0),
    );
    let p = pole(&net, "power/node/2/0");
    assert!(p.moved);
    assert!(
        (p.at.0 - 140.0).abs() >= 3.2 || (p.at.1 - 100.0).abs() >= 3.2,
        "{p:?}"
    );
    // a power line kept in the surroundings is no obstacle
    let net = poles(
        &lines,
        &square(KeepKind::PowerLine, 138.0, 98.0, 142.0, 102.0),
    );
    assert!(net.poles.iter().all(|p| !p.moved));
}

#[test]
fn the_foot_is_the_lowest_corner() {
    let lines = straight(&[(100.0, 100.0), (140.0, 100.0), (180.0, 100.0)]);
    let slope = 30.0_f64.to_radians().tan();
    let net = poles_on(&lines, &Surroundings::default(), &terrain(|x, _| x * slope));
    let p = pole(&net, "power/node/2/0");
    assert!((p.foot_m - (140.0 - 0.2) * slope).abs() < 1e-3, "{p:?}");
}

#[test]
fn a_bend_faces_the_middle() {
    let lines = straight(&[(100.0, 100.0), (140.0, 100.0), (140.0, 140.0)]);
    let net = poles(&lines, &Surroundings::default());
    let p = pole(&net, "power/node/2/0");
    assert_eq!(p.model, WOOD5_PATH);
    assert!(faces(p, (1.0, 1.0)), "{p:?}");
}

/// Small lines from node 9 at (200, 200) to nodes 1 (west), 2 (east), 3 (north) and, if asked, 4 (south).
fn star(south: bool) -> Scene {
    let mut s = Scene::default();
    s.node(9, 200.0, 200.0);
    s.pole(1, 160.0, 200.0);
    s.pole(2, 240.0, 200.0);
    s.pole(3, 200.0, 240.0);
    s.minor(10, &[1, 9]);
    s.minor(20, &[9, 2]);
    s.minor(30, &[3, 9]);
    if south {
        s.pole(4, 200.0, 160.0);
        s.minor(40, &[4, 9]);
    }
    s
}

/// The arm of the span of `way` at the pole `id`.
fn arm(net: &PowerNet, way: i64, id: &str) -> Arm {
    net.spans
        .iter()
        .filter(|s| s.way == way)
        .flat_map(|s| [s.from, s.to])
        .find(|&(i, _)| net.poles[i].id.to_string() == id)
        .expect("a span at the pole")
        .1
}

#[test]
fn three_lines_share_a_joint_pole() {
    let net = poles(&star(false).lines(), &Surroundings::default());
    sound(&net);
    assert_eq!((net.poles.len(), net.spans.len()), (4, 3));
    let j = pole(&net, "power/node/9/0");
    assert_eq!(j.model, J_PATH);
    assert!(gap(j.at, (200.0, 200.0)) < 0.01);
    assert!(faces(j, (0.0, 1.0)), "{j:?}");
    assert_eq!(arm(&net, 30, "power/node/9/0"), Arm::Main);
    for (way, dir) in [(10, -1.0), (20, 1.0)] {
        let a = arm(&net, way, "power/node/9/0");
        assert!(a == Arm::LowerPlus || a == Arm::LowerMinus, "{a:?}");
        let wires = j.conductors(a, j.at).expect("conductors");
        assert!(
            wires.iter().all(|w| (w[0] - 200.0) * dir > 0.3),
            "{way}: {wires:?}"
        );
    }
}

#[test]
fn a_joint_pole_turns_by_45_degrees_at_most() {
    let mut s = Scene::default();
    s.node(9, 200.0, 200.0);
    s.pole(1, 160.0, 200.0);
    s.pole(2, 240.0, 200.0);
    s.pole(3, 235.0, 210.0);
    s.minor(10, &[1, 9]);
    s.minor(20, &[9, 2]);
    s.minor(30, &[3, 9]);
    let net = poles(&s.lines(), &Surroundings::default());
    let j = pole(&net, "power/node/9/0");
    assert_eq!(j.model, J_PATH);
    assert_eq!(arm(&net, 30, "power/node/9/0"), Arm::Main);
    // the third line leaves at atan(35 / 10) = 74.05 degrees from north, x of the pair would have z north, more than
    // 45 degrees from it: z stops 45 degrees short of the line, at 29.05 degrees
    let want = 35.0_f64.atan2(10.0).to_degrees() - 45.0;
    assert!((j.yaw.to_degrees() - want).abs() < 0.1, "{j:?}");
    arms_face_their_lines(&net);
}

#[test]
fn four_lines_end_beside_each_other() {
    let net = poles(&star(true).lines(), &Surroundings::default());
    sound(&net);
    assert_eq!((net.poles.len(), net.spans.len(), net.dropped), (7, 4, 0));
    let through = pole(&net, "power/node/9/0");
    assert_eq!(through.model, WOOD5_PATH);
    let ends: Vec<&Pole> = net
        .poles
        .iter()
        .filter(|p| p.id.feature.starts_with("node/9/way/"))
        .collect();
    assert_eq!(ends.len(), 2);
    for e in ends {
        assert_eq!(e.model, END_PATH);
        assert!((gap(e.at, (200.0, 200.0)) - 3.0).abs() < 0.01, "{e:?}");
        assert!(faces(e, (e.at.0 - 200.0, e.at.1 - 200.0)), "{e:?}");
    }
}

#[test]
fn a_small_line_ends_beside_a_tower() {
    let mut s = Scene::default();
    s.put(9, 200.0, 200.0, &[("power", "tower")]);
    s.put(1, 100.0, 200.0, &[("power", "tower")]);
    s.put(2, 300.0, 200.0, &[("power", "tower")]);
    s.pole(3, 200.0, 240.0);
    s.way(20, "line", &[1, 9, 2]);
    s.minor(30, &[9, 3]);
    let net = poles(&s.lines(), &Surroundings::default());
    sound(&net);
    assert_eq!((net.poles.len(), net.spans.len(), net.dropped), (2, 1, 0));
    let e = pole(&net, "power/node/9/way/30/0");
    assert_eq!(e.model, END_PATH);
    assert!(gap(e.at, (200.0, 206.0)) < 0.01, "{e:?}");
    assert!(faces(e, (0.0, 1.0)));
}

#[test]
fn a_line_too_short_for_its_offset_is_dropped() {
    let mut s = Scene::default();
    s.put(9, 200.0, 200.0, &[("power", "tower")]);
    s.put(1, 100.0, 200.0, &[("power", "tower")]);
    s.pole(3, 200.0, 205.0);
    s.way(20, "line", &[1, 9]);
    s.minor(30, &[9, 3]);
    let net = poles(&s.lines(), &Surroundings::default());
    assert_eq!((net.poles.len(), net.spans.len()), (0, 0));
    assert_eq!(net.interruptions.len(), 1);
    assert_eq!(net.interruptions[0].way, 30);
    // the two poles of the small line
    assert_eq!(net.dropped, 2);
}

#[test]
fn a_ring_has_one_pole_at_its_start() {
    let mut s = Scene::default();
    s.pole(1, 100.0, 100.0);
    s.pole(2, 160.0, 100.0);
    s.pole(3, 130.0, 150.0);
    s.minor(10, &[1, 2, 3, 1]);
    let net = poles(&s.lines(), &Surroundings::default());
    sound(&net);
    assert_eq!((net.poles.len(), net.spans.len()), (3, 3));
    assert!(net.poles.iter().all(|p| p.model == WOOD5_PATH));
}

#[test]
fn a_line_that_ends_twice_at_one_joint_shares_the_pole() {
    let mut s = Scene::default();
    s.node(9, 200.0, 200.0);
    s.pole(1, 240.0, 220.0);
    s.pole(2, 240.0, 180.0);
    s.pole(3, 150.0, 200.0);
    s.minor(10, &[9, 1, 2, 9]);
    s.minor(20, &[9, 3]);
    let net = poles(&s.lines(), &Surroundings::default());
    sound(&net);
    assert_eq!((net.poles.len(), net.spans.len()), (4, 4));
    let j = pole(&net, "power/node/9/0");
    assert_eq!(j.model, J_PATH);
    assert_ne!(arm(&net, 20, "power/node/9/0"), Arm::Main);
}

#[test]
fn no_two_poles_stand_on_one_place() {
    let mut s = Scene::default();
    s.pole(1, 100.0, 100.0);
    s.pole(2, 140.0, 100.0);
    s.pole(3, 180.0, 100.0);
    s.pole(4, 140.2, 100.0);
    s.pole(5, 140.0, 140.0);
    s.minor(10, &[1, 2, 3]);
    s.minor(20, &[4, 5]);
    let net = poles(&s.lines(), &Surroundings::default());
    for (i, a) in net.poles.iter().enumerate() {
        for b in &net.poles[i + 1..] {
            assert!(gap(a.at, b.at) >= 0.5, "{a:?} {b:?}");
        }
    }
    assert_eq!(net.poles.len(), 5);
}

#[test]
fn a_large_line_is_skipped_for_now() {
    let mut s = Scene::default();
    s.put(1, 100.0, 100.0, &[("power", "tower")]);
    s.put(2, 300.0, 100.0, &[("power", "tower")]);
    s.way(10, "line", &[1, 2]);
    let net = poles(&s.lines(), &Surroundings::default());
    // its towers are no dropped poles: the report counts the line
    assert_eq!((net.poles.len(), net.spans.len(), net.dropped), (0, 0, 0));
    assert_eq!(net.interruptions, Vec::new());
}

#[test]
fn the_result_does_not_depend_on_the_order_of_the_ways() {
    let mut s = star(true);
    s.pole(11, 100.0, 500.0);
    s.pole(12, 400.0, 500.0);
    s.minor(50, &[11, 12]);
    let along = [(50.0, 500.0), (450.0, 500.0)];
    let surroundings = road(&along, &along);
    let lines = s.lines();
    let net = poles(&lines, &surroundings);
    let mut shuffled = lines.clone();
    shuffled.reverse();
    assert_eq!(poles(&shuffled, &surroundings), net);
    let mut reversed = s.clone();
    for way in reversed.0.ways.values_mut() {
        way.nodes.reverse();
    }
    assert_eq!(poles(&reversed.lines(), &surroundings), net);
}

#[test]
fn an_end_pole_at_a_tower_only_moves_away_from_it() {
    let mut s = Scene::default();
    s.put(9, 200.0, 200.0, &[("power", "tower")]);
    s.put(1, 100.0, 200.0, &[("power", "tower")]);
    s.pole(3, 200.0, 260.0);
    s.way(20, "line", &[1, 9]);
    s.minor(30, &[9, 3]);
    let net = poles(
        &s.lines(),
        &square(KeepKind::PlacedModel, 195.0, 205.0, 205.0, 209.0),
    );
    sound(&net);
    let e = pole(&net, "power/node/9/way/30/0");
    assert!(e.moved && e.at.1 > 209.0, "{e:?}");
}

#[test]
fn a_ring_left_with_one_pole_is_reported() {
    let mut s = Scene::default();
    s.pole(1, 100.0, 100.0);
    s.pole(2, 180.0, 100.0);
    s.pole(3, 140.0, 170.0);
    s.minor(10, &[1, 2, 3, 1]);
    // water under two of the three poles, too far to get out of
    let mut water = square(KeepKind::WaterBank, 150.0, 60.0, 260.0, 130.0);
    water.merge(square(KeepKind::WaterBank, 100.5, 135.0, 260.0, 230.0));
    let net = poles(&s.lines(), &water);
    assert_eq!((net.poles.len(), net.spans.len(), net.dropped), (0, 0, 3));
    assert_eq!(net.interruptions.len(), 1, "{net:#?}");
}

#[test]
fn a_blocked_side_of_a_road_leaves_the_other() {
    let lines = straight(&[(100.0, 500.0), (400.0, 500.0)]);
    let along = [(50.0, 500.0), (450.0, 500.0)];
    let mut s = road(&along, &along);
    // houses on the south side along most of the line, on the north side along its end
    s.merge(square(KeepKind::Building, 90.0, 480.0, 300.0, 497.0));
    s.merge(square(KeepKind::Building, 320.0, 503.0, 440.0, 530.0));
    let net = poles(&lines, &s);
    sound(&net);
    assert_eq!((net.poles.len(), net.dropped), (5, 0), "{net:#?}");
    // the pole at the house goes back along the line, the last one has no place on the north side
    let south: Vec<String> = net
        .poles
        .iter()
        .filter(|p| p.at.1 < 500.0)
        .map(|p| p.id.to_string())
        .collect();
    assert_eq!(south, ["power/node/2/0"], "{net:#?}");
}

// --- sides of a road ------------------------------------------------------------------------------------------

/// Built roads of 6 m that did not move.
fn roads(courses: &[&[(f64, f64)]]) -> Surroundings {
    let mut s = Surroundings::default();
    for course in courses {
        s.merge(road(course, course));
    }
    s
}

/// A T of small lines along a road at y = 500, with a branch to the north.
fn tee_on_road() -> Scene {
    let mut s = Scene::default();
    s.node(9, 250.0, 500.0);
    s.pole(1, 190.0, 500.0);
    s.pole(2, 310.0, 500.0);
    s.pole(3, 250.0, 560.0);
    s.minor(10, &[1, 9]);
    s.minor(20, &[9, 2]);
    s.minor(30, &[3, 9]);
    s
}

#[test]
fn a_joint_on_a_road_keeps_its_lines_on_one_side() {
    let net = poles(
        &tee_on_road().lines(),
        &roads(&[&[(100.0, 500.0), (400.0, 500.0)]]),
    );
    sound(&net);
    let side = pole(&net, "power/node/9/0").at.1 - 500.0;
    for id in ["power/node/1/0", "power/node/2/0", "power/node/9/0"] {
        assert!((pole(&net, id).at.1 - 500.0) * side > 16.0, "{net:#?}");
    }
}

#[test]
fn poles_beside_the_middle_of_a_road_take_one_side() {
    let lines = straight(&[
        (100.0, 501.5),
        (160.0, 498.5),
        (220.0, 501.5),
        (280.0, 498.5),
    ]);
    let net = poles(&lines, &roads(&[&[(50.0, 500.0), (350.0, 500.0)]]));
    sound(&net);
    assert_eq!(net.poles.len(), 4);
    let side = net.poles[0].at.1 - 500.0;
    for p in &net.poles {
        assert!((p.at.1 - 500.0) * side > 16.0, "{net:#?}");
    }
}

#[test]
fn a_blocked_pole_goes_on_along_its_side_of_the_road() {
    let lines = straight(&along_x(100.0, 80.0, 5, 500.0));
    // houses on the north side of two poles; a side road from the south where the third would stand
    let mut s = roads(&[
        &[(50.0, 500.0), (460.0, 500.0)],
        &[(260.0, 500.0), (260.0, 460.0)],
    ]);
    s.merge(square(KeepKind::Building, 90.0, 503.0, 190.0, 530.0));
    let net = poles(&lines, &s);
    sound(&net);
    assert_eq!((net.poles.len(), net.dropped), (5, 0), "{net:#?}");
    for p in &net.poles {
        assert!(p.at.1 < 495.8, "{net:#?}");
    }
}

#[test]
fn a_road_that_ends_before_a_pole_leaves_it_alone() {
    let lines = straight(&[(100.0, 500.0), (180.0, 500.0), (260.0, 500.0)]);
    let short = [(100.0, 490.0), (170.0, 490.0)];
    let net = poles(&lines, &roads(&[&short]));
    let p = pole(&net, "power/node/2/0");
    assert!(!p.moved, "{p:?}");
}

#[test]
fn a_pole_outside_a_corner_stays() {
    let lines = straight(&[(129.0, 509.0), (189.0, 509.0), (249.0, 509.0)]);
    let corner: &[(f64, f64)] = &[(100.0, 505.0), (185.0, 505.0), (185.0, 400.0)];
    let net = poles(&lines, &roads(&[corner]));
    let p = pole(&net, "power/node/2/0");
    assert!(!p.moved, "{p:?}");
}

#[test]
fn a_free_pole_beside_an_unmoved_road_stays() {
    let lines = straight(&[(100.0, 505.0), (180.0, 505.0), (260.0, 505.0)]);
    let net = poles(&lines, &roads(&[&[(50.0, 500.0), (350.0, 500.0)]]));
    assert!(net.poles.iter().all(|p| !p.moved), "{net:#?}");
}

// --- joint poles ----------------------------------------------------------------------------------------------

/// Every span at a joint pole's lower arm leaves towards that arm's side, and the upper one towards its z.
fn arms_face_their_lines(net: &PowerNet) {
    for (i, j) in net.poles.iter().enumerate() {
        if j.model != J_PATH {
            continue;
        }
        let x = (j.yaw.cos(), -j.yaw.sin());
        for s in &net.spans {
            for ((here, arm), (there, _)) in [(s.from, s.to), (s.to, s.from)] {
                if here != i {
                    continue;
                }
                let d = (
                    net.poles[there].at.0 - j.at.0,
                    net.poles[there].at.1 - j.at.1,
                );
                let across = d.0 * x.0 + d.1 * x.1;
                let ahead = d.0 * heading(j.yaw).0 + d.1 * heading(j.yaw).1;
                match arm {
                    Arm::LowerPlus => assert!(across > 0.0, "{j:?} {d:?}"),
                    Arm::LowerMinus => assert!(across < 0.0, "{j:?} {d:?}"),
                    Arm::Main => assert!(ahead > 0.0, "{j:?} {d:?}"),
                }
            }
        }
    }
}

#[test]
fn a_moved_joint_faces_its_lines_as_built() {
    // the third line leaves almost along the pair; water under the joint moves it past that line's direction
    let mut s = Scene::default();
    s.node(9, 200.0, 200.0);
    s.pole(1, 160.0, 200.0);
    s.pole(2, 240.0, 200.0);
    s.pole(3, 240.0, 202.0);
    s.minor(10, &[1, 9]);
    s.minor(20, &[9, 2]);
    s.minor(30, &[3, 9]);
    let water = square(KeepKind::WaterBank, 175.0, 190.0, 225.0, 202.5);
    let net = poles(&s.lines(), &water);
    sound(&net);
    let j = pole(&net, "power/node/9/0");
    assert!(j.moved);
    arms_face_their_lines(&net);
}

// --- span lengths, spacing and ends ---------------------------------------------------------------------------

fn longest(net: &PowerNet) -> f64 {
    net.spans
        .iter()
        .map(|s| gap(net.poles[s.from.0].at, net.poles[s.to.0].at))
        .fold(0.0, f64::max)
}

#[test]
fn a_lot_does_not_stretch_a_span() {
    // the nearest free place of the second pole is beyond the lot, 93 m from the first; 12 m back is one too
    let lines = straight(&[
        (100.0, 100.0),
        (188.0, 100.0),
        (228.0, 100.0),
        (268.0, 100.0),
    ]);
    let lot = square(KeepKind::Lot, 178.0, 70.0, 191.0, 130.0);
    let net = poles(&lines, &lot);
    sound(&net);
    assert!(longest(&net) <= 90.001, "{} m: {net:#?}", longest(&net));
    assert!(pole(&net, "power/node/2/0").at.0 < 178.0, "{net:#?}");
}

#[test]
fn a_span_goes_past_90_m_only_where_nothing_else_will_do() {
    // a lot of 53 m around the third of poles 85 m apart: dropping it would join 170 m
    let lines = straight(&along_x(100.0, 85.0, 5, 100.0));
    let lot = square(KeepKind::Lot, 243.5, 70.0, 296.5, 130.0);
    let net = poles(&lines, &lot);
    sound(&net);
    assert_eq!(
        (net.poles.len(), net.dropped, net.interruptions.len()),
        (5, 0, 0)
    );
    assert!(longest(&net) <= 126.0, "{} m", longest(&net));
}

#[test]
fn two_end_poles_keep_their_widths_apart() {
    let mut s = Scene::default();
    s.pole(1, 100.0, 100.0);
    s.pole(2, 140.0, 100.0);
    s.pole(3, 140.8, 100.0);
    s.pole(4, 180.0, 100.0);
    s.minor(10, &[1, 2]);
    s.minor(20, &[3, 4]);
    let net = poles(&s.lines(), &Surroundings::default());
    let (a, b) = (pole(&net, "power/node/2/0"), pole(&net, "power/node/3/0"));
    assert!(gap(a.at, b.at) >= 1.26, "{a:?} {b:?}");
}

#[test]
fn a_ring_left_with_two_poles_has_end_poles() {
    let mut s = Scene::default();
    s.pole(1, 100.0, 100.0);
    s.pole(2, 160.0, 100.0);
    s.pole(3, 130.0, 140.0);
    s.minor(10, &[1, 2, 3, 1]);
    let water = square(KeepKind::WaterBank, 110.0, 120.0, 150.0, 160.0);
    let net = poles(&s.lines(), &water);
    sound(&net);
    assert_eq!((net.poles.len(), net.spans.len()), (2, 1), "{net:#?}");
    assert!(net.poles.iter().all(|p| p.model == END_PATH), "{net:#?}");
}

#[test]
fn the_through_pole_of_four_lines_becomes_an_end() {
    let mut s = star(true);
    // the western line reaches into water too wide to leave
    s.pole(1, 100.0, 200.0);
    let water = square(KeepKind::WaterBank, 60.0, 150.0, 188.0, 250.0);
    let net = poles(&s.lines(), &water);
    let through = pole(&net, "power/node/9/0");
    assert_eq!(through.model, END_PATH, "{net:#?}");
}

#[test]
fn a_line_half_on_the_map_ends_on_a_pole_inside_the_edge() {
    let lines = straight(&[(60.0, 100.0), (-60.0, 100.0)]);
    let net = poles(&lines, &Surroundings::default());
    sound(&net);
    let edge = net
        .poles
        .iter()
        .min_by(|a, b| a.at.0.total_cmp(&b.at.0))
        .expect("poles");
    assert!(
        (edge.at.0 - 1.0).abs() < 0.01 && edge.model == WOOD5_PATH,
        "{net:#?}"
    );
}

/// The lines of three shapes whose only other site is beside the cut at the map edge: a pole 2.7 m inside it with the
/// way going on outside, and a pole 3 m inside it between two cuts. Each is drawn forwards or backwards.
fn short_at_the_edge(backwards: bool) -> [Vec<PowerLine>; 2] {
    let size = frame().map_size_m();
    let drawn = |nodes: &mut Vec<i64>| {
        if backwards {
            nodes.reverse();
        }
    };
    let mut one = Scene::default();
    one.pole(1, size - 2.7, 100.0);
    one.node(2, size + 50.0, 100.0);
    let mut nodes = vec![1, 2];
    drawn(&mut nodes);
    one.minor(10, &nodes);
    let mut two = Scene::default();
    two.node(1, size + 50.0, 100.0);
    two.pole(2, size - 3.0, 140.0);
    two.node(3, size + 50.0, 180.0);
    let mut nodes = vec![1, 2, 3];
    drawn(&mut nodes);
    two.minor(10, &nodes);
    [one.lines(), two.lines()]
}

#[test]
fn a_line_with_one_site_beside_the_edge_is_not_built() {
    for backwards in [false, true] {
        for lines in short_at_the_edge(backwards) {
            let net = poles(&lines, &Surroundings::default());
            assert!(net.poles.is_empty() && net.spans.is_empty(), "{net:#?}");
            assert!(!net.courses.is_empty(), "{net:#?}");
            assert!(net.courses.iter().all(|c| !c.segments.is_empty()));
        }
    }
}

#[test]
fn an_arm_with_one_site_beside_the_edge_is_no_arm_of_the_joint() {
    let size = frame().map_size_m();
    let mut seen = Vec::new();
    for backwards in [false, true] {
        let mut s = Scene::default();
        s.pole(1, size - 2.7, 100.0);
        s.pole(2, size - 62.7, 100.0);
        s.pole(3, size - 2.7, 160.0);
        s.node(4, size + 50.0, 100.0);
        for (way, mut nodes) in [(10, vec![2, 1]), (20, vec![3, 1]), (30, vec![1, 4])] {
            if backwards {
                nodes.reverse();
            }
            s.minor(way, &nodes);
        }
        let net = poles(&s.lines(), &Surroundings::default());
        sound(&net);
        assert_eq!(
            pole_ids(&net),
            ["power/node/1/0", "power/node/2/0", "power/node/3/0"]
        );
        let shared = pole(&net, "power/node/1/0");
        assert_eq!(shared.model, WOOD5_PATH);
        // the pole of a bend: its z axis halves the two spans
        assert!(
            faces(shared, (1.0, 1.0)) || faces(shared, (-1.0, -1.0)),
            "{shared:?}"
        );
        seen.push(net.poles.iter().map(|p| (p.at, p.yaw)).collect::<Vec<_>>());
    }
    for (a, b) in seen[0].iter().zip(&seen[1]) {
        assert!(gap(a.0, b.0) < 0.01, "{seen:?}");
        assert!(
            (a.1.sin() - b.1.sin()).abs() + (a.1.cos() - b.1.cos()).abs() < 1e-6
                || (a.1.sin() + b.1.sin()).abs() + (a.1.cos() + b.1.cos()).abs() < 1e-6,
            "{seen:?}"
        );
    }
}

#[test]
fn lines_within_20_m_of_the_edge_do_not_panic() {
    let size = frame().map_size_m();
    for backwards in [false, true] {
        for (a, b, c) in [
            ((-5.0, 10.0), (10.0, -5.0), (20.0, -5.0)),
            ((size + 5.0, 8.0), (size - 8.0, 8.0), (size - 8.0, -5.0)),
            ((10.0, -5.0), (10.0, 10.0), (-5.0, 10.0)),
            ((0.5, 100.0), (0.2, 110.0), (0.9, 120.0)),
            ((5.0, 100.0), (6.0, 100.0), (-9.0, 100.0)),
        ] {
            let mut s = Scene::default();
            s.pole(1, a.0, a.1);
            s.pole(2, b.0, b.1);
            s.node(3, c.0, c.1);
            let mut nodes = vec![1, 2, 3];
            if backwards {
                nodes.reverse();
            }
            s.minor(10, &nodes);
            let net = poles(&s.lines(), &Surroundings::default());
            sound(&net);
        }
    }
}

#[test]
fn a_line_across_a_corner_stays_on_the_map() {
    let lines = straight(&[(-20.0, 40.0), (40.0, -20.0)]);
    let net = poles(&lines, &Surroundings::default());
    let size = frame().map_size_m();
    for p in &net.poles {
        let inside = |v: f64| (1.0 - 1e-6..=size - 1.0).contains(&v);
        assert!(inside(p.at.0) && inside(p.at.1), "{p:?}");
    }
}

// --- a village ------------------------------------------------------------------------------------------------

/// Roads with a side road and a moved one, lots, houses and lines with joints, off the edge of the map too.
fn village() -> (Scene, Surroundings) {
    let mut s = roads(&[
        &[(100.0, 500.0), (600.0, 500.0)],
        &[(340.0, 500.0), (340.0, 700.0)],
    ]);
    s.merge(road(
        &[(100.0, 300.0), (600.0, 300.0)],
        &[(100.0, 306.0), (600.0, 306.0)],
    ));
    s.merge(square(KeepKind::Lot, 400.0, 505.0, 453.0, 545.0));
    s.merge(square(KeepKind::Building, 180.0, 505.0, 215.0, 525.0));
    s.merge(square(KeepKind::Lot, 500.0, 330.0, 553.0, 370.0));
    let mut scene = Scene::default();
    // along the upper road, through two joints
    for (id, x, y) in [
        (1, 120.0, 501.5),
        (2, 200.0, 498.5),
        (9, 280.0, 500.0),
        (3, 340.0, 501.0),
        (4, 425.0, 499.0),
        (8, 500.0, 500.0),
        (5, 580.0, 500.0),
    ] {
        scene.pole(id, x, y);
    }
    scene.minor(10, &[1, 2, 9]);
    scene.minor(11, &[9, 3, 4, 8]);
    scene.minor(12, &[8, 5]);
    // away from the first joint, four lines at the second
    scene.pole(20, 280.0, 570.0);
    scene.minor(13, &[9, 20]);
    scene.pole(21, 500.0, 560.0);
    scene.pole(22, 500.0, 420.0);
    scene.minor(14, &[8, 21]);
    scene.minor(15, &[8, 22]);
    // beside the moved road, past the lot, and off the map
    for (id, x, y) in [(30, 150.0, 304.0), (31, 235.0, 304.0), (32, 320.0, 304.0)] {
        scene.pole(id, x, y);
    }
    scene.minor(16, &[30, 31, 32]);
    scene.pole(40, 440.0, 350.0);
    scene.pole(41, 525.0, 350.0);
    scene.pole(42, 610.0, 350.0);
    scene.minor(17, &[40, 41, 42]);
    scene.pole(50, 80.0, 800.0);
    scene.pole(51, -80.0, 800.0);
    scene.minor(18, &[50, 51]);
    (scene, s)
}

#[test]
fn a_village_keeps_every_rule() {
    let (scene, surroundings) = village();
    let lines = scene.lines();
    let net = poles(&lines, &surroundings);
    sound(&net);
    arms_face_their_lines(&net);
    let size = frame().map_size_m();
    let half = |p: &Pole| if p.model == WOOD5_PATH { 0.2 } else { 0.63 };
    for (i, p) in net.poles.iter().enumerate() {
        let inside = |v: f64| (1.0 - 1e-6..=size - 1.0).contains(&v);
        assert!(inside(p.at.0) && inside(p.at.1), "{p:?}");
        for kept in &surroundings.kept {
            let clear = match &kept.outline {
                Outline::Strip { line, half_m } => line
                    .windows(2)
                    .all(|w| from_segment(p.at, w[0], w[1]) >= half_m + 1.0 + half(p) - 1e-6),
                Outline::Ring { outer, .. } => {
                    let inside = p.at.0 > outer[0].0
                        && p.at.0 < outer[2].0
                        && p.at.1 > outer[0].1
                        && p.at.1 < outer[2].1;
                    !inside
                        && (0..4).all(|k| {
                            from_segment(p.at, outer[k], outer[(k + 1) % 4]) >= 1.0 + half(p) - 1e-6
                        })
                }
            };
            assert!(clear, "{p:?} too near {kept:?}");
        }
        for q in &net.poles[i + 1..] {
            assert!(gap(p.at, q.at) >= half(p) + half(q), "{p:?} {q:?}");
        }
    }
    assert!(longest(&net) <= 126.0, "{} m", longest(&net));
    // the line along the upper road stays on one side of it
    let along: Vec<&Pole> = net
        .spans
        .iter()
        .filter(|s| (10..=12).contains(&s.way))
        .flat_map(|s| [&net.poles[s.from.0], &net.poles[s.to.0]])
        .collect();
    let north = along[0].at.1 - 500.0;
    for p in along {
        assert!((p.at.1 - 500.0) * north > 0.0, "{net:#?}");
    }
    let mut shuffled = lines.clone();
    shuffled.reverse();
    assert_eq!(poles(&shuffled, &surroundings), net);
    let mut reversed = scene.clone();
    for way in reversed.0.ways.values_mut() {
        way.nodes.reverse();
    }
    assert_eq!(poles(&reversed.lines(), &surroundings), net);
}

fn from_segment(p: (f64, f64), a: (f64, f64), b: (f64, f64)) -> f64 {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let t = (((p.0 - a.0) * dx + (p.1 - a.1) * dy) / (dx * dx + dy * dy)).clamp(0.0, 1.0);
    (p.0 - a.0 - t * dx).hypot(p.1 - a.1 - t * dy)
}

#[test]
fn a_free_pole_past_the_end_of_a_built_road_stays() {
    let lines = straight(&[(280.0, 500.0), (340.0, 500.0), (400.0, 499.0)]);
    // the road was drawn to x = 400 and built to x = 390
    let net = poles(
        &lines,
        &road(
            &[(100.0, 500.0), (400.0, 500.0)],
            &[(100.0, 500.0), (390.0, 500.0)],
        ),
    );
    sound(&net);
    let p = pole(&net, "power/node/3/0");
    assert!(!p.moved, "{p:?}");
}

#[test]
fn a_lower_arm_points_to_its_line_when_the_spans_differ() {
    let mut s = Scene::default();
    s.node(9, 200.0, 200.0);
    s.pole(1, 203.5, 219.7);
    s.pole(2, 261.3, 251.4);
    s.pole(3, 230.0, 252.0);
    s.minor(10, &[1, 9]);
    s.minor(20, &[9, 2]);
    s.minor(30, &[3, 9]);
    let net = poles(&s.lines(), &Surroundings::default());
    sound(&net);
    assert_eq!(pole(&net, "power/node/9/0").model, J_PATH);
    arms_face_their_lines(&net);
}

#[test]
fn a_joint_faces_a_moved_neighbour_where_it_stands() {
    let mut s = Scene::default();
    s.node(9, 200.0, 200.0);
    s.pole(1, 180.0, 200.0);
    s.pole(2, 220.0, 200.0);
    s.pole(3, 200.0, 240.0);
    s.minor(10, &[1, 9]);
    s.minor(20, &[9, 2]);
    s.minor(30, &[3, 9]);
    // the eastern pole steps aside to the north
    let house = square(KeepKind::PlacedModel, 208.0, 188.0, 235.0, 202.0);
    let net = poles(&s.lines(), &house);
    let east = pole(&net, "power/node/2/0").at;
    assert!(east.1 > 202.0, "{east:?}");
    // z halves the angle between the two arms: it turns from north by half of what the eastern arm rose
    let want = -(east.1 - 200.0).atan2(east.0 - 200.0) / 2.0;
    let j = pole(&net, "power/node/9/0");
    assert!((j.yaw - want).abs() < 1e-3, "{j:?} {want}");
}

#[test]
fn a_span_up_to_126_m_is_joined_before_the_line_is_cut() {
    let lines = straight(&[
        (100.0, 100.0),
        (140.0, 100.0),
        (185.0, 100.0),
        (260.0, 100.0),
    ]);
    let mut s = square(KeepKind::WaterBank, 120.0, 60.0, 165.0, 140.0);
    s.merge(square(KeepKind::Lot, 150.0, 60.0, 189.5, 140.0));
    let net = poles(&lines, &s);
    sound(&net);
    assert_eq!(
        (net.poles.len(), net.dropped, net.interruptions.len()),
        (3, 1, 0),
        "{net:#?}"
    );
    assert!((90.0..=126.0).contains(&longest(&net)), "{}", longest(&net));
}

#[test]
fn a_dropped_pole_is_moved_after_all_before_a_longer_span_is_joined() {
    // a sharp bend: the second pole is dropped at first, as its neighbours are 78 m apart; then the third finds no
    // place, and the first and the last are 148 m apart
    let lines = straight(&[
        (100.0, 100.0),
        (185.0, 100.0),
        (150.0, 160.0),
        (150.0, 240.0),
    ]);
    let mut s = square(KeepKind::Lot, 150.0, 80.0, 189.5, 125.0);
    s.merge(square(KeepKind::WaterBank, 112.0, 130.0, 180.0, 190.0));
    let net = poles(&lines, &s);
    sound(&net);
    assert_eq!(
        pole_ids(&net),
        ["power/node/1/0", "power/node/2/0", "power/node/4/0"],
        "{net:#?}"
    );
    assert_eq!(net.interruptions, Vec::new());
    assert!(longest(&net) <= 126.0, "{}", longest(&net));
}

#[test]
fn a_pole_does_not_cross_its_road_past_the_end_of_a_way() {
    // one straight road of 4 m, mapped as two ways that meet at x = 300
    let way = |from: f64, to: f64| {
        let mut s = road(&[(from, 500.0), (to, 500.0)], &[(from, 500.0), (to, 500.0)]);
        s.lines[0].half_width_m = 2.0;
        s.kept = vec![strip_of(KeepKind::Road, &s.lines[0].built[0].clone(), 2.0)];
        s
    };
    for x in [296.0, 299.0, 300.0] {
        let lines = straight(&[
            (160.0, 500.0),
            (230.0, 500.0),
            (x, 500.0),
            (370.0, 500.0),
            (440.0, 500.0),
        ]);
        let mut s = way(100.0, 300.0);
        s.merge(way(300.0, 500.0));
        s.merge(square(KeepKind::Building, 287.0, 502.5, 311.0, 530.0));
        s.merge(square(KeepKind::Building, 150.0, 470.0, 240.0, 497.5));
        let net = poles(&lines, &s);
        sound(&net);
        assert_eq!((net.poles.len(), net.dropped), (5, 0), "{x}: {net:#?}");
        assert!(net.poles.iter().all(|p| p.at.1 > 502.0), "{x}: {net:#?}");
    }
}
